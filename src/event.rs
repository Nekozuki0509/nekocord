//! イベントの型と `BOT.on`。

use std::{
    ops::Deref,
    sync::{Arc, Mutex},
};

use futures::{FutureExt, future::BoxFuture};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Bot, Channel, ChannelId, Cmd, Guild, GuildId, Member, Message, MessageId, Role, RoleId, Scope, User,
    UserId,
    guard::Guard,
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
    ($($name:ident($inner:ty) = $kind:literal, |$s:ident| $scope:expr;)+) => {$(
        #[derive(Clone, Debug, Serialize, Deserialize)]
        pub struct $name(pub $inner);
        impl Deref for $name {
            type Target = $inner;
            fn deref(&self) -> &$inner {
                &self.0
            }
        }
        impl Event for $name {
            const KIND: &'static str = $kind;
            fn decode(bot: Bot, json: &str) -> serde_json::Result<Self> {
                model::<$inner>(bot, json).map(Self)
            }
            fn scope(&self) -> Scope {
                let $s = &self.0;
                $scope
            }
        }
    )+};
}

fn message_scope(m: &Message) -> Scope {
    Scope {
        user: Some(m.author.id),
        roles: m.member.as_ref().map(|m| m.roles.clone()).unwrap_or_default(),
        channel: Some(m.channel_id),
        category: None,
        is_bot: m.author.bot,
    }
}
fn member_scope(m: &Member) -> Scope {
    Scope { user: Some(m.user.id), roles: m.roles.clone(), is_bot: m.user.bot, ..Scope::default() }
}
fn channel_scope(c: &Channel) -> Scope {
    Scope { channel: Some(c.id), category: c.parent_id, ..Scope::default() }
}

wrapper! {
    MessageCreate(Message) = "MESSAGE_CREATE", |m| message_scope(m);
    MessageUpdate(Message) = "MESSAGE_UPDATE", |m| message_scope(m);
    MemberAdd(Member) = "GUILD_MEMBER_ADD", |m| member_scope(m);
    MemberUpdate(Member) = "GUILD_MEMBER_UPDATE", |m| member_scope(m);
    ChannelCreate(Channel) = "CHANNEL_CREATE", |c| channel_scope(c);
    ChannelUpdate(Channel) = "CHANNEL_UPDATE", |c| channel_scope(c);
    ChannelDelete(Channel) = "CHANNEL_DELETE", |c| channel_scope(c);
    ThreadCreate(Channel) = "THREAD_CREATE", |c| channel_scope(c);
    ThreadUpdate(Channel) = "THREAD_UPDATE", |c| channel_scope(c);
    ThreadDelete(Channel) = "THREAD_DELETE", |c| channel_scope(c);
    GuildCreate(Guild) = "GUILD_CREATE", |_g| Scope::default();
    GuildUpdate(Guild) = "GUILD_UPDATE", |_g| Scope::default();
}

/// 項目が決まっているイベント。
macro_rules! record {
    ($($(#[$m:meta])* $name:ident = $kind:literal { $($(#[$fm:meta])* $field:ident : $ty:ty),+ $(,)? } |$s:ident| $scope:expr;)+) => {$(
        $(#[$m])*
        #[derive(Clone, Debug, Serialize, Deserialize)]
        pub struct $name {
            $($(#[$fm])* pub $field: $ty,)+
            #[serde(rename = "_bot", default)]
            pub bot: Bot,
        }
        impl Event for $name {
            const KIND: &'static str = $kind;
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

record! {
    MessageDelete = "MESSAGE_DELETE" {
        id: MessageId, channel_id: ChannelId, #[serde(default)] guild_id: Option<GuildId>,
    } |e| Scope { channel: Some(e.channel_id), ..Scope::default() };
    ReactionAdd = "MESSAGE_REACTION_ADD" {
        user_id: UserId, channel_id: ChannelId, message_id: MessageId,
        #[serde(default)] guild_id: Option<GuildId>,
        #[serde(default)] member: Option<Member>,
        emoji: Value,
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
        emoji: Value,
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
    VoiceStateUpdate = "VOICE_STATE_UPDATE" {
        user_id: UserId,
        #[serde(default)] guild_id: Option<GuildId>,
        #[serde(default)] channel_id: Option<ChannelId>,
        #[serde(default)] member: Option<Member>,
        #[serde(default)] self_mute: bool,
        #[serde(default)] self_deaf: bool,
        #[serde(default)] mute: bool,
        #[serde(default)] deaf: bool,
    } |e| Scope {
        user: Some(e.user_id),
        roles: e.member.as_ref().map(|m| m.roles.clone()).unwrap_or_default(),
        channel: e.channel_id,
        category: None,
        is_bot: e.member.as_ref().is_some_and(|m| m.user.bot),
    };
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
    VoiceStateUpdate: |e| e.member.bind(Bind { bot: e.bot, guild: e.guild_id });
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
    Ready = "READY", Resumed = "RESUMED", RateLimited = "RATE_LIMITED",
    MessageDeleteBulk = "MESSAGE_DELETE_BULK", TypingStart = "TYPING_START",
    ReactionRemoveAll = "MESSAGE_REACTION_REMOVE_ALL",
    ReactionRemoveEmoji = "MESSAGE_REACTION_REMOVE_EMOJI",
    MessagePollVoteAdd = "MESSAGE_POLL_VOTE_ADD", MessagePollVoteRemove = "MESSAGE_POLL_VOTE_REMOVE",
    InteractionCreate = "INTERACTION_CREATE",
    CommandPermissionsUpdate = "APPLICATION_COMMAND_PERMISSIONS_UPDATE",
    GuildDelete = "GUILD_DELETE", UnavailableGuild = "UNAVAILABLE_GUILD",
    GuildAuditLogEntryCreate = "GUILD_AUDIT_LOG_ENTRY_CREATE",
    GuildEmojisUpdate = "GUILD_EMOJIS_UPDATE", GuildStickersUpdate = "GUILD_STICKERS_UPDATE",
    GuildIntegrationsUpdate = "GUILD_INTEGRATIONS_UPDATE", WebhooksUpdate = "WEBHOOKS_UPDATE",
    ChannelPinsUpdate = "CHANNEL_PINS_UPDATE", ThreadListSync = "THREAD_LIST_SYNC",
    ThreadMemberUpdate = "THREAD_MEMBER_UPDATE", ThreadMembersUpdate = "THREAD_MEMBERS_UPDATE",
    MemberChunk = "GUILD_MEMBERS_CHUNK", PresenceUpdate = "PRESENCE_UPDATE",
    UserUpdate = "USER_UPDATE", InviteCreate = "INVITE_CREATE", InviteDelete = "INVITE_DELETE",
    GuildScheduledEventCreate = "GUILD_SCHEDULED_EVENT_CREATE",
    GuildScheduledEventUpdate = "GUILD_SCHEDULED_EVENT_UPDATE",
    GuildScheduledEventDelete = "GUILD_SCHEDULED_EVENT_DELETE",
    GuildScheduledEventUserAdd = "GUILD_SCHEDULED_EVENT_USER_ADD",
    GuildScheduledEventUserRemove = "GUILD_SCHEDULED_EVENT_USER_REMOVE",
    StageInstanceCreate = "STAGE_INSTANCE_CREATE", StageInstanceUpdate = "STAGE_INSTANCE_UPDATE",
    StageInstanceDelete = "STAGE_INSTANCE_DELETE",
    AutoModerationRuleCreate = "AUTO_MODERATION_RULE_CREATE",
    AutoModerationRuleUpdate = "AUTO_MODERATION_RULE_UPDATE",
    AutoModerationRuleDelete = "AUTO_MODERATION_RULE_DELETE",
    AutoModerationActionExecution = "AUTO_MODERATION_ACTION_EXECUTION",
    IntegrationCreate = "INTEGRATION_CREATE", IntegrationUpdate = "INTEGRATION_UPDATE",
    IntegrationDelete = "INTEGRATION_DELETE", EntitlementCreate = "ENTITLEMENT_CREATE",
    EntitlementUpdate = "ENTITLEMENT_UPDATE", EntitlementDelete = "ENTITLEMENT_DELETE",
    VoiceServerUpdate = "VOICE_SERVER_UPDATE",
}

/// ハンドラが返したエラー。
pub struct HandlerError {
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

/// 登録したイベントに制限を付ける。
pub struct On(Arc<Mutex<Guard>>);

macro_rules! on_methods {
    ($($method:ident : $id:ty),+) => {
        impl On {
            $(pub fn $method<I: Into<$id>>(self, ids: impl IntoIterator<Item = I>) -> Self {
                {
                    let mut guard = self.0.lock().unwrap();
                    *guard = std::mem::take(&mut *guard).$method(ids);
                }
                self
            })+
        }
    };
}
on_methods!(
    include_users: UserId, include_roles: RoleId, include_channels: ChannelId,
    include_categories: ChannelId, exclude_users: UserId, exclude_roles: RoleId,
    exclude_channels: ChannelId, exclude_categories: ChannelId
);

impl On {
    pub fn exclude_bots(self) -> Self {
        self.0.lock().unwrap().not_bots = true;
        self
    }

    pub fn guard(self, other: &Guard) -> Self {
        self.0.lock().unwrap().merge(other);
        self
    }
}

async fn run_one<E, F, Fut, Er>(bot: Bot, json: Arc<str>, guard: Guard, f: Arc<F>) -> anyhow::Result<()>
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
    if !guard.allows(&scope) {
        return Ok(());
    }
    f(event).await.map_err(Into::into)
}

impl Bot {
    fn add_event<E, F, Fut, Er>(self, durable: bool, f: F) -> On
    where
        E: Event,
        F: Fn(E) -> Fut + std::marker::Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + std::marker::Send + 'static,
        Er: Into<anyhow::Error> + 'static,
    {
        let guard = Arc::new(Mutex::new(Guard::new()));
        let f = Arc::new(f);
        self.state().events.lock().unwrap().push(EventReg {
            kind: E::KIND,
            durable,
            name: std::any::type_name::<F>(),
            guard: guard.clone(),
            run: Arc::new(move |bot, json, guard| run_one(bot, json, guard, f.clone()).boxed()),
        });
        On(guard)
    }

    /// イベントを受ける。種類は引数の型で決まる。`service.add(BOT)` より前に呼ぶ。
    pub fn on<E, F, Fut, Er>(self, f: F) -> On
    where
        E: Event,
        F: Fn(E) -> Fut + std::marker::Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + std::marker::Send + 'static,
        Er: Into<anyhow::Error> + 'static,
    {
        self.add_event(false, f)
    }

    /// 取りこぼせないイベント。止まっていた間の分も後で届く(NATS の場合)。
    pub fn on_durable<E, F, Fut, Er>(self, f: F) -> On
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
                eprintln!("{} で失敗: {:?}", error.name, error.error);
                if let Some(cx) = error.interaction {
                    let _ = cx.reply_private("失敗しました").await;
                }
            }
        }
    }
}
