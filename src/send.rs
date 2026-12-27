//! メッセージの送信。

use std::time::Duration;

use serde_json::{Value, json};

use crate::{
    ChannelRef, Message, MessageId, MessageRef, RoleId, StickerId, UserId, UserRef,
    model::Bind,
    req::{Req, model},
    wire::{FilePart, Method},
};

/// メッセージを作る操作の目印。
pub struct Send;
/// Webhook でメッセージを作る操作の目印。
pub struct HookSend;

/// 本文や添付を付けられる操作。
pub trait Composes {}
impl Composes for Send {}
impl Composes for HookSend {}

/// 通知するメンションの指定。
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct AllowedMentions {
    parse: Vec<&'static str>,
    users: Vec<UserId>,
    roles: Vec<RoleId>,
    replied_user: bool,
}

impl AllowedMentions {
    /// 誰にも通知しない。
    pub fn none() -> Self {
        Self::default()
    }
    pub fn users(mut self, ids: impl IntoIterator<Item = UserId>) -> Self {
        self.users.extend(ids);
        self
    }
    pub fn roles(mut self, ids: impl IntoIterator<Item = RoleId>) -> Self {
        self.roles.extend(ids);
        self
    }
    pub fn everyone(mut self) -> Self {
        self.parse.push("everyone");
        self
    }
    pub fn replied_user(mut self) -> Self {
        self.replied_user = true;
        self
    }
}

impl<T: 'static, K: Composes> Req<T, K> {
    pub fn content(self, content: impl Into<String>) -> Self {
        self.set("content", content.into())
    }

    fn push(mut self, key: &str, value: Value) -> Self {
        match self.body.entry(key.to_string()).or_insert_with(|| json!([])) {
            Value::Array(list) => list.push(value),
            other => *other = json!([value]),
        }
        self
    }

    fn flag(mut self, flag: u64) -> Self {
        let now = self.body.get("flags").and_then(Value::as_u64).unwrap_or(0);
        self.body.insert("flags".into(), json!(now | flag));
        self
    }

    pub fn embed(self, embed: impl serde::Serialize) -> Self {
        let value = serde_json::to_value(embed).unwrap_or(Value::Null);
        self.push("embeds", value)
    }

    pub fn file(mut self, name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        self.files.push(FilePart { name: name.into(), data: data.into() });
        self
    }

    pub fn components(self, rows: impl serde::Serialize) -> Self {
        self.set("components", rows)
    }

    pub fn sticker(self, id: StickerId) -> Self {
        self.push("sticker_ids", json!(id))
    }

    pub fn poll(self, poll: impl serde::Serialize) -> Self {
        self.set("poll", poll)
    }

    pub fn mentions(self, mentions: AllowedMentions) -> Self {
        self.set("allowed_mentions", mentions)
    }

    /// 通知を鳴らさない。
    pub fn silent(self) -> Self {
        self.flag(1 << 12)
    }

    pub fn tts(self) -> Self {
        self.set("tts", true)
    }

    pub fn components_v2(self) -> Self {
        self.flag(1 << 15)
    }

    /// 返信で、相手に通知しない。
    pub fn no_ping(self) -> Self {
        self.set("allowed_mentions", json!({"parse": ["users", "roles", "everyone"], "replied_user": false}))
    }

}

impl<T: 'static> Req<T, Send> {
    /// ボタンや選択メニューを使える人(`choose!` などで使う)。
    pub fn include_users<I: Into<UserId>>(mut self, ids: impl IntoIterator<Item = I>) -> Self {
        self.allow = std::mem::take(&mut self.allow).include_users(ids);
        self
    }
    pub fn include_roles<I: Into<RoleId>>(mut self, ids: impl IntoIterator<Item = I>) -> Self {
        self.allow = std::mem::take(&mut self.allow).include_roles(ids);
        self
    }
    pub fn exclude_users<I: Into<UserId>>(mut self, ids: impl IntoIterator<Item = I>) -> Self {
        self.allow = std::mem::take(&mut self.allow).exclude_users(ids);
        self
    }
    pub fn exclude_roles<I: Into<RoleId>>(mut self, ids: impl IntoIterator<Item = I>) -> Self {
        self.allow = std::mem::take(&mut self.allow).exclude_roles(ids);
        self
    }

    /// 待ち時間(`choose!` などの場合)。
    pub(crate) fn wait_time(&self) -> Option<Duration> {
        self.timeout
    }
}

impl ChannelRef {
    pub fn send(&self, content: impl Into<String>) -> Req<Message, Send> {
        model::<Message, Send>(Bind::new(self.bot), Method::Post, format!("channels/{}/messages", self.id))
            .content(content)
    }
}

impl MessageRef {
    pub fn reply(&self, content: impl Into<String>) -> Req<Message, Send> {
        self.bot
            .channel(self.channel_id)
            .send(content)
            .set("message_reference", json!({"message_id": self.id}))
    }
}

impl UserRef {
    /// DM チャンネルを開く。
    pub fn dm_channel(&self) -> Req<crate::Channel> {
        model::<crate::Channel, ()>(Bind::new(self.bot), Method::Post, "users/@me/channels")
            .set("recipient_id", self.id)
    }

    /// DM を送る。
    pub async fn dm(&self, content: impl Into<String>) -> Result<Message, crate::ApiError> {
        let channel = self.dm_channel().await?;
        channel.send(content).await
    }
}

/// `ch.message(id)`
impl ChannelRef {
    pub fn message(&self, id: impl Into<MessageId>) -> MessageRef {
        self.bot.message(self.id, id)
    }
}

/// `msg.channel()`
impl MessageRef {
    pub fn channel(&self) -> ChannelRef {
        self.bot.channel(self.channel_id)
    }
}
