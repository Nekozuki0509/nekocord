//! コマンド、ボタン、イベントの処理から、他のサービスを呼ぶ。
mod common;

use common::Mock;
use nekocord::{
    BOT, Button, Cmd, Discord, MessageCreate, Press,
    nekobus::{Event, Job, LocalBus, Report, Rpc, SERVICE_REPORT, Service, ServiceName},
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::mpsc;

struct Other;
impl ServiceName for Other {
    fn name(&self) -> &'static str {
        "other"
    }
}

#[derive(Serialize, Deserialize)]
struct Double(u32);
impl Rpc for Double {
    const SERVICE: &'static dyn ServiceName = &Other;
    const OP: &'static str = "double";
    type Res = u32;
}

#[derive(Serialize, Deserialize)]
struct Work(String);
impl Job for Work {
    const SERVICE: &'static dyn ServiceName = &Other;
    const OP: &'static str = "work";
}

#[derive(Serialize, Deserialize)]
struct Done(String);
impl Event for Done {
    const TOPIC: &'static str = "call.done";
}

fn interaction(kind: u8, data: serde_json::Value) -> serde_json::Value {
    json!({"id": "55", "application_id": "999", "type": kind, "token": "tk", "guild_id": "3", "channel_id": "5",
        "member": {"user": {"id": "2", "username": "u"}, "roles": [], "permissions": "0"}, "data": data})
}

#[tokio::test(flavor = "multi_thread")]
async fn handlers_can_call_other_services() {
    let mut mock = Mock::start().await;
    let bus = LocalBus::new();
    let bot = BOT.named("call");
    // 載せる前は、分かるエラーになる
    assert!(bot.request(&Double(1)).await.is_err());

    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    let mut other = Service::on_bus(&bus, "other");
    other.serve(|_, Double(x)| async move { Ok(x * 2) });
    let t = tx.clone();
    other.serve_job(move |_, Work(s)| {
        let t = t.clone();
        async move { Ok(t.send(s)?) }
    });
    let t = tx.clone();
    other.subscribe(move |_, Done(s)| {
        let t = t.clone();
        async move { Ok(t.send(s)?) }
    });
    other.on_durable_event(SERVICE_REPORT, move |_, r: Report| {
        let t = tx.clone();
        async move { Ok(t.send(format!("{}: {}", r.service, r.text))?) }
    });
    tokio::spawn(other.run());

    let mut app = Service::on_bus(&bus, "app");
    bot.command("double", "2倍").handle(|cx: Cmd| async move {
        let n = cx.request(&Double(21)).await?;
        cx.submit(&Work("job".into())).await?;
        cx.reply(n.to_string()).await?;
        anyhow::Ok(())
    });
    bot.component("go").handle(|press: Press, key: String| async move {
        press.publish(&Done(key)).await?;
        anyhow::Ok(())
    });
    bot.on(move |m: MessageCreate| async move {
        bot.notify(m.content.clone()).await?;
        anyhow::Ok(())
    });
    app.add(bot);
    tokio::spawn(app.run());
    // 1プロセスで分けるときは、処理側を先に載せる(先に載せた方の名前で動くため)
    let mut host = Service::on_bus(&bus, "discord-call");
    host.add(Discord::host("t").named("call").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run());
    mock.connected().await;
    mock.expect("POST", "applications/999/commands").await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    let command = json!({"name": "app", "options": [{"type": 1, "name": "double", "options": []}]});
    mock.event("INTERACTION_CREATE", interaction(2, command));
    let reply = mock.expect("PATCH", "webhooks/999/tk/messages/@original").await;
    assert_eq!(reply.json()["content"], "42");
    assert_eq!(rx.recv().await.unwrap(), "job");

    mock.event("MESSAGE_CREATE", common::message(1, 5, "知らせ"));
    let text = rx.recv().await.unwrap();
    assert_eq!(text, "app: 知らせ");

    let button = bot.button("go", "k", Button::primary("x")).unwrap();
    let button = serde_json::to_value(button).unwrap();
    mock.event("INTERACTION_CREATE", interaction(3, json!({"custom_id": button["custom_id"], "component_type": 2})));
    assert_eq!(rx.recv().await.unwrap(), "k");
}
