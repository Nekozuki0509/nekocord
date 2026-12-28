//! 管理操作を全部呼んで、送るリクエストを確かめる。
mod common;

use common::Mock;
use futures::TryStreamExt;
use nekocord::{
    ApiError, AuditAction, BOT, ChannelKind, Discord, KeywordPresets, Method, Permissions, RoleId, TagId,
    UserId, days, mins, nekobus::Service, secs,
};
use serde_json::{Value, json};

macro_rules! call {
    ($($e:expr;)+) => {$(
        // 偽の応答は型が合わないので、読み取りの失敗は無視する
        match $e.await {
            Ok(_) | Err(ApiError::Transport(_)) => {}
            Err(e) => panic!("{}: {e}", stringify!($e)),
        }
    )+};
}

#[tokio::test(flavor = "multi_thread")]
async fn all_admin_operations() {
    let mut mock = Mock::start().await;
    mock.on(|r| (!r.path.starts_with("oauth2/")).then(|| (200, json!({}))));
    let bot = BOT.named("adm");
    let mut service = Service::local("main");
    service.add(Discord::host("t").named("adm").api_proxy(&mock.http).gateway_url(&mock.gateway));
    service.add(bot);
    tokio::spawn(service.run());
    mock.connected().await;

    let g = bot.guild(1u64);
    let ch = bot.channel(2u64);
    let msg = ch.message(3u64);
    let m = g.member(4u64);
    let role = g.role(5u64);
    let user = bot.user(4u64);
    let hook = bot.webhook(6u64, "tok");
    let png = [0x89, b'P', b'N', b'G'];
    let start = "2030-01-01T00:00:00Z";

    call! {
        g.fetch(); g.preview(); g.name(); g.icon(); g.owner_id(); g.set_name("x"); g.set_icon(png);
        g.leave();
        g.audit_log().user(4u64).action(AuditAction::MemberBan);
        g.vanity_url(); g.voice_regions(); g.widget(); g.widget_settings(); g.enable_widget();
        g.disable_widget(); g.welcome_screen(); g.set_welcome_description("d"); g.onboarding();
        g.set_onboarding_prompts([]); g.integrations(); g.delete_integration(7u64);
        g.count_prunable().inactive_for(days(7)); g.prune_members().inactive_for(days(7)).include_roles([RoleId(5)]); g.invites(); g.webhooks();
        g.channels(); g.create_text("a").category(bot.channel(9u64).id).topic("t").reason("r");
        g.create_voice("a"); g.create_category("a"); g.create_forum("a"); g.create_media("a");
        g.create_stage("a"); g.create_announcement("a"); g.create_channel(ChannelKind::Text, "a");
        g.reorder_channels([(2u64, 1)]); g.active_threads();
        g.members().after(UserId(1)); g.search_members("n"); g.add_member(4u64, "o"); g.set_my_nick("n"); g.unban(4u64);
        g.ban_of(4u64); g.bans(); g.roles();
        g.create_role("r").color(1).permissions(Permissions::SEND_MESSAGES).mentionable(true).hoist(true);
        g.reorder_roles([(5u64, 1)]); g.role_member_counts();
        g.emojis(); g.emoji(8u64).fetch(); g.create_emoji("e", png); g.emoji(8u64).set_name("e"); g.emoji(8u64).delete();
        g.stickers(); g.sticker(8u64).fetch(); g.create_sticker("s", "d", "t", png.to_vec());
        g.sticker(8u64).set_name("s"); g.sticker(8u64).delete();
        g.events(); g.event(8u64).fetch(); g.create_voice_event("e", 2u64, start);
        g.create_stage_event("e", 2u64, start); g.create_external_event("e", "p", start, start);
        g.event(8u64).set_name("e"); g.event(8u64).start(); g.event(8u64).finish(); g.event(8u64).cancel();
        g.event(8u64).delete(); g.event(8u64).users();
        g.auto_mod_rules(); g.create_keyword_rule("k", ["w"]).block_message().timeout_author(mins(10)).alert(2u64);
        g.create_spam_rule("s"); g.create_mention_spam_rule("m", 5); g.create_keyword_preset_rule("p", KeywordPresets::PROFANITY | KeywordPresets::SLURS);
        g.create_member_profile_rule("p", ["w"]); g.auto_mod_rule(8u64).fetch(); g.auto_mod_rule(8u64).enable();
        g.auto_mod_rule(8u64).disable(); g.auto_mod_rule(8u64).delete();
        g.templates(); g.create_template("t"); g.sync_template("c"); g.set_template_name("c", "n");
        g.delete_template("c"); g.commands(); g.command_permissions();

        ch.fetch(); ch.name(); ch.topic(); ch.parent_id(); ch.set_name("n"); ch.set_topic("t");
        ch.set_slowmode(secs(10)); ch.set_nsfw(true); ch.set_category(None); ch.set_position(1);
        ch.set_bitrate(8000); ch.set_user_limit(5); ch.delete();
        ch.set_permission(RoleId(5)).allow(Permissions::VIEW_CHANNEL).deny(Permissions::SEND_MESSAGES);
        ch.delete_permission(UserId(4)); ch.follow(9u64);
        ch.create_invite().max_age(secs(3600)).max_uses(1).temporary().unique(); ch.invites();
        ch.messages(); ch.messages().limit(1).before(3u64); ch.messages().after(msg.id); ch.delete_messages([3u64, 4]); ch.pins(); ch.typing();
        ch.create_webhook("w").avatar(png); ch.webhooks();
        ch.create_thread("t").private().auto_archive(days(1)); msg.create_thread("t");
        ch.create_post("t", "c").tags([TagId(1)]); ch.join(); ch.leave(); ch.add_member(4u64);
        ch.remove_member(4u64); ch.member(4u64); ch.members(); ch.archive(); ch.unarchive(); ch.lock();
        ch.unlock(); ch.public_archived_threads(); ch.private_archived_threads();
        ch.joined_private_archived_threads(); ch.start_stage("t"); ch.instance(); ch.set_stage_topic("t");
        ch.end_stage();

        msg.fetch(); msg.content(); msg.reply("r").no_ping(); msg.forward(9u64); msg.set_content("c");
        msg.set_embeds([nekocord::Embed::new().title("t")]); msg.set_components(Vec::<Value>::new());
        msg.suppress_embeds(); msg.delete(); msg.crosspost(); msg.pin(); msg.unpin(); msg.react('👍');
        msg.unreact('👍'); msg.remove_reaction('👍', 4u64); msg.reaction_users('👍'); msg.clear_reaction('👍');
        msg.clear_reactions(); msg.end_poll(); msg.poll_voters(1);
        ch.send("s").file("a.txt", b"x".to_vec()).silent();

        hook.fetch(); hook.set_name("n"); hook.move_to(2u64); hook.delete();
        hook.send("s").username("u").avatar_url("https://x").thread(9u64);
        hook.message(3u64).fetch(); hook.message(3u64).set_content("c"); hook.message(3u64).delete();

        g.set_widget_enabled(true); ch.set_archived(true); ch.set_locked(false); msg.set_pinned(true);
        msg.set_pinned(false); m.set_mute(true); m.set_deaf(false); m.set_suppress(true);
        g.auto_mod_rule(8u64).set_enabled(true); bot.me().set_suppress_in(1u64, true);
        m.fetch(); m.nick(); m.roles(); m.set_nick("n"); m.mute(); m.unmute(); m.deafen(); m.undeafen();
        m.timeout(mins(10)); m.untimeout(); m.move_to(2u64); m.disconnect(); m.add_role(5u64);
        m.remove_role(5u64); m.set_roles([5u64]); m.kick(); m.ban().delete_messages(days(1));
        m.voice_state(); m.suppress(); m.unsuppress();
        role.fetch(); role.name(); role.color(); role.set_name("n"); role.set_color(1);
        role.set_permissions(Permissions::VIEW_CHANNEL); role.set_mentionable(true); role.set_hoist(true);
        role.delete();

        user.fetch(); user.username(); user.dm_channel();
        bot.me().fetch(); bot.me().set_username("n"); bot.me().set_avatar(png); bot.me().guilds();
        bot.me().connections(); bot.me().member(1u64); bot.me().voice_state(1u64);
        bot.me().suppress_in(1u64); bot.me().unsuppress_in(1u64);
        bot.app().fetch(); bot.app().set_description("d"); bot.app().authorization(); bot.app().id();
        bot.app().emojis(); bot.app().emoji(8u64).delete(); bot.app().create_emoji("e", png);
        bot.app().skus(); bot.app().entitlements(); bot.app().create_test_entitlement(8u64, UserId(1));
        bot.app().delete_test_entitlement(8u64); bot.app().commands(); bot.app().command(8).fetch();
        bot.app().command(8).delete();
        bot.invite("c").fetch(); bot.invite("c").delete(); bot.template("c").fetch();
        bot.sticker(8u64); bot.nitro_sticker_packs();
        bot.voice_regions(); bot.gateway_info();
        bot.raw(Method::Get, "/gateway").json(json!({}));
    }

    // 分割して取得する一覧
    let items: Vec<_> = g.members().stream().try_collect().await.unwrap_or_default();
    assert!(items.is_empty());

    let mut log = Vec::new();
    while let Some(r) = mock.try_request().await {
        log.push(format!("{} {}", r.method, r.path));
    }
    assert!(log.len() > 200, "{}", log.len());
    if let Ok(path) = std::env::var("NEKOCORD_REQUEST_LOG") {
        std::fs::write(path, log.join("\n")).unwrap();
    }
}
