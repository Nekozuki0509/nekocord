//! 読み取り専用に近いデータ。ここにない項目は `extra` に入る。

use std::ops::Deref;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{
    AuditAction, Channel, ChannelRef, Emoji, Member, MemberRef, Permissions, ScheduledEvent, Sticker, User,
    Webhook,
    id::*,
    model::{AutoModRule, Bind, Model, data},
};

macro_rules! plain {
    ($($(#[$m:meta])* $name:ident |$s:ident, $b:ident| $bind:expr, {
        $($(#[$fm:meta])* $field:ident : $ty:ty),* $(,)?
    })+) => {$(
        $(#[$m])*
        #[derive(Clone, Debug, Default, Deserialize, Serialize)]
        #[serde(default)]
        pub struct $name {
            $($(#[$fm])* pub $field: $ty,)*
            /// ここにない項目
            #[serde(flatten)]
            pub extra: Map<String, Value>,
        }
        impl Model for $name {
            #[allow(unused_variables)]
            fn bind(&mut self, $b: Bind) {
                let $s = self;
                $bind
            }
        }
    )+};
}

// ───────────── ボイス、ステージ、スレッド ─────────────

data!(
    /// ボイスチャンネルでの状態。そのままメンバーとして操作できる。
    VoiceState => MemberRef |s, b| {
        let b = b.or(s.guild_id);
        s.guild_id = b.guild;
        s.member.bind(b);
        s.r = MemberRef { bot: b.bot, guild_id: b.guild.unwrap_or_default(), user_id: s.user_id };
    }, {
        user_id: UserId,
        #[serde(default)] guild_id: Option<GuildId>,
        /// 切断したときは `None`
        #[serde(default)] channel_id: Option<ChannelId>,
        #[serde(default)] member: Option<Member>,
        #[serde(default)] session_id: String,
        #[serde(default)] mute: bool,
        #[serde(default)] deaf: bool,
        #[serde(default)] self_mute: bool,
        #[serde(default)] self_deaf: bool,
        /// 画面を共有している
        #[serde(default)] self_stream: bool,
        #[serde(default)] self_video: bool,
        /// ステージの聞き手
        #[serde(default)] suppress: bool,
        #[serde(default)] request_to_speak_timestamp: Option<String>,
    }
);

data!(
    /// 開催中のステージ。そのままチャンネルとして操作できる。
    StageInstance => ChannelRef |s, b| s.r = ChannelRef { bot: b.bot, id: s.channel_id }, {
        #[serde(rename = "id")] instance_id: StageInstanceId,
        channel_id: ChannelId,
        guild_id: GuildId,
        #[serde(default)] topic: String,
        #[serde(default)] guild_scheduled_event_id: Option<EventId>,
    }
);

plain! {
    /// スレッドの参加者。
    ThreadMember |s, b| {
        let b = b.or(s.guild_id);
        s.member.bind(b);
    }, {
        /// スレッド
        id: Option<ChannelId>,
        user_id: Option<UserId>,
        guild_id: Option<GuildId>,
        join_timestamp: String,
        member: Option<Member>,
    }

    /// 音声サーバーの地域。
    VoiceRegion |s, b| (), {
        id: String,
        name: String,
        optimal: bool,
        deprecated: bool,
        custom: bool,
    }

    // ───────────── サーバー ─────────────

    GuildPreview |s, b| {
        let b = Bind::guild(b.bot, s.id);
        s.emojis.bind(b);
        s.stickers.bind(b);
    }, {
        id: GuildId,
        name: String,
        icon: Option<String>,
        splash: Option<String>,
        description: Option<String>,
        features: Vec<String>,
        emojis: Vec<Emoji>,
        stickers: Vec<Sticker>,
        approximate_member_count: u64,
        approximate_presence_count: u64,
    }

    /// 使えなくなったサーバー、または抜けたサーバー。
    PartialGuild |s, b| (), {
        id: GuildId,
        /// `true` なら Discord 側の障害。付いていなければ、bot が抜けた
        unavailable: Option<bool>,
    }

    VanityUrl |s, b| (), {
        /// 設定していなければ `None`
        code: Option<String>,
        uses: u64,
    }

    WidgetSettings |s, b| (), {
        enabled: bool,
        channel_id: Option<ChannelId>,
    }

    Widget |s, b| s.channels.bind(Bind::guild(b.bot, s.id)), {
        id: GuildId,
        name: String,
        instant_invite: Option<String>,
        channels: Vec<Channel>,
        /// Discord が匿名にした参加者
        members: Vec<WidgetMember>,
        presence_count: u64,
    }

    WidgetMember |s, b| (), {
        id: String,
        username: String,
        status: String,
        avatar_url: String,
    }

    WelcomeScreen |s, b| (), {
        description: Option<String>,
        welcome_channels: Vec<WelcomeChannel>,
    }

    WelcomeChannel |s, b| (), {
        channel_id: ChannelId,
        description: String,
        emoji_id: Option<EmojiId>,
        emoji_name: Option<String>,
    }

    Onboarding |s, b| (), {
        guild_id: GuildId,
        prompts: Vec<OnboardingPrompt>,
        default_channel_ids: Vec<ChannelId>,
        enabled: bool,
        mode: u8,
    }

    /// オンボーディングの質問。
    OnboardingPrompt |s, b| (), {
        id: PromptId,
        /// 0=選択肢、1=ドロップダウン
        #[serde(rename = "type")] kind: u8,
        title: String,
        options: Vec<OnboardingOption>,
        single_select: bool,
        required: bool,
        in_onboarding: bool,
    }

    OnboardingOption |s, b| (), {
        id: PromptId,
        title: String,
        description: Option<String>,
        channel_ids: Vec<ChannelId>,
        role_ids: Vec<RoleId>,
    }

    Integration |s, b| s.user.bind(b), {
        id: IntegrationId,
        guild_id: Option<GuildId>,
        name: String,
        /// `twitch`、`youtube`、`discord` など
        #[serde(rename = "type")] kind: String,
        enabled: bool,
        role_id: Option<RoleId>,
        user: Option<User>,
        account: IntegrationAccount,
        application: Option<Application>,
        scopes: Vec<String>,
    }

    IntegrationAccount |s, b| (), {
        id: String,
        name: String,
    }

    Template |s, b| s.creator.bind(b), {
        code: String,
        name: String,
        description: Option<String>,
        usage_count: u64,
        creator_id: UserId,
        creator: User,
        created_at: String,
        updated_at: String,
        source_guild_id: GuildId,
        is_dirty: Option<bool>,
    }

    /// 予定に参加する人。
    EventUser |s, b| {
        s.user.bind(b);
        s.member.bind(b);
    }, {
        guild_scheduled_event_id: EventId,
        user: User,
        member: Option<Member>,
    }

    // ───────────── 監査ログ ─────────────

    AuditLog |s, b| {
        s.users.bind(b);
        s.threads.bind(b);
        s.webhooks.bind(b);
        s.integrations.bind(b);
        s.auto_moderation_rules.bind(b);
        s.guild_scheduled_events.bind(b);
    }, {
        #[serde(rename = "audit_log_entries")] entries: Vec<AuditLogEntry>,
        /// 記録に出てくるユーザー
        users: Vec<User>,
        threads: Vec<Channel>,
        webhooks: Vec<Webhook>,
        integrations: Vec<Integration>,
        auto_moderation_rules: Vec<AutoModRule>,
        guild_scheduled_events: Vec<ScheduledEvent>,
        application_commands: Vec<AppCommandInfo>,
    }

    AuditLogEntry |s, b| s.guild_id = b.or(s.guild_id).guild, {
        id: AuditLogEntryId,
        guild_id: Option<GuildId>,
        /// 操作した人
        user_id: Option<UserId>,
        /// 操作された対象の ID(種類は `action_type` による)
        target_id: Option<String>,
        /// 種類は [`AuditLogEntry::is`] で調べる
        action_type: u16,
        changes: Vec<AuditLogChange>,
        options: Option<Value>,
        reason: Option<String>,
    }

    AuditLogChange |s, b| (), {
        key: String,
        /// 型は項目ごとに違う
        old_value: Value,
        new_value: Value,
    }

    // ───────────── アプリ ─────────────

    Application |s, b| {
        s.bot.bind(b);
        s.owner.bind(b);
    }, {
        id: ApplicationId,
        name: String,
        icon: Option<String>,
        description: String,
        bot_public: bool,
        bot: Option<User>,
        owner: Option<User>,
        flags: Option<u64>,
        tags: Vec<String>,
        approximate_guild_count: Option<u64>,
        approximate_user_install_count: Option<u64>,
        interactions_endpoint_url: Option<String>,
    }

    AppCommandInfo |s, b| (), {
        id: CommandId,
        application_id: ApplicationId,
        guild_id: Option<GuildId>,
        /// 1=スラッシュコマンド、2=ユーザー、3=メッセージ
        #[serde(rename = "type")] kind: u8,
        name: String,
        description: String,
        options: Vec<AppCommandOption>,
        default_member_permissions: Option<Permissions>,
        nsfw: bool,
    }

    AppCommandOption |s, b| (), {
        #[serde(rename = "type")] kind: u8,
        name: String,
        description: String,
        required: bool,
        /// サブコマンドの引数など
        options: Vec<AppCommandOption>,
    }

    /// コマンドごとの、使える人と場所の設定。
    CommandPermissions |s, b| (), {
        /// コマンド。アプリ全体の設定ならアプリの ID
        id: CommandId,
        application_id: ApplicationId,
        guild_id: GuildId,
        permissions: Vec<CommandPermission>,
    }

    CommandPermission |s, b| (), {
        /// ロール、ユーザー、チャンネルのどれか
        id: TargetId,
        /// 1=ロール、2=ユーザー、3=チャンネル
        #[serde(rename = "type")] kind: u8,
        permission: bool,
    }

    Sku |s, b| (), {
        id: SkuId,
        #[serde(rename = "type")] kind: u8,
        application_id: ApplicationId,
        name: String,
        slug: String,
        flags: u64,
    }

    /// 購入した権利。
    Entitlement |s, b| (), {
        id: EntitlementId,
        sku_id: SkuId,
        application_id: ApplicationId,
        user_id: Option<UserId>,
        guild_id: Option<GuildId>,
        #[serde(rename = "type")] kind: u8,
        deleted: bool,
        consumed: Option<bool>,
        starts_at: Option<String>,
        ends_at: Option<String>,
    }

    /// ユーザーが連携した外部アカウント。
    Connection |s, b| (), {
        id: String,
        name: String,
        #[serde(rename = "type")] kind: String,
        verified: bool,
        visibility: u8,
    }

    StickerPack |s, b| s.stickers.bind(b), {
        id: StickerPackId,
        name: String,
        description: String,
        sku_id: SkuId,
        stickers: Vec<Sticker>,
    }

    /// Gateway の接続先と、残りの接続回数。
    GatewayInfo |s, b| (), {
        url: String,
        shards: u32,
        session_start_limit: SessionStartLimit,
    }

    SessionStartLimit |s, b| (), {
        total: u32,
        remaining: u32,
        /// 回復までのミリ秒
        reset_after: u64,
        max_concurrency: u32,
    }

    // ───────────── 絵文字、活動 ─────────────

    /// リアクションなどの絵文字。`msg.react(&emoji)` にそのまま渡せる。
    PartialEmoji |s, b| (), {
        /// 普通の絵文字なら `None`
        id: Option<EmojiId>,
        name: Option<String>,
        animated: bool,
    }

    /// 「プレイ中」などの表示。
    Activity |s, b| (), {
        name: String,
        /// 0=プレイ中、1=配信中、2=再生中、3=視聴中、4=カスタム、5=参戦中
        #[serde(rename = "type")] kind: u8,
        url: Option<String>,
        state: Option<String>,
        details: Option<String>,
        application_id: Option<ApplicationId>,
        emoji: Option<PartialEmoji>,
    }

    /// オンライン状態と「プレイ中」など。
    Presence |s, b| s.user.bind(b), {
        /// `id` 以外は入っていないことがある
        user: User,
        guild_id: Option<GuildId>,
        /// `online`、`idle`、`dnd`、`offline`
        status: String,
        activities: Vec<Activity>,
        client_status: ClientStatus,
    }

    /// 端末ごとの状態。使っていない端末は `None`。
    ClientStatus |s, b| (), {
        desktop: Option<String>,
        mobile: Option<String>,
        web: Option<String>,
    }
}

impl AuditLogEntry {
    pub fn is(&self, action: AuditAction) -> bool {
        self.action_type == action as u16
    }
}

impl std::fmt::Display for PartialEmoji {
    /// メッセージに書ける形。
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let name = self.name.as_deref().unwrap_or("_");
        match self.id {
            Some(id) => write!(f, "<{}:{name}:{id}>", if self.animated { "a" } else { "" }),
            None => f.write_str(name),
        }
    }
}
