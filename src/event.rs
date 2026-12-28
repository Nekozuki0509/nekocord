//! イベントの型と `bot.on`。

use std::{
    ops::Deref,
    sync::{Arc, Mutex},
};

use futures::{FutureExt, future::BoxFuture};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    ApplicationId, AuditLogEntry, AutoModAction, AutoModRule, Bot, Channel, ChannelId, Cmd,
    CommandPermissions, Emoji, Entitlement, EventId, Guild, GuildId, Integration, IntegrationId, Member,
    Message, MessageId, PartialEmoji, PartialGuild, Presence, Role, RoleId, RuleId, ScheduledEvent, Scope,
    StageInstance, Sticker, ThreadMember, User, UserId, VoiceState,
    guard::{Guard, Scoped},
    model::{Bind, Model},
};

pub trait Event: Sized + std::marker::Send + 'static {
    /// Discord のイベント名
    const KIND: &'static str;
    fn decode(bot: Bot, json: &str) -> serde_json::Result<Self>;
    /// 制限の判定に使う情報
    fn scope(&self) -> Scope {
        Scope::default()
    }
}

fn model<T: for<'de> Deserialize<'de> + Model>(bot: Bot, json: &str) -> serde_json::Result<T> {
    let mut value: T = serde_json::from_str(json)?;
    value.bind(Bind::new(bot));
    Ok(value)
}

macro_rules! wrapper {
    ($($(#[$m:meta])* $name:ident($inner:ty) = $kind:literal, |$s:ident| $scope:expr;)+) => {$(
        $(#[$m])*
        #[derive(Clone, Debug, Serialize, Deserialize)]
        pub struct $name {
            pub data: $inner,
            pub bot: Bot,
        }
        impl Deref for $name {
            type Target = $inner;
            fn deref(&self) -> &$inner {
                &self.data
            }
        }
        impl Event for $name {
            const KIND: &'static str = $kind;
            fn decode(bot: Bot, json: &str) -> serde_json::Result<Self> {
                model::<$inner>(bot, json).map(|data| Self { data, bot })
            }
            fn scope(&self) -> Scope {
                let $s = &self.data;
                $scope
            }
        }
    )+};
}

fn on(channel: Option<ChannelId>) -> Scope {
    Scope { channel, ..Scope::default() }
}

wrapper! {
    MessageCreate(Message) = "MESSAGE_CREATE", |m| m.scope();
    MessageUpdate(Message) = "MESSAGE_UPDATE", |m| m.scope();
    MemberAdd(Member) = "GUILD_MEMBER_ADD", |m| m.scope();
    MemberUpdate(Member) = "GUILD_MEMBER_UPDATE", |m| m.scope();
    ChannelCreate(Channel) = "CHANNEL_CREATE", |c| c.scope();
    ChannelUpdate(Channel) = "CHANNEL_UPDATE", |c| c.scope();
    ChannelDelete(Channel) = "CHANNEL_DELETE", |c| c.scope();
    ThreadCreate(Channel) = "THREAD_CREATE", |c| c.scope();
    ThreadUpdate(Channel) = "THREAD_UPDATE", |c| c.scope();
    ThreadDelete(Channel) = "THREAD_DELETE", |c| c.scope();
    GuildCreate(Guild) = "GUILD_CREATE", |_g| Scope::default();
    GuildUpdate(Guild) = "GUILD_UPDATE", |_g| Scope::default();
    GuildDelete(PartialGuild) = "GUILD_DELETE", |_g| Scope::default();
    UnavailableGuild(PartialGuild) = "UNAVAILABLE_GUILD", |_g| Scope::default();
    GuildAuditLogEntryCreate(AuditLogEntry) = "GUILD_AUDIT_LOG_ENTRY_CREATE",
        |e| Scope { user: e.user_id, ..Scope::default() };
    ThreadMemberUpdate(ThreadMember) = "THREAD_MEMBER_UPDATE",
        |m| Scope { user: m.user_id, channel: m.id, ..Scope::default() };
    /// 接続、移動、切断、ミュートなど。
    VoiceStateUpdate(VoiceState) = "VOICE_STATE_UPDATE", |v| v.scope();
    /// `GUILD_PRESENCES` の Intent が必要。
    PresenceUpdate(Presence) = "PRESENCE_UPDATE", |p| Scope { user: Some(p.user.id), ..Scope::default() };
    UserUpdate(User) = "USER_UPDATE", |u| u.scope();
    CommandPermissionsUpdate(CommandPermissions) = "APPLICATION_COMMAND_PERMISSIONS_UPDATE",
        |_c| Scope::default();
    GuildScheduledEventCreate(ScheduledEvent) = "GUILD_SCHEDULED_EVENT_CREATE", |e| on(e.channel_id);
    GuildScheduledEventUpdate(ScheduledEvent) = "GUILD_SCHEDULED_EVENT_UPDATE", |e| on(e.channel_id);
    GuildScheduledEventDelete(ScheduledEvent) = "GUILD_SCHEDULED_EVENT_DELETE", |e| on(e.channel_id);
    StageInstanceCreate(StageInstance) = "STAGE_INSTANCE_CREATE", |s| on(Some(s.channel_id));
    StageInstanceUpdate(StageInstance) = "STAGE_INSTANCE_UPDATE", |s| on(Some(s.channel_id));
    StageInstanceDelete(StageInstance) = "STAGE_INSTANCE_DELETE", |s| on(Some(s.channel_id));
    AutoModerationRuleCreate(AutoModRule) = "AUTO_MODERATION_RULE_CREATE", |_r| Scope::default();
    AutoModerationRuleUpdate(AutoModRule) = "AUTO_MODERATION_RULE_UPDATE", |_r| Scope::default();
    AutoModerationRuleDelete(AutoModRule) = "AUTO_MODERATION_RULE_DELETE", |_r| Scope::default();
    IntegrationCreate(Integration) = "INTEGRATION_CREATE", |_i| Scope::default();
    IntegrationUpdate(Integration) = "INTEGRATION_UPDATE", |_i| Scope::default();
    EntitlementCreate(Entitlement) = "ENTITLEMENT_CREATE",
        |e| Scope { user: e.user_id, ..Scope::default() };
    EntitlementUpdate(Entitlement) = "ENTITLEMENT_UPDATE",
        |e| Scope { user: e.user_id, ..Scope::default() };
    EntitlementDelete(Entitlement) = "ENTITLEMENT_DELETE",
        |e| Scope { user: e.user_id, ..Scope::default() };
}

/// 項目が決まっているイベント。
macro_rules! record {
    ($($(#[$m:meta])* $name:ident = $kind:literal { $($(#[$fm:meta])* $field:ident : $ty:ty),* $(,)? } |$s:ident| $scope:expr;)+) => {$(
        $(#[$m])*
        #[derive(Clone, Debug, Serialize, Deserialize)]
        pub struct $name {
            $($(#[$fm])* pub $field: $ty,)*
            #[serde(rename = "_bot", default)]
            pub bot: Bot,
        }
        impl Event for $name {
            const KIND: &'static str = $kind;
            #[allow(unused_variables)]
            fn decode(bot: Bot, json: &str) -> serde_json::Result<Self> {
                let mut value: Self = serde_json::from_str(json)?;
                value.bot = bot;
                value.bind_fields();
                Ok(value)
            }
            fn scope(&self) -> Scope {
                let $s = self;
                $scope
            }
        }
    )+};
}

fn at(channel: ChannelId) -> Scope {
    Scope { channel: Some(channel), ..Scope::default() }
}

fn who(user: UserId, member: &Option<Member>) -> Scope {
    match member {
        Some(m) => m.scope(),
        None => Scope { user: Some(user), ..Scope::default() },
    }
}

record! {
    MessageDelete = "MESSAGE_DELETE" {
        id: MessageId, channel_id: ChannelId, #[serde(default)] guild_id: Option<GuildId>,
    } |e| Scope { channel: Some(e.channel_id), ..Scope::default() };
    ReactionAdd = "MESSAGE_REACTION_ADD" {
        user_id: UserId, channel_id: ChannelId, message_id: MessageId,
        #[serde(default)] guild_id: Option<GuildId>,
        #[serde(default)] member: Option<Member>,
        emoji: PartialEmoji,
    } |e| Scope {
        user: Some(e.user_id),
        roles: e.member.as_ref().map(|m| m.roles.clone()).unwrap_or_default(),
        channel: Some(e.channel_id),
        category: None,
        is_bot: e.member.as_ref().is_some_and(|m| m.user.bot),
    };
    ReactionRemove = "MESSAGE_REACTION_REMOVE" {
        user_id: UserId, channel_id: ChannelId, message_id: MessageId,
        #[serde(default)] guild_id: Option<GuildId>,
        emoji: PartialEmoji,
    } |e| Scope { user: Some(e.user_id), channel: Some(e.channel_id), ..Scope::default() };
    MemberRemove = "GUILD_MEMBER_REMOVE" { guild_id: GuildId, user: User }
        |e| Scope { user: Some(e.user.id), is_bot: e.user.bot, ..Scope::default() };
    BanAdd = "GUILD_BAN_ADD" { guild_id: GuildId, user: User }
        |e| Scope { user: Some(e.user.id), is_bot: e.user.bot, ..Scope::default() };
    BanRemove = "GUILD_BAN_REMOVE" { guild_id: GuildId, user: User }
        |e| Scope { user: Some(e.user.id), is_bot: e.user.bot, ..Scope::default() };
    RoleCreate = "GUILD_ROLE_CREATE" { guild_id: GuildId, role: Role } |_e| Scope::default();
    RoleUpdate = "GUILD_ROLE_UPDATE" { guild_id: GuildId, role: Role } |_e| Scope::default();
    RoleDelete = "GUILD_ROLE_DELETE" { guild_id: GuildId, role_id: RoleId } |_e| Scope::default();

    // メッセージ
    MessageDeleteBulk = "MESSAGE_DELETE_BULK" {
        ids: Vec<MessageId>, channel_id: ChannelId, #[serde(default)] guild_id: Option<GuildId>,
    } |e| at(e.channel_id);
    TypingStart = "TYPING_START" {
        user_id: UserId, channel_id: ChannelId,
        #[serde(default)] guild_id: Option<GuildId>,
        #[serde(default)] member: Option<Member>,
        /// UNIX 時刻(秒)
        #[serde(default)] timestamp: u64,
    } |e| Scope { channel: Some(e.channel_id), ..who(e.user_id, &e.member) };
    ReactionRemoveAll = "MESSAGE_REACTION_REMOVE_ALL" {
        channel_id: ChannelId, message_id: MessageId, #[serde(default)] guild_id: Option<GuildId>,
    } |e| at(e.channel_id);
    ReactionRemoveEmoji = "MESSAGE_REACTION_REMOVE_EMOJI" {
        channel_id: ChannelId, message_id: MessageId, #[serde(default)] guild_id: Option<GuildId>,
        emoji: PartialEmoji,
    } |e| at(e.channel_id);
    MessagePollVoteAdd = "MESSAGE_POLL_VOTE_ADD" {
        user_id: UserId, channel_id: ChannelId, message_id: MessageId,
        #[serde(default)] guild_id: Option<GuildId>,
        answer_id: u32,
    } |e| Scope { user: Some(e.user_id), ..at(e.channel_id) };
    MessagePollVoteRemove = "MESSAGE_POLL_VOTE_REMOVE" {
        user_id: UserId, channel_id: ChannelId, message_id: MessageId,
        #[serde(default)] guild_id: Option<GuildId>,
        answer_id: u32,
    } |e| Scope { user: Some(e.user_id), ..at(e.channel_id) };
    ChannelPinsUpdate = "CHANNEL_PINS_UPDATE" {
        channel_id: ChannelId,
        #[serde(default)] guild_id: Option<GuildId>,
        #[serde(default)] last_pin_timestamp: Option<String>,
    } |e| at(e.channel_id);

    // スレッド
    ThreadListSync = "THREAD_LIST_SYNC" {
        guild_id: GuildId,
        /// 同期した親チャンネル。空ならサーバー全体
        #[serde(default)] channel_ids: Vec<ChannelId>,
        #[serde(default)] threads: Vec<Channel>,
        #[serde(default)] members: Vec<ThreadMember>,
    } |_e| Scope::default();
    ThreadMembersUpdate = "THREAD_MEMBERS_UPDATE" {
        /// スレッド
        id: ChannelId, guild_id: GuildId,
        #[serde(default)] member_count: u64,
        #[serde(default)] added_members: Vec<ThreadMember>,
        #[serde(default)] removed_member_ids: Vec<UserId>,
    } |e| at(e.id);

    // サーバー
    GuildEmojisUpdate = "GUILD_EMOJIS_UPDATE" { guild_id: GuildId, emojis: Vec<Emoji> } |_e| Scope::default();
    GuildStickersUpdate = "GUILD_STICKERS_UPDATE" { guild_id: GuildId, stickers: Vec<Sticker> }
        |_e| Scope::default();
    GuildIntegrationsUpdate = "GUILD_INTEGRATIONS_UPDATE" { guild_id: GuildId } |_e| Scope::default();
    WebhooksUpdate = "WEBHOOKS_UPDATE" { guild_id: GuildId, channel_id: ChannelId } |e| at(e.channel_id);
    /// `guild.request_members()` の結果。何回かに分かれて届く。
    MemberChunk = "GUILD_MEMBERS_CHUNK" {
        guild_id: GuildId,
        members: Vec<Member>,
        chunk_index: u32,
        chunk_count: u32,
        /// 見つからなかったユーザー
        #[serde(default)] not_found: Vec<UserId>,
        #[serde(default)] presences: Vec<Presence>,
        #[serde(default)] nonce: Option<String>,
    } |_e| Scope::default();
    InviteCreate = "INVITE_CREATE" {
        code: String, channel_id: ChannelId,
        #[serde(default)] guild_id: Option<GuildId>,
        /// 作った人
        #[serde(default)] inviter: Option<User>,
        /// 有効な秒数。0 なら無期限
        #[serde(default)] max_age: u64,
        #[serde(default)] max_uses: u64,
        #[serde(default)] temporary: bool,
        #[serde(default)] created_at: String,
        #[serde(default)] expires_at: Option<String>,
        #[serde(default)] role_ids: Vec<RoleId>,
    } |e| Scope { user: e.inviter.as_ref().map(|u| u.id), ..at(e.channel_id) };
    InviteDelete = "INVITE_DELETE" {
        code: String, channel_id: ChannelId, #[serde(default)] guild_id: Option<GuildId>,
    } |e| at(e.channel_id);
    GuildScheduledEventUserAdd = "GUILD_SCHEDULED_EVENT_USER_ADD" {
        guild_scheduled_event_id: EventId, user_id: UserId, guild_id: GuildId,
    } |e| who(e.user_id, &None);
    GuildScheduledEventUserRemove = "GUILD_SCHEDULED_EVENT_USER_REMOVE" {
        guild_scheduled_event_id: EventId, user_id: UserId, guild_id: GuildId,
    } |e| who(e.user_id, &None);
    AutoModerationActionExecution = "AUTO_MODERATION_ACTION_EXECUTION" {
        guild_id: GuildId, rule_id: RuleId, user_id: UserId,
        action: AutoModAction,
        rule_trigger_type: u8,
        #[serde(default)] channel_id: Option<ChannelId>,
        #[serde(default)] message_id: Option<MessageId>,
        #[serde(default)] alert_system_message_id: Option<MessageId>,
        #[serde(default)] content: String,
        #[serde(default)] matched_keyword: Option<String>,
        #[serde(default)] matched_content: Option<String>,
    } |e| Scope { channel: e.channel_id, ..who(e.user_id, &None) };
    IntegrationDelete = "INTEGRATION_DELETE" {
        id: IntegrationId, guild_id: GuildId, #[serde(default)] application_id: Option<ApplicationId>,
    } |_e| Scope::default();
    VoiceServerUpdate = "VOICE_SERVER_UPDATE" {
        guild_id: GuildId, token: String, #[serde(default)] endpoint: Option<String>,
    } |_e| Scope::default();

    // 接続
    Ready = "READY" {
        /// bot 自身
        user: User,
        #[serde(default)] guilds: Vec<PartialGuild>,
        #[serde(default)] session_id: String,
    } |_e| Scope::default();
    Resumed = "RESUMED" {} |_e| Scope::default();
    RateLimited = "RATE_LIMITED" {
        opcode: u8,
        /// 待つ秒数
        retry_after: f64,
        #[serde(default)] meta: Value,
    } |_e| Scope::default();
}

trait BindFields {
    fn bind_fields(&mut self);
}
macro_rules! bind_fields {
    ($($name:ident: |$s:ident| $body:expr;)+) => {$(
        impl BindFields for $name {
            fn bind_fields(&mut self) {
                let $s = self;
                $body
            }
        }
    )+};
}
bind_fields! {
    MessageDelete: |_e| ();
    ReactionAdd: |e| e.member.bind(Bind { bot: e.bot, guild: e.guild_id });
    ReactionRemove: |_e| ();
    MemberRemove: |e| e.user.bind(Bind::new(e.bot));
    BanAdd: |e| e.user.bind(Bind::new(e.bot));
    BanRemove: |e| e.user.bind(Bind::new(e.bot));
    RoleCreate: |e| e.role.bind(Bind::guild(e.bot, e.guild_id));
    RoleUpdate: |e| e.role.bind(Bind::guild(e.bot, e.guild_id));
    RoleDelete: |_e| ();
    MessageDeleteBulk: |_e| ();
    TypingStart: |e| e.member.bind(Bind { bot: e.bot, guild: e.guild_id });
    ReactionRemoveAll: |_e| ();
    ReactionRemoveEmoji: |_e| ();
    MessagePollVoteAdd: |_e| ();
    MessagePollVoteRemove: |_e| ();
    ChannelPinsUpdate: |_e| ();
    ThreadListSync: |e| {
        e.threads.bind(Bind::guild(e.bot, e.guild_id));
        e.members.bind(Bind::guild(e.bot, e.guild_id));
    };
    ThreadMembersUpdate: |e| e.added_members.bind(Bind::guild(e.bot, e.guild_id));
    GuildEmojisUpdate: |e| e.emojis.bind(Bind::guild(e.bot, e.guild_id));
    GuildStickersUpdate: |e| e.stickers.bind(Bind::guild(e.bot, e.guild_id));
    GuildIntegrationsUpdate: |_e| ();
    WebhooksUpdate: |_e| ();
    MemberChunk: |e| {
        e.members.bind(Bind::guild(e.bot, e.guild_id));
        e.presences.bind(Bind::guild(e.bot, e.guild_id));
    };
    InviteCreate: |e| e.inviter.bind(Bind::new(e.bot));
    InviteDelete: |_e| ();
    GuildScheduledEventUserAdd: |_e| ();
    GuildScheduledEventUserRemove: |_e| ();
    AutoModerationActionExecution: |_e| ();
    IntegrationDelete: |_e| ();
    VoiceServerUpdate: |_e| ();
    Ready: |e| e.user.bind(Bind::new(e.bot));
    Resumed: |_e| ();
    RateLimited: |_e| ();
}

/// 項目をそのまま持つイベント。
macro_rules! raw {
    ($($name:ident = $kind:literal),+ $(,)?) => {$(
        #[derive(Clone, Debug, Serialize, Deserialize)]
        pub struct $name {
            pub data: Value,
            pub bot: Bot,
        }
        impl Event for $name {
            const KIND: &'static str = $kind;
            fn decode(bot: Bot, json: &str) -> serde_json::Result<Self> {
                Ok(Self { data: serde_json::from_str(json)?, bot })
            }
            fn scope(&self) -> Scope {
                let id = |key: &str| self.data[key].as_str().and_then(|s| s.parse::<u64>().ok());
                Scope {
                    user: id("user_id").map(UserId),
                    channel: id("channel_id").map(ChannelId),
                    ..Scope::default()
                }
            }
        }
    )+};
}

raw! {
    // 中身が種類ごとに違う。普通は `bot.command` やボタンの処理で受ける
    InteractionCreate = "INTERACTION_CREATE",
}

/// ハンドラが返したエラー。
pub struct HandlerError {
    pub bot: Bot,
    /// ハンドラ名
    pub name: String,
    pub error: anyhow::Error,
    /// 返信できる場合(コマンド、ボタン)
    pub interaction: Option<Cmd>,
}

pub(crate) type ErrorHandler = Arc<dyn Fn(HandlerError) -> BoxFuture<'static, ()> + std::marker::Send + Sync>;

type Run =
    Arc<dyn Fn(Bot, Arc<str>, Guard) -> BoxFuture<'static, anyhow::Result<()>> + std::marker::Send + Sync>;

#[derive(Clone)]
pub(crate) struct EventReg {
    pub kind: &'static str,
    pub durable: bool,
    pub name: &'static str,
    pub guard: Arc<Mutex<Guard>>,
    pub run: Run,
}

type EventFilters<E> = Arc<Mutex<Vec<Arc<dyn Fn(&E) -> bool + std::marker::Send + Sync>>>>;

/// 登録したイベントに制限を付ける。
pub struct On<E> {
    limit: Arc<Mutex<Guard>>,
    filters: EventFilters<E>,
}

macro_rules! on_methods {
    ($($method:ident : $id:ty),+) => {
        impl<E> On<E> {
            $(pub fn $method<I: Into<$id>>(self, ids: impl IntoIterator<Item = I>) -> Self {
                self.guard(&Guard::new().$method(ids))
            })+
        }
    };
}
on_methods!(
    include_users: UserId, include_roles: RoleId, include_channels: ChannelId,
    include_categories: ChannelId, exclude_users: UserId, exclude_roles: RoleId,
    exclude_channels: ChannelId, exclude_categories: ChannelId
);

impl<E> On<E> {
    /// 条件に合うイベントだけを処理する。`include_*` などと両方を満たす必要がある。
    pub fn filter(self, f: impl Fn(&E) -> bool + std::marker::Send + Sync + 'static) -> Self {
        self.filters.lock().unwrap().push(Arc::new(f));
        self
    }

    pub fn exclude_bots(self) -> Self {
        self.guard(&Guard::new().exclude_bots())
    }

    pub fn guard(self, other: &Guard) -> Self {
        self.limit.lock().unwrap().merge(other);
        self
    }
}

async fn run_one<E, F, Fut, Er>(
    bot: Bot,
    json: Arc<str>,
    guard: Guard,
    filters: EventFilters<E>,
    f: Arc<F>,
) -> anyhow::Result<()>
where
    E: Event,
    F: Fn(E) -> Fut,
    Fut: Future<Output = Result<(), Er>>,
    Er: Into<anyhow::Error>,
{
    let event = E::decode(bot, &json)?;
    let mut scope = event.scope();
    if guard.needs_category()
        && scope.category.is_none()
        && let Some(channel) = scope.channel
    {
        scope.category = bot.channel(channel).fetch().await?.parent_id;
    }
    if !guard.allows(&scope) || !filters.lock().unwrap().iter().all(|f| f(&event)) {
        return Ok(());
    }
    f(event).await.map_err(Into::into)
}

impl Bot {
    fn add_event<E, F, Fut, Er>(self, durable: bool, f: F) -> On<E>
    where
        E: Event,
        F: Fn(E) -> Fut + std::marker::Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + std::marker::Send + 'static,
        Er: Into<anyhow::Error> + 'static,
    {
        self.assert_open();
        let guard = Arc::new(Mutex::new(Guard::new()));
        let f = Arc::new(f);
        let filters = EventFilters::<E>::default();
        let used = filters.clone();
        self.state().events.lock().unwrap().push(EventReg {
            kind: E::KIND,
            durable,
            name: std::any::type_name::<F>(),
            guard: guard.clone(),
            run: Arc::new(move |bot, json, guard| run_one(bot, json, guard, used.clone(), f.clone()).boxed()),
        });
        On { limit: guard, filters }
    }

    /// イベントを受ける。種類は引数の型で決まる。`service.run` より前に呼ぶ。
    pub fn on<E, F, Fut, Er>(self, f: F) -> On<E>
    where
        E: Event,
        F: Fn(E) -> Fut + std::marker::Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + std::marker::Send + 'static,
        Er: Into<anyhow::Error> + 'static,
    {
        self.add_event(false, f)
    }

    /// 取りこぼせないイベント。止まっていた間の分も後で届く(NATS の場合)。
    pub fn on_durable<E, F, Fut, Er>(self, f: F) -> On<E>
    where
        E: Event,
        F: Fn(E) -> Fut + std::marker::Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + std::marker::Send + 'static,
        Er: Into<anyhow::Error> + 'static,
    {
        self.add_event(true, f)
    }

    /// すべてのハンドラのエラーを受ける。
    pub fn on_error<F, Fut>(self, f: F)
    where
        F: Fn(HandlerError) -> Fut + std::marker::Send + Sync + 'static,
        Fut: Future<Output = ()> + std::marker::Send + 'static,
    {
        *self.state().on_error.lock().unwrap() = Some(Arc::new(move |e| f(e).boxed()));
    }

    pub(crate) async fn report(self, error: HandlerError) {
        let handler = self.state().on_error.lock().unwrap().clone();
        match handler {
            Some(h) => h(error).await,
            None => {
                tracing::error!("{} で失敗: {:?}", error.name, error.error);
                if let Some(cx) = error.interaction {
                    let _ = cx.reply_private("失敗しました").await;
                }
            }
        }
    }
}
