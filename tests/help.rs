//! ホストが自動で作る `/help`。
mod common;

use common::Mock;
use nekocord::{Bot, Cmd, Discord, Permissions, Type, command, group, nekobus::{LocalBus, Service}};
use serde_json::{Value, json};

async fn nothing(_: Cmd) -> anyhow::Result<()> {
    Ok(())
}

fn use_help(permissions: &str, options: Value) -> Value {
    json!({
        "type": 2, "id": "1", "token": "tok", "application_id": "999", "guild_id": "2", "channel_id": "5",
        "member": {"user": {"id": "3", "username": "u"}, "roles": [], "permissions": permissions},
        "data": {"name": "help", "options": options},
    })
}

async fn answer(mock: &mut Mock, data: Value) -> Value {
    mock.event("INTERACTION_CREATE", data);
    mock.expect("POST", "interactions/1/tok/callback").await.json()
}

fn text(reply: &Value) -> String {
    reply["data"]["embeds"][0]["description"].as_str().unwrap_or_default().to_string()
}

#[tokio::test(flavor = "multi_thread")]
async fn help_lists_commands_of_every_service() {
    let mut mock = Mock::start().await;
    mock.on(|r| (r.path == "applications/999/commands").then(|| (200, json!({"id": "77"}))));
    let bus = LocalBus::new();
    let mut host = Service::on_bus(&bus, "discord");
    host.add(Discord::host("t").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run());
    mock.connected().await;

    let mut bank = Service::on_bus(&bus, "bank");
    Bot::new(&mut bank).commands([
        command("create", "口座を作る").arg("name", Type::STRING, "口座の名前").handle(async |_: Cmd, _: String| anyhow::Ok(())),
        command("init", "パネルを置く").permission(Permissions::ADMINISTRATOR).handle(nothing),
        group("admin", "管理用").commands([
            command("reset", "全部消す").permission(Permissions::MANAGE_GUILD).include_channels([5u64]).handle(nothing),
        ]),
    ]);
    tokio::spawn(bank.run());
    mock.expect("POST", "applications/999/commands").await;
    let mut shop = Service::on_bus(&bus, "shop");
    Bot::new(&mut shop).command("buy", "買う").handle(nothing);
    tokio::spawn(shop.run());
    mock.expect("POST", "applications/999/commands").await;
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    // 普通の人: 使えるものだけが、本人にだけ見える
    let reply = answer(&mut mock, use_help("0", json!([]))).await;
    assert_eq!(reply["data"]["flags"], 64);
    let all = text(&reply);
    assert!(all.contains("</bank create:77> 口座を作る") && all.contains("</shop buy:77> 買う"), "{all}");
    assert!(!all.contains("init") && !all.contains("reset") && !all.contains('🔒'), "{all}");

    // 途中まで指定すると、その下だけ
    let admin = "8";
    let only = |q: &str| json!([{"name": "command", "type": 3, "value": q}]);
    let bank = text(&answer(&mut mock, use_help(admin, only("bank"))).await);
    assert!(bank.contains("create") && bank.contains("</bank admin reset:77>") && !bank.contains("shop"), "{bank}");
    let group = text(&answer(&mut mock, use_help(admin, only("/Bank  admin"))).await);
    assert!(group.contains("reset") && !group.contains("create"), "{group}");
    // 1つだけなら引数も出る
    let one = answer(&mut mock, use_help("0", only("bank create"))).await;
    assert_eq!(one["data"]["embeds"][0]["title"], "/bank create");
    assert!(text(&one).contains("`name` 口座の名前"), "{one}");
    // 語の途中では当てはまらない。使えないものは、あることも教えない
    for q in ["ban", "bank init"] {
        let none = answer(&mut mock, use_help("0", only(q))).await;
        assert!(none["data"]["content"].as_str().unwrap().contains("ありません"), "{none}");
    }

    // 全員に見せるのは管理者だけ。権限と制限も出る
    let public = json!([{"name": "public", "type": 5, "value": true}]);
    let refused = answer(&mut mock, use_help("0", public.clone())).await;
    assert!(refused["data"]["content"].as_str().unwrap().contains("管理者だけ") && refused["data"]["flags"] == 64);
    let shown = answer(&mut mock, use_help(admin, public)).await;
    assert_eq!(shown["data"]["flags"], 0);
    let all = text(&shown);
    println!("{all}");
    assert!(all.contains("🔒 権限: 管理者\n") && all.contains("🔒 権限: サーバー管理、使える場所: <#5>"), "{all}");

    // 付いているボタンで、押した人の分が本人にだけ見える
    let button = &shown["data"]["components"][0]["components"][0]["custom_id"];
    let mut press = use_help("0", json!([]));
    press["type"] = json!(3);
    press["data"] = json!({"custom_id": button, "component_type": 2});
    let mine = answer(&mut mock, press).await;
    assert_eq!(mine["type"], 4);
    assert_eq!(mine["data"]["flags"], 64);
    assert!(text(&mine).contains("create") && !text(&mine).contains("init"));

    // 入力中の候補
    let mut typing = use_help("0", json!([{"name": "command", "type": 3, "value": "ban", "focused": true}]));
    typing["type"] = json!(4);
    let choices = answer(&mut mock, typing).await;
    let values: Vec<_> = choices["data"]["choices"].as_array().unwrap().iter().map(|c| c["value"].clone()).collect();
    assert_eq!(values, ["bank", "bank create"]);
}

/// 長い一覧は、Discord の上限に収まるように分ける。
#[tokio::test(flavor = "multi_thread")]
async fn long_help_is_split() {
    let mut mock = Mock::start().await;
    let mut service = Service::local("discord");
    service.add(Discord::host("t").api_proxy(&mock.http).gateway_url(&mock.gateway));
    let long = "あ".repeat(95);
    let bot = Bot::new(&mut service);
    for g in 0..4 {
        bot.commands([group(&format!("g{g}"), "まとまり")
            .commands((0..25).map(|i| command(&format!("c{i}"), &long).handle(nothing)))]);
    }
    tokio::spawn(service.run());
    mock.connected().await;
    mock.expect("POST", "applications/999/commands").await;
    let mut total = 0;
    let first = answer(&mut mock, use_help("0", json!([]))).await;
    let mut page = text(&first);
    loop {
        assert!(page.chars().count() <= 4096);
        total += page.matches("あ`").count() + page.matches(&long).count();
        if total == 100 {
            break;
        }
        let next = mock.expect("POST", "webhooks/999/tok").await.json();
        assert_eq!(next["flags"], 64);
        page = next["embeds"][0]["description"].as_str().unwrap().to_string();
    }
}
