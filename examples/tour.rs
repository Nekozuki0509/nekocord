//! 設計書の使用例をまとめたもの。`DISCORD_TOKEN=... cargo run --example tour`
//!
//! 起動するのは `main` の部分だけ。他の関数は、書き方がコンパイルできることを保つための見本。
#![allow(dead_code)]

use std::collections::HashSet;

use futures::TryStreamExt;
use nekocord::{nekobus::Service, *};

const CHAT: ChannelId = ChannelId(1);
const OWNER: UserId = UserId(2);
const STAFF: RoleId = RoleId(3);

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let token = std::env::var("DISCORD_TOKEN")?;
    let mut service = Service::local("main");
    let bot = Bot::new(&mut service);
    service.add(Discord::host(token).intents(Intents::MESSAGE_CONTENT | Intents::GUILD_MEMBERS));

    bot.on(on_message).exclude_bots();
    bot.on(|m: MessageCreate| async move {
        if m.content == "ping" {
            m.reply("pong").await?;
        }
        anyhow::Ok(())
    });
    let admin = Guard::new().include_users([OWNER]).include_roles([STAFF]);
    bot.commands([
        command("join", "参加者を募集する").handle(recruit),
        group("server", "サーバー管理").guard(&admin).commands([
            command("stop", "サーバーを止める").check(not_in_maintenance).handle(stop),
            command("give", "アイテムを渡す")
                .permission(Permissions::ADMINISTRATOR)
                .arg("member", Type::MEMBER, "渡す相手")
                .arg("item", Type::STRING.autocomplete(suggest_item), "アイテム名")
                .arg("count", Type::INTEGER.range(1..=64).optional(), "個数")
                .handle(give),
        ]),
    ]);
    bot.on_error(report);

    service.run().await
}

async fn on_message(m: MessageCreate) -> anyhow::Result<()> {
    if m.content == "!hello" {
        m.reply("こんにちは").no_ping().await?;
    }
    Ok(())
}

fn not_in_maintenance(_: Cmd) -> Result<(), String> {
    Ok(())
}

async fn suggest_item(ac: Autocomplete) -> anyhow::Result<Vec<Choice<String>>> {
    let _who: Option<String> = ac.arg("member");
    Ok(["stone", "dirt"].iter().filter(|s| s.contains(ac.input())).map(|s| Choice::new(*s, *s)).collect())
}

async fn give(cx: Cmd, member: Member, item: String, count: Option<i64>) -> anyhow::Result<()> {
    cx.reply(format!("{} に {item} を {} 個", member.user.id, count.unwrap_or(1))).await?;
    Ok(())
}

async fn report(err: HandlerError) {
    eprintln!("{}で失敗: {:?}", err.name, err.error);
    if let Some(cx) = err.interaction {
        let _ = cx.reply_private("失敗しました").await;
    }
}

async fn stop(cx: Cmd) -> anyhow::Result<()> {
    let ok = cx.confirm("止めますか？").include_users([cx.user.id]).timeout(secs(30)).await?;
    if !ok {
        return Ok(());
    }
    choose!(cx.reply("再起動しますか？").include_users([cx.user.id]).timeout(secs(30)), {
        danger("今すぐ") as press => {
            press.set_message("再起動します").await?;
        }
        secondary("やめる") as press => {
            press.set_message("やめました").await?;
        }
        timeout => {
            cx.set_reply("時間切れです").await?;
        }
    });
    Ok(())
}

async fn recruit(cx: Cmd) -> anyhow::Result<()> {
    let mut players = HashSet::new();
    collect!(cx.reply("参加者募集中").timeout(mins(1)), {
        success("参加") as press => {
            players.insert(press.user.id);
            press.set_message(format!("{}人", players.len())).await?;
        }
        secondary("退出") as press => {
            players.remove(&press.user.id);
            press.set_message(format!("{}人", players.len())).await?;
        }
        primary("締め切る") as press => {
            if press.user.id == cx.user.id { break; }
            press.reply_private("募集した人だけが締め切れます").await?;
        }
        timeout => {}
    });
    Ok(())
}

async fn selects(cx: Cmd, press: Press, ch: ChannelRef, msg: MessageRef) -> anyhow::Result<()> {
    let servers = vec![String::from("lobby")];
    let _picked: Option<(&String, Press)> = cx
        .reply("どこへ移動する？")
        .select(&servers, |s| s.clone())
        .include_users([cx.user.id])
        .timeout(secs(30))
        .wait()
        .await?;
    let _: Option<(Vec<&String>, Press)> =
        cx.reply("複数").select_many(&servers, |s| s.clone(), 1..=3).wait().await?;
    let _: Option<(UserId, Press)> = cx.reply("人").select_user().wait().await?;
    let _: Option<(RoleId, Press)> = cx.reply("ロール").select_role().wait().await?;
    let _: Option<(ChannelId, Press)> = cx.reply("場所").select_channel().wait().await?;
    let modal = Modal::new("入力").short("name", "名前");
    let _submit: Option<Press> = press.open_modal(modal).timeout(secs(300)).await?;
    let _next =
        ch.wait_message().include_users([OWNER]).filter(|m| !m.content.is_empty()).timeout(secs(60)).await?;
    let _r = msg.wait_reaction().timeout(secs(60)).await?;
    Ok(())
}

async fn messages(msg: Message, ch: ChannelRef, user: UserRef) -> Result<(), ApiError> {
    ch.send("本文")
        .embed(Embed::new().title("t"))
        .file("a.txt", b"a".to_vec())
        .sticker(StickerId(1))
        .mentions(AllowedMentions::none())
        .silent()
        .await?;
    msg.reply("返信").await?;
    msg.forward(CHAT).await?;
    msg.set_content("新").await?;
    msg.set_embeds([Embed::new()]).await?;
    msg.set_components([]).await?;
    msg.suppress_embeds().await?;
    msg.delete().await?;
    msg.crosspost().await?;
    msg.pin().await?;
    msg.unpin().await?;
    msg.fetch().await?;
    let _ = ch.message(1u64);
    ch.messages().limit(50).await?;
    ch.delete_messages([MessageId(1)]).await?;
    ch.pins().await?;
    ch.typing().await?;
    user.dm("本文").await?;
    user.dm_channel().await?;

    msg.react('👍').await?;
    msg.unreact('👍').await?;
    msg.remove_reaction('👍', user.id).await?;
    msg.reaction_users('👍').await?;
    msg.clear_reaction('👍').await?;
    msg.clear_reactions().await?;
    msg.end_poll().await?;
    msg.poll_voters(1).await?;
    let hook = ch.create_webhook("名前").await?;
    ch.webhooks().await?;
    hook.fetch().await?;
    hook.set_name("新").await?;
    hook.move_to(CHAT).await?;
    hook.send("本文").username("Steve").avatar_url("https://example.com/a.png").thread(CHAT).await?;
    hook.message(1u64).fetch().await?;
    hook.message(1u64).set_content("新").await?;
    hook.message(1u64).delete().await?;
    hook.delete().await?;
    Ok(())
}

async fn management(guild: GuildRef, ch: ChannelRef, member: MemberRef, role: RoleId) -> anyhow::Result<()> {
    let bot = guild.bot;
    let user = member.user_id;
    for m in guild.members().await?.into_iter().include_roles([role]).exclude_bots() {
        m.remove_role(role).await?;
    }
    let mut members = guild.members().stream();
    while let Some(_m) = members.try_next().await? {}

    guild.name().await?;
    guild.icon().await?;
    guild.fetch().await?;
    guild.set_name("新").reason("理由").await?;
    guild.audit_log().user(user).action(AuditAction::MemberBan).await?;
    guild.count_prunable().inactive_for(days(7)).await?;
    guild.prune_members().inactive_for(days(7)).await?;
    guild.webhooks().await?;

    let category = ChannelId(4);
    guild.create_text("雑談").category(category).topic("..").await?;
    guild.create_channel(ChannelKind::Voice, "声").await?;
    ch.set_slowmode(secs(10)).await?;
    ch.set_permission(role).allow(Permissions::VIEW_CHANNEL).deny(Permissions::SEND_MESSAGES).await?;
    ch.delete_permission(role).await?;
    ch.follow(CHAT).await?;
    ch.create_invite().max_age(secs(3600)).max_uses(1).await?;
    ch.create_thread("名前").private().await?;
    ch.create_post("題名", "本文").tags([TagId(1)]).await?;
    ch.add_member(user).await?;
    ch.member(user).await?;
    guild.active_threads().await?;

    guild.member(user).fetch().await?;
    guild.search_members("nek").await?;
    guild.add_member(user, "token").await?;
    member.set_nick("名").await?;
    member.timeout(mins(10)).await?;
    member.move_to(CHAT).await?;
    member.add_role(role).await?;
    member.set_roles([role]).await?;
    member.ban().delete_messages(days(1)).await?;
    guild.unban(user).await?;
    guild.bans().await?;
    let created = guild
        .create_role("名")
        .color(0x00ff00)
        .permissions(Permissions::VIEW_CHANNEL)
        .mentionable(true)
        .await?;
    created.set_name("新").await?;
    ch.set_permission(*created).allow(Permissions::VIEW_CHANNEL).await?;
    guild.role(role).fetch().await?;
    guild.reorder_roles([(role, 1)]).await?;

    let image = vec![0u8];
    let emoji = guild.create_emoji("name", &image).await?;
    emoji.set_name("n").await?;
    bot.app().emojis().await?;
    guild.create_sticker("name", "desc", "tags", image.clone()).await?;
    bot.sticker(1u64).await?;
    bot.nitro_sticker_packs().await?;
    let start = std::time::SystemTime::now() + hours(1);
    let event = guild.create_voice_event("名", CHAT, start).await?;
    event.start().await?;
    guild.create_stage_event("名", CHAT, start).await?;
    guild.create_external_event("名", "場所", start, start + hours(1)).await?;
    ch.start_stage("話題").await?;
    ch.end_stage().await?;
    let rule = guild
        .create_keyword_rule("禁止語", ["x"])
        .block_message()
        .timeout_author(mins(10))
        .alert(CHAT)
        .await?;
    rule.disable().await?;
    guild.templates().await?;
    guild.sync_template("code").await?;
    bot.template("code").fetch().await?;
    bot.invite("code").delete().await?;

    bot.me().fetch().await?;
    bot.me().set_avatar(&image).await?;
    bot.me().member(guild.id).await?;
    guild.set_my_nick("名").await?;
    bot.me().suppress_in(guild.id).await?;
    member.suppress().await?;
    bot.app().fetch().await?;
    bot.app().create_test_entitlement(SkuId(1), guild.id).await?;
    bot.app().create_test_entitlement(SkuId(1), user).await?;
    guild.commands().await?;
    bot.app().command(1).delete().await?;
    bot.raw(Method::Get, "/gateway").json(serde_json::json!({})).await?;
    bot.channel(CHAT).send("停止中でも届く").queued().await?;
    Ok(())
}

async fn voice_and_gateway(guild: GuildRef) -> Result<(), ApiError> {
    let vc = guild.voice();
    vc.join(CHAT).await?;
    vc.mute().await?;
    vc.undeafen().await?;
    let track = vc.play_bytes(vec![0u8]).await?;
    vc.play_url("https://example.com/a.mp3").await?;
    vc.play_file("a.wav").await?;
    vc.enqueue_url("https://example.com/a.mp3").await?;
    vc.skip().await?;
    vc.stop().await?;
    vc.queue().await?;
    track.pause().await?;
    track.resume().await?;
    track.set_volume(0.5).await?;
    track.seek(secs(10)).await?;
    track.repeat().await?;
    track.info().await?;
    track.wait_end().await?;
    track.stop().await?;
    vc.leave().await?;

    let bot = guild.bot;
    bot.set_status(Status::Dnd).await?;
    bot.set_playing("Minecraft").await?;
    guild.request_members().query("").await?;
    Ok(())
}

/// 2つ目の bot。`Discord::host(token).named("sub")` と組にする。
async fn second(service: &mut Service) -> Result<(), ApiError> {
    let sub = Bot::named(service, "sub");
    sub.channel(CHAT).send("別のbotから").await?;
    Ok(())
}

fn every_event(bot: Bot) {
    macro_rules! events {
        ($($name:ident)+) => {$( bot.on(|_: $name| async { anyhow::Ok(()) }); )+};
    }
    events!(Ready Resumed RateLimited MessageCreate MessageUpdate MessageDelete MessageDeleteBulk
        TypingStart ReactionAdd ReactionRemove ReactionRemoveAll ReactionRemoveEmoji MessagePollVoteAdd
        MessagePollVoteRemove InteractionCreate CommandPermissionsUpdate GuildCreate GuildUpdate
        GuildDelete UnavailableGuild GuildAuditLogEntryCreate GuildEmojisUpdate GuildStickersUpdate
        GuildIntegrationsUpdate WebhooksUpdate ChannelCreate ChannelUpdate ChannelDelete
        ChannelPinsUpdate ThreadCreate ThreadUpdate ThreadDelete ThreadListSync ThreadMemberUpdate
        ThreadMembersUpdate MemberAdd MemberUpdate MemberRemove MemberChunk BanAdd BanRemove
        PresenceUpdate UserUpdate RoleCreate RoleUpdate RoleDelete InviteCreate InviteDelete
        GuildScheduledEventCreate GuildScheduledEventUpdate GuildScheduledEventDelete
        GuildScheduledEventUserAdd GuildScheduledEventUserRemove StageInstanceCreate
        StageInstanceUpdate StageInstanceDelete AutoModerationRuleCreate AutoModerationRuleUpdate
        AutoModerationRuleDelete AutoModerationActionExecution IntegrationCreate IntegrationUpdate
        IntegrationDelete EntitlementCreate EntitlementUpdate EntitlementDelete VoiceStateUpdate
        VoiceServerUpdate);
}
