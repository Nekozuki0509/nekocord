mod common;

use std::{collections::HashSet, time::Duration};

use common::{Mock, Request};
use nekocord::{
    BOT, Bot, Button, ChannelId, Cmd, Discord, Modal, PanelButton, Press, choose, collect, nekobus::Service,
};
use serde_json::{Value, json};

fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

async fn restart(cx: Cmd) -> anyhow::Result<()> {
    choose!(cx.reply("再起動しますか？").include_users([cx.user.id]).timeout(secs(20)), {
        danger("今すぐ") as press => { press.set_message("再起動します").await?; }
        secondary("やめる") as press => { press.set_message("やめました").await?; }
        timeout => { cx.set_reply("時間切れです").await?; }
    });
    Ok(())
}

async fn join(cx: Cmd) -> anyhow::Result<()> {
    let mut players = HashSet::new();
    collect!(cx.reply("募集中").timeout(secs(20)), {
        success("参加") as press => {
            players.insert(press.user.id);
            press.set_message(format!("{}人", players.len())).await?;
        }
        primary("締め切る") as press => {
            if press.user.id == cx.user.id { break; }
            press.reply_private("募集した人だけ").await?;
        }
        timeout => {}
    });
    cx.reply(format!("締切 {}人", players.len())).await?;
    Ok(())
}

async fn quick(cx: Cmd) -> anyhow::Result<()> {
    choose!(cx.reply("すぐ切れる").timeout(Duration::from_millis(200)), {
        primary("a") as _press => {}
        timeout => { cx.set_reply("時間切れです").await?; }
    });
    Ok(())
}

async fn pick(cx: Cmd) -> anyhow::Result<()> {
    let items: Vec<String> = (0..30).map(|i| format!("item{i}")).collect();
    let picked = cx.reply("どれ？").select(&items, Clone::clone).timeout(secs(20)).wait().await?;
    if let Some((item, press)) = picked {
        press.reply(format!("{item} を選びました")).await?;
    }
    Ok(())
}

async fn form(cx: Cmd) -> anyhow::Result<()> {
    choose!(cx.reply("入力").timeout(secs(20)), {
        primary("開く").opens_modal() as press => {
            let modal = Modal::new("題").short("name", "名前").paragraph("memo", "メモ").optional();
            if let Some(submit) = press.open_modal(modal).timeout(secs(20)).await? {
                submit.set_message(format!("こんにちは {}", submit.get("name"))).await?;
            }
        }
        timeout => {}
    });
    Ok(())
}

async fn ask(cx: Cmd) -> anyhow::Result<()> {
    let ok = cx.confirm("本当に？").include_users([cx.user.id]).timeout(secs(20)).await?;
    cx.reply(format!("{ok}")).await?;
    let next = cx.channel().wait_message().include_users([cx.user.id]).timeout(secs(20)).await?;
    cx.reply(format!("次: {}", next.map(|m| m.content.clone()).unwrap_or_default())).await?;
    Ok(())
}

#[derive(Clone, Copy)]
struct RoleButton(u8);
impl PanelButton for RoleButton {
    fn id(&self) -> String {
        format!("role{}", self.0)
    }
    fn button(&self) -> Button {
        Button::primary(format!("ロール{}", self.0))
    }
}

fn command(name: &str) -> Value {
    json!({"id": "55", "application_id": "999", "type": 2, "token": "tk", "guild_id": "3",
        "channel_id": "5", "member": {"user": {"id": "2", "username": "u"}, "roles": [], "permissions": "0"},
        "data": {"name": "ui", "options": [{"type": 1, "name": name}]}})
}

fn press(token: &str, custom_id: &str, user: u64, values: &[&str]) -> Value {
    json!({"id": "66", "application_id": "999", "type": 3, "token": token, "guild_id": "3",
        "channel_id": "5", "member": {"user": {"id": user.to_string(), "username": "u"}, "roles": []},
        "message": common::message(100, 5, "x"),
        "data": {"custom_id": custom_id, "values": values}})
}

/// 送られたボタンの custom_id
fn ids(r: &Request) -> Vec<String> {
    let body = r.json();
    let body = if body["data"].is_object() { &body["data"] } else { &body };
    body["components"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|row| row["components"].as_array().unwrap())
        .map(|c| c["custom_id"].as_str().unwrap().to_string())
        .collect()
}

async fn start(bot: Bot, name: &'static str) -> Mock {
    let mut mock = Mock::start().await;
    let mut service = Service::local("ui");
    service.add(Discord::host("t").named(name).api_proxy(&mock.http).gateway_url(&mock.gateway));
    bot.command("restart", "d").handle(restart);
    bot.component("wolf.kick").handle(|press: Press, key: String| async move {
        press.reply_private(format!("{key} {}", press.values.join(","))).await?;
        anyhow::Ok(())
    });
    bot.command("join", "d").handle(join);
    bot.command("quick", "d").handle(quick);
    bot.command("pick", "d").handle(pick);
    bot.command("form", "d").handle(form);
    bot.command("ask", "d").handle(ask);
    bot.buttons([RoleButton(1), RoleButton(2)]).handle(|p: Press, b: RoleButton| async move {
        p.reply_private(format!("role {}", b.0)).await?;
        anyhow::Ok(())
    });
    service.add(bot);
    tokio::spawn(service.run());
    mock.connected().await;
    mock.expect("POST", "applications/999/commands").await;
    mock
}

async fn run(mock: &mut Mock, name: &str) -> Request {
    mock.event("INTERACTION_CREATE", command(name));
    mock.expect("PATCH", "webhooks/999/tk/messages/@original").await
}

#[tokio::test(flavor = "multi_thread")]
async fn buttons_selects_modals() {
    let mut mock = start(BOT.named("ui"), "ui").await;

    // choose!
    let r = run(&mut mock, "restart").await;
    let id = ids(&r);
    assert_eq!(id.len(), 2);
    mock.event("INTERACTION_CREATE", press("p1", &id[0], 3, &[]));
    let r = mock.expect("POST", "webhooks/999/p1").await;
    assert_eq!(r.json()["content"], "操作できません");
    mock.event("INTERACTION_CREATE", press("p2", &id[1], 2, &[]));
    let r = mock.expect("PATCH", "webhooks/999/p2/messages/@original").await;
    assert_eq!(r.json()["content"], "やめました");
    assert_eq!(r.json()["components"], json!([]));
    mock.quiet().await;

    // 時間切れ: 書き換えてからボタンを消す
    let _ = run(&mut mock, "quick").await;
    let r = mock.expect("PATCH", "webhooks/999/tk/messages/@original").await;
    assert_eq!(r.json()["content"], "時間切れです");
    let r = mock.expect("PATCH", "webhooks/999/tk/messages/100").await;
    assert_eq!(r.json()["components"], json!([]));

    // collect!
    let id = ids(&run(&mut mock, "join").await);
    mock.event("INTERACTION_CREATE", press("a", &id[0], 4, &[]));
    mock.expect("PATCH", "webhooks/999/a/messages/@original").await;
    mock.event("INTERACTION_CREATE", press("b", &id[0], 5, &[]));
    let r = mock.expect("PATCH", "webhooks/999/b/messages/@original").await;
    assert_eq!(r.json()["content"], "2人");
    mock.event("INTERACTION_CREATE", press("c", &id[1], 4, &[]));
    assert_eq!(mock.expect("POST", "webhooks/999/c").await.json()["content"], "募集した人だけ");
    mock.event("INTERACTION_CREATE", press("d", &id[1], 2, &[]));
    mock.expect("PATCH", "webhooks/999/tk/messages/100").await;
    assert_eq!(mock.expect("POST", "webhooks/999/tk").await.json()["content"], "締切 2人");

    // 30件の選択メニュー
    let r = run(&mut mock, "pick").await;
    assert_eq!(r.json()["components"][0]["components"][0]["options"].as_array().unwrap().len(), 25);
    let id = ids(&r);
    mock.event("INTERACTION_CREATE", press("e", &id[2], 2, &[]));
    let r = mock.expect("PATCH", "webhooks/999/e/messages/@original").await;
    assert_eq!(r.json()["components"][0]["components"][0]["options"].as_array().unwrap().len(), 5);
    mock.event("INTERACTION_CREATE", press("f", &ids(&r)[0], 2, &["27"]));
    assert_eq!(mock.expect("POST", "webhooks/999/f").await.json()["content"], "item27 を選びました");

    // モーダル
    let id = ids(&run(&mut mock, "form").await);
    assert!(id[0].contains(":wm:"));
    mock.event("INTERACTION_CREATE", press("g", &id[0], 2, &[]));
    let r = mock.expect("POST", "interactions/66/g/callback").await;
    assert_eq!(r.json()["type"], 9);
    let custom = r.json()["data"]["custom_id"].as_str().unwrap().to_string();
    let mut submit = press("h", &custom, 2, &[]);
    submit["type"] = json!(5);
    submit["data"] = json!({"custom_id": custom, "components": [
        {"type": 1, "components": [{"type": 4, "custom_id": "name", "value": "neko"}]}]});
    mock.event("INTERACTION_CREATE", submit);
    let r = mock.expect("PATCH", "webhooks/999/h/messages/@original").await;
    assert_eq!(r.json()["content"], "こんにちは neko");

    // confirm と wait_message
    let id = ids(&run(&mut mock, "ask").await);
    mock.event("INTERACTION_CREATE", press("i", &id[0], 2, &[]));
    let r = mock.expect("POST", "webhooks/999/tk").await;
    assert_eq!(r.json()["content"], "true");
    tokio::time::sleep(Duration::from_millis(200)).await;
    mock.event(
        "MESSAGE_CREATE",
        json!({"id": "8", "channel_id": "5", "content": "やあ", "author": {"id": "2", "username": "u"}}),
    );
    assert_eq!(mock.expect("POST", "webhooks/999/tk").await.json()["content"], "次: やあ");

    // パネル用のボタン
    let panel = BOT.named("ui").panel([RoleButton(1), RoleButton(2)]).unwrap();
    BOT.named("ui").channel(ChannelId(5)).send("panel").components(panel).await.unwrap();
    let r = mock.expect("POST", "channels/5/messages").await;
    let id = ids(&r);
    assert_eq!(id[1], "ui:b:role2");
    mock.event("INTERACTION_CREATE", press("j", &id[1], 9, &[]));
    assert_eq!(mock.expect("POST", "webhooks/999/j").await.json()["content"], "role 2");

    // 名前で登録する操作。送った側の記憶がなくても custom_id だけで呼ばれる
    let bot = BOT.named("ui");
    let menu = bot
        .select("wolf.kick", "game:3")
        .options(&[("A", "10"), ("B", "20")], |(name, id)| (*name, *id))
        .unwrap();
    let button = bot.button("wolf.skip", "game:3", Button::secondary("飛ばす")).unwrap();
    bot.channel(ChannelId(5)).send("vote").components([menu, bot.row([button])]).await.unwrap();
    let id = ids(&mock.expect("POST", "channels/5/messages").await);
    assert_eq!(id, ["ui:c:wolf.kick:game:3", "ui:c:wolf.skip:game:3"]);
    mock.event("INTERACTION_CREATE", press("k", &id[0], 9, &["20"]));
    assert_eq!(mock.expect("POST", "webhooks/999/k").await.json()["content"], "game:3 20");
    mock.event("INTERACTION_CREATE", press("l", "ui:c:gone:1", 9, &[]));
    assert_eq!(mock.expect("POST", "webhooks/999/l").await.json()["content"], "この操作は使えません");

    // 6個以上のボタンは自動で改行し、他の部品とも並べられる
    let menu = bot.select("wolf.kick", "g").options(&["a"], |s| *s).unwrap();
    let many = (0..7).map(|i| bot.button("wolf.skip", i, Button::primary("a")).unwrap());
    bot.channel(ChannelId(5)).send("rows").components([menu, bot.row(many)]).await.unwrap();
    let body = mock.expect("POST", "channels/5/messages").await.json();
    let sizes: Vec<_> = body["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["components"].as_array().unwrap().len())
        .collect();
    assert_eq!(sizes, [1, 5, 2]);

    // 組み立て時の誤り
    assert!(bot.select("wolf.kick", "g").options::<&str, &str>(&[], |s| *s).is_err());
    assert!(bot.select("wolf.kick", "g").options(&["a", "a"], |s| *s).is_err());
    assert!(bot.button("wolf.skip", "x".repeat(100), Button::primary("a")).is_err());
}
