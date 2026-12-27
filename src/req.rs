//! `.await` するまで何も送らない、操作の組み立て。

use std::{future::IntoFuture, marker::PhantomData, sync::Arc, time::Duration};

use futures::{FutureExt, future::BoxFuture};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use crate::{
    ApiError, Bot,
    guard::Guard,
    model::{Bind, Model},
    respond::Responder,
    wire::{Action, FilePart, HttpRequest, Method},
};

/// REST 以外の送り先。
pub(crate) enum Custom {
    /// Gateway の op。`body` が `d` になる
    Gateway(u8),
    Voice(crate::voice::VoiceOp),
}

pub(crate) type Parse<T> = Box<dyn FnOnce(&str) -> Result<T, ApiError> + Send>;

pub(crate) enum Dest {
    Direct,
    /// interaction への返信(状態に応じて送り先が変わる)
    Respond {
        responder: Arc<Responder>,
        private: bool,
    },
    /// ボタンが付いたメッセージを、最初の応答として書き換える
    Update(Arc<Responder>),
}

/// 1回分の操作。`K` は操作ごとの設定メソッドを分けるための目印。
#[must_use = ".await するまで実行されません"]
pub struct Req<T, K = ()> {
    pub(crate) bot: Bot,
    pub(crate) method: Method,
    pub(crate) path: String,
    pub(crate) query: Vec<(&'static str, String)>,
    pub(crate) body: Map<String, Value>,
    /// 配列などをそのまま本文にする場合
    pub(crate) raw_body: Option<Value>,
    pub(crate) files: Vec<FilePart>,
    pub(crate) form_fields: bool,
    pub(crate) reason: Option<String>,
    pub(crate) timeout: Option<Duration>,
    pub(crate) parse: Parse<T>,
    pub(crate) dest: Dest,
    /// ボタンなどを押せる人
    pub(crate) allow: Guard,
    pub(crate) kind: PhantomData<fn() -> K>,
    pub(crate) custom: Option<Custom>,
    /// 組み立ての時点で分かった誤り
    pub(crate) invalid: Option<ApiError>,
}

pub(crate) fn parse_json<T: DeserializeOwned>(json: &str) -> Result<T, ApiError> {
    let json = if json.is_empty() { "null" } else { json };
    serde_json::from_str(json).map_err(|e| ApiError::Transport(format!("応答を読めません: {e}")))
}

impl<T: 'static, K> Req<T, K> {
    pub(crate) fn with(bot: Bot, method: Method, path: impl Into<String>, parse: Parse<T>) -> Self {
        Self {
            bot,
            method,
            path: path.into(),
            query: Vec::new(),
            body: Map::new(),
            raw_body: None,
            files: Vec::new(),
            form_fields: false,
            reason: None,
            timeout: None,
            parse,
            dest: Dest::Direct,
            allow: Guard::new(),
            kind: PhantomData,
            custom: None,
            invalid: None,
        }
    }

    /// 監査ログに残す理由(Discord が対応する操作のみ)。
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }

    /// 返事を待つ時間。`choose!` などに渡した場合は、押されるのを待つ時間。
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// ホストが止まっていても、復帰後に実行する(戻り値なし)。
    pub fn queued(self) -> Queued<T, K> {
        Queued(self)
    }

    pub(crate) fn set(mut self, key: &str, value: impl Serialize) -> Self {
        let value = serde_json::to_value(value).unwrap_or(Value::Null);
        self.body.insert(key.to_string(), value);
        self
    }

    pub(crate) fn param(mut self, key: &'static str, value: impl ToString) -> Self {
        self.query.retain(|(k, _)| *k != key);
        self.query.push((key, value.to_string()));
        self
    }

    pub(crate) fn full_path(&self) -> String {
        let mut path = self.path.clone();
        for (i, (k, v)) in self.query.iter().enumerate() {
            path.push(if i == 0 { '?' } else { '&' });
            path.push_str(k);
            path.push('=');
            path.extend(utf8_percent_encode(v, NON_ALPHANUMERIC));
        }
        path
    }

    /// 本文(JSON)。何も設定していなければ None。
    pub(crate) fn body_value(&self) -> Option<Value> {
        match &self.raw_body {
            Some(v) => Some(v.clone()),
            None if !self.body.is_empty() => Some(Value::Object(self.body.clone())),
            None if !self.files.is_empty() => Some(Value::Object(Map::new())),
            None => None,
        }
    }

    pub(crate) fn to_action(&self) -> Action {
        match &self.custom {
            Some(Custom::Voice(op)) => return Action::Voice(op.clone()),
            Some(Custom::Gateway(op)) => {
                let payload = serde_json::json!({"op": op, "d": self.body});
                return Action::Gateway(payload.to_string());
            }
            None => {}
        }
        Action::Http(HttpRequest {
            method: self.method,
            path: self.full_path(),
            body: self.body_value().map(|v| v.to_string()),
            files: self.files.clone(),
            form_fields: self.form_fields,
            reason: self.reason.clone(),
        })
    }

    pub(crate) async fn run(self) -> Result<T, ApiError> {
        if let Some(e) = self.invalid {
            return Err(e);
        }
        if !matches!(self.dest, Dest::Direct) {
            return crate::respond::send_reply(self).await;
        }
        self.run_direct().await
    }

    pub(crate) async fn run_direct(self) -> Result<T, ApiError> {
        let json = self.bot.perform(self.to_action(), self.timeout).await?;
        (self.parse)(&json)
    }
}

impl<T: 'static, K: 'static> IntoFuture for Req<T, K> {
    type Output = Result<T, ApiError>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        self.run().boxed()
    }
}

/// `.queued()` を付けた操作。
#[must_use = ".await するまで実行されません"]
pub struct Queued<T, K>(Req<T, K>);

impl<T: 'static, K: 'static> IntoFuture for Queued<T, K> {
    type Output = Result<(), ApiError>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        let req = self.0;
        async move {
            if !matches!(req.dest, Dest::Direct) {
                return Err(ApiError::Invalid("interaction への返信は queued にできません".into()));
            }
            if let Some(e) = req.invalid {
                return Err(e);
            }
            req.bot.enqueue(req.to_action()).await
        }
        .boxed()
    }
}

/// 戻り値がモデルの操作。
pub(crate) fn model<T, K>(bind: Bind, method: Method, path: impl Into<String>) -> Req<T, K>
where
    T: DeserializeOwned + Model + 'static,
{
    Req::with(
        bind.bot,
        method,
        path,
        Box::new(move |json| {
            let mut value: T = parse_json(json)?;
            value.bind(bind);
            Ok(value)
        }),
    )
}

/// 戻り値なしの操作。
pub(crate) fn unit<K>(bot: Bot, method: Method, path: impl Into<String>) -> Req<(), K> {
    Req::with(bot, method, path, Box::new(|_| Ok(())))
}

/// 応答の JSON から一部だけを取り出す操作。
pub(crate) fn pick<T, K>(
    bot: Bot,
    method: Method,
    path: impl Into<String>,
    pointer: &'static str,
) -> Req<T, K>
where
    T: DeserializeOwned + 'static,
{
    Req::with(
        bot,
        method,
        path,
        Box::new(move |json| {
            let value: Value = parse_json(json)?;
            let part = value.pointer(pointer).cloned().unwrap_or(Value::Null);
            serde_json::from_value(part).map_err(|e| ApiError::Transport(format!("応答を読めません: {e}")))
        }),
    )
}

/// `&str` / `String` / それぞれの `Option` を受け取る。
pub trait OptStr {
    fn opt(self) -> Option<String>;
}
impl OptStr for &str {
    fn opt(self) -> Option<String> {
        Some(self.to_string())
    }
}
impl OptStr for String {
    fn opt(self) -> Option<String> {
        Some(self)
    }
}
impl OptStr for &String {
    fn opt(self) -> Option<String> {
        Some(self.clone())
    }
}
impl OptStr for Option<&str> {
    fn opt(self) -> Option<String> {
        self.map(str::to_string)
    }
}
impl OptStr for Option<String> {
    fn opt(self) -> Option<String> {
        self
    }
}
