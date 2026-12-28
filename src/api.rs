//! 管理操作。作成は親から、変更と削除は対象自身から呼ぶ。

use std::{collections::HashMap, time::Duration, time::SystemTime};

use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    ApiError, AppCommandInfo, Application, ApplicationId, AuditLog, AutoModRule, Bot, Channel, ChannelId,
    ChannelKind, ChannelRef, CommandPermissions, Connection, EmojiId, Entitlement, EntitlementId, EventId,
    EventRef, EventUser, GatewayInfo, Guild, GuildId, GuildPreview, GuildRef, HookSend, Integration,
    IntegrationId, KeywordPresets, Member, MemberRef, Message, MessageId, MessageRef, Onboarding,
    OnboardingPrompt, OptStr, Paged, PartialEmoji, Permissions, Role, RoleId, RoleRef, RuleId, RuleRef,
    ScheduledEvent, Sku, SkuId, StageInstance, Sticker, StickerId, StickerPack, StickerRef, TagId, Template,
    ThreadMember, Timestamp, User, UserId, UserRef, VanityUrl, VoiceRegion, VoiceState, WebhookId,
    WelcomeScreen, Widget, WidgetSettings,
    model::{Bind, Model},
    req::{Req, model, pick, unit},
    util::data_uri,
    wire::{FilePart, Method},
};

use Method::{Delete, Get, Patch, Post, Put};

// ───────────── 設定メソッドを分けるための目印 ─────────────

macro_rules! markers {
    ($($name:ident),+) => {$(pub struct $name;)+};
}
markers!(
    CreateChannel,
    CreateRole,
    CreateInvite,
    CreateThread,
    ForumPost,
    Ban,
    AuditQuery,
    Prune,
    Overwrite,
    CreateWebhook,
    CreateRule,
    CreateEvent,
    Raw
);

macro_rules! setters {
    ($marker:ident { $($(#[$m:meta])* $name:ident($arg:ident: $ty:ty) => $key:literal : $value:expr;)+ }) => {
        impl<T: 'static> Req<T, $marker> {
            $($(#[$m])* pub fn $name(self, $arg: $ty) -> Self {
                self.set($key, $value)
            })+
        }
    };
}

fn encode(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

/// 項目を変える操作。
fn patch(bot: Bot, path: String, key: &str, value: impl serde::Serialize) -> Req<()> {
    unit::<()>(bot, Patch, path).set(key, value)
}

/// 一覧が `key` の中に入っている応答。
fn list<T: Model + serde::de::DeserializeOwned + 'static>(
    bind: Bind,
    path: impl Into<String>,
    key: &'static str,
) -> Req<Vec<T>> {
    Req::with(
        bind.bot,
        Get,
        path,
        Box::new(move |json| {
            let value: Value = crate::req::parse_json(json)?;
            let mut items: Vec<T> = serde_json::from_value(value[key].clone())
                .map_err(|e| ApiError::Transport(format!("応答を読めません: {e}")))?;
            items.bind(bind);
            Ok(items)
        }),
    )
}

// ───────────── 他のモデル ─────────────

/// サーバーかアプリの絵文字。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmojiRef {
    pub(crate) bot: Bot,
    /// アプリの絵文字なら `None`
    pub guild_id: Option<GuildId>,
    pub id: EmojiId,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Emoji {
    pub id: EmojiId,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub animated: bool,
    #[serde(rename = "_ref", default)]
    pub(crate) r: EmojiRef,
}
impl std::ops::Deref for Emoji {
    type Target = EmojiRef;
    fn deref(&self) -> &EmojiRef {
        &self.r
    }
}
impl Model for Emoji {
    fn bind(&mut self, b: Bind) {
        self.r = EmojiRef { bot: b.bot, guild_id: b.guild, id: self.id };
    }
}
impl Emoji {
    /// 本文に書く形。
    pub fn mention(&self) -> String {
        format!("<{}:{}:{}>", if self.animated { "a" } else { "" }, self.name, self.id)
    }
}

/// Webhook。送信にはトークンが必要。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct WebhookRef {
    pub(crate) bot: Bot,
    pub id: WebhookId,
    pub token: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Webhook {
    pub id: WebhookId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    #[serde(default)]
    pub token: Option<String>,
    #[serde(rename = "_ref", default)]
    pub(crate) r: WebhookRef,
}
impl std::ops::Deref for Webhook {
    type Target = WebhookRef;
    fn deref(&self) -> &WebhookRef {
        &self.r
    }
}
impl Model for Webhook {
    fn bind(&mut self, b: Bind) {
        self.r = WebhookRef { bot: b.bot, id: self.id, token: self.token.clone() };
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Invite {
    pub code: String,
    pub guild: Option<Guild>,
    pub channel: Option<Channel>,
    /// 作った人
    pub inviter: Option<User>,
    pub uses: Option<u64>,
    pub max_uses: Option<u64>,
    /// 有効な秒数。0 なら無期限
    pub max_age: Option<u64>,
    pub temporary: bool,
    pub created_at: Option<String>,
    pub expires_at: Option<String>,
    pub approximate_member_count: Option<u64>,
    pub approximate_presence_count: Option<u64>,
}
impl Model for Invite {
    fn bind(&mut self, b: Bind) {
        self.guild.bind(b);
        self.channel.bind(b.or(self.guild.as_ref().map(|g| g.id)));
        self.inviter.bind(b);
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct BanEntry {
    #[serde(default)]
    pub reason: Option<String>,
    pub user: User,
}
impl Model for BanEntry {
    fn bind(&mut self, b: Bind) {
        self.user.bind(b);
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct ThreadList {
    #[serde(default)]
    pub threads: Vec<Channel>,
    /// bot 自身が参加しているスレッドの分
    #[serde(default)]
    pub members: Vec<ThreadMember>,
    #[serde(default)]
    pub has_more: bool,
}
impl Model for ThreadList {
    fn bind(&mut self, b: Bind) {
        self.threads.bind(b);
        self.members.bind(b);
    }
}

// ───────────── サーバー ─────────────

impl GuildRef {
    fn path(&self, rest: &str) -> String {
        format!("guilds/{}{rest}", self.id)
    }
    fn bind_in(&self) -> Bind {
        Bind::guild(self.bot, self.id)
    }

    pub fn member(&self, user: impl Into<UserId>) -> MemberRef {
        MemberRef { bot: self.bot, guild_id: self.id, user_id: user.into() }
    }
    pub fn role(&self, id: impl Into<RoleId>) -> RoleRef {
        RoleRef { bot: self.bot, guild_id: self.id, id: id.into() }
    }
    pub fn emoji(&self, id: impl Into<EmojiId>) -> EmojiRef {
        EmojiRef { bot: self.bot, guild_id: Some(self.id), id: id.into() }
    }
    pub fn sticker(&self, id: impl Into<StickerId>) -> StickerRef {
        StickerRef { bot: self.bot, guild_id: self.id, id: id.into() }
    }
    pub fn event(&self, id: impl Into<EventId>) -> EventRef {
        EventRef { bot: self.bot, guild_id: self.id, id: id.into() }
    }
    pub fn auto_mod_rule(&self, id: impl Into<RuleId>) -> RuleRef {
        RuleRef { bot: self.bot, guild_id: self.id, id: id.into() }
    }

    pub fn fetch(&self) -> Req<Guild> {
        model(self.bind_in(), Get, self.path("?with_counts=true"))
    }
    pub fn name(&self) -> Req<String> {
        pick(self.bot, Get, self.path(""), "/name")
    }
    pub fn icon(&self) -> Req<Option<String>> {
        pick(self.bot, Get, self.path(""), "/icon")
    }
    pub fn owner_id(&self) -> Req<UserId> {
        pick(self.bot, Get, self.path(""), "/owner_id")
    }
    pub fn preview(&self) -> Req<GuildPreview> {
        model(self.bind_in(), Get, self.path("/preview"))
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(""), "name", name)
    }
    pub fn set_icon(&self, image: impl AsRef<[u8]>) -> Req<()> {
        patch(self.bot, self.path(""), "icon", data_uri(image.as_ref()))
    }
    pub fn leave(&self) -> Req<()> {
        unit(self.bot, Delete, format!("users/@me/guilds/{}", self.id))
    }
    pub fn audit_log(&self) -> Req<AuditLog, AuditQuery> {
        model(self.bind_in(), Get, self.path("/audit-logs"))
    }
    pub fn vanity_url(&self) -> Req<VanityUrl> {
        model(self.bind_in(), Get, self.path("/vanity-url"))
    }
    pub fn voice_regions(&self) -> Req<Vec<VoiceRegion>> {
        model(self.bind_in(), Get, self.path("/regions"))
    }
    pub fn widget(&self) -> Req<Widget> {
        model(self.bind_in(), Get, self.path("/widget.json"))
    }
    pub fn widget_settings(&self) -> Req<WidgetSettings> {
        model(self.bind_in(), Get, self.path("/widget"))
    }
    pub fn set_widget_enabled(&self, enabled: bool) -> Req<()> {
        patch(self.bot, self.path("/widget"), "enabled", enabled)
    }
    pub fn enable_widget(&self) -> Req<()> {
        self.set_widget_enabled(true)
    }
    pub fn disable_widget(&self) -> Req<()> {
        self.set_widget_enabled(false)
    }
    pub fn welcome_screen(&self) -> Req<WelcomeScreen> {
        model(self.bind_in(), Get, self.path("/welcome-screen"))
    }
    pub fn set_welcome_description(&self, description: &str) -> Req<()> {
        patch(self.bot, self.path("/welcome-screen"), "description", description)
    }
    pub fn onboarding(&self) -> Req<Onboarding> {
        model(self.bind_in(), Get, self.path("/onboarding"))
    }
    pub fn set_onboarding_prompts(&self, prompts: impl IntoIterator<Item = OnboardingPrompt>) -> Req<()> {
        unit::<()>(self.bot, Put, self.path("/onboarding"))
            .set("prompts", prompts.into_iter().collect::<Vec<_>>())
    }
    pub fn integrations(&self) -> Req<Vec<Integration>> {
        model(self.bind_in(), Get, self.path("/integrations"))
    }
    pub fn delete_integration(&self, id: impl Into<IntegrationId>) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/integrations/{}", id.into())))
    }
    pub fn count_prunable(&self) -> Req<u64, Prune> {
        pick(self.bot, Get, self.path("/prune"), "/pruned")
    }
    pub fn prune_members(&self) -> Req<Option<u64>, Prune> {
        pick(self.bot, Post, self.path("/prune"), "/pruned")
    }
    pub fn invites(&self) -> Req<Vec<Invite>> {
        model(self.bind_in(), Get, self.path("/invites"))
    }
    pub fn webhooks(&self) -> Req<Vec<Webhook>> {
        model(self.bind_in(), Get, self.path("/webhooks"))
    }

    // チャンネル
    pub fn channels(&self) -> Req<Vec<Channel>> {
        model(self.bind_in(), Get, self.path("/channels"))
    }
    /// 種類が実行時に決まる場合。
    pub fn create_channel(&self, kind: ChannelKind, name: &str) -> Req<Channel, CreateChannel> {
        model::<Channel, CreateChannel>(self.bind_in(), Post, self.path("/channels"))
            .set("name", name)
            .set("type", u8::from(kind))
    }
    pub fn create_text(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Text, name)
    }
    pub fn create_voice(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Voice, name)
    }
    pub fn create_category(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Category, name)
    }
    pub fn create_forum(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Forum, name)
    }
    pub fn create_media(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Media, name)
    }
    pub fn create_stage(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Stage, name)
    }
    pub fn create_announcement(&self, name: &str) -> Req<Channel, CreateChannel> {
        self.create_channel(ChannelKind::Announcement, name)
    }
    pub fn reorder_channels<I: Into<ChannelId>>(
        &self,
        positions: impl IntoIterator<Item = (I, u32)>,
    ) -> Req<()> {
        let mut req = unit::<()>(self.bot, Patch, self.path("/channels"));
        req.raw_body =
            Some(positions.into_iter().map(|(id, p)| json!({"id": id.into(), "position": p})).collect());
        req
    }
    pub fn active_threads(&self) -> Req<ThreadList> {
        model(self.bind_in(), Get, self.path("/threads/active"))
    }

    // メンバー
    pub fn members(&self) -> Paged<Member> {
        Paged::new(self.bind_in(), self.path("/members"), 1000, "after", "/user/id")
    }
    pub fn search_members(&self, query: &str) -> Req<Vec<Member>> {
        model::<Vec<Member>, ()>(self.bind_in(), Get, self.path("/members/search"))
            .param("query", query)
            .param("limit", 1000)
    }
    pub fn add_member(&self, user: impl Into<UserId>, oauth_token: &str) -> Req<()> {
        unit::<()>(self.bot, Put, self.path(&format!("/members/{}", user.into())))
            .set("access_token", oauth_token)
    }
    pub fn set_my_nick(&self, nick: impl OptStr) -> Req<()> {
        patch(self.bot, self.path("/members/@me"), "nick", nick.opt())
    }
    pub fn unban(&self, user: impl Into<UserId>) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/bans/{}", user.into())))
    }
    pub fn ban_of(&self, user: impl Into<UserId>) -> Req<BanEntry> {
        model(self.bind_in(), Get, self.path(&format!("/bans/{}", user.into())))
    }
    pub fn bans(&self) -> Paged<BanEntry> {
        Paged::new(self.bind_in(), self.path("/bans"), 1000, "after", "/user/id")
    }

    // ロール
    pub fn roles(&self) -> Req<Vec<Role>> {
        model(self.bind_in(), Get, self.path("/roles"))
    }
    pub fn create_role(&self, name: &str) -> Req<Role, CreateRole> {
        model::<Role, CreateRole>(self.bind_in(), Post, self.path("/roles")).set("name", name)
    }
    pub fn reorder_roles<I: Into<RoleId>>(&self, positions: impl IntoIterator<Item = (I, u32)>) -> Req<()> {
        let mut req = unit::<()>(self.bot, Patch, self.path("/roles"));
        req.raw_body =
            Some(positions.into_iter().map(|(id, p)| json!({"id": id.into(), "position": p})).collect());
        req
    }
    pub fn role_member_counts(&self) -> Req<HashMap<RoleId, u64>> {
        Req::with(self.bot, Get, self.path("/roles/member-counts"), Box::new(crate::req::parse_json))
    }

    // 絵文字、スタンプ
    pub fn emojis(&self) -> Req<Vec<Emoji>> {
        model(self.bind_in(), Get, self.path("/emojis"))
    }
    pub fn create_emoji(&self, name: &str, image: impl AsRef<[u8]>) -> Req<Emoji> {
        model::<Emoji, ()>(self.bind_in(), Post, self.path("/emojis"))
            .set("name", name)
            .set("image", data_uri(image.as_ref()))
    }
    pub fn stickers(&self) -> Req<Vec<Sticker>> {
        model(self.bind_in(), Get, self.path("/stickers"))
    }
    pub fn create_sticker(
        &self,
        name: &str,
        description: &str,
        tags: &str,
        file: impl Into<Vec<u8>>,
    ) -> Req<Sticker> {
        let mut req = model::<Sticker, ()>(self.bind_in(), Post, self.path("/stickers"))
            .set("name", name)
            .set("description", description)
            .set("tags", tags);
        let data: Vec<u8> = file.into();
        let extension = match data.first() {
            Some(b'{') => "json",
            Some(b'G') => "gif",
            _ => "png",
        };
        req.files.push(FilePart { name: format!("sticker.{extension}"), data });
        req.form_fields = true;
        req
    }

    // 予定
    pub fn events(&self) -> Req<Vec<ScheduledEvent>> {
        model(self.bind_in(), Get, self.path("/scheduled-events"))
    }
    fn create_event(
        &self,
        name: &str,
        kind: u8,
        start: impl Into<Timestamp>,
    ) -> Req<ScheduledEvent, CreateEvent> {
        model::<ScheduledEvent, CreateEvent>(self.bind_in(), Post, self.path("/scheduled-events"))
            .set("name", name)
            .set("privacy_level", 2)
            .set("entity_type", kind)
            .set("scheduled_start_time", start.into())
    }
    pub fn create_voice_event(
        &self,
        name: &str,
        channel: impl Into<ChannelId>,
        start: impl Into<Timestamp>,
    ) -> Req<ScheduledEvent, CreateEvent> {
        self.create_event(name, 2, start).set("channel_id", channel.into())
    }
    pub fn create_stage_event(
        &self,
        name: &str,
        channel: impl Into<ChannelId>,
        start: impl Into<Timestamp>,
    ) -> Req<ScheduledEvent, CreateEvent> {
        self.create_event(name, 1, start).set("channel_id", channel.into())
    }
    pub fn create_external_event(
        &self,
        name: &str,
        place: &str,
        start: impl Into<Timestamp>,
        end: impl Into<Timestamp>,
    ) -> Req<ScheduledEvent, CreateEvent> {
        self.create_event(name, 3, start)
            .set("entity_metadata", json!({"location": place}))
            .set("scheduled_end_time", end.into())
    }

    // 自動管理
    pub fn auto_mod_rules(&self) -> Req<Vec<AutoModRule>> {
        model(self.bind_in(), Get, self.path("/auto-moderation/rules"))
    }
    fn create_rule(
        &self,
        name: &str,
        event: u8,
        trigger: u8,
        metadata: Value,
    ) -> Req<AutoModRule, CreateRule> {
        model::<AutoModRule, CreateRule>(self.bind_in(), Post, self.path("/auto-moderation/rules"))
            .set("name", name)
            .set("event_type", event)
            .set("trigger_type", trigger)
            .set("trigger_metadata", metadata)
            .set("enabled", true)
            .set("actions", json!([]))
    }
    pub fn create_keyword_rule<S: Into<String>>(
        &self,
        name: &str,
        words: impl IntoIterator<Item = S>,
    ) -> Req<AutoModRule, CreateRule> {
        let words: Vec<String> = words.into_iter().map(Into::into).collect();
        self.create_rule(name, 1, 1, json!({"keyword_filter": words}))
    }
    pub fn create_spam_rule(&self, name: &str) -> Req<AutoModRule, CreateRule> {
        self.create_rule(name, 1, 3, json!({}))
    }
    pub fn create_keyword_preset_rule(
        &self,
        name: &str,
        presets: KeywordPresets,
    ) -> Req<AutoModRule, CreateRule> {
        self.create_rule(name, 1, 4, json!({"presets": presets.numbers()}))
    }
    pub fn create_mention_spam_rule(&self, name: &str, max_mentions: u8) -> Req<AutoModRule, CreateRule> {
        self.create_rule(name, 1, 5, json!({"mention_total_limit": max_mentions}))
    }
    pub fn create_member_profile_rule<S: Into<String>>(
        &self,
        name: &str,
        words: impl IntoIterator<Item = S>,
    ) -> Req<AutoModRule, CreateRule> {
        let words: Vec<String> = words.into_iter().map(Into::into).collect();
        self.create_rule(name, 2, 6, json!({"keyword_filter": words}))
    }

    // テンプレート
    pub fn templates(&self) -> Req<Vec<Template>> {
        model(self.bind_in(), Get, self.path("/templates"))
    }
    pub fn create_template(&self, name: &str) -> Req<Template> {
        model::<Template, ()>(self.bind_in(), Post, self.path("/templates")).set("name", name)
    }
    pub fn sync_template(&self, code: &str) -> Req<()> {
        unit(self.bot, Put, self.path(&format!("/templates/{}", encode(code))))
    }
    pub fn set_template_name(&self, code: &str, name: &str) -> Req<()> {
        patch(self.bot, self.path(&format!("/templates/{}", encode(code))), "name", name)
    }
    pub fn delete_template(&self, code: &str) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/templates/{}", encode(code))))
    }

    // コマンド
    pub fn commands(&self) -> Req<Vec<AppCommandInfo>> {
        model(self.bind_in(), Get, format!("applications/{{app}}/guilds/{}/commands", self.id))
    }
    pub fn command_permissions(&self) -> Req<Vec<CommandPermissions>> {
        model(self.bind_in(), Get, format!("applications/{{app}}/guilds/{}/commands/permissions", self.id))
    }
}

impl<T: 'static> Req<T, AuditQuery> {
    pub fn user(self, user: impl Into<UserId>) -> Self {
        self.param("user_id", user.into())
    }
    pub fn action(self, action: AuditAction) -> Self {
        self.param("action_type", action as u16)
    }
    pub fn before(self, entry: u64) -> Self {
        self.param("before", entry)
    }
    pub fn limit(self, limit: u8) -> Self {
        self.param("limit", limit)
    }
}

/// 監査ログの操作の種類。
#[derive(Clone, Copy, Debug)]
#[repr(u16)]
pub enum AuditAction {
    GuildUpdate = 1,
    ChannelCreate = 10,
    ChannelUpdate = 11,
    ChannelDelete = 12,
    ChannelOverwriteCreate = 13,
    ChannelOverwriteUpdate = 14,
    ChannelOverwriteDelete = 15,
    MemberKick = 20,
    MemberPrune = 21,
    MemberBan = 22,
    MemberUnban = 23,
    MemberUpdate = 24,
    MemberRoleUpdate = 25,
    MemberMove = 26,
    MemberDisconnect = 27,
    BotAdd = 28,
    RoleCreate = 30,
    RoleUpdate = 31,
    RoleDelete = 32,
    InviteCreate = 40,
    InviteUpdate = 41,
    InviteDelete = 42,
    WebhookCreate = 50,
    WebhookUpdate = 51,
    WebhookDelete = 52,
    EmojiCreate = 60,
    EmojiUpdate = 61,
    EmojiDelete = 62,
    MessageDelete = 72,
    MessageBulkDelete = 73,
    MessagePin = 74,
    MessageUnpin = 75,
    IntegrationCreate = 80,
    IntegrationUpdate = 81,
    IntegrationDelete = 82,
    StageInstanceCreate = 83,
    StageInstanceUpdate = 84,
    StageInstanceDelete = 85,
    StickerCreate = 90,
    StickerUpdate = 91,
    StickerDelete = 92,
    ScheduledEventCreate = 100,
    ScheduledEventUpdate = 101,
    ScheduledEventDelete = 102,
    ThreadCreate = 110,
    ThreadUpdate = 111,
    ThreadDelete = 112,
    AutoModRuleCreate = 140,
    AutoModRuleUpdate = 141,
    AutoModRuleDelete = 142,
    AutoModBlockMessage = 143,
}

impl<T: 'static> Req<T, Prune> {
    /// この期間、来ていないメンバーを対象にする(1〜30日。日単位に切り捨て)。
    pub fn inactive_for(mut self, period: Duration) -> Self {
        let days = period.as_secs() / 86400;
        if self.method == Get {
            self.param("days", days)
        } else {
            self.body.insert("days".into(), json!(days));
            self
        }
    }
    pub fn include_roles<I: Into<RoleId>>(self, roles: impl IntoIterator<Item = I>) -> Self {
        let roles: Vec<RoleId> = roles.into_iter().map(Into::into).collect();
        if self.method == Get {
            let list = roles.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
            self.param("include_roles", list)
        } else {
            self.set("include_roles", roles)
        }
    }
}

// ───────────── チャンネル、スレッド ─────────────

setters!(CreateChannel {
    category(id: impl Into<Option<ChannelId>>) => "parent_id": id.into();
    topic(topic: impl OptStr) => "topic": topic.opt();
    nsfw(nsfw: bool) => "nsfw": nsfw;
    slowmode(interval: Duration) => "rate_limit_per_user": interval.as_secs();
    position(position: u32) => "position": position;
    bitrate(bitrate: u32) => "bitrate": bitrate;
    user_limit(limit: u32) => "user_limit": limit;
});

/// 権限の上書きの相手(ロールかメンバー)。
pub trait PermissionTarget {
    fn target(&self) -> (u64, u8);
}
impl PermissionTarget for RoleId {
    fn target(&self) -> (u64, u8) {
        (self.0, 0)
    }
}
impl PermissionTarget for UserId {
    fn target(&self) -> (u64, u8) {
        (self.0, 1)
    }
}
impl PermissionTarget for RoleRef {
    fn target(&self) -> (u64, u8) {
        (self.id.0, 0)
    }
}
impl PermissionTarget for MemberRef {
    fn target(&self) -> (u64, u8) {
        (self.user_id.0, 1)
    }
}

setters!(Overwrite {
    allow(permissions: Permissions) => "allow": permissions;
    deny(permissions: Permissions) => "deny": permissions;
});

impl<T: 'static> Req<T, CreateInvite> {
    pub fn max_age(self, age: Duration) -> Self {
        self.set("max_age", age.as_secs())
    }
    pub fn max_uses(self, uses: u32) -> Self {
        self.set("max_uses", uses)
    }
    pub fn temporary(self) -> Self {
        self.set("temporary", true)
    }
    pub fn unique(self) -> Self {
        self.set("unique", true)
    }
}

impl<T: 'static> Req<T, CreateThread> {
    /// 招待した人だけのスレッド。
    pub fn private(self) -> Self {
        self.set("type", 12)
    }
    pub fn auto_archive(self, after: Duration) -> Self {
        self.set("auto_archive_duration", after.as_secs() / 60)
    }
    pub fn slowmode(self, interval: Duration) -> Self {
        self.set("rate_limit_per_user", interval.as_secs())
    }
}

setters!(ForumPost {
    tags(tags: impl IntoIterator<Item = TagId>) => "applied_tags": tags.into_iter().collect::<Vec<_>>();
});

impl ChannelRef {
    fn path(&self, rest: &str) -> String {
        format!("channels/{}{rest}", self.id)
    }
    fn bind_in(&self) -> Bind {
        Bind::new(self.bot)
    }

    pub fn fetch(&self) -> Req<Channel> {
        model(self.bind_in(), Get, self.path(""))
    }
    pub fn name(&self) -> Req<Option<String>> {
        pick(self.bot, Get, self.path(""), "/name")
    }
    pub fn topic(&self) -> Req<Option<String>> {
        pick(self.bot, Get, self.path(""), "/topic")
    }
    pub fn parent_id(&self) -> Req<Option<ChannelId>> {
        pick(self.bot, Get, self.path(""), "/parent_id")
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(""), "name", name)
    }
    pub fn set_topic(&self, topic: impl OptStr) -> Req<()> {
        patch(self.bot, self.path(""), "topic", topic.opt())
    }
    pub fn set_slowmode(&self, interval: Duration) -> Req<()> {
        patch(self.bot, self.path(""), "rate_limit_per_user", interval.as_secs())
    }
    pub fn set_nsfw(&self, nsfw: bool) -> Req<()> {
        patch(self.bot, self.path(""), "nsfw", nsfw)
    }
    pub fn set_category(&self, category: impl Into<Option<ChannelId>>) -> Req<()> {
        patch(self.bot, self.path(""), "parent_id", category.into())
    }
    pub fn set_position(&self, position: u32) -> Req<()> {
        patch(self.bot, self.path(""), "position", position)
    }
    pub fn set_bitrate(&self, bitrate: u32) -> Req<()> {
        patch(self.bot, self.path(""), "bitrate", bitrate)
    }
    pub fn set_user_limit(&self, limit: u32) -> Req<()> {
        patch(self.bot, self.path(""), "user_limit", limit)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path(""))
    }
    pub fn set_permission(&self, target: impl PermissionTarget) -> Req<(), Overwrite> {
        let (id, kind) = target.target();
        unit::<Overwrite>(self.bot, Put, self.path(&format!("/permissions/{id}"))).set("type", kind)
    }
    pub fn delete_permission(&self, target: impl PermissionTarget) -> Req<()> {
        let (id, _) = target.target();
        unit(self.bot, Delete, self.path(&format!("/permissions/{id}")))
    }
    /// このアナウンスチャンネルを `target` に配信する。
    pub fn follow(&self, target: impl Into<ChannelId>) -> Req<()> {
        unit::<()>(self.bot, Post, self.path("/followers")).set("webhook_channel_id", target.into())
    }
    pub fn create_invite(&self) -> Req<Invite, CreateInvite> {
        model::<Invite, CreateInvite>(self.bind_in(), Post, self.path("/invites")).set("max_age", 86400)
    }
    pub fn invites(&self) -> Req<Vec<Invite>> {
        model(self.bind_in(), Get, self.path("/invites"))
    }

    // メッセージ
    pub fn messages(&self) -> Paged<Message> {
        // 指定がなければ直近の50件
        Paged::new(self.bind_in(), self.path("/messages"), 100, "before", "/id").limit(50)
    }
    pub fn delete_messages<I: Into<MessageId>>(&self, ids: impl IntoIterator<Item = I>) -> Req<()> {
        let ids: Vec<MessageId> = ids.into_iter().map(Into::into).collect();
        unit::<()>(self.bot, Post, self.path("/messages/bulk-delete")).set("messages", ids)
    }
    pub fn pins(&self) -> Req<Vec<Message>> {
        let bind = self.bind_in();
        Req::with(
            self.bot,
            Get,
            self.path("/messages/pins"),
            Box::new(move |json| {
                let value: Value = crate::req::parse_json(json)?;
                let mut messages = value["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|item| serde_json::from_value::<Message>(item["message"].clone()))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| ApiError::Transport(e.to_string()))?;
                messages.bind(bind);
                Ok(messages)
            }),
        )
    }
    pub fn typing(&self) -> Req<()> {
        unit(self.bot, Post, self.path("/typing"))
    }

    // Webhook
    pub fn create_webhook(&self, name: &str) -> Req<Webhook, CreateWebhook> {
        model::<Webhook, CreateWebhook>(self.bind_in(), Post, self.path("/webhooks")).set("name", name)
    }
    pub fn webhooks(&self) -> Req<Vec<Webhook>> {
        model(self.bind_in(), Get, self.path("/webhooks"))
    }

    // スレッド
    pub fn create_thread(&self, name: &str) -> Req<Channel, CreateThread> {
        model::<Channel, CreateThread>(self.bind_in(), Post, self.path("/threads"))
            .set("name", name)
            .set("type", 11)
    }
    /// フォーラムに投稿する。
    pub fn create_post(&self, title: &str, content: &str) -> Req<Channel, ForumPost> {
        model::<Channel, ForumPost>(self.bind_in(), Post, self.path("/threads"))
            .set("name", title)
            .set("message", json!({"content": content}))
    }
    pub fn join(&self) -> Req<()> {
        unit(self.bot, Put, self.path("/thread-members/@me"))
    }
    pub fn leave(&self) -> Req<()> {
        unit(self.bot, Delete, self.path("/thread-members/@me"))
    }
    pub fn add_member(&self, user: impl Into<UserId>) -> Req<()> {
        unit(self.bot, Put, self.path(&format!("/thread-members/{}", user.into())))
    }
    pub fn remove_member(&self, user: impl Into<UserId>) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/thread-members/{}", user.into())))
    }
    pub fn member(&self, user: impl Into<UserId>) -> Req<ThreadMember> {
        model(self.bind_in(), Get, self.path(&format!("/thread-members/{}", user.into())))
    }
    pub fn members(&self) -> Req<Vec<ThreadMember>> {
        model(self.bind_in(), Get, self.path("/thread-members"))
    }
    pub fn set_archived(&self, archived: bool) -> Req<()> {
        patch(self.bot, self.path(""), "archived", archived)
    }
    pub fn archive(&self) -> Req<()> {
        self.set_archived(true)
    }
    pub fn unarchive(&self) -> Req<()> {
        self.set_archived(false)
    }
    pub fn set_locked(&self, locked: bool) -> Req<()> {
        patch(self.bot, self.path(""), "locked", locked)
    }
    pub fn lock(&self) -> Req<()> {
        self.set_locked(true)
    }
    pub fn unlock(&self) -> Req<()> {
        self.set_locked(false)
    }
    pub fn public_archived_threads(&self) -> Req<ThreadList> {
        model(self.bind_in(), Get, self.path("/threads/archived/public"))
    }
    pub fn private_archived_threads(&self) -> Req<ThreadList> {
        model(self.bind_in(), Get, self.path("/threads/archived/private"))
    }
    pub fn joined_private_archived_threads(&self) -> Req<ThreadList> {
        model(self.bind_in(), Get, self.path("/users/@me/threads/archived/private"))
    }

    // ステージ
    pub fn start_stage(&self, topic: &str) -> Req<()> {
        unit::<()>(self.bot, Post, "stage-instances").set("channel_id", self.id).set("topic", topic)
    }
    pub fn instance(&self) -> Req<StageInstance> {
        model(self.bind_in(), Get, format!("stage-instances/{}", self.id))
    }
    pub fn set_stage_topic(&self, topic: &str) -> Req<()> {
        patch(self.bot, format!("stage-instances/{}", self.id), "topic", topic)
    }
    pub fn end_stage(&self) -> Req<()> {
        unit(self.bot, Delete, format!("stage-instances/{}", self.id))
    }
}

// ───────────── メッセージ ─────────────

/// 絵文字の指定。`'👍'`、`"name:id"`、`&Emoji`。
pub trait ReactionEmoji {
    fn code(&self) -> String;
}
impl ReactionEmoji for char {
    fn code(&self) -> String {
        encode(&self.to_string())
    }
}
impl ReactionEmoji for &str {
    fn code(&self) -> String {
        let s = self.trim_start_matches("<a:").trim_start_matches("<:").trim_end_matches('>');
        encode(s)
    }
}
impl ReactionEmoji for &PartialEmoji {
    fn code(&self) -> String {
        let name = self.name.as_deref().unwrap_or("_");
        match self.id {
            Some(id) => encode(&format!("{name}:{id}")),
            None => encode(name),
        }
    }
}
impl ReactionEmoji for &Emoji {
    fn code(&self) -> String {
        encode(&format!("{}:{}", self.name, self.id))
    }
}

impl MessageRef {
    fn path(&self, rest: &str) -> String {
        format!("channels/{}/messages/{}{rest}", self.channel_id, self.id)
    }

    pub fn fetch(&self) -> Req<Message> {
        model(Bind::new(self.bot), Get, self.path(""))
    }
    pub fn content(&self) -> Req<String> {
        pick(self.bot, Get, self.path(""), "/content")
    }
    pub fn forward(&self, to: impl Into<ChannelId>) -> Req<Message> {
        model::<Message, ()>(Bind::new(self.bot), Post, format!("channels/{}/messages", to.into())).set(
            "message_reference",
            json!({"type": 1, "message_id": self.id, "channel_id": self.channel_id}),
        )
    }
    pub fn set_content(&self, content: &str) -> Req<()> {
        patch(self.bot, self.path(""), "content", content)
    }
    pub fn set_embeds(&self, embeds: impl serde::Serialize) -> Req<()> {
        patch(self.bot, self.path(""), "embeds", embeds)
    }
    /// `[]` でボタンを消す。
    pub fn set_components(&self, rows: impl IntoIterator<Item = Value>) -> Req<()> {
        patch(self.bot, self.path(""), "components", crate::ui::flat_rows(rows.into_iter().collect()))
    }
    pub fn suppress_embeds(&self) -> Req<()> {
        patch(self.bot, self.path(""), "flags", 1 << 2)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path(""))
    }
    /// アナウンスを配信する。
    pub fn crosspost(&self) -> Req<()> {
        unit(self.bot, Post, self.path("/crosspost"))
    }
    pub fn set_pinned(&self, pinned: bool) -> Req<()> {
        let method = if pinned { Put } else { Delete };
        unit(self.bot, method, format!("channels/{}/messages/pins/{}", self.channel_id, self.id))
    }
    pub fn pin(&self) -> Req<()> {
        self.set_pinned(true)
    }
    pub fn unpin(&self) -> Req<()> {
        self.set_pinned(false)
    }
    pub fn react(&self, emoji: impl ReactionEmoji) -> Req<()> {
        unit(self.bot, Put, self.path(&format!("/reactions/{}/@me", emoji.code())))
    }
    /// 自分の分を外す。
    pub fn unreact(&self, emoji: impl ReactionEmoji) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/reactions/{}/@me", emoji.code())))
    }
    pub fn remove_reaction(&self, emoji: impl ReactionEmoji, user: impl Into<UserId>) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/reactions/{}/{}", emoji.code(), user.into())))
    }
    pub fn reaction_users(&self, emoji: impl ReactionEmoji) -> Paged<User> {
        Paged::new(
            Bind::new(self.bot),
            self.path(&format!("/reactions/{}", emoji.code())),
            100,
            "after",
            "/id",
        )
    }
    pub fn clear_reaction(&self, emoji: impl ReactionEmoji) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/reactions/{}", emoji.code())))
    }
    pub fn clear_reactions(&self) -> Req<()> {
        unit(self.bot, Delete, self.path("/reactions"))
    }
    pub fn end_poll(&self) -> Req<()> {
        unit(self.bot, Post, format!("channels/{}/polls/{}/expire", self.channel_id, self.id))
    }
    pub fn poll_voters(&self, answer: u32) -> Req<Vec<User>> {
        let path = format!("channels/{}/polls/{}/answers/{answer}?limit=100", self.channel_id, self.id);
        list(Bind::new(self.bot), path, "users")
    }
    pub fn create_thread(&self, name: &str) -> Req<Channel, CreateThread> {
        model::<Channel, CreateThread>(Bind::new(self.bot), Post, self.path("/threads")).set("name", name)
    }
}

// ───────────── Webhook ─────────────

/// Webhook が送ったメッセージ。
pub struct WebhookMessage {
    bot: Bot,
    path: Result<String, ApiError>,
}

impl WebhookRef {
    fn token_path(&self) -> Result<String, ApiError> {
        match &self.token {
            Some(token) => Ok(format!("webhooks/{}/{}", self.id, encode(token))),
            None => Err(ApiError::Invalid("この Webhook のトークンがありません".into())),
        }
    }
    fn path(&self) -> String {
        format!("webhooks/{}", self.id)
    }

    pub fn fetch(&self) -> Req<Webhook> {
        model(Bind::new(self.bot), Get, self.path())
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(), "name", name)
    }
    pub fn move_to(&self, channel: impl Into<ChannelId>) -> Req<()> {
        patch(self.bot, self.path(), "channel_id", channel.into())
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path())
    }
    pub fn send(&self, content: impl Into<String>) -> Req<Message, HookSend> {
        let path = self.token_path();
        let invalid = path.clone().err();
        let mut req = model::<Message, HookSend>(Bind::new(self.bot), Post, path.unwrap_or_default())
            .param("wait", true)
            .content(content);
        if let Some(e) = invalid {
            req.invalid = Some(e);
        }
        req
    }
    pub fn message(&self, id: impl Into<MessageId>) -> WebhookMessage {
        let id = id.into();
        WebhookMessage { bot: self.bot, path: self.token_path().map(|p| format!("{p}/messages/{id}")) }
    }
}

impl WebhookMessage {
    fn req<T: 'static>(&self, mut req: Req<T>) -> Req<T> {
        match &self.path {
            Ok(path) => req.path = path.clone(),
            Err(e) => req.invalid = Some(e.clone()),
        }
        req
    }
    pub fn fetch(&self) -> Req<Message> {
        self.req(model(Bind::new(self.bot), Get, ""))
    }
    pub fn set_content(&self, content: &str) -> Req<()> {
        self.req(unit(self.bot, Patch, "")).set("content", content)
    }
    pub fn delete(&self) -> Req<()> {
        self.req(unit(self.bot, Delete, ""))
    }
}

impl<T: 'static> Req<T, HookSend> {
    pub fn username(self, name: &str) -> Self {
        self.set("username", name)
    }
    pub fn avatar_url(self, url: &str) -> Self {
        self.set("avatar_url", url)
    }
    pub fn thread(self, thread: impl Into<ChannelId>) -> Self {
        self.param("thread_id", thread.into())
    }
}

impl<T: 'static> Req<T, CreateWebhook> {
    pub fn avatar(self, image: impl AsRef<[u8]>) -> Self {
        self.set("avatar", data_uri(image.as_ref()))
    }
}

// ───────────── メンバー、ロール、BAN ─────────────

impl MemberRef {
    fn path(&self, rest: &str) -> String {
        format!("guilds/{}/members/{}{rest}", self.guild_id, self.user_id)
    }
    fn voice_path(&self) -> String {
        format!("guilds/{}/voice-states/{}", self.guild_id, self.user_id)
    }
    fn set(&self, key: &str, value: impl serde::Serialize) -> Req<()> {
        patch(self.bot, self.path(""), key, value)
    }

    pub fn fetch(&self) -> Req<Member> {
        model(Bind::guild(self.bot, self.guild_id), Get, self.path(""))
    }
    pub fn nick(&self) -> Req<Option<String>> {
        pick(self.bot, Get, self.path(""), "/nick")
    }
    pub fn roles(&self) -> Req<Vec<RoleId>> {
        pick(self.bot, Get, self.path(""), "/roles")
    }
    pub fn set_nick(&self, nick: impl OptStr) -> Req<()> {
        self.set("nick", nick.opt())
    }
    pub fn set_mute(&self, mute: bool) -> Req<()> {
        self.set("mute", mute)
    }
    pub fn mute(&self) -> Req<()> {
        self.set_mute(true)
    }
    pub fn unmute(&self) -> Req<()> {
        self.set_mute(false)
    }
    pub fn set_deaf(&self, deaf: bool) -> Req<()> {
        self.set("deaf", deaf)
    }
    pub fn deafen(&self) -> Req<()> {
        self.set_deaf(true)
    }
    pub fn undeafen(&self) -> Req<()> {
        self.set_deaf(false)
    }
    pub fn timeout(&self, duration: Duration) -> Req<()> {
        self.set("communication_disabled_until", Timestamp::from(SystemTime::now() + duration))
    }
    pub fn untimeout(&self) -> Req<()> {
        self.set("communication_disabled_until", Value::Null)
    }
    pub fn move_to(&self, channel: impl Into<ChannelId>) -> Req<()> {
        self.set("channel_id", channel.into())
    }
    /// ボイスチャンネルから切断する。
    pub fn disconnect(&self) -> Req<()> {
        self.set("channel_id", Value::Null)
    }
    pub fn add_role(&self, role: impl Into<RoleId>) -> Req<()> {
        unit(self.bot, Put, self.path(&format!("/roles/{}", role.into())))
    }
    pub fn remove_role(&self, role: impl Into<RoleId>) -> Req<()> {
        unit(self.bot, Delete, self.path(&format!("/roles/{}", role.into())))
    }
    pub fn set_roles<I: Into<RoleId>>(&self, roles: impl IntoIterator<Item = I>) -> Req<()> {
        self.set("roles", roles.into_iter().map(Into::into).collect::<Vec<RoleId>>())
    }
    pub fn kick(&self) -> Req<()> {
        unit(self.bot, Delete, self.path(""))
    }
    pub fn ban(&self) -> Req<(), Ban> {
        unit(self.bot, Put, format!("guilds/{}/bans/{}", self.guild_id, self.user_id))
    }
    pub fn voice_state(&self) -> Req<VoiceState> {
        model(Bind::guild(self.bot, self.guild_id), Get, self.voice_path())
    }
    /// ステージで聞き手にする。
    pub fn set_suppress(&self, suppress: bool) -> Req<()> {
        patch(self.bot, self.voice_path(), "suppress", suppress)
    }
    pub fn suppress(&self) -> Req<()> {
        self.set_suppress(true)
    }
    pub fn unsuppress(&self) -> Req<()> {
        self.set_suppress(false)
    }
}

impl<T: 'static> Req<T, Ban> {
    /// 直近のメッセージも削除する(最大7日分)。
    pub fn delete_messages(self, period: Duration) -> Self {
        self.set("delete_message_seconds", period.as_secs())
    }
}

setters!(CreateRole {
    color(color: u32) => "color": color;
    permissions(permissions: Permissions) => "permissions": permissions;
    mentionable(mentionable: bool) => "mentionable": mentionable;
    hoist(hoist: bool) => "hoist": hoist;
});

impl RoleRef {
    fn path(&self) -> String {
        format!("guilds/{}/roles/{}", self.guild_id, self.id)
    }

    pub fn fetch(&self) -> Req<Role> {
        model(Bind::guild(self.bot, self.guild_id), Get, self.path())
    }
    pub fn name(&self) -> Req<String> {
        pick(self.bot, Get, self.path(), "/name")
    }
    pub fn color(&self) -> Req<u32> {
        pick(self.bot, Get, self.path(), "/color")
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(), "name", name)
    }
    pub fn set_color(&self, color: u32) -> Req<()> {
        patch(self.bot, self.path(), "color", color)
    }
    pub fn set_permissions(&self, permissions: Permissions) -> Req<()> {
        patch(self.bot, self.path(), "permissions", permissions)
    }
    pub fn set_mentionable(&self, mentionable: bool) -> Req<()> {
        patch(self.bot, self.path(), "mentionable", mentionable)
    }
    pub fn set_hoist(&self, hoist: bool) -> Req<()> {
        patch(self.bot, self.path(), "hoist", hoist)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path())
    }
    /// `<@&id>`
    pub fn mention(&self) -> String {
        format!("<@&{}>", self.id)
    }
}

// ───────────── 絵文字、スタンプ、予定、自動管理 ─────────────

impl EmojiRef {
    fn path(&self) -> String {
        match self.guild_id {
            Some(g) => format!("guilds/{g}/emojis/{}", self.id),
            None => format!("applications/{{app}}/emojis/{}", self.id),
        }
    }
    pub fn fetch(&self) -> Req<Emoji> {
        model(Bind { bot: self.bot, guild: self.guild_id }, Get, self.path())
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(), "name", name)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path())
    }
}

impl StickerRef {
    fn path(&self) -> String {
        format!("guilds/{}/stickers/{}", self.guild_id, self.id)
    }
    pub fn fetch(&self) -> Req<Sticker> {
        model(Bind::guild(self.bot, self.guild_id), Get, self.path())
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(), "name", name)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path())
    }
}

setters!(CreateEvent {
    description(description: impl OptStr) => "description": description.opt();
    end(end: impl Into<Timestamp>) => "scheduled_end_time": end.into();
});

impl EventRef {
    fn path(&self) -> String {
        format!("guilds/{}/scheduled-events/{}", self.guild_id, self.id)
    }
    pub fn fetch(&self) -> Req<ScheduledEvent> {
        model(Bind::guild(self.bot, self.guild_id), Get, self.path())
    }
    pub fn set_name(&self, name: &str) -> Req<()> {
        patch(self.bot, self.path(), "name", name)
    }
    pub fn start(&self) -> Req<()> {
        patch(self.bot, self.path(), "status", 2)
    }
    pub fn finish(&self) -> Req<()> {
        patch(self.bot, self.path(), "status", 3)
    }
    pub fn cancel(&self) -> Req<()> {
        patch(self.bot, self.path(), "status", 4)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path())
    }
    pub fn users(&self) -> Req<Vec<EventUser>> {
        model(Bind::guild(self.bot, self.guild_id), Get, format!("{}/users", self.path()))
    }
}

impl<T: 'static> Req<T, CreateRule> {
    fn add_action(mut self, action: Value) -> Self {
        if let Some(Value::Array(actions)) = self.body.get_mut("actions") {
            actions.push(action);
        }
        self
    }
    pub fn block_message(self) -> Self {
        self.add_action(json!({"type": 1}))
    }
    pub fn alert(self, channel: impl Into<ChannelId>) -> Self {
        self.add_action(json!({"type": 2, "metadata": {"channel_id": channel.into()}}))
    }
    pub fn timeout_author(self, duration: Duration) -> Self {
        self.add_action(json!({"type": 3, "metadata": {"duration_seconds": duration.as_secs()}}))
    }
    pub fn block_member_interaction(self) -> Self {
        self.add_action(json!({"type": 4}))
    }
    pub fn exempt_roles(self, roles: impl IntoIterator<Item = RoleId>) -> Self {
        self.set("exempt_roles", roles.into_iter().collect::<Vec<_>>())
    }
    pub fn exempt_channels(self, channels: impl IntoIterator<Item = ChannelId>) -> Self {
        self.set("exempt_channels", channels.into_iter().collect::<Vec<_>>())
    }
}

impl RuleRef {
    fn path(&self) -> String {
        format!("guilds/{}/auto-moderation/rules/{}", self.guild_id, self.id)
    }
    pub fn fetch(&self) -> Req<AutoModRule> {
        model(Bind::guild(self.bot, self.guild_id), Get, self.path())
    }
    pub fn set_enabled(&self, enabled: bool) -> Req<()> {
        patch(self.bot, self.path(), "enabled", enabled)
    }
    pub fn enable(&self) -> Req<()> {
        self.set_enabled(true)
    }
    pub fn disable(&self) -> Req<()> {
        self.set_enabled(false)
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.bot, Delete, self.path())
    }
}

// ───────────── bot 自身、ユーザー、アプリ ─────────────

impl UserRef {
    pub fn fetch(&self) -> Req<User> {
        model(Bind::new(self.bot), Get, format!("users/{}", self.id))
    }
    pub fn username(&self) -> Req<String> {
        pick(self.bot, Get, format!("users/{}", self.id), "/username")
    }
}

/// bot 自身。
pub struct Me(Bot);

impl Me {
    pub fn fetch(&self) -> Req<User> {
        model(Bind::new(self.0), Get, "users/@me")
    }
    pub fn set_username(&self, name: &str) -> Req<()> {
        patch(self.0, "users/@me".into(), "username", name)
    }
    pub fn set_avatar(&self, image: impl AsRef<[u8]>) -> Req<()> {
        patch(self.0, "users/@me".into(), "avatar", data_uri(image.as_ref()))
    }
    pub fn guilds(&self) -> Req<Vec<Guild>> {
        model(Bind::new(self.0), Get, "users/@me/guilds")
    }
    pub fn connections(&self) -> Req<Vec<Connection>> {
        model(Bind::new(self.0), Get, "users/@me/connections")
    }
    pub fn member(&self, guild: impl Into<GuildId>) -> Req<Member> {
        let guild = guild.into();
        model(Bind::guild(self.0, guild), Get, format!("users/@me/guilds/{guild}/member"))
    }
    pub fn voice_state(&self, guild: impl Into<GuildId>) -> Req<VoiceState> {
        let guild = guild.into();
        model(Bind::guild(self.0, guild), Get, format!("guilds/{guild}/voice-states/@me"))
    }
    pub fn set_suppress_in(&self, guild: impl Into<GuildId>, suppress: bool) -> Req<()> {
        patch(self.0, format!("guilds/{}/voice-states/@me", guild.into()), "suppress", suppress)
    }
    pub fn suppress_in(&self, guild: impl Into<GuildId>) -> Req<()> {
        self.set_suppress_in(guild, true)
    }
    pub fn unsuppress_in(&self, guild: impl Into<GuildId>) -> Req<()> {
        self.set_suppress_in(guild, false)
    }
}

pub trait EntitlementOwner {
    fn owner(&self) -> (u64, u8);
}
impl EntitlementOwner for GuildId {
    fn owner(&self) -> (u64, u8) {
        (self.0, 1)
    }
}
impl EntitlementOwner for UserId {
    fn owner(&self) -> (u64, u8) {
        (self.0, 2)
    }
}

/// アプリ。
pub struct App(Bot);

impl App {
    fn path(rest: &str) -> String {
        format!("applications/{{app}}{rest}")
    }
    pub fn fetch(&self) -> Req<Application> {
        model(Bind::new(self.0), Get, "applications/@me")
    }
    pub fn set_description(&self, description: &str) -> Req<()> {
        patch(self.0, "applications/@me".into(), "description", description)
    }
    pub fn authorization(&self) -> Req<Application> {
        model(Bind::new(self.0), Get, "oauth2/applications/@me")
    }
    pub fn id(&self) -> Req<ApplicationId> {
        pick(self.0, Get, "oauth2/applications/@me", "/id")
    }
    pub fn emojis(&self) -> Req<Vec<Emoji>> {
        list(Bind::new(self.0), Self::path("/emojis"), "items")
    }
    pub fn emoji(&self, id: impl Into<EmojiId>) -> EmojiRef {
        EmojiRef { bot: self.0, guild_id: None, id: id.into() }
    }
    pub fn create_emoji(&self, name: &str, image: impl AsRef<[u8]>) -> Req<Emoji> {
        model::<Emoji, ()>(Bind::new(self.0), Post, Self::path("/emojis"))
            .set("name", name)
            .set("image", data_uri(image.as_ref()))
    }
    pub fn skus(&self) -> Req<Vec<Sku>> {
        model(Bind::new(self.0), Get, Self::path("/skus"))
    }
    pub fn entitlements(&self) -> Req<Vec<Entitlement>> {
        model(Bind::new(self.0), Get, Self::path("/entitlements"))
    }
    /// 持ち主はサーバー(`GuildId`)かユーザー(`UserId`)。
    pub fn create_test_entitlement(
        &self,
        sku: impl Into<SkuId>,
        owner: impl EntitlementOwner,
    ) -> Req<Entitlement> {
        let (owner, owner_type) = owner.owner();
        model::<Entitlement, ()>(Bind::new(self.0), Post, Self::path("/entitlements"))
            .set("sku_id", sku.into())
            .set("owner_id", owner.to_string())
            .set("owner_type", owner_type)
    }
    pub fn delete_test_entitlement(&self, id: impl Into<EntitlementId>) -> Req<()> {
        unit(self.0, Delete, Self::path(&format!("/entitlements/{}", id.into())))
    }
    pub fn commands(&self) -> Req<Vec<AppCommandInfo>> {
        model(Bind::new(self.0), Get, Self::path("/commands"))
    }
    pub fn command(&self, id: u64) -> AppCommand {
        AppCommand(self.0, id)
    }
}

/// 登録済みのコマンド。
pub struct AppCommand(Bot, u64);

impl AppCommand {
    fn path(&self) -> String {
        App::path(&format!("/commands/{}", self.1))
    }
    pub fn fetch(&self) -> Req<AppCommandInfo> {
        model(Bind::new(self.0), Get, self.path())
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.0, Delete, self.path())
    }
}

pub struct InviteRef(Bot, String);

impl InviteRef {
    pub fn fetch(&self) -> Req<Invite> {
        model(Bind::new(self.0), Get, format!("invites/{}", encode(&self.1)))
    }
    pub fn delete(&self) -> Req<()> {
        unit(self.0, Delete, format!("invites/{}", encode(&self.1)))
    }
}

pub struct TemplateRef(Bot, String);

impl TemplateRef {
    pub fn fetch(&self) -> Req<Template> {
        model(Bind::new(self.0), Get, format!("guilds/templates/{}", encode(&self.1)))
    }
}

impl Bot {
    pub fn me(self) -> Me {
        Me(self)
    }
    pub fn app(self) -> App {
        App(self)
    }
    pub fn invite(self, code: impl Into<String>) -> InviteRef {
        InviteRef(self, code.into())
    }
    pub fn template(self, code: impl Into<String>) -> TemplateRef {
        TemplateRef(self, code.into())
    }
    pub fn webhook(self, id: impl Into<WebhookId>, token: impl Into<String>) -> WebhookRef {
        WebhookRef { bot: self, id: id.into(), token: Some(token.into()) }
    }
    pub fn sticker(self, id: impl Into<StickerId>) -> Req<Sticker> {
        model(Bind::new(self), Get, format!("stickers/{}", id.into()))
    }
    pub fn nitro_sticker_packs(self) -> Req<Vec<StickerPack>> {
        list(Bind::new(self), "sticker-packs", "sticker_packs")
    }
    pub fn voice_regions(self) -> Req<Vec<VoiceRegion>> {
        model(Bind::new(self), Get, "voice/regions")
    }
    pub fn gateway_info(self) -> Req<GatewayInfo> {
        model(Bind::new(self), Get, "gateway/bot")
    }
    /// 未対応の機能を直接呼ぶ。
    pub fn raw(self, method: Method, path: &str) -> Req<Value, Raw> {
        Req::with(self, method, path.trim_start_matches('/'), Box::new(crate::req::parse_json))
    }
}

impl<T: 'static> Req<T, Raw> {
    pub fn json(mut self, body: impl serde::Serialize) -> Self {
        self.raw_body = serde_json::to_value(body).ok();
        self
    }
}
