//! ホストと処理を NATS で分けた場合。`NEKOCORD_TEST_NATS=nats://127.0.0.1:4222` で動く。
mod common;

use std::time::Duration;

use common::Mock;
use nekocord::{BOT, Cmd, Discord, MessageCreate, nekobus::Service};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn split_over_nats() {
    let Ok(url) = std::env::var("NEKOCORD_TEST_NATS") else { return };
    let mut mock = Mock::start().await;
    // 1つのプロセス内のテストなので、ホストと処理は名前を分けた2つの Service にする
    let bot = BOT.named("nats");
    let mut host = Service::nats("nekocord-test", "discord-nats", &url).await.unwrap();
    host.add(Discord::host("t").named("nats").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run());
    mock.connected().await;

    let mut app = Service::nats("nekocord-test", "app-nats", &url).await.unwrap();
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
    app.add(bot);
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
