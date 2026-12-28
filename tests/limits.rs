//! 使える人の制限と、接続の設定。
mod common;

use common::Mock;
use nekocord::{
    BOT, Button, Discord, Intents, MessageCreate, Press, RoleId,
    nekobus::{LocalBus, Service},
};
use serde_json::{Value, json};

fn press(custom_id: &str, user: u64, roles: &[&str]) -> Value {
    json!({"id": "55", "application_id": "999", "type": 3, "token": "tk", "guild_id": "3", "channel_id": "5",
        "member": {"user": {"id": user.to_string(), "username": "u"}, "roles": roles, "permissions": "0"},
        "message": common::message(100, 5, "x"),
        "data": {"component_type": 2, "custom_id": custom_id}})
}

#[tokio::test(flavor = "multi_thread")]
async fn filters_and_components() {
    let mut mock = Mock::start().await;
    let bot = BOT.named("lim");
    let mut service = Service::local("main");
    service.add(
        Discord::host("t")
            .named("lim")
            .intents(Intents::MESSAGE_CONTENT)
            .api_proxy(&mock.http)
            .gateway_url(&mock.gateway),
    );
    bot.on(|m: MessageCreate| async move { m.reply("はい").await.map(drop) })
        .filter(|m| m.content.starts_with('!'))
        .exclude_users([9u64]);
    bot.component("add").include_roles([RoleId(10)]).filter(|p| p.user.id.0 != 7).handle(
        |press: Press, key: String| async move { press.set_message(format!("{key} ok")).await.map(drop) },
    );
    service.add(bot);
    tokio::spawn(service.run());
    mock.connected().await;

    // 既定の Intent に足される
    let intents = mock.identify.lock().unwrap()["intents"].as_u64().unwrap();
    let has = |i: Intents| intents & i.bits() == i.bits();
    assert!(has(Intents::MESSAGE_CONTENT | Intents::GUILD_MESSAGES | Intents::GUILDS));
    assert!(!has(Intents::GUILD_MEMBERS) && !has(Intents::GUILD_PRESENCES));

    let say = |user: u64, text: &str| {
        mock.event(
            "MESSAGE_CREATE",
            json!({"id": "7", "channel_id": "5", "content": text, "author": {"id": user.to_string(), "username": "u"}}),
        );
    };
    say(2, "無視する");
    say(9, "!除外された人");
    say(2, "!返事する");
    let r = mock.request().await;
    assert_eq!(r.json()["message_reference"]["message_id"], "7");
    mock.quiet().await;

    let button = bot.button("add", "k", Button::primary("増やす")).unwrap();
    let id = button["custom_id"].as_str().unwrap().to_string();
    for (user, roles, ok) in [(2, vec!["10"], true), (2, vec![], false), (7, vec!["10"], false)] {
        mock.event("INTERACTION_CREATE", press(&id, user, &roles));
        mock.expect("POST", "interactions/55/tk/callback").await;
        let r = mock.request().await;
        let want = if ok { "k ok" } else { "操作できません" };
        assert_eq!(r.json()["content"], want, "user {user}");
    }
}

/// 接続役のサービス名は変えられる。
#[tokio::test(flavor = "multi_thread")]
async fn host_can_be_renamed() {
    let mut mock = Mock::start().await;
    let bot = BOT.named("ren");
    let bus = LocalBus::new();
    let mut app = Service::on_bus(&bus, "app");
    app.add(bot.hosted_by("gateway"));
    let ctx = app.ctx();
    tokio::spawn(app.run());
    // 同じプロセス内では接続役が名前を上書きするので、別の名前で受けて、宛先だけを確かめる
    let mut fake = Service::on_bus(&bus, "gateway");
    fake.handle("discord.ren.action", |_, _: nekocord::wire::Action| async move {
        anyhow::Ok(Ok::<String, nekocord::ApiError>("{\"id\":\"1\",\"channel_id\":\"5\"}".into()))
    });
    tokio::spawn(fake.run());
    let sent = bot.channel(5u64).send("x").await.unwrap();
    assert_eq!(sent.id.0, 1);
    drop(ctx);
    mock.quiet().await;
}
