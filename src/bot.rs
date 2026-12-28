//! 操作の入口 `BOT` と、botごとの状態。

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::Duration,
};

use nekobus::Ctx;

use crate::{
    ApiError, ChannelId, ChannelRef, GuildId, GuildRef, MessageId, MessageRef, UserId, UserRef,
    command::CommandDef,
    event::{ErrorHandler, EventReg},
    ui::{ComponentHandler, PanelHandler, Waiter},
    wire::{Action, ActionReply},
};

/// Discord への入口。イベントの外からも同じように使える。
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Bot {
    name: &'static str,
}

// `name` が `&'static str` なので手で実装する。名前は種類が少ないので、初めて見たものだけを保持し続ける
impl serde::Serialize for Bot {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.name)
    }
}

impl<'de> serde::Deserialize<'de> for Bot {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        static NAMES: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
        let name = <String as serde::Deserialize>::deserialize(d)?;
        if name.is_empty() {
            return Ok(BOT);
        }
        let mut names = NAMES.lock().unwrap();
        if let Some(known) = names.get(name.as_str()) {
            return Ok(Bot { name: known });
        }
        let leaked: &'static str = Box::leak(name.into_boxed_str());
        names.insert(leaked);
        Ok(Bot { name: leaked })
    }
}

pub const BOT: Bot = Bot { name: "" };

pub(crate) const ACTION_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(crate) struct BotState {
    pub ctx: OnceLock<Ctx>,
    /// このプロセスにホストがある場合の、サービス名
    pub hosted: Mutex<Option<String>>,
    pub events: Mutex<Vec<EventReg>>,
    pub commands: Mutex<Vec<CommandDef>>,
    pub on_error: Mutex<Option<ErrorHandler>>,
    /// イベントの一時的な待ち受け。true を返したら外す
    taps: Mutex<Vec<(&'static str, Tap)>>,
    pub waiters: Mutex<HashMap<String, Waiter>>,
    pub panels: Mutex<Vec<PanelHandler>>,
    /// 名前で引く操作の処理(`BOT.component`)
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

static STATES: LazyLock<Mutex<HashMap<&'static str, Arc<BotState>>>> = LazyLock::new(Default::default);

impl Bot {
    /// 2つ目以降のbot。`BOT.named("sub")`
    pub const fn named(self, name: &'static str) -> Bot {
        Bot { name }
    }

    pub(crate) fn state(self) -> Arc<BotState> {
        STATES.lock().unwrap().entry(self.name).or_default().clone()
    }

    /// nekobus の op / topic 名。
    pub(crate) fn op(self, what: &str) -> String {
        if self.name.is_empty() { format!("discord.{what}") } else { format!("discord.{}.{what}", self.name) }
    }

    /// Discord に接続しているサービスの名前を変える。既定は `discord`(2つ目以降は `discord-名前`)。
    /// `service.add(BOT)` より前に呼ぶ。
    pub fn hosted_by(self, service: &str) -> Bot {
        *self.state().hosted.lock().unwrap() = Some(service.to_string());
        self
    }

    pub(crate) fn default_host(self) -> String {
        if self.name.is_empty() { "discord".into() } else { format!("discord-{}", self.name) }
    }

    /// Discord に接続しているサービスの名前。
    pub(crate) fn host_service(self) -> String {
        self.state().hosted.lock().unwrap().clone().unwrap_or_else(|| self.default_host())
    }

    pub(crate) fn ctx(self) -> Result<Ctx, ApiError> {
        self.state().ctx.get().cloned().ok_or_else(|| {
            ApiError::Transport("service.add(BOT) または Discord::host より前は操作できません".into())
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
