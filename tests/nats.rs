//! ホストと処理を NATS で分けた場合。`NEKOCORD_TEST_NATS=nats://127.0.0.1:4222` で動く。
mod common;

use std::time::Duration;

use common::Mock;
use nekocord::{Bot, Cmd, Discord, MessageCreate, nekobus::Service};
use serde_json::json;
use tokio::sync::mpsc::UnboundedSender;

#[tokio::test(flavor = "multi_thread")]
async fn split_over_nats() {
    let Ok(url) = std::env::var("NEKOCORD_TEST_NATS") else { return };
    let mut mock = Mock::start().await;
    // 1つのプロセス内のテストなので、ホストと処理は名前を分けた2つの Service にする
    let mut host = Service::nats("nekocord-test", "discord-nats", &url).await.unwrap();
    host.add(Discord::host("t").named("nats").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run());
    mock.connected().await;

    let mut app = Service::nats("nekocord-test", "app-nats", &url).await.unwrap();
    let bot = Bot::named(&mut app, "nats");
    bot.on(|m: MessageCreate| async move {
        if m.content == "ping" {
            m.reply("pong").await?;
        }
        anyhow::Ok(())
    });
    bot.command("hello", "あいさつ").handle(|cx: Cmd| async move {
        cx.reply("こんにちは").await?;
        anyhow::Ok(())
    });
    tokio::spawn(app.run());

    let registered = mock.expect("POST", "applications/999/commands").await;
    assert_eq!(registered.json()["name"], "app-nats");
    tokio::time::sleep(Duration::from_millis(500)).await;

    mock.event("MESSAGE_CREATE", common::message(7, 5, "ping"));
    let reply = mock.expect("POST", "channels/5/messages").await;
    assert_eq!(reply.json()["content"], "pong");

    mock.event(
        "INTERACTION_CREATE",
        json!({
            "type": 2, "id": "1", "token": "tok", "application_id": "999", "guild_id": "2", "channel_id": "5",
            "member": {"user": {"id": "3", "username": "u"}, "roles": [], "permissions": "0"},
            "data": {"name": "app-nats", "options": [{"type": 1, "name": "hello", "options": []}]},
        }),
    );
    let done = mock.expect("PATCH", "webhooks/999/tok/messages/@original").await;
    assert_eq!(done.json()["content"], "こんにちは");

    bot.channel(5u64).send("あとで").queued().await.unwrap();
    let queued = mock.expect("POST", "channels/5/messages").await;
    assert_eq!(queued.json()["content"], "あとで");
    // ジョブの完了を返す前に終了すると、次の実行で再配送を待つことになる
    tokio::time::sleep(Duration::from_millis(500)).await;
}

async fn keep_host(project: &str, url: &str, mock: &Mock) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    let mut host = Service::nats(project, "discord-keep", url).await.unwrap();
    host.add(Discord::host("t").named("keep").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run())
}

async fn keep_app(project: &str, url: &str, tx: UnboundedSender<String>) -> tokio::task::JoinHandle<anyhow::Result<()>> {
    let mut app = Service::nats(project, "app-keep", url).await.unwrap();
    Bot::named(&mut app, "keep").on_durable(move |m: MessageCreate| {
        let tx = tx.clone();
        async move { tx.send(m.content.clone()) }
    });
    tokio::spawn(app.run())
}

/// ホストが、処理側の止まっている間に再起動しても、取りこぼせないイベントは残る。
#[tokio::test(flavor = "multi_thread")]
async fn durable_events_survive_restarts() {
    let Ok(url) = std::env::var("NEKOCORD_TEST_NATS") else { return };
    let mut mock = Mock::start().await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let project = format!("keep-{}", std::process::id());
    let host = keep_host(&project, &url, &mock).await;
    let app = keep_app(&project, &url, tx.clone()).await;
    mock.connected().await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    mock.event("MESSAGE_CREATE", common::message(1, 5, "起動中"));
    let got = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert_eq!(got.unwrap(), "起動中");

    app.abort();
    host.abort();
    tokio::time::sleep(Duration::from_millis(300)).await;
    keep_host(&project, &url, &mock).await;
    mock.connected().await;
    mock.event("MESSAGE_CREATE", common::message(2, 5, "停止中"));
    tokio::time::sleep(Duration::from_millis(500)).await;
    keep_app(&project, &url, tx).await;
    let got = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap();
    assert_eq!(got.unwrap(), "停止中");
}

fn hello() -> serde_json::Value {
    json!({
        "type": 2, "id": "1", "token": "tok", "application_id": "999", "guild_id": "2", "channel_id": "5",
        "member": {"user": {"id": "3", "username": "u"}, "roles": [], "permissions": "0"},
        "data": {"name": "app-keep", "options": [{"type": 1, "name": "hello", "options": []}]},
    })
}

/// ホストだけが再起動しても、動き続けている処理側がコマンドを登録し直す。登録が届いていなければ、使われたときに聞く。
#[tokio::test(flavor = "multi_thread")]
async fn commands_survive_a_host_restart() {
    let Ok(url) = std::env::var("NEKOCORD_TEST_NATS") else { return };
    let mut mock = Mock::start().await;
    let project = format!("again-{}", std::process::id());
    let host = keep_host(&project, &url, &mock).await;
    mock.connected().await;

    let mut app = Service::nats(&project, "app-keep", &url).await.unwrap();
    let ctx = app.ctx();
    Bot::named(&mut app, "keep").command("hello", "あいさつ").handle(|cx: Cmd| async move {
        cx.reply("こんにちは").await?;
        anyhow::Ok(())
    });
    let app = tokio::spawn(app.run());
    mock.expect("POST", "applications/999/commands").await;

    host.abort();
    tokio::time::sleep(Duration::from_millis(300)).await;
    keep_host(&project, &url, &mock).await;
    mock.connected().await;
    let again = mock.expect("POST", "applications/999/commands").await;
    assert_eq!(again.json()["name"], "app-keep");
    mock.event("INTERACTION_CREATE", hello());
    let done = mock.expect("PATCH", "webhooks/999/tok/messages/@original").await;
    assert_eq!(done.json()["content"], "こんにちは");

    // 登録が届かなかった状態にする
    let forget = json!({"service": "app-keep", "commands": []});
    let forgot: Result<(), String> = ctx.call("discord-keep", "discord.keep.register", &forget).await.unwrap();
    forgot.unwrap();
    mock.event("INTERACTION_CREATE", hello());
    let done = mock.expect("PATCH", "webhooks/999/tok/messages/@original").await;
    assert_eq!(done.json()["content"], "こんにちは");

    // 処理側が本当に止まっていれば、そう答える
    app.abort();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let forgot: Result<(), String> = ctx.call("discord-keep", "discord.keep.register", &forget).await.unwrap();
    forgot.unwrap();
    mock.event("INTERACTION_CREATE", hello());
    let notice = mock.expect("POST", "interactions/1/tok/callback").await;
    assert_eq!(notice.json()["data"]["content"], "停止中です");
}
