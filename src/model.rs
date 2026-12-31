//! Discord のデータ。`Ref` は ID だけを持つ操作対象で、データは対応する `Ref` に Deref する。

use std::ops::{BitAnd, BitOr, Deref};

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::{Bot, id::*};

/// 受け取ったデータに、どのbot・どのサーバーのものかを持たせる。
#[derive(Clone, Copy, Debug)]
pub struct Bind {
    pub(crate) bot: Bot,
    pub(crate) guild: Option<GuildId>,
}

impl Bind {
    pub(crate) fn new(bot: Bot) -> Self {
        Self { bot, guild: None }
    }

    pub(crate) fn guild(bot: Bot, guild: GuildId) -> Self {
        Self { bot, guild: Some(guild) }
    }

    pub(crate) fn or(self, guild: Option<GuildId>) -> Self {
        Self { bot: self.bot, guild: guild.or(self.guild) }
    }
}

pub trait Model {
    fn bind(&mut self, bind: Bind);
}

impl<T: Model> Model for Vec<T> {
    fn bind(&mut self, bind: Bind) {
        self.iter_mut().for_each(|v| v.bind(bind));
    }
}
impl<T: Model> Model for Option<T> {
    fn bind(&mut self, bind: Bind) {
        if let Some(v) = self {
            v.bind(bind);
        }
    }
}
impl<T: Model> Model for Box<T> {
    fn bind(&mut self, bind: Bind) {
        (**self).bind(bind);
    }
}
impl Model for Value {
    fn bind(&mut self, _: Bind) {}
}

/// 自動管理で禁止する、Discord が用意した語の種類。`|` で組み合わせる。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct KeywordPresets(u8);

impl KeywordPresets {
    /// 冒涜的な表現
    pub const PROFANITY: Self = Self(1 << 1);
    /// 性的な表現
    pub const SEXUAL_CONTENT: Self = Self(1 << 2);
    /// 中傷
    pub const SLURS: Self = Self(1 << 3);

    pub(crate) fn numbers(self) -> Vec<u8> {
        (1..=3).filter(|n| self.0 & (1 << n) != 0).collect()
    }
}
impl BitOr for KeywordPresets {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

/// 権限のビット。
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Permissions(pub u64);

macro_rules! permissions {
    ($($name:ident = $bit:literal),+ $(,)?) => {
        impl Permissions {
            $(pub const $name: Self = Self(1 << $bit);)+

            const ALL: &[(Self, &str)] = &[$((Self::$name, stringify!($name))),+];
        }
    };
}
permissions!(
    CREATE_INSTANT_INVITE = 0,
    KICK_MEMBERS = 1,
    BAN_MEMBERS = 2,
    ADMINISTRATOR = 3,
    MANAGE_CHANNELS = 4,
    MANAGE_GUILD = 5,
    ADD_REACTIONS = 6,
    VIEW_AUDIT_LOG = 7,
    PRIORITY_SPEAKER = 8,
    STREAM = 9,
    VIEW_CHANNEL = 10,
    SEND_MESSAGES = 11,
    SEND_TTS_MESSAGES = 12,
    MANAGE_MESSAGES = 13,
    EMBED_LINKS = 14,
    ATTACH_FILES = 15,
    READ_MESSAGE_HISTORY = 16,
    MENTION_EVERYONE = 17,
    USE_EXTERNAL_EMOJIS = 18,
    VIEW_GUILD_INSIGHTS = 19,
    CONNECT = 20,
    SPEAK = 21,
    MUTE_MEMBERS = 22,
    DEAFEN_MEMBERS = 23,
    MOVE_MEMBERS = 24,
    USE_VAD = 25,
    CHANGE_NICKNAME = 26,
    MANAGE_NICKNAMES = 27,
    MANAGE_ROLES = 28,
    MANAGE_WEBHOOKS = 29,
    MANAGE_GUILD_EXPRESSIONS = 30,
    USE_APPLICATION_COMMANDS = 31,
    REQUEST_TO_SPEAK = 32,
    MANAGE_EVENTS = 33,
    MANAGE_THREADS = 34,
    CREATE_PUBLIC_THREADS = 35,
    CREATE_PRIVATE_THREADS = 36,
    USE_EXTERNAL_STICKERS = 37,
    SEND_MESSAGES_IN_THREADS = 38,
    USE_EMBEDDED_ACTIVITIES = 39,
    MODERATE_MEMBERS = 40,
    SEND_VOICE_MESSAGES = 46,
    SEND_POLLS = 49,
);

impl Permissions {
    /// 含まれる権限の、Discord の画面での呼び名。
    pub(crate) fn labels(self) -> Vec<&'static str> {
        let label = |(permission, name): &(Self, &'static str)| match *permission {
            Self::ADMINISTRATOR => "管理者",
            Self::KICK_MEMBERS => "メンバーをキック",
            Self::BAN_MEMBERS => "メンバーをBAN",
            Self::MANAGE_CHANNELS => "チャンネルの管理",
            Self::MANAGE_GUILD => "サーバー管理",
            Self::VIEW_AUDIT_LOG => "監査ログを表示",
            Self::MANAGE_MESSAGES => "メッセージの管理",
            Self::MUTE_MEMBERS => "メンバーをミュート",
            Self::DEAFEN_MEMBERS => "メンバーのスピーカーをミュート",
            Self::MOVE_MEMBERS => "メンバーを移動",
            Self::MANAGE_NICKNAMES => "ニックネームの管理",
            Self::MANAGE_ROLES => "ロールの管理",
            Self::MANAGE_WEBHOOKS => "ウェブフックの管理",
            Self::MANAGE_EVENTS => "イベントの管理",
            Self::MANAGE_THREADS => "スレッドの管理",
            Self::MODERATE_MEMBERS => "メンバーをタイムアウト",
            _ => name,
        };
        Self::ALL.iter().filter(|(p, _)| self.contains(*p)).map(label).collect()
    }

    pub fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}
impl BitOr for Permissions {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}
impl BitAnd for Permissions {
    type Output = Self;
    fn bitand(self, rhs: Self) -> Self {
        Self(self.0 & rhs.0)
    }
}
impl Serialize for Permissions {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if s.is_human_readable() { s.collect_str(&self.0) } else { s.serialize_u64(self.0) }
    }
}
impl<'de> Deserialize<'de> for Permissions {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        crate::id::deserialize_u64(d).map(Self)
    }
}

macro_rules! refs {
    ($($(#[$m:meta])* $name:ident { $($field:ident : $ty:ty),+ })+) => {$(
        $(#[$m])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        pub struct $name {
            /// 操作に使う bot
            pub bot: Bot,
            $(pub $field: $ty,)+
        }
    )+};
}
refs! {
    GuildRef { id: GuildId }
    ChannelRef { id: ChannelId }
    UserRef { id: UserId }
    MemberRef { guild_id: GuildId, user_id: UserId }
    RoleRef { guild_id: GuildId, id: RoleId }
    MessageRef { channel_id: ChannelId, id: MessageId }
    StickerRef { guild_id: GuildId, id: StickerId }
    EventRef { guild_id: GuildId, id: EventId }
    RuleRef { guild_id: GuildId, id: RuleId }
}

macro_rules! into_id {
    ($id:ident: $($from:ty => $field:ident),+) => {$(
        impl From<$from> for $id {
            fn from(v: $from) -> $id { v.$field }
        }
        impl From<&$from> for $id {
            fn from(v: &$from) -> $id { v.$field }
        }
    )+};
}
into_id!(GuildId: GuildRef => id);
into_id!(ChannelId: ChannelRef => id);
into_id!(UserId: UserRef => id, MemberRef => user_id);
into_id!(RoleId: RoleRef => id);
into_id!(MessageId: MessageRef => id);

macro_rules! data {
    (
        $(#[$m:meta])*
        $name:ident => $r:ident |$s:ident, $b:ident| $make:expr,
        { $($(#[$fm:meta])* $field:ident : $ty:ty),* $(,)? }
    ) => {
        $(#[$m])*
        #[derive(Clone, Debug, Default, Deserialize, Serialize)]
        pub struct $name {
            $($(#[$fm])* pub $field: $ty,)*
            /// ここにない項目
            #[serde(flatten)]
            pub extra: Map<String, Value>,
            /// 操作先。サービス間で渡しても操作できるように、データと一緒に送る
            #[serde(rename = "_ref", default)]
            pub(crate) r: $r,
        }
        impl Deref for $name {
            type Target = $r;
            fn deref(&self) -> &$r {
                &self.r
            }
        }
        impl Model for $name {
            fn bind(&mut self, $b: Bind) {
                let $s = self;
                $make
            }
        }
    };
}
pub(crate) use data;

data!(User => UserRef |s, b| s.r = UserRef { bot: b.bot, id: s.id }, {
    id: UserId,
    #[serde(default)] username: String,
    #[serde(default)] global_name: Option<String>,
    #[serde(default)] avatar: Option<String>,
    #[serde(default)] bot: bool,
});

impl User {
    /// 表示名(グローバル表示名、なければユーザー名)。
    pub fn display_name(&self) -> &str {
        self.global_name.as_deref().unwrap_or(&self.username)
    }
    /// `<@id>`
    pub fn mention(&self) -> String {
        format!("<@{}>", self.id)
    }
}

data!(Member => MemberRef |s, b| {
    let guild = b.or(s.guild_id).guild.unwrap_or_default();
    s.guild_id = Some(guild);
    s.user.bind(b);
    s.r = MemberRef { bot: b.bot, guild_id: guild, user_id: s.user.id };
}, {
    #[serde(default)] user: User,
    #[serde(default)] guild_id: Option<GuildId>,
    #[serde(default)] nick: Option<String>,
    #[serde(default)] roles: Vec<RoleId>,
    #[serde(default)] joined_at: Option<String>,
    #[serde(default)] mute: bool,
    #[serde(default)] deaf: bool,
    #[serde(default)] communication_disabled_until: Option<String>,
    /// interaction で届いた場合の、そのチャンネルでの権限
    #[serde(default)] permissions: Option<Permissions>,
});

impl Member {
    pub fn display_name(&self) -> &str {
        self.nick.as_deref().unwrap_or_else(|| self.user.display_name())
    }
}

data!(Role => RoleRef |s, b| s.r = RoleRef { bot: b.bot, guild_id: b.guild.unwrap_or_default(), id: s.id }, {
    id: RoleId,
    #[serde(default)] name: String,
    #[serde(default)] color: u32,
    #[serde(default)] permissions: Permissions,
    #[serde(default)] position: i64,
    #[serde(default)] mentionable: bool,
    #[serde(default)] hoist: bool,
    #[serde(default)] managed: bool,
});

/// チャンネルの種類。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "u8", into = "u8")]
pub enum ChannelKind {
    #[default]
    Text,
    Dm,
    Voice,
    GroupDm,
    Category,
    Announcement,
    AnnouncementThread,
    PublicThread,
    PrivateThread,
    Stage,
    Directory,
    Forum,
    Media,
    Other(u8),
}

impl From<u8> for ChannelKind {
    fn from(v: u8) -> Self {
        match v {
            0 => Self::Text,
            1 => Self::Dm,
            2 => Self::Voice,
            3 => Self::GroupDm,
            4 => Self::Category,
            5 => Self::Announcement,
            10 => Self::AnnouncementThread,
            11 => Self::PublicThread,
            12 => Self::PrivateThread,
            13 => Self::Stage,
            14 => Self::Directory,
            15 => Self::Forum,
            16 => Self::Media,
            n => Self::Other(n),
        }
    }
}
impl From<ChannelKind> for u8 {
    fn from(k: ChannelKind) -> u8 {
        use ChannelKind::*;
        match k {
            Text => 0,
            Dm => 1,
            Voice => 2,
            GroupDm => 3,
            Category => 4,
            Announcement => 5,
            AnnouncementThread => 10,
            PublicThread => 11,
            PrivateThread => 12,
            Stage => 13,
            Directory => 14,
            Forum => 15,
            Media => 16,
            Other(n) => n,
        }
    }
}

data!(Channel => ChannelRef |s, b| {
    s.guild_id = b.or(s.guild_id).guild;
    s.r = ChannelRef { bot: b.bot, id: s.id };
}, {
    id: ChannelId,
    #[serde(default, rename = "type")] kind: ChannelKind,
    #[serde(default)] guild_id: Option<GuildId>,
    #[serde(default)] name: Option<String>,
    #[serde(default)] topic: Option<String>,
    #[serde(default)] parent_id: Option<ChannelId>,
    #[serde(default)] position: Option<i64>,
    #[serde(default)] nsfw: bool,
    #[serde(default)] rate_limit_per_user: Option<u32>,
    #[serde(default)] owner_id: Option<UserId>,
});

data!(Guild => GuildRef |s, b| {
    s.r = GuildRef { bot: b.bot, id: s.id };
    s.roles.bind(Bind::guild(b.bot, s.id));
}, {
    id: GuildId,
    #[serde(default)] name: String,
    #[serde(default)] icon: Option<String>,
    #[serde(default)] owner_id: Option<UserId>,
    #[serde(default)] description: Option<String>,
    #[serde(default)] roles: Vec<Role>,
    #[serde(default)] approximate_member_count: Option<u64>,
});

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Attachment {
    pub id: AttachmentId,
    #[serde(default)]
    pub filename: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub content_type: Option<String>,
}
impl Model for Attachment {
    fn bind(&mut self, _: Bind) {}
}

data!(Message => MessageRef |s, b| {
    let b = b.or(s.guild_id);
    s.guild_id = b.guild;
    s.author.bind(b);
    if let Some(member) = &mut s.member {
        // MESSAGE_CREATE の member には user が入らない
        member.user = s.author.clone();
        member.bind(b);
    }
    s.mentions.bind(b);
    s.referenced_message.bind(b);
    s.r = MessageRef { bot: b.bot, channel_id: s.channel_id, id: s.id };
}, {
    id: MessageId,
    channel_id: ChannelId,
    #[serde(default)] guild_id: Option<GuildId>,
    #[serde(default)] author: User,
    #[serde(default)] member: Option<Box<Member>>,
    #[serde(default)] content: String,
    #[serde(default)] timestamp: String,
    #[serde(default)] edited_timestamp: Option<String>,
    #[serde(default)] attachments: Vec<Attachment>,
    #[serde(default)] embeds: Vec<Value>,
    #[serde(default)] components: Vec<Value>,
    #[serde(default)] mentions: Vec<User>,
    #[serde(default)] pinned: bool,
    #[serde(default, rename = "type")] kind: u8,
    #[serde(default)] referenced_message: Option<Box<Message>>,
    #[serde(default)] webhook_id: Option<WebhookId>,
});

data!(Sticker => StickerRef |s, b| s.r = StickerRef { bot: b.bot, guild_id: b.guild.unwrap_or_default(), id: s.id }, {
    id: StickerId,
    #[serde(default)] name: String,
    #[serde(default)] description: Option<String>,
    #[serde(default)] tags: String,
});

data!(ScheduledEvent => EventRef |s, b| s.r = EventRef { bot: b.bot, guild_id: s.guild_id, id: s.id }, {
    id: EventId,
    guild_id: GuildId,
    #[serde(default)] channel_id: Option<ChannelId>,
    #[serde(default)] name: String,
    #[serde(default)] description: Option<String>,
    #[serde(default)] scheduled_start_time: String,
    #[serde(default)] scheduled_end_time: Option<String>,
    #[serde(default)] status: u8,
    #[serde(default)] entity_type: u8,
    #[serde(default)] user_count: Option<u64>,
});

data!(AutoModRule => RuleRef |s, b| s.r = RuleRef { bot: b.bot, guild_id: s.guild_id, id: s.id }, {
    id: RuleId,
    guild_id: GuildId,
    #[serde(default)] name: String,
    #[serde(default)] event_type: u8,
    #[serde(default)] trigger_type: u8,
    #[serde(default)] actions: Vec<AutoModAction>,
    #[serde(default)] enabled: bool,
    #[serde(default)] exempt_roles: Vec<RoleId>,
    #[serde(default)] exempt_channels: Vec<ChannelId>,
});

/// 自動管理で、規則に触れたときの対応。
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AutoModAction {
    /// 1=投稿を止める、2=通知する、3=タイムアウト、4=操作を止める
    #[serde(default, rename = "type")]
    pub kind: u8,
    #[serde(default)]
    pub metadata: Option<AutoModActionMetadata>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct AutoModActionMetadata {
    /// 通知先
    #[serde(default)]
    pub channel_id: Option<ChannelId>,
    /// タイムアウトの秒数
    #[serde(default)]
    pub duration_seconds: Option<u64>,
    #[serde(default)]
    pub custom_message: Option<String>,
}
