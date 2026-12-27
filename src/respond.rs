//! interaction(コマンド、ボタン、モーダル)への応答。

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use crate::{
    ApiError, ApplicationId, Bot, ChannelId, ChannelRef, GuildId, GuildRef, InteractionId, Member,
    Message, User,
    model::{Bind, Model},
    req::{Dest, Req, model, unit},
    send::Send,
    wire::{Deferred, Method},
};

pub(crate) const EPHEMERAL: u64 = 1 << 6;

pub(crate) struct Responder {
    pub bot: Bot,
    pub id: InteractionId,
    pub application_id: ApplicationId,
    pub token: String,
    pub deferred: Deferred,
    replied: Mutex<bool>,
}

impl Responder {
    pub fn new(bot: Bot, data: &Value, deferred: Deferred) -> Arc<Self> {
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_string();
        Arc::new(Self {
            bot,
            id: InteractionId(text("id").parse().unwrap_or_default()),
            application_id: ApplicationId(text("application_id").parse().unwrap_or_default()),
            token: text("token"),
            deferred,
            replied: Mutex::new(false),
        })
    }

    pub fn callback_path(&self) -> String {
        format!("interactions/{}/{}/callback", self.id, self.token)
    }

    pub fn followup_path(&self) -> String {
        format!("webhooks/{}/{}", self.application_id, self.token)
    }

    pub fn original_path(&self) -> String {
        format!("{}/messages/@original", self.followup_path())
    }

    pub fn set_replied(&self) -> bool {
        std::mem::replace(&mut *self.replied.lock().unwrap(), true)
    }
}

fn add_flags(body: &mut serde_json::Map<String, Value>, flags: u64) {
    let now = body.get("flags").and_then(Value::as_u64).unwrap_or(0);
    body.insert("flags".into(), json!(now | flags));
}

/// 返信を、状況に合った API に置き換えて送る。
pub(crate) async fn send_reply<T: 'static, K>(mut req: Req<T, K>) -> Result<T, ApiError> {
    let (responder, private) = match std::mem::replace(&mut req.dest, Dest::Direct) {
        Dest::Respond { responder, private } => (responder, private),
        Dest::Update(responder) => {
            let data = Value::Object(std::mem::take(&mut req.body));
            req.method = Method::Post;
            req.path = responder.callback_path();
            req.query = vec![("with_response", "true".into())];
            req.body.insert("type".into(), json!(7));
            req.body.insert("data".into(), data);
            let json = req.bot.perform(req.to_action(), req.timeout).await?;
            let value: Value = crate::req::parse_json(&json)?;
            return (req.parse)(&value["resource"]["message"].to_string());
        }
        Dest::Direct => return req.run_direct().await,
    };
    let first = !responder.set_replied();
    req.method = Method::Post;
    req.path = responder.followup_path();
    req.query.clear();
    if private {
        add_flags(&mut req.body, EPHEMERAL);
    }
    match responder.deferred {
        Deferred::None if first => {
            req.path = responder.callback_path();
            req.query.push(("with_response", "true".into()));
            let data = Value::Object(std::mem::take(&mut req.body));
            req.body.insert("type".into(), json!(4));
            req.body.insert("data".into(), data);
            let json = req.bot.perform(req.to_action(), req.timeout).await?;
            let value: Value = crate::req::parse_json(&json)?;
            (req.parse)(&value["resource"]["message"].to_string())
        }
        Deferred::Reply { private: was_private } if first => {
            if private && !was_private {
                // 公開の「考え中」は非公開にできないので、消してから送り直す
                unit::<()>(req.bot, Method::Delete, responder.original_path()).await?;
            } else {
                req.method = Method::Patch;
                req.path = responder.original_path();
            }
            req.run_direct().await
        }
        _ => req.run_direct().await,
    }
}

/// コマンドを実行した状況。
#[derive(Clone)]
pub struct Cmd {
    pub bot: Bot,
    /// 実行した人
    pub user: User,
    /// サーバー内で実行した場合
    pub member: Option<Member>,
    pub guild_id: Option<GuildId>,
    pub channel_id: ChannelId,
    pub(crate) responder: Arc<Responder>,
    pub(crate) data: Arc<Value>,
}

impl Cmd {
    pub(crate) fn new(bot: Bot, data: Value, deferred: Deferred) -> Self {
        let id = |key: &str| data[key].as_str().and_then(|s| s.parse::<u64>().ok());
        let guild_id = id("guild_id").map(GuildId);
        let bind = Bind { bot, guild: guild_id };
        let mut member: Option<Member> = serde_json::from_value(data["member"].clone()).ok();
        member.bind(bind);
        let mut user = match &member {
            Some(m) => m.user.clone(),
            None => serde_json::from_value(data["user"].clone()).unwrap_or_default(),
        };
        user.bind(bind);
        Self {
            bot,
            user,
            member,
            guild_id,
            channel_id: ChannelId(id("channel_id").unwrap_or_default()),
            responder: Responder::new(bot, &data, deferred),
            data: Arc::new(data),
        }
    }

    /// 実行されたサーバー。DM の場合は ID が 0 になる。
    pub fn guild(&self) -> GuildRef {
        self.bot.guild(self.guild_id.unwrap_or_default())
    }

    pub fn channel(&self) -> ChannelRef {
        self.bot.channel(self.channel_id)
    }

    fn respond(&self, private: bool, content: impl Into<String>) -> Req<Message, Send> {
        let bind = Bind { bot: self.bot, guild: self.guild_id };
        let mut req = model::<Message, Send>(bind, Method::Post, self.responder.followup_path())
            .content(content);
        req.dest = Dest::Respond { responder: self.responder.clone(), private };
        req
    }

    /// 返信する(2回目以降は追加のメッセージ)。
    pub fn reply(&self, content: impl Into<String>) -> Req<Message, Send> {
        let private = matches!(self.responder.deferred, Deferred::Reply { private: true });
        self.respond(private, content)
    }

    /// 本人にだけ見える返信。
    pub fn reply_private(&self, content: impl Into<String>) -> Req<Message, Send> {
        self.respond(true, content)
    }

    /// 追加のメッセージ。
    pub fn send(&self, content: impl Into<String>) -> Req<Message, Send> {
        self.reply(content)
    }

    /// 最初の返信を書き換える。
    pub fn edit_reply(&self, content: impl Into<String>) -> Req<Message, Send> {
        let bind = Bind { bot: self.bot, guild: self.guild_id };
        model::<Message, Send>(bind, Method::Patch, self.responder.original_path()).content(content)
    }

    pub fn delete_reply(&self) -> Req<()> {
        unit(self.bot, Method::Delete, self.responder.original_path())
    }
}
