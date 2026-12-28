//! イベントと応答に型を付けて読めること。値は公式ドキュメントの項目に合わせている。

use nekocord::{nekobus::Service, *};
use serde_json::{Value, json};

/// 読み込み、JSON にして戻しても読めることを確かめる。
fn read<E: Event + serde::Serialize + serde::de::DeserializeOwned>(data: Value) -> E {
    let event = E::decode(BOT.named("ev"), &data.to_string()).unwrap_or_else(|e| panic!("{}: {e}", E::KIND));
    let again = serde_json::to_string(&event).unwrap();
    serde_json::from_str::<E>(&again).unwrap_or_else(|e| panic!("{} を読み戻せない: {e}\n{again}", E::KIND));
    event
}

fn user() -> Value {
    json!({"id": "2", "username": "u", "global_name": null, "avatar": null})
}
fn member() -> Value {
    json!({"user": user(), "roles": ["10"], "nick": null, "joined_at": "2024-01-01T00:00:00Z", "deaf": false, "mute": false})
}

#[test]
fn gateway_events() {
    let v: VoiceStateUpdate =
        read(json!({"guild_id": "3", "channel_id": null, "user_id": "2", "member": member(),
        "session_id": "s", "deaf": false, "mute": false, "self_deaf": false, "self_mute": true,
        "self_video": false, "suppress": false, "request_to_speak_timestamp": null}));
    assert!(v.channel_id.is_none() && v.self_mute);
    assert_eq!((v.guild_id, v.user_id), (Some(GuildId(3)), UserId(2)));
    assert_eq!(v.member.as_ref().unwrap().user.id, UserId(2));
    assert_eq!(Event::scope(&v).roles, [RoleId(10)]);

    let p: PresenceUpdate = read(json!({"user": {"id": "2"}, "guild_id": "3", "status": "idle",
        "activities": [{"name": "Minecraft", "type": 0, "created_at": 1}], "client_status": {"desktop": "idle"}}));
    assert_eq!((p.status.as_str(), p.activities[0].name.as_str()), ("idle", "Minecraft"));
    assert_eq!(p.client_status.desktop.as_deref(), Some("idle"));

    let t: TypingStart =
        read(json!({"channel_id": "5", "guild_id": "3", "user_id": "2", "timestamp": 1, "member": member()}));
    assert_eq!(t.user_id, UserId(2));
    let b: MessageDeleteBulk = read(json!({"ids": ["1", "2"], "channel_id": "5", "guild_id": "3"}));
    assert_eq!(b.ids, [MessageId(1), MessageId(2)]);
    let i: InviteCreate =
        read(json!({"channel_id": "5", "code": "abc", "created_at": "x", "guild_id": "3", "inviter": user(),
        "max_age": 0, "max_uses": 0, "temporary": false, "uses": 0, "expires_at": null}));
    assert_eq!((i.code.as_str(), i.inviter.unwrap().username.as_str()), ("abc", "u"));
    read::<InviteDelete>(json!({"channel_id": "5", "guild_id": "3", "code": "abc"}));
    let g: GuildDelete = read(json!({"id": "3"}));
    assert!(g.unavailable.is_none());
    read::<UnavailableGuild>(json!({"id": "3", "unavailable": true}));

    let r: ReactionAdd = read(
        json!({"user_id": "2", "channel_id": "5", "message_id": "1", "guild_id": "3", "member": member(),
        "emoji": {"id": null, "name": "👍"}, "burst": false, "type": 0}),
    );
    assert_eq!(r.emoji.to_string(), "👍");
    let r: ReactionRemoveEmoji = read(json!({"channel_id": "5", "guild_id": "3", "message_id": "1",
        "emoji": {"id": "41771983429993937", "name": "LUL", "animated": true}}));
    assert_eq!(r.emoji.to_string(), "<a:LUL:41771983429993937>");
    read::<ReactionRemoveAll>(json!({"channel_id": "5", "message_id": "1"}));
    read::<MessagePollVoteAdd>(json!({"user_id": "2", "channel_id": "5", "message_id": "1", "answer_id": 1}));
    read::<MessagePollVoteRemove>(
        json!({"user_id": "2", "channel_id": "5", "message_id": "1", "answer_id": 1}),
    );
    read::<ChannelPinsUpdate>(json!({"channel_id": "5", "last_pin_timestamp": null}));

    let thread = json!({"id": "6", "type": 11, "name": "t", "parent_id": "5"});
    let tm = json!({"id": "6", "user_id": "2", "join_timestamp": "x", "flags": 1});
    let s: ThreadListSync = read(json!({"guild_id": "3", "threads": [thread], "members": [tm]}));
    assert_eq!(s.threads[0].guild_id, Some(GuildId(3)));
    read::<ThreadMemberUpdate>(
        json!({"id": "6", "user_id": "2", "join_timestamp": "x", "flags": 1, "guild_id": "3"}),
    );
    let m: ThreadMembersUpdate = read(json!({"id": "6", "guild_id": "3", "member_count": 1,
        "added_members": [{"id": "6", "user_id": "2", "join_timestamp": "x", "flags": 1, "member": member(), "presence": null}]}));
    assert_eq!(m.added_members[0].member.as_ref().unwrap().guild_id, Some(GuildId(3)));

    let c: MemberChunk = read(
        json!({"guild_id": "3", "members": [member()], "chunk_index": 0, "chunk_count": 1, "not_found": ["9"]}),
    );
    assert_eq!(c.members[0].guild_id, Some(GuildId(3)));
    let e: GuildAuditLogEntryCreate =
        read(json!({"guild_id": "3", "id": "8", "user_id": "2", "target_id": "4", "action_type": 22,
        "changes": [{"key": "nick", "new_value": "a"}], "reason": "荒らし"}));
    assert!(e.is(AuditAction::MemberBan) && !e.is(AuditAction::MemberKick));
    assert_eq!(e.guild_id, Some(GuildId(3)));

    let a: AutoModerationActionExecution = read(
        json!({"guild_id": "3", "action": {"type": 3, "metadata": {"duration_seconds": 60}},
        "rule_id": "7", "rule_trigger_type": 1, "user_id": "2", "content": "x", "matched_keyword": null, "matched_content": null}),
    );
    assert_eq!(a.action.metadata.unwrap().duration_seconds, Some(60));
    read::<AutoModerationRuleCreate>(
        json!({"id": "7", "guild_id": "3", "name": "n", "event_type": 1, "trigger_type": 1,
        "trigger_metadata": {}, "actions": [{"type": 1, "metadata": {}}], "enabled": true, "exempt_roles": [], "exempt_channels": []}),
    );
    read::<GuildEmojisUpdate>(json!({"guild_id": "3", "emojis": [{"id": "1", "name": "e"}]}));
    read::<GuildStickersUpdate>(
        json!({"guild_id": "3", "stickers": [{"id": "1", "name": "e", "tags": "", "type": 2, "format_type": 1, "description": null}]}),
    );
    read::<GuildIntegrationsUpdate>(json!({"guild_id": "3"}));
    read::<WebhooksUpdate>(json!({"guild_id": "3", "channel_id": "5"}));
    let integration = json!({"id": "1", "guild_id": "3", "name": "n", "type": "discord", "enabled": true, "account": {"id": "1", "name": "n"}});
    read::<IntegrationCreate>(integration.clone());
    read::<IntegrationUpdate>(integration);
    read::<IntegrationDelete>(json!({"id": "1", "guild_id": "3"}));
    read::<GuildScheduledEventUserAdd>(
        json!({"guild_scheduled_event_id": "1", "user_id": "2", "guild_id": "3"}),
    );
    read::<GuildScheduledEventUserRemove>(
        json!({"guild_scheduled_event_id": "1", "user_id": "2", "guild_id": "3"}),
    );
    read::<GuildScheduledEventCreate>(json!({"id": "1", "guild_id": "3", "channel_id": null, "name": "n",
        "scheduled_start_time": "x", "scheduled_end_time": null, "privacy_level": 2, "status": 1, "entity_type": 3}));
    let s: StageInstanceCreate =
        read(json!({"id": "1", "guild_id": "3", "channel_id": "5", "topic": "t", "privacy_level": 2,
        "discoverable_disabled": true, "guild_scheduled_event_id": null}));
    assert_eq!((s.instance_id.0, s.id), (1, ChannelId(5))); // `id` は操作先のチャンネル
    read::<EntitlementCreate>(
        json!({"id": "1", "sku_id": "2", "application_id": "3", "type": 8, "deleted": false, "starts_at": null, "ends_at": null}),
    );
    read::<CommandPermissionsUpdate>(json!({"id": "1", "application_id": "2", "guild_id": "3",
        "permissions": [{"id": "4", "type": 1, "permission": true}]}));
    read::<VoiceServerUpdate>(json!({"token": "t", "guild_id": "3", "endpoint": null}));
    read::<UserUpdate>(user());
    read::<Ready>(
        json!({"v": 10, "user": user(), "guilds": [{"id": "3", "unavailable": true}], "session_id": "s",
        "resume_gateway_url": "u", "application": {"id": "1", "flags": 0}}),
    );
    read::<Resumed>(json!({}));
    read::<RateLimited>(json!({"opcode": 8, "retry_after": 1.5, "meta": {"guild_id": "3"}}));
}

#[test]
fn responses() {
    fn parse<T: serde::de::DeserializeOwned>(v: Value) -> T {
        serde_json::from_value(v).unwrap()
    }
    let w: WelcomeScreen = parse(json!({"description": null, "welcome_channels": [
        {"channel_id": "5", "description": "d", "emoji_id": null, "emoji_name": "👋"}]}));
    assert_eq!(w.welcome_channels[0].channel_id, ChannelId(5));
    let o: Onboarding = parse(
        json!({"guild_id": "3", "default_channel_ids": ["5"], "enabled": true, "mode": 0, "prompts": [
        {"id": "1", "type": 0, "title": "q", "single_select": false, "required": false, "in_onboarding": true,
         "options": [{"id": "2", "title": "a", "description": null, "role_ids": ["10"], "channel_ids": []}]}]}),
    );
    assert_eq!(o.prompts[0].options[0].role_ids, [RoleId(10)]);
    let counts: std::collections::HashMap<RoleId, u64> = parse(json!({"613425648685547541": 1337}));
    assert_eq!(counts[&RoleId(613425648685547541)], 1337);
    let c: Vec<AppCommandInfo> = parse(
        json!([{"id": "1", "type": 1, "application_id": "2", "name": "example", "description": "",
        "default_member_permissions": "8", "version": "9", "options": [{"type": 1, "name": "count", "description": "d"}]}]),
    );
    assert_eq!(c[0].default_member_permissions, Some(Permissions::ADMINISTRATOR));
    let log: AuditLog = parse(
        json!({"audit_log_entries": [{"id": "1", "user_id": "2", "target_id": null, "action_type": 1}],
        "users": [user()], "threads": [], "webhooks": [], "integrations": [], "auto_moderation_rules": [],
        "guild_scheduled_events": [], "application_commands": []}),
    );
    assert_eq!(log.entries[0].user_id, Some(log.users[0].id));
}

/// サービス間(MessagePack)でも、そのまま渡せる。
#[tokio::test]
async fn between_services() {
    let mut service = Service::local("a");
    service.handle(
        "echo",
        |_, v: (VoiceStateUpdate, MemberChunk, GuildAuditLogEntryCreate)| async move { Ok(v) },
    );
    let v: VoiceStateUpdate = read(
        json!({"guild_id": "3", "channel_id": "5", "user_id": "2", "member": member(), "session_id": "s"}),
    );
    let c: MemberChunk =
        read(json!({"guild_id": "3", "members": [member()], "chunk_index": 0, "chunk_count": 1,
        "presences": [{"user": {"id": "2"}, "status": "online", "activities": [], "client_status": {}}]}));
    let e: GuildAuditLogEntryCreate =
        read(json!({"guild_id": "3", "id": "8", "user_id": "2", "target_id": "4", "action_type": 22,
        "changes": [{"key": "nick", "new_value": "a"}]}));
    let (v2, c2, e2): (VoiceStateUpdate, MemberChunk, GuildAuditLogEntryCreate) =
        service.ctx().call("a", "echo", &(v.clone(), c.clone(), e.clone())).await.unwrap();
    assert_eq!(format!("{v:?}{c:?}{e:?}"), format!("{v2:?}{c2:?}{e2:?}"));
}
