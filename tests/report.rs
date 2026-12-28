//! 警告とエラーが、管理者のチャンネルに投稿される。`NEKOCORD_TEST_NATS` があれば NATS も使う。
mod common;

use std::time::Duration;

use common::Mock;
use nekocord::{
    BOT, Discord, MessageCreate, ReportTo,
    nekobus::{LocalBus, Service},
};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn problems_are_posted_with_mentions() {
    let mut mock = Mock::start().await;
    let nats = std::env::var("NEKOCORD_TEST_NATS").ok();
    let bus = LocalBus::new();
    let project = format!("report-{}", std::process::id());
    let open = async |name: &str| match &nats {
        Some(url) => Service::nats(&project, name, url).await.unwrap(),
        None => Service::on_bus(&bus, name),
    };

    let bot = BOT.named("rep");
    bot.on(|_: MessageCreate| async move { anyhow::bail!("```@everyone だめ") });
    let mut app = open("app").await;
    app.add(bot);
    let ctx = app.ctx();
    // 知らせは、プロセスで先に動いたサービス(普段は1つだけ)の名前になる
    let app = tokio::spawn(app.run_with(async |_| {
        // NATS は、受ける相手が一度もいないと残さないので、ホストを待つ
        tokio::time::sleep(Duration::from_secs(1)).await;
        tracing::warn!("準備の警告");
        Ok(())
    }));
    tokio::time::sleep(Duration::from_millis(100)).await;

    let mut host = open("discord-rep").await;
    let to = ReportTo::channel(77u64).user(8u64).role(9u64);
    host.add(Discord::host("t").named("rep").api_proxy(&mock.http).gateway_url(&mock.gateway).report_to(to));
    tokio::spawn(host.run());
    mock.connected().await;

    let post = mock.expect("POST", "channels/77/messages").await.json();
    let text = post["content"].as_str().unwrap();
    assert!(text.starts_with("<@8> <@&9> 🟡 警告 **app**") && text.contains("準備の警告"), "{text}");
    assert_eq!(post["allowed_mentions"], json!({"users": ["8"], "roles": ["9"]}));

    // ハンドラの失敗は、同じ内容なら1回だけ
    for id in 0..3 {
        mock.event("MESSAGE_CREATE", common::message(id + 1, 5, "x"));
    }
    let post = mock.expect("POST", "channels/77/messages").await.json();
    let text = post["content"].as_str().unwrap();
    assert!(text.contains("🔴 エラー") && text.contains("だめ"), "{text}");
    assert_eq!(text.matches("```").count(), 2, "{text}");
    mock.quiet().await;

    ctx.notify("長".repeat(5000)).await.unwrap();
    let post = mock.expect("POST", "channels/77/messages").await.json();
    let text = post["content"].as_str().unwrap();
    assert!(text.contains("🔵 お知らせ") && text.chars().count() < 2000);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!app.is_finished());
}
