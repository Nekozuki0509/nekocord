//! 操作の入口 `Bot` と、botごとの状態。

use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use nekobus::{Ctx, Service};

use crate::{
    ApiError, ChannelId, ChannelRef, GuildId, GuildRef, MessageId, MessageRef, UserId, UserRef,
    command::CommandDef,
    event::{ErrorHandler, EventReg},
    ui::{ComponentHandler, PanelHandler, Waiter},
    wire::{Action, ActionReply},
};

/// Discord への入口。[`Bot::new`] で作る。コピーできるので、必要なところへそのまま渡す。
///
/// 処理の中では、引数の `cx.bot`、`press.bot`、`event.bot` から取り出せる。
#[derive(Clone, Copy)]
pub struct Bot(&'static BotState);

impl PartialEq for Bot {
    fn eq(&self, other: &Self) -> bool {
        self.0.name == other.0.name
    }
}
impl Eq for Bot {}
impl std::hash::Hash for Bot {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.name.hash(state);
    }
}
impl std::fmt::Debug for Bot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Bot({:?})", self.0.name)
    }
}

/// データに操作先が入っていないときの値。操作するとエラーになる。
impl Default for Bot {
    fn default() -> Self {
        static NONE: LazyLock<Bot> = LazyLock::new(|| Bot::leak("", None));
        *NONE
    }
}

/// このプロセスにあるbot。他のサービスから届いたデータを、同じ名前のbotに結びつけるために使う。
static BOTS: LazyLock<Mutex<HashMap<&'static str, Bot>>> = LazyLock::new(Default::default);
/// このプロセスにホストがある場合の、(botの名前, サービス名)
static HOSTS: LazyLock<Mutex<HashMap<&'static str, String>>> = LazyLock::new(Default::default);

fn find(name: &str) -> Bot {
    let mut bots = BOTS.lock().unwrap();
    if let Some(bot) = bots.get(name) {
        return *bot;
    }
    // まだ作られていない名前。種類が少ないので、保持し続けてよい
    let bot = Bot::leak(Box::leak(name.to_string().into_boxed_str()), None);
    bots.insert(bot.0.name, bot);
    bot
}

// サービス間では名前だけを送る
impl serde::Serialize for Bot {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.0.name)
    }
}

impl<'de> serde::Deserialize<'de> for Bot {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        <String as serde::Deserialize>::deserialize(d).map(|name| find(&name))
    }
}

/// nekobus の op / topic 名。
pub(crate) fn op(bot: &str, what: &str) -> String {
    if bot.is_empty() { format!("discord.{what}") } else { format!("discord.{bot}.{what}") }
}

pub(crate) fn default_host(bot: &str) -> String {
    if bot.is_empty() { "discord".into() } else { format!("discord-{bot}") }
}

pub(crate) fn set_host(bot: &'static str, service: &str) {
    HOSTS.lock().unwrap().insert(bot, service.to_string());
}

pub(crate) const ACTION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(crate) struct BotState {
    pub name: &'static str,
    ctx: Option<Ctx>,
    /// `hosted_by` で指定したサービス名
    hosted: Mutex<Option<String>>,
    /// `run` が始まり、登録を締め切ったか
    pub started: AtomicBool,
    pub events: Mutex<Vec<EventReg>>,
    pub commands: Mutex<Vec<CommandDef>>,
    pub on_error: Mutex<Option<ErrorHandler>>,
    /// イベントの一時的な待ち受け。true を返したら外す
    taps: Mutex<Vec<(&'static str, Tap)>>,
    pub waiters: Mutex<HashMap<String, Waiter>>,
    pub panels: Mutex<Vec<PanelHandler>>,
    /// 名前で引く操作の処理(`bot.component`)
    pub components: Mutex<HashMap<String, ComponentHandler>>,
}

pub(crate) type Tap = Box<dyn FnMut(&str) -> bool + Send>;

impl BotState {
    pub fn add_tap(&self, kind: &'static str, tap: Tap) {
        self.taps.lock().unwrap().push((kind, tap));
    }

    pub fn tap(&self, kind: &str, json: &str) {
        self.taps.lock().unwrap().retain_mut(|(k, tap)| *k != kind || !tap(json));
    }
}

impl Bot {
    /// `service` で動く bot を作る。コマンドやイベントは、`run` より前に登録する。
    ///
    /// ```no_run
    /// # use nekocord::{Bot, Cmd, nekobus::Service};
    /// # async fn f(service: &mut Service) {
    /// let bot = Bot::new(service);
    /// bot.command("ping", "応答を確かめる").handle(|cx: Cmd| async move { cx.reply("pong").await.map(drop) });
    /// # }
    /// ```
    ///
    /// # Panics
    /// 同じ `service` で2回作った場合。
    pub fn new(service: &mut Service) -> Self {
        Self::named(service, "")
    }

    /// 2つ目以降の bot。`Discord::host(token).named(name)` に対応する。
    pub fn named(service: &mut Service, name: &'static str) -> Self {
        let bot = Self::leak(name, Some(service.ctx()));
        let mut bots = BOTS.lock().unwrap();
        if bots.get(name).is_none_or(|old| old.0.ctx.is_none()) {
            bots.insert(name, bot);
        }
        drop(bots);
        bot.install(service);
        bot
    }

    /// プロセスの間ずっと使うので、解放しない(作るのは起動時の数個だけ)。
    fn leak(name: &'static str, ctx: Option<Ctx>) -> Self {
        Self(Box::leak(Box::new(BotState { name, ctx, ..Default::default() })))
    }

    pub(crate) fn state(self) -> &'static BotState {
        self.0
    }

    pub(crate) fn op(self, what: &str) -> String {
        op(self.0.name, what)
    }

    /// Discord に接続しているサービスの名前を変える。既定は `discord`(2つ目以降は `discord-名前`)。
    pub fn hosted_by(self, service: &str) -> Bot {
        *self.0.hosted.lock().unwrap() = Some(service.to_string());
        self
    }

    /// Discord に接続しているサービスの名前。
    pub(crate) fn host_service(self) -> String {
        let chosen = self.0.hosted.lock().unwrap().clone();
        chosen
            .or_else(|| HOSTS.lock().unwrap().get(self.0.name).cloned())
            .unwrap_or_else(|| default_host(self.0.name))
    }

    /// `run` の後の登録は届かないので、気付けるようにする。
    pub(crate) fn assert_open(self) {
        assert!(!self.0.started.load(Ordering::Relaxed), "コマンドとイベントは service.run より前に登録してください");
    }

    pub(crate) fn ctx(self) -> Result<Ctx, ApiError> {
        self.0.ctx.clone().ok_or_else(|| {
            let name = self.0.name;
            ApiError::Transport(format!("このプロセスに bot がありません(名前: {name:?})。Bot::new で作ってください"))
        })
    }

    pub(crate) async fn perform(self, action: Action, timeout: Option<Duration>) -> ActionReply {
        let reply: ActionReply = self
            .ctx()?
            .call_timeout(
                &self.host_service(),
                &self.op("action"),
                &action,
                timeout.unwrap_or(ACTION_TIMEOUT),
            )
            .await?;
        reply
    }

    pub(crate) async fn enqueue(self, action: Action) -> Result<(), ApiError> {
        self.ctx()?.send(&self.host_service(), &self.op("job"), &action).await?;
        Ok(())
    }

    pub fn guild(self, id: impl Into<GuildId>) -> GuildRef {
        GuildRef { bot: self, id: id.into() }
    }

    pub fn channel(self, id: impl Into<ChannelId>) -> ChannelRef {
        ChannelRef { bot: self, id: id.into() }
    }

    pub fn user(self, id: impl Into<UserId>) -> UserRef {
        UserRef { bot: self, id: id.into() }
    }

    pub(crate) fn message(self, channel: impl Into<ChannelId>, id: impl Into<MessageId>) -> MessageRef {
        MessageRef { bot: self, channel_id: channel.into(), id: id.into() }
    }
}
