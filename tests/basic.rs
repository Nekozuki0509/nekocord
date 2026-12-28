mod common;

use common::Mock;
use nekocord::{
    ApiError, Autocomplete, Bot, ChannelId, Cmd, Discord, Member, MessageCreate, Permissions, Type, UserId,
    command, group,
    nekobus::{LocalBus, Service},
};
use serde_json::json;

const CH: ChannelId = ChannelId(5);

#[tokio::test(flavor = "multi_thread")]
async fn event_reply_in_one_process() {
    let mut mock = Mock::start().await;
    let mut service = Service::local("main");
    let bot = Bot::named(&mut service, "t1");
    service.add(Discord::host("token").named("t1").api_proxy(&mock.http).gateway_url(&mock.gateway));
    bot.on(|m: MessageCreate| async move {
        if m.content == "ping" {
            m.reply("pong").await?;
        }
        anyhow::Ok(())
    })
    .exclude_bots();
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
    // 同じプロセス内で、ホストと利用側を別の Service にする
    let mut host = Service::on_bus(&bus, "discord-t2");
    host.add(Discord::host("token").named("t2").api_proxy(&mock.http).gateway_url(&mock.gateway));
    tokio::spawn(host.run());
    mock.connected().await;

    let mut service = Service::on_bus(&bus, "svc");
    let bot = Bot::named(&mut service, "t2");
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

/// `/サービス名 グループ コマンド` と、チェーンでの定義。
#[tokio::test(flavor = "multi_thread")]
async fn command_groups() {
    async fn say(cx: Cmd) -> anyhow::Result<()> {
        cx.reply("直下").await?;
        Ok(())
    }
    let mut mock = Mock::start().await;
    let mut service = Service::local("svc");
    let bot = Bot::named(&mut service, "t3");
    service.add(Discord::host("token").named("t3").api_proxy(&mock.http).gateway_url(&mock.gateway));
    let complete = |ac: Autocomplete| async move { Ok(vec![format!("{}!", ac.input())]) };
    bot.commands([
        command("reset", "直下").handle(say),
        group("admin", "管理").permission(Permissions::ADMINISTRATOR).exclude_users([UserId(4)]).commands([
            command("reset", "消す").arg("target", Type::STRING.autocomplete(complete), "対象").handle(
                |cx: Cmd, target: String| async move { cx.reply(format!("{target} を消す")).await.map(drop) },
            ),
            command("export", "書き出す")
                .include_users([UserId(2), UserId(4)])
                .handle(|cx: Cmd| async move { cx.reply("書き出す").await.map(drop) }),
        ]),
        group("user", "ユーザー").filter(|cx| cx.user.id.0 != 5).commands([
            command("reset", "戻す").handle(|cx: Cmd| async move { cx.reply("戻す").await.map(drop) })
        ]),
    ]);
    tokio::spawn(service.run());
    mock.connected().await;

    let body = mock.expect("POST", "applications/999/commands").await.json();
    let shape: Vec<_> = body["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (o["type"].as_u64().unwrap(), o["name"].as_str().unwrap(), o["options"].as_array().unwrap().len())
        })
        .collect();
    assert_eq!(shape, [(1, "reset", 0), (2, "admin", 2), (2, "user", 1)]);

    let grouped = |group: &str, sub: &str, options: serde_json::Value, permissions: &str| {
        let mut i = interaction(sub, options, permissions);
        let inner = i["data"]["options"].take();
        i["data"]["options"] = json!([{"type": 2, "name": group, "options": inner}]);
        i
    };
    let target = json!([{"name": "target", "type": 3, "value": "A"}]);
    for (event, want) in [
        (interaction("reset", json!([]), "0"), "直下"),
        (grouped("admin", "reset", target.clone(), "8"), "A を消す"),
        (grouped("admin", "export", json!([]), "8"), "書き出す"),
        (grouped("user", "reset", json!([]), "0"), "戻す"),
    ] {
        mock.event("INTERACTION_CREATE", event);
        mock.expect("POST", "interactions/55/tk/callback").await;
        let r = mock.expect("PATCH", "webhooks/999/tk/messages/@original").await;
        assert_eq!(r.json()["content"], want);
    }

    // グループに付けた制限は、中のコマンドすべてに効く
    for sub in ["reset", "export"] {
        mock.event("INTERACTION_CREATE", grouped("admin", sub, target.clone(), "0"));
        let r = mock.expect("POST", "interactions/55/tk/callback").await;
        assert_eq!(r.json()["data"]["content"], "権限がありません");
        // コマンド側で許していても、グループで除外した人は使えない
        let mut event = grouped("admin", sub, target.clone(), "8");
        event["member"]["user"]["id"] = json!("4");
        mock.event("INTERACTION_CREATE", event);
        let r = mock.expect("POST", "interactions/55/tk/callback").await;
        assert_eq!(r.json()["data"]["content"], "このコマンドは使えません");
    }
    let mut event = grouped("user", "reset", json!([]), "0");
    event["member"]["user"]["id"] = json!("5");
    mock.event("INTERACTION_CREATE", event);
    mock.expect("POST", "interactions/55/tk/callback").await;
    mock.expect("DELETE", "webhooks/999/tk/messages/@original").await;
    let r = mock.expect("POST", "webhooks/999/tk").await;
    assert_eq!(r.json()["content"], "このコマンドは使えません");

    let mut ac =
        grouped("admin", "reset", json!([{"name": "target", "type": 3, "value": "a", "focused": true}]), "8");
    ac["type"] = json!(4);
    mock.event("INTERACTION_CREATE", ac);
    let r = mock.expect("POST", "interactions/55/tk/callback").await;
    assert_eq!(r.json()["data"]["choices"][0]["value"], "a!");
}

async fn nothing(_: Cmd) -> anyhow::Result<()> {
    Ok(())
}

#[test]
#[should_panic(expected = "コマンドとグループに同じ名前は使えません: a")]
fn group_name_conflict() {
    Bot::named(&mut Service::local("svc"), "t4").commands([
        command("a", "d").handle(nothing),
        group("a", "d").commands([command("b", "d").handle(nothing)]),
    ]);
}

#[test]
#[should_panic(expected = "グループの中にグループは置けません: a")]
fn nested_groups() {
    let inner = group("b", "d").commands([command("c", "d").handle(nothing)]);
    let _ = group("a", "d").commands([inner]);
}

#[test]
#[should_panic(expected = "1グループ25個まで: a")]
fn too_many() {
    let many = (0..26).map(|i| command(&format!("c{i}"), "d").handle(nothing));
    Bot::named(&mut Service::local("svc"), "t5").commands([group("a", "d").commands(many)]);
}
