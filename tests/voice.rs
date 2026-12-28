//! 音声と Gateway の操作。実際の音声サーバーは使わない。
mod common;

use std::time::Duration;

use common::Mock;
use nekocord::{ApiError, BOT, Discord, UserId, nekobus::Service};
use serde_json::{Value, json};
use tokio::time::timeout;

async fn command(mock: &mut Mock, op: u64) -> Value {
    loop {
        let value = timeout(Duration::from_secs(10), mock.commands.recv()).await.expect("gateway").unwrap();
        if value["op"] == op {
            return value["d"].clone();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn presence_members_and_voice() {
    let mut mock = Mock::start().await;
    let bot = BOT.named("vc");
    let mut service = Service::local("main");
    service.add(Discord::host("t").named("vc").api_proxy(&mock.http).gateway_url(&mock.gateway));
    service.add(bot);
    tokio::spawn(service.run());
    mock.connected().await;
    tokio::time::sleep(Duration::from_millis(300)).await;

    bot.set_playing("Minecraft").await.unwrap();
    let d = command(&mut mock, 3).await;
    assert_eq!(d["activities"][0]["name"], "Minecraft");
    assert_eq!(d["status"], "online");
    bot.set_status(nekocord::Status::Idle).await.unwrap();
    let d = command(&mut mock, 3).await;
    assert_eq!(d["status"], "idle");
    assert_eq!(d["activities"][0]["name"], "Minecraft", "前の内容が残る");

    let guild = bot.guild(10u64);
    guild.request_members().query("ne").limit(5).await.unwrap();
    assert_eq!(command(&mut mock, 8).await, json!({"guild_id": "10", "query": "ne", "limit": 5}));
    guild.request_members().users([UserId(3)]).await.unwrap();
    assert_eq!(command(&mut mock, 8).await, json!({"guild_id": "10", "user_ids": ["3"]}));

    // 参加していない間の操作
    let vc = guild.voice();
    assert!(matches!(vc.play_bytes(vec![0u8]).await, Err(ApiError::Invalid(_))));
    assert!(matches!(vc.skip().await, Err(ApiError::Invalid(_))));
    assert!(matches!(vc.leave().await, Err(ApiError::Invalid(_))));

    // 参加: Gateway に op 4 を送り、返事がなければ失敗する
    let join = tokio::spawn(async move { guild.voice().join(20u64).timeout(Duration::from_secs(30)).await });
    let d = command(&mut mock, 4).await;
    assert_eq!(
        d["channel_id"]
            .as_str()
            .map(str::to_string)
            .or_else(|| d["channel_id"].as_u64().map(|v| v.to_string())),
        Some("20".into())
    );
    mock.event(
        "VOICE_STATE_UPDATE",
        json!({"guild_id": "10", "channel_id": "20", "user_id": "1",
        "session_id": "vs", "deaf": false, "mute": false, "self_deaf": false, "self_mute": false,
        "self_video": false, "suppress": false, "request_to_speak_timestamp": null}),
    );
    mock.event("VOICE_SERVER_UPDATE", json!({"guild_id": "10", "token": "v", "endpoint": "127.0.0.1:1"}));
    let result = join.await.unwrap();
    assert!(result.is_err(), "偽の音声サーバーには接続できない: {result:?}");
}
