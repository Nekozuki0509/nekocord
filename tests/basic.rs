mod common;

use common::Mock;
use nekocord::{
    ApiError, BOT, ChannelId, Cmd, Discord, Member, MessageCreate, Permissions, Type,
    nekobus::{LocalBus, Service},
};
use serde_json::json;

const CH: ChannelId = ChannelId(5);

#[tokio::test(flavor = "multi_thread")]
async fn event_reply_in_one_process() {
    let mut mock = Mock::start().await;
    let bot = BOT.named("t1");
    let mut service = Service::local("main");
    service.add(Discord::host("token").named("t1").api_proxy(&mock.http).gateway_url(&mock.gateway));
    bot.on(|m: MessageCreate| async move {
        if m.content == "ping" {
            m.reply("pong").await?;
        }
        anyhow::Ok(())
    })
    .exclude_bots();
    service.add(bot);
    tokio::spawn(service.run());
    mock.connected().await;

    mock.event(
        "MESSAGE_CREATE",
        json!({"id": "7", "channel_id": "5", "content": "ping", "author": {"id": "2", "username": "u"}}),
    );
    let r = mock.expect("POST", "channels/5/messages").await;
    assert_eq!(r.json()["content"], "pong");
    assert_eq!(r.json()["message_reference"]["message_id"], "7");
    assert!(r.headers.contains("authorization: bot token"));

    // イベントの外から
    let sent = bot.channel(CH).send("外から").reason("理由").await.unwrap();
    assert_eq!(sent.content, "外から");
    let r = mock.expect("POST", "channels/5/messages").await;
    assert!(r.headers.contains("x-audit-log-reason: %e7%90%86%e7%94%b1"), "{}", r.headers);

    // Discord が拒否した場合
    mock.on(|r| (r.path == "channels/6/messages").then(|| (403, json!({"code": 50013, "message": "no"}))));
    let e = bot.channel(6u64).send("x").await.unwrap_err();
    assert!(matches!(e, ApiError::Api { status: 403, code: 50013, .. }), "{e:?}");
}

async fn give(cx: Cmd, member: Member, item: String, count: Option<i64>) -> anyhow::Result<()> {
    cx.reply(format!("{} に {item} x{}", member.display_name(), count.unwrap_or(1))).await?;
    Ok(())
}

fn interaction(sub: &str, options: serde_json::Value, permissions: &str) -> serde_json::Value {
    json!({"id": "55", "application_id": "999", "type": 2, "token": "tk", "guild_id": "3",
        "channel_id": "5",
        "member": {"user": {"id": "2", "username": "u"}, "roles": [], "permissions": permissions},
        "data": {"name": "svc", "options": [{"type": 1, "name": sub, "options": options}],
            "resolved": {"users": {"9": {"id": "9", "username": "neko"}}, "members": {"9": {"roles": []}}}}})
}

#[tokio::test(flavor = "multi_thread")]
async fn command_from_separate_service() {
    let mut mock = Mock::start().await;
    let bus = LocalBus::new();
    let bot = BOT.named("t2");
    // 同じプロセス内で、ホストと利用側を別の Service にする
    let mut host = Service::on_bus(&bus, "discord-t2");
    host.add(Discord::host("token").named("t2").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run());
    mock.connected().await;

    let mut service = Service::on_bus(&bus, "svc");
    bot.command("give", "渡す")
        .permission(Permissions::ADMINISTRATOR)
        .arg("member", Type::MEMBER, "相手")
        .arg(
            "item",
            Type::STRING.autocomplete(|ac| async move {
                Ok((0..40).map(|i| format!("{}{i}", ac.input())).collect::<Vec<_>>())
            }),
            "アイテム",
        )
        .arg("count", Type::INTEGER.range(1..=64).optional(), "個数")
        .handle(give);
    bot.command("fail", "失敗する").handle(|_cx: Cmd| async move { Err::<(), _>(anyhow::anyhow!("x")) });
    service.add(bot);
    tokio::spawn(service.run());

    let r = mock.expect("POST", "applications/999/commands").await;
    let body = r.json();
    assert_eq!(body["name"], "svc");
    assert_eq!(body["options"][0]["options"][2]["max_value"], 64);
    assert!(body["default_member_permissions"].is_null());

    let options =
        json!([{"name": "member", "type": 6, "value": "9"}, {"name": "item", "type": 3, "value": "魚"}]);
    mock.event("INTERACTION_CREATE", interaction("give", options.clone(), "8"));
    let r = mock.expect("POST", "interactions/55/tk/callback").await;
    assert_eq!(r.json()["type"], 5);
    let r = mock.expect("PATCH", "webhooks/999/tk/messages/@original").await;
    assert_eq!(r.json()["content"], "neko に 魚 x1");

    // 権限がない
    mock.event("INTERACTION_CREATE", interaction("give", options, "0"));
    let r = mock.expect("POST", "interactions/55/tk/callback").await;
    assert_eq!(r.json()["data"]["content"], "権限がありません");

    // エラーは既定で本人に知らせる(公開の「考え中」は消してから)
    mock.event("INTERACTION_CREATE", interaction("fail", json!([]), "0"));
    mock.expect("DELETE", "webhooks/999/tk/messages/@original").await;
    let r = mock.expect("POST", "webhooks/999/tk").await;
    assert_eq!(r.json()["content"], "失敗しました");
    assert_eq!(r.json()["flags"], 64);

    // 補完は25件まで
    let mut ac =
        interaction("give", json!([{"name": "item", "type": 3, "value": "a", "focused": true}]), "0");
    ac["type"] = json!(4);
    mock.event("INTERACTION_CREATE", ac);
    let r = mock.expect("POST", "interactions/55/tk/callback").await;
    assert_eq!(r.json()["type"], 8);
    assert_eq!(r.json()["data"]["choices"].as_array().unwrap().len(), 25);
    assert_eq!(r.json()["data"]["choices"][1]["value"], "a1");
}
