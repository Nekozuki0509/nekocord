//! 受け取ったデータを別のサービスに渡しても、そのまま操作できること。

mod common;

use common::Mock;
use nekocord::{
    Bot, ChannelId, Discord, GuildId, Member, Message, Role,
    nekobus::{LocalBus, Service},
};
use serde_json::json;

#[tokio::test(flavor = "multi_thread")]
async fn models_keep_their_target_across_services() {
    let mut mock = Mock::start().await;
    let bus = LocalBus::new();
    let mut host = Service::on_bus(&bus, "discord-transfer");
    host.add(Discord::host("t").named("transfer").api_proxy(&mock.http).gateway_url(&mock.gateway));
    let mut other = Service::on_bus(&bus, "other");
    Bot::named(&mut other, "transfer");
    other.handle("use_them", |_, (member, role, message): (Member, Role, Message)| async move {
        member.kick().await?;
        role.delete().await?;
        message.delete().await?;
        Ok(())
    });
    let mut sender = Service::on_bus(&bus, "sender");
    let ctx = sender.ctx();
    let bot = Bot::named(&mut sender, "transfer");
    tokio::spawn(host.run());
    tokio::spawn(other.run());
    tokio::spawn(sender.run());
    mock.connected().await;

    mock.on(|r| {
        let body = match r.path.as_str() {
            "guilds/3/members/2" => json!({"user": {"id": "2", "username": "u"}, "roles": []}),
            "guilds/3/roles/7" => json!({"id": "7", "name": "r"}),
            "channels/5/messages/100" => common::message(100, 5, "x"),
            _ => return None,
        };
        (r.method == "GET").then_some((200, body))
    });
    let guild = bot.guild(GuildId(3));
    let member = guild.member(2u64).fetch().await.unwrap();
    let role = guild.role(7u64).fetch().await.unwrap();
    let message = bot.channel(ChannelId(5)).message(100u64).fetch().await.unwrap();

    // JSON にして戻しても操作先は残る
    let again: Member = serde_json::from_value(serde_json::to_value(&member).unwrap()).unwrap();
    assert_eq!(*again, *member);

    let () = ctx.call("other", "use_them", &(member, role, message)).await.unwrap();
    mock.expect("DELETE", "guilds/3/members/2").await;
    mock.expect("DELETE", "guilds/3/roles/7").await;
    mock.expect("DELETE", "channels/5/messages/100").await;
}
