//! 実機確認用の bot。手順は VERIFY.md。
//! `DISCORD_TOKEN=... GUILD_ID=... cargo run --example check`

use std::collections::HashSet;

use nekocord::{nekobus::Service, *};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let token = std::env::var("DISCORD_TOKEN")?;
    // サーバーを指定するとコマンドがすぐ反映される
    let guild: GuildId = std::env::var("GUILD_ID")?.parse()?;

    let mut service = Service::local("check");
    let bot = Bot::new(&mut service);
    service.add(Discord::host(token).intents(Intents::MESSAGE_CONTENT));

    bot.on(|m: MessageCreate| async move {
        if m.content == "ping" {
            m.reply("pong").no_ping().await?;
        }
        anyhow::Ok(())
    })
    .exclude_bots();

    bot.command("buttons", "ボタンと確認").guild(guild).handle(buttons);
    bot.command("join", "複数人のボタン").guild(guild).handle(recruit);
    bot.command("select", "選択メニュー").guild(guild).handle(select);
    bot.command("modal", "入力欄").guild(guild).no_defer().handle(modal);
    bot.command("echo", "引数と補完")
        .guild(guild)
        .arg("word", Type::STRING.autocomplete(words), "言葉")
        .arg("times", Type::INTEGER.range(1..=5).optional(), "回数")
        .handle(echo);
    bot.command("admin", "チャンネルを作って消す")
        .guild(guild)
        .permission(Permissions::ADMINISTRATOR)
        .private()
        .handle(admin);
    bot.command("play", "ボイスチャンネルで音を鳴らす")
        .guild(guild)
        .arg("channel", Type::CHANNEL.include_kinds([ChannelKind::Voice]), "参加先")
        .handle(play);

    bot.command("persist", "再起動後も動くボタンとメニュー").guild(guild).handle(persist);
    // 処理は起動時に登録する。部品はコマンドの実行時に作る
    bot.component("check.pick").handle(|press: Press, key: String| async move {
        press.reply_private(format!("{key}: {}", press.values.join(", "))).await?;
        anyhow::Ok(())
    });
    bot.component("check.close").handle(|press: Press, key: String| async move {
        press.set_message(format!("{key} を閉じました")).await?;
        anyhow::Ok(())
    });

    service.run().await
}

async fn buttons(cx: Cmd) -> anyhow::Result<()> {
    let ok = cx.confirm("続けますか？").include_users([cx.user.id]).timeout(secs(30)).await?;
    if !ok {
        cx.reply("やめました").await?;
        return Ok(());
    }
    choose!(cx.reply("どちらにしますか？").timeout(secs(30)), {
        primary("左") as press => {
            press.set_message("左を選びました").await?;
        }
        secondary("右") as press => {
            press.set_message("右を選びました").await?;
        }
        timeout => {
            cx.reply("時間切れです").await?;
        }
    });
    Ok(())
}

async fn recruit(cx: Cmd) -> anyhow::Result<()> {
    let mut players = HashSet::new();
    collect!(cx.reply("参加者募集中(1分)").timeout(mins(1)), {
        success("参加") as press => {
            players.insert(press.user.id);
            press.set_message(format!("{}人", players.len())).await?;
        }
        danger("締め切る") as press => {
            if press.user.id == cx.user.id {
                press.set_message(format!("締め切り: {}人", players.len())).await?;
                break;
            }
            press.reply_private("募集した人だけが締め切れます").await?;
        }
        timeout => {}
    });
    Ok(())
}

async fn select(cx: Cmd) -> anyhow::Result<()> {
    let items: Vec<String> = (1..=30).map(|n| format!("項目{n}")).collect();
    let picked = cx
        .reply("選んでください(30件なのでページが分かれます)")
        .select(&items, |s| s.clone())
        .include_users([cx.user.id])
        .timeout(secs(60))
        .wait()
        .await?;
    if let Some((item, press)) = picked {
        press.set_message(format!("{item} を選びました")).await?;
    }
    Ok(())
}

async fn modal(cx: Cmd) -> anyhow::Result<()> {
    let form = Modal::new("入力").short("name", "名前");
    if let Some(submit) = cx.open_modal(form).timeout(secs(120)).await? {
        submit.reply(format!("こんにちは、{}さん", submit.get("name"))).await?;
    }
    Ok(())
}

async fn words(ac: Autocomplete) -> anyhow::Result<Vec<Choice<String>>> {
    Ok(["apple", "banana", "cherry"]
        .into_iter()
        .filter(|w| w.contains(ac.input()))
        .map(|w| Choice::new(w, w))
        .collect())
}

async fn echo(cx: Cmd, word: String, times: Option<i64>) -> anyhow::Result<()> {
    cx.reply(vec![word; times.unwrap_or(1) as usize].join(" ")).await?;
    Ok(())
}

async fn admin(cx: Cmd) -> anyhow::Result<()> {
    let guild = cx.guild();
    let name = guild.name().await?;
    let channel = guild.create_text("nekocord-check").reason("動作確認").await?;
    channel.send("作成しました").await?;
    channel.set_topic("すぐ消します").await?;
    tokio::time::sleep(secs(3)).await;
    channel.delete().reason("動作確認").await?;
    cx.reply(format!("{name}: 作成と削除ができました")).await?;
    Ok(())
}

/// 2秒間の 440Hz。
fn beep() -> Vec<u8> {
    let samples: u32 = 48_000 * 2;
    let data = samples * 2;
    let mut out = Vec::new();
    out.extend(b"RIFF");
    out.extend((36 + data).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(48_000u32.to_le_bytes());
    out.extend(96_000u32.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend(b"data");
    out.extend(data.to_le_bytes());
    for i in 0..samples {
        let t = i as f32 / 48_000.0;
        let v = (t * 440.0 * std::f32::consts::TAU).sin() * 6000.0;
        out.extend((v as i16).to_le_bytes());
    }
    out
}

async fn play(cx: Cmd, channel: ChannelId) -> anyhow::Result<()> {
    let guild = cx.guild();
    let voice = guild.voice();
    voice.join(channel).await?;
    cx.bot.set_playing("動作確認").await?;
    let track = voice.play_bytes(beep()).await?;
    track.set_volume(0.5).await?;
    track.wait_end().await?;
    voice.leave().await?;
    cx.reply("再生して退出しました").await?;
    Ok(())
}

async fn persist(cx: Cmd) -> anyhow::Result<()> {
    let key = cx.user.id.to_string();
    let menu = cx.bot.select("check.pick", &key).options(&["りんご", "みかん"], |s| *s)?;
    let close = cx.bot.button("check.close", &key, Button::danger("閉じる"))?;
    cx.reply("bot を再起動してから操作してください").components([menu, row([close])]).await?;
    Ok(())
}
