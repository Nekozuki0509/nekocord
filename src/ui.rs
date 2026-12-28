//! ボタン、選択メニュー、モーダル、埋め込み、待ち受け。

use std::{
    collections::BTreeSet,
    future::IntoFuture,
    ops::RangeInclusive,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures::{FutureExt, future::BoxFuture};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::{
    sync::{mpsc, oneshot},
    time::Instant,
};

use crate::{
    ApiError, Bot, ChannelId, ChannelRef, Cmd, Event, GuildId, HandlerError, Member, Message, MessageCreate,
    MessageRef, ReactionAdd, RoleId, Scope, Sending, User, UserId,
    guard::{Allow, Guard, allow_setters, who_setters},
    model::{Bind, Model},
    req::{Dest, Req, model, unit},
    respond::Responder,
    wire::{Deferred, Method},
};

// ───────────── ボタンと埋め込み ─────────────

/// ボタン1個。`Button::primary("押す")`
#[derive(Clone, Debug)]
pub struct Button {
    style: u8,
    label: String,
    emoji: Option<String>,
    url: Option<String>,
    disabled: bool,
    modal: bool,
}

impl Button {
    fn new(style: u8, label: impl Into<String>) -> Self {
        Self { style, label: label.into(), emoji: None, url: None, disabled: false, modal: false }
    }
    pub fn primary(label: impl Into<String>) -> Self {
        Self::new(1, label)
    }
    pub fn secondary(label: impl Into<String>) -> Self {
        Self::new(2, label)
    }
    pub fn success(label: impl Into<String>) -> Self {
        Self::new(3, label)
    }
    pub fn danger(label: impl Into<String>) -> Self {
        Self::new(4, label)
    }
    /// 押すと URL を開くボタン。
    pub fn link(label: impl Into<String>, url: impl Into<String>) -> Self {
        Self { url: Some(url.into()), ..Self::new(5, label) }
    }
    pub fn emoji(mut self, emoji: impl Into<String>) -> Self {
        self.emoji = Some(emoji.into());
        self
    }
    pub fn disabled(mut self) -> Self {
        self.disabled = true;
        self
    }
    /// 押したときにモーダルを開くボタンに付ける。
    pub fn opens_modal(mut self) -> Self {
        self.modal = true;
        self
    }

    fn json(&self, custom_id: String) -> Value {
        let mut v = json!({"type": 2, "style": self.style, "label": self.label, "disabled": self.disabled});
        match &self.url {
            Some(url) => v["url"] = json!(url),
            None => v["custom_id"] = json!(custom_id),
        }
        if let Some(emoji) = &self.emoji {
            v["emoji"] = emoji_json(emoji);
        }
        v
    }
}

/// `name:id` はサーバーの絵文字、それ以外は Unicode。
fn emoji_json(emoji: &str) -> Value {
    match emoji.rsplit_once(':') {
        Some((name, id)) if id.parse::<u64>().is_ok() => {
            json!({"name": name.trim_start_matches(['<', ':']), "id": id.trim_end_matches('>')})
        }
        _ => json!({"name": emoji}),
    }
}

/// `BOT.row(..)` は複数行になることがあるので、`[menu, BOT.row(..)]` の入れ子を平らにする。
pub(crate) fn flat_rows(rows: Value) -> Value {
    let Value::Array(items) = rows else { return rows };
    let flat = items.into_iter().flat_map(|item| match item {
        Value::Array(rows) => rows,
        row => vec![row],
    });
    Value::Array(flat.collect())
}

fn rows(items: Vec<Value>) -> Vec<Value> {
    items.chunks(5).map(|c| json!({"type": 1, "components": c})).collect()
}

/// 再起動後も押せるパネル用のボタン。
pub trait PanelButton: Clone + Send + Sync + 'static {
    /// ボタンを区別する文字列(変えると、送信済みのボタンが動かなくなる)
    fn id(&self) -> String;
    fn button(&self) -> Button;
}

/// 埋め込み。
#[derive(Clone, Debug, Default, Serialize)]
pub struct Embed {
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    color: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timestamp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    footer: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thumbnail: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    fields: Vec<Value>,
}

impl Embed {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn title(mut self, v: impl Into<String>) -> Self {
        self.title = Some(v.into());
        self
    }
    pub fn description(mut self, v: impl Into<String>) -> Self {
        self.description = Some(v.into());
        self
    }
    pub fn url(mut self, v: impl Into<String>) -> Self {
        self.url = Some(v.into());
        self
    }
    pub fn color(mut self, v: u32) -> Self {
        self.color = Some(v);
        self
    }
    /// ISO 8601
    pub fn timestamp(mut self, v: impl Into<crate::Timestamp>) -> Self {
        self.timestamp = Some(v.into().0);
        self
    }
    pub fn footer(mut self, text: impl Into<String>) -> Self {
        self.footer = Some(json!({"text": text.into()}));
        self
    }
    pub fn image(mut self, url: impl Into<String>) -> Self {
        self.image = Some(json!({"url": url.into()}));
        self
    }
    pub fn thumbnail(mut self, url: impl Into<String>) -> Self {
        self.thumbnail = Some(json!({"url": url.into()}));
        self
    }
    pub fn author(mut self, name: impl Into<String>) -> Self {
        self.author = Some(json!({"name": name.into()}));
        self
    }
    pub fn field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.push(json!({"name": name.into(), "value": value.into()}));
        self
    }
    pub fn inline_field(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.fields.push(json!({"name": name.into(), "value": value.into(), "inline": true}));
        self
    }
}

/// 入力欄を並べた画面。
#[derive(Clone, Debug)]
pub struct Modal {
    title: String,
    fields: Vec<Value>,
}

impl Modal {
    pub fn new(title: impl Into<String>) -> Self {
        Self { title: title.into(), fields: Vec::new() }
    }
    fn input(mut self, style: u8, id: &str, label: &str) -> Self {
        self.fields
            .push(json!({"type": 4, "style": style, "custom_id": id, "label": label, "required": true}));
        self
    }
    /// 1行の入力欄。
    pub fn short(self, id: &str, label: &str) -> Self {
        self.input(1, id, label)
    }
    /// 複数行の入力欄。
    pub fn paragraph(self, id: &str, label: &str) -> Self {
        self.input(2, id, label)
    }
    /// 直前の欄を省略可能にする。
    pub fn optional(mut self) -> Self {
        if let Some(f) = self.fields.last_mut() {
            f["required"] = json!(false);
        }
        self
    }
    /// 直前の欄の初期値。
    pub fn value(mut self, value: impl Into<String>) -> Self {
        if let Some(f) = self.fields.last_mut() {
            f["value"] = json!(value.into());
        }
        self
    }
}

// ───────────── 押された操作 ─────────────

/// ボタン、選択メニュー、モーダルの送信。
#[derive(Clone)]
pub struct Press {
    pub bot: Bot,
    pub user: User,
    pub member: Option<Member>,
    pub guild_id: Option<GuildId>,
    pub channel_id: ChannelId,
    /// ボタンが付いていたメッセージ
    pub message: Option<Message>,
    /// 選択メニューで選ばれた値
    pub values: Vec<String>,
    pub(crate) custom_id: String,
    fields: Vec<(String, String)>,
    pub(crate) responder: Arc<Responder>,
    /// `set_message` でボタンも消す(`choose!` の場合)
    clears: Option<Arc<AtomicBool>>,
}

/// モーダルの送信内容。
pub type Submit = Press;

impl Press {
    fn new(bot: Bot, data: &Value, deferred: Deferred) -> Self {
        let cx = Cmd::new(bot, data.clone(), deferred);
        let mut message: Option<Message> = serde_json::from_value(data["message"].clone()).ok();
        message.bind(Bind { bot, guild: cx.guild_id });
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let values =
            data["data"]["values"].as_array().map(|a| a.iter().map(text).collect()).unwrap_or_default();
        let fields = data["data"]["components"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|row| {
                row["components"].as_array().cloned().unwrap_or_else(|| vec![row["component"].clone()])
            })
            .map(|c| (text(&c["custom_id"]), text(&c["value"])))
            .collect();
        Self {
            bot,
            user: cx.user,
            member: cx.member,
            guild_id: cx.guild_id,
            channel_id: cx.channel_id,
            message,
            values,
            custom_id: text(&data["data"]["custom_id"]),
            fields,
            responder: cx.responder,
            clears: None,
        }
    }

    /// モーダルの入力値。
    pub fn get(&self, id: &str) -> &str {
        self.fields.iter().find(|(k, _)| k == id).map_or("", |(_, v)| v)
    }

    pub(crate) fn scope(&self) -> Scope {
        Scope {
            user: Some(self.user.id),
            roles: self.member.as_ref().map(|m| m.roles.clone()).unwrap_or_default(),
            channel: Some(self.channel_id),
            category: None,
            is_bot: self.user.bot,
        }
    }

    fn bind(&self) -> Bind {
        Bind { bot: self.bot, guild: self.guild_id }
    }

    fn respond(&self, private: bool, content: impl Into<String>) -> Req<Message, Sending> {
        let mut req = model::<Message, Sending>(self.bind(), Method::Post, self.responder.followup_path())
            .content(content);
        req.dest = Dest::Respond { responder: self.responder.clone(), private };
        req
    }

    pub fn reply(&self, content: impl Into<String>) -> Req<Message, Sending> {
        self.respond(false, content)
    }

    /// 押した人にだけ見える返信。
    pub fn reply_private(&self, content: impl Into<String>) -> Req<Message, Sending> {
        self.respond(true, content)
    }

    fn update(&self) -> Req<Message, Sending> {
        let responder = &self.responder;
        let mut req = model::<Message, Sending>(self.bind(), Method::Patch, responder.original_path());
        // まだ何も返していなければ、その場で書き換える応答にする
        if responder.deferred == Deferred::None && !responder.set_replied() {
            req.dest = Dest::Update(responder.clone());
        }
        req
    }

    /// ボタンが付いているメッセージを書き換える。
    pub fn set_message(&self, content: impl Into<String>) -> Req<Message, Sending> {
        let req = self.update().content(content);
        match &self.clears {
            Some(cleared) => {
                cleared.store(true, Ordering::Relaxed);
                req.components(json!([]))
            }
            None => req,
        }
    }

    pub fn delete_message(&self) -> Req<()> {
        unit(self.bot, Method::Delete, self.responder.original_path())
    }

    /// モーダルを開く。ボタンには `.opens_modal()` を付けておく。
    pub fn open_modal(&self, modal: Modal) -> OpenModal {
        OpenModal { responder: self.responder.clone(), modal, timeout: None }
    }

    /// 「はい / やめる」を尋ねる。
    pub fn confirm(&self, text: impl Into<String>) -> Confirm {
        Confirm(self.reply_private(text))
    }
}

impl Cmd {
    /// モーダルを開く。コマンドには `.no_defer()` を付けておく。
    pub fn open_modal(&self, modal: Modal) -> OpenModal {
        OpenModal { responder: self.responder.clone(), modal, timeout: None }
    }

    /// 「はい / やめる」を尋ねる。
    pub fn confirm(&self, text: impl Into<String>) -> Confirm {
        Confirm(self.reply(text))
    }
}

impl ChannelRef {
    /// 「はい / やめる」を尋ねる。
    pub fn confirm(&self, text: impl Into<String>) -> Confirm {
        Confirm(self.send(text))
    }
}

// ───────────── 待ち受け ─────────────

pub(crate) struct Waiter {
    tx: mpsc::UnboundedSender<(Value, Deferred)>,
    allow: Allow,
}

fn nonce() -> String {
    static START: LazyLock<u128> =
        LazyLock::new(|| SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis()));
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!("{:x}-{}", *START, NEXT.fetch_add(1, Ordering::Relaxed))
}

async fn until<T>(deadline: Option<Instant>, f: impl Future<Output = Option<T>>) -> Option<T> {
    match deadline {
        Some(d) => tokio::time::timeout_at(d, f).await.ok().flatten(),
        None => f.await,
    }
}

/// 待ち受けの登録。drop で外れる。
struct Listen {
    bot: Bot,
    nonce: String,
    rx: mpsc::UnboundedReceiver<(Value, Deferred)>,
    deadline: Option<Instant>,
}

impl Listen {
    fn new(bot: Bot, allow: Allow, timeout: Option<Duration>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let nonce = nonce();
        bot.state().waiters.lock().unwrap().insert(nonce.clone(), Waiter { tx, allow });
        Self { bot, nonce, rx, deadline: timeout.map(|t| Instant::now() + t) }
    }

    fn id(&self, modal: bool, part: &str) -> Result<String, ApiError> {
        let service = self.bot.ctx()?.name().to_string();
        let flags = if modal { "wm" } else { "w" };
        Ok(format!("{service}:{flags}:{}:{part}", self.nonce))
    }

    async fn next(&mut self) -> Option<Press> {
        let (data, deferred) = until(self.deadline, self.rx.recv()).await?;
        Some(Press::new(self.bot, &data, deferred))
    }
}

impl Drop for Listen {
    fn drop(&mut self) {
        self.bot.state().waiters.lock().unwrap().remove(&self.nonce);
    }
}

/// ボタンなどを付けて送ったメッセージ。
struct Sent {
    message: Message,
    path: String,
}

async fn send_with(mut req: Req<Message, Sending>, components: Vec<Value>) -> Result<Sent, ApiError> {
    let responder = match &req.dest {
        Dest::Respond { responder, .. } => Some(responder.clone()),
        _ => None,
    };
    req.timeout = None;
    let message = req.components(components).await?;
    let path = match responder {
        Some(r) => format!("{}/messages/{}", r.followup_path(), message.id),
        None => format!("channels/{}/messages/{}", message.channel_id, message.id),
    };
    Ok(Sent { message, path })
}

async fn clear_components(bot: Bot, path: String) {
    let result = unit::<()>(bot, Method::Patch, path).set("components", json!([])).await;
    if let Err(e) = result {
        tracing::warn!("ボタンを消せません: {e}");
    }
}

/// `choose!` / `collect!` の本体。
#[doc(hidden)]
pub struct Buttons {
    listen: Listen,
    sent: Sent,
    keep: bool,
    cleared: Arc<AtomicBool>,
    pub index: usize,
}

impl Buttons {
    #[doc(hidden)]
    pub async fn ask(req: Req<Message, Sending>, buttons: Vec<Button>, keep: bool) -> Result<Self, ApiError> {
        let listen = Listen::new(req.bot, req.allow.clone(), req.wait_time());
        let components = buttons
            .iter()
            .enumerate()
            .map(|(i, b)| Ok(b.json(listen.id(b.modal, &i.to_string())?)))
            .collect::<Result<Vec<_>, ApiError>>()?;
        let sent = send_with(req, rows(components)).await?;
        Ok(Self { listen, sent, keep, cleared: Arc::default(), index: 0 })
    }

    /// 送ったメッセージ。
    pub fn message(&self) -> &Message {
        &self.sent.message
    }

    #[doc(hidden)]
    pub async fn next(&mut self) -> Option<Press> {
        let mut press = self.listen.next().await?;
        self.index = press.custom_id.rsplit(':').next().and_then(|s| s.parse().ok()).unwrap_or(0);
        if !self.keep {
            press.clears = Some(self.cleared.clone());
        }
        Some(press)
    }

    #[doc(hidden)]
    pub async fn finish(mut self) {
        if !self.cleared.swap(true, Ordering::Relaxed) {
            clear_components(self.listen.bot, std::mem::take(&mut self.sent.path)).await;
        }
    }
}

impl Drop for Buttons {
    // 途中で return した場合もボタンは消す
    fn drop(&mut self) {
        if !self.cleared.swap(true, Ordering::Relaxed)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(clear_components(self.listen.bot, std::mem::take(&mut self.sent.path)));
        }
    }
}

/// 固定のボタンを出し、押された1つの処理を実行する。
///
/// ```ignore
/// choose!(cx.reply("再起動しますか？").include_users([cx.user.id]).timeout(secs(30)), {
///     danger("今すぐ") as press => { press.set_message("再起動します").await?; }
///     secondary("やめる") as press => { press.set_message("やめました").await?; }
///     timeout => { cx.set_reply("時間切れです").await?; }
/// });
/// ```
#[macro_export]
macro_rules! choose {
    ($reply:expr, { $($arms:tt)* }) => {
        $crate::__arms!(@parse [choose] ($reply) [] $($arms)*)
    };
}

/// 時間切れか `break` まで、押されるたびに処理する(順番に1件ずつ)。
#[macro_export]
macro_rules! collect {
    ($reply:expr, { $($arms:tt)* }) => {
        $crate::__arms!(@parse [collect] ($reply) [] $($arms)*)
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __arms {
    (@parse [$mode:ident] ($reply:expr) [$($acc:tt)*] timeout => $t:block $(,)?) => {
        $crate::__arms!(@$mode ($reply) [$($acc)*] $t)
    };
    (@parse $mode:tt ($reply:expr) $acc:tt , $($rest:tt)*) => {
        $crate::__arms!(@parse $mode ($reply) $acc $($rest)*)
    };
    (@parse $mode:tt ($reply:expr) [$($acc:tt)*]
        $style:ident($($label:expr),+) $(.$m:ident($($a:expr),*))* as $press:ident => $body:block
        $($rest:tt)*) => {
        $crate::__arms!(@parse $mode ($reply)
            [$($acc)* {($crate::Button::$style($($label),+)$(.$m($($a),*))*) $press $body}] $($rest)*)
    };
    (@parse $($other:tt)*) => {
        compile_error!("choose! / collect! の最後には timeout => { .. } が必要です")
    };
    (@choose ($reply:expr) [$({($button:expr) $press:ident $body:block})+] $t:block) => {{
        let mut __buttons = $crate::Buttons::ask($reply, vec![$($button),+], false).await?;
        match __buttons.next().await {
            Some(__press) => {
                $crate::__arms!(@pick (__buttons.index) __press (0usize) $({$press $body})+)
            }
            None => $t,
        }
        __buttons.finish().await;
    }};
    (@collect ($reply:expr) [$({($button:expr) $press:ident $body:block})+] $t:block) => {{
        let mut __buttons = $crate::Buttons::ask($reply, vec![$($button),+], true).await?;
        loop {
            match __buttons.next().await {
                Some(__press) => {
                    $crate::__arms!(@pick (__buttons.index) __press (0usize) $({$press $body})+)
                }
                None => {
                    $t
                    break;
                }
            }
        }
        __buttons.finish().await;
    }};
    (@pick ($index:expr) $p:ident ($n:expr) {$press:ident $body:block} $($rest:tt)*) => {
        if $index == $n {
            #[allow(unused_variables)]
            let $press = $p;
            $body
        } else {
            $crate::__arms!(@pick ($index) $p ($n + 1usize) $($rest)*)
        }
    };
    (@pick ($index:expr) $p:ident ($n:expr)) => {{}};
}

/// `confirm` の組み立て。
#[must_use = ".await するまで実行されません"]
pub struct Confirm(Req<Message, Sending>);

impl Confirm {
    fn allow_mut(&mut self) -> &mut Allow {
        &mut self.0.allow
    }
    allow_setters!();
    pub fn timeout(self, timeout: Duration) -> Self {
        Self(self.0.timeout(timeout))
    }
}

impl IntoFuture for Confirm {
    type Output = Result<bool, ApiError>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        async move {
            let buttons = vec![Button::danger("はい"), Button::secondary("やめる")];
            let mut buttons = Buttons::ask(self.0, buttons, false).await?;
            let ok = match buttons.next().await {
                Some(press) => {
                    let ok = buttons.index == 0;
                    // 押されたことを画面に反映する
                    press.update().components(json!([])).await?;
                    buttons.cleared.store(true, Ordering::Relaxed);
                    ok
                }
                None => false,
            };
            buttons.finish().await;
            Ok(ok)
        }
        .boxed()
    }
}

/// 選択メニューの組み立て。
#[must_use = ".wait() するまで実行されません"]
pub struct Select<'a, T> {
    req: Req<Message, Sending>,
    items: &'a [T],
    labels: Vec<String>,
    range: (usize, usize),
}

macro_rules! waiting_setters {
    () => {
        fn allow_mut(&mut self) -> &mut Allow {
            &mut self.req.allow
        }
        allow_setters!();
        pub fn timeout(mut self, timeout: Duration) -> Self {
            self.req = self.req.timeout(timeout);
            self
        }
    };
}

const PAGE: usize = 25;

impl<'a, T> Select<'a, T> {
    waiting_setters!();

    async fn run(self) -> Result<Option<(Vec<&'a T>, Press)>, ApiError> {
        let Self { req, items, labels, range: (min, max) } = self;
        if items.is_empty() {
            return Err(ApiError::Invalid("選択肢がありません".into()));
        }
        let mut listen = Listen::new(req.bot, req.allow.clone(), req.wait_time());
        let pages = items.len().div_ceil(PAGE);
        let many = max > 1;
        let mut page = 0;
        let mut chosen = BTreeSet::new();

        let view = |listen: &Listen, page: usize, chosen: &BTreeSet<usize>| -> Result<Vec<Value>, ApiError> {
            let start = page * PAGE;
            let end = items.len().min(start + PAGE);
            let options: Vec<Value> = (start..end)
                .map(|i| {
                    let label: String = labels[i].chars().take(100).collect();
                    json!({"label": label, "value": i.to_string(), "default": chosen.contains(&i)})
                })
                .collect();
            let limit = max.min(options.len());
            // 1ページなら Discord 側で下限を確かめられる
            let lower = if pages == 1 {
                min.min(limit)
            } else if many {
                0
            } else {
                1
            };
            let mut view = vec![json!({"type": 1, "components": [{
                "type": 3, "custom_id": listen.id(false, "s")?, "options": options,
                "min_values": lower, "max_values": limit,
            }]})];
            if pages > 1 {
                let mut buttons = vec![
                    Button::secondary("◀").json(listen.id(false, "p")?),
                    Button::secondary("▶").json(listen.id(false, "n")?),
                ];
                if many {
                    buttons.push(
                        Button::primary(format!("決定({}件)", chosen.len())).json(listen.id(false, "ok")?),
                    );
                }
                view.extend(rows(buttons));
            }
            Ok(view)
        };

        let sent = send_with(req, view(&listen, page, &chosen)?).await?;
        loop {
            let Some(press) = listen.next().await else {
                clear_components(listen.bot, sent.path).await;
                return Ok(None);
            };
            let part = press.custom_id.rsplit(':').next().unwrap_or_default().to_string();
            match part.as_str() {
                "s" => {
                    let picked: Vec<usize> = press.values.iter().filter_map(|v| v.parse().ok()).collect();
                    if !many || pages == 1 {
                        chosen = picked.into_iter().collect();
                        break finish_select(items, &chosen, press).await;
                    }
                    chosen.retain(|i| i / PAGE != page);
                    chosen.extend(picked);
                }
                "p" => page = (page + pages - 1) % pages,
                "n" => page = (page + 1) % pages,
                "ok" if (min..=max).contains(&chosen.len()) => {
                    break finish_select(items, &chosen, press).await;
                }
                _ => {
                    press.reply_private(format!("{min}〜{max}個選んでください")).await?;
                    continue;
                }
            }
            press.update().components(view(&listen, page, &chosen)?).await?;
        }
    }

    /// 選ばれた項目。時間切れは `None`。
    pub async fn wait(self) -> Result<Option<(&'a T, Press)>, ApiError> {
        Ok(self.run().await?.and_then(|(v, p)| v.first().map(|first| (*first, p))))
    }
}

async fn finish_select<'a, T>(
    items: &'a [T],
    chosen: &BTreeSet<usize>,
    press: Press,
) -> Result<Option<(Vec<&'a T>, Press)>, ApiError> {
    press.update().components(json!([])).await?;
    Ok(Some((chosen.iter().filter_map(|i| items.get(*i)).collect(), press)))
}

/// 複数選択。
#[must_use = ".wait() するまで実行されません"]
pub struct SelectMany<'a, T>(Select<'a, T>);

impl<'a, T> SelectMany<'a, T> {
    fn allow_mut(&mut self) -> &mut Allow {
        &mut self.0.req.allow
    }
    allow_setters!();
    pub fn timeout(self, timeout: Duration) -> Self {
        Self(self.0.timeout(timeout))
    }
    pub async fn wait(self) -> Result<Option<(Vec<&'a T>, Press)>, ApiError> {
        self.0.run().await
    }
}

/// ユーザー、ロール、チャンネルの選択メニュー。
#[must_use = ".wait() するまで実行されません"]
pub struct SelectId<I> {
    req: Req<Message, Sending>,
    kind: u8,
    _id: std::marker::PhantomData<I>,
}

impl<Id: From<u64>> SelectId<Id> {
    waiting_setters!();

    pub async fn wait(self) -> Result<Option<(Id, Press)>, ApiError> {
        let mut listen = Listen::new(self.req.bot, self.req.allow.clone(), self.req.wait_time());
        let menu =
            json!({"type": 1, "components": [{"type": self.kind, "custom_id": listen.id(false, "s")?}]});
        let sent = send_with(self.req, vec![menu]).await?;
        let Some(press) = listen.next().await else {
            clear_components(listen.bot, sent.path).await;
            return Ok(None);
        };
        press.update().components(json!([])).await?;
        let id = press.values.first().and_then(|v| v.parse::<u64>().ok()).unwrap_or_default();
        Ok(Some((Id::from(id), press)))
    }
}

impl Req<Message, Sending> {
    /// 項目から1つ選んでもらう。25件を超える分はページに分ける。
    pub fn select<'a, T>(self, items: &'a [T], label: impl Fn(&T) -> String) -> Select<'a, T> {
        Select { req: self, items, labels: items.iter().map(label).collect(), range: (1, 1) }
    }

    pub fn select_many<'a, T>(
        self,
        items: &'a [T],
        label: impl Fn(&T) -> String,
        range: RangeInclusive<usize>,
    ) -> SelectMany<'a, T> {
        let mut select = self.select(items, label);
        select.range = (*range.start(), *range.end());
        SelectMany(select)
    }

    fn select_id<I>(self, kind: u8) -> SelectId<I> {
        SelectId { req: self, kind, _id: std::marker::PhantomData }
    }
    pub fn select_user(self) -> SelectId<UserId> {
        self.select_id(5)
    }
    pub fn select_role(self) -> SelectId<RoleId> {
        self.select_id(6)
    }
    pub fn select_channel(self) -> SelectId<ChannelId> {
        self.select_id(8)
    }
}

/// モーダルを開く操作。送信されなければ `None`。
#[must_use = ".await するまで実行されません"]
pub struct OpenModal {
    responder: Arc<Responder>,
    modal: Modal,
    timeout: Option<Duration>,
}

impl OpenModal {
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

impl IntoFuture for OpenModal {
    type Output = Result<Option<Submit>, ApiError>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        async move {
            let Self { responder, modal, timeout } = self;
            if responder.deferred != Deferred::None || responder.set_replied() {
                return Err(ApiError::Invalid(
                    "モーダルは最初の応答でだけ開けます(.opens_modal() / .no_defer() を付けてください)"
                        .into(),
                ));
            }
            // 開いた本人だけが送信できるので、制限は不要
            let mut listen = Listen::new(responder.bot, Allow::default(), timeout);
            let inputs: Vec<Value> =
                modal.fields.iter().map(|f| json!({"type": 1, "components": [f]})).collect();
            let custom_id = listen.id(false, "modal")?;
            unit::<()>(responder.bot, Method::Post, responder.callback_path())
                .set("type", 9)
                .set("data", json!({"custom_id": custom_id, "title": modal.title, "components": inputs}))
                .await?;
            Ok(listen.next().await)
        }
        .boxed()
    }
}

type EventFilter<E> = Box<dyn Fn(&E) -> bool + Send + Sync>;

/// 次のメッセージやリアクションを待つ。
#[must_use = ".await するまで実行されません"]
pub struct WaitFor<E> {
    bot: Bot,
    channel: ChannelId,
    message: Option<crate::MessageId>,
    guard: Guard,
    timeout: Option<Duration>,
    filters: Vec<EventFilter<E>>,
}

impl<E> WaitFor<E> {
    fn guard_mut(&mut self) -> &mut Guard {
        &mut self.guard
    }
    who_setters!();
    /// 待つ条件。`include_*` などと両方を満たす必要がある。
    pub fn filter(mut self, f: impl Fn(&E) -> bool + Send + Sync + 'static) -> Self {
        self.filters.push(Box::new(f));
        self
    }
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

impl<E: Event + Sync> IntoFuture for WaitFor<E> {
    type Output = Result<Option<E>, ApiError>;
    type IntoFuture = BoxFuture<'static, Self::Output>;

    fn into_future(self) -> Self::IntoFuture {
        let Self { bot, channel, message, mut guard, timeout, filters } = self;
        guard.not_bots = true;
        let (tx, rx) = oneshot::channel::<E>();
        let mut tx = Some(tx);
        bot.state().add_tap(
            E::KIND,
            Box::new(move |json| {
                if tx.as_ref().is_none_or(oneshot::Sender::is_closed) {
                    return true;
                }
                let Ok(event) = E::decode(bot, json) else { return false };
                let scope = event.scope();
                let same_message = message.is_none_or(|id| {
                    serde_json::from_str::<Value>(json)
                        .is_ok_and(|v| v["message_id"] == id.to_string().as_str())
                });
                if scope.channel != Some(channel)
                    || !same_message
                    || !guard.allows(&scope)
                    || !filters.iter().all(|f| f(&event))
                {
                    return false;
                }
                tx.take().is_some_and(|tx| tx.send(event).is_ok())
            }),
        );
        async move {
            bot.ctx()?;
            Ok(until(timeout.map(|t| Instant::now() + t), async { rx.await.ok() }).await)
        }
        .boxed()
    }
}

fn wait_for<E>(bot: Bot, channel: ChannelId, message: Option<crate::MessageId>) -> WaitFor<E> {
    WaitFor { bot, channel, message, guard: Guard::new(), timeout: None, filters: Vec::new() }
}

impl ChannelRef {
    /// このチャンネルの次のメッセージ(bot のものは除く)。
    pub fn wait_message(&self) -> WaitFor<MessageCreate> {
        wait_for(self.bot, self.id, None)
    }
}

impl MessageRef {
    /// このメッセージへの次のリアクション。
    pub fn wait_reaction(&self) -> WaitFor<ReactionAdd> {
        wait_for(self.bot, self.channel_id, Some(self.id))
    }
}

// ───────────── 再起動後も動く操作 ─────────────

pub(crate) type ComponentHandler =
    Arc<dyn Fn(Press, String) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

/// 名前で登録する処理。起動時に [`Component::handle`] し、部品は実行時に組み立てる。
///
/// `custom_id` に名前とキー(ゲームの ID など)を入れるので、再起動後も同じ名前の処理が呼ばれる。
/// 押した人に権利があるかは、処理の中で確かめる。
///
/// ```ignore
/// BOT.component("wolf.kick").handle(|press: Press, game_id: String| async move { /* .. */ });
///
/// let menu = BOT.select("wolf.kick", &game_id).options(&alive, |p| (p.name.clone(), p.id.to_string()))?;
/// ch.send("追放する人を選んでください").components([menu]).await?;
/// ```
#[must_use = ".handle(f) で登録します"]
pub struct Component {
    bot: Bot,
    name: String,
    allow: Allow,
}

/// 使えない人が押したときの返事。
async fn refuse(press: Press) -> anyhow::Result<()> {
    press.reply_private("操作できません").await?;
    Ok(())
}

impl Component {
    fn allow_mut(&mut self) -> &mut Allow {
        &mut self.allow
    }
    allow_setters!();

    /// 第2引数は、部品を作るときに渡したキー。
    pub fn handle<F, Fut, Er>(self, f: F)
    where
        F: Fn(Press, String) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + Send + 'static,
        Er: Into<anyhow::Error>,
    {
        let allow = self.allow;
        let handler: ComponentHandler = Arc::new(move |press, key| {
            if !allow.allows(&press) {
                return refuse(press).boxed();
            }
            let fut = f(press, key);
            async move { fut.await.map_err(Into::into) }.boxed()
        });
        self.bot.state().components.lock().unwrap().insert(self.name, handler);
    }
}

/// 選択肢。文字列なら表示と値が同じ、`(表示, 値)` なら別々。
pub struct SelectOption {
    label: String,
    value: String,
}

impl From<String> for SelectOption {
    fn from(s: String) -> Self {
        Self { label: s.clone(), value: s }
    }
}

impl From<&str> for SelectOption {
    fn from(s: &str) -> Self {
        s.to_string().into()
    }
}

impl<L: Into<String>, V: Into<String>> From<(L, V)> for SelectOption {
    fn from((label, value): (L, V)) -> Self {
        Self { label: label.into(), value: value.into() }
    }
}

/// [`Component`] を呼ぶ選択メニュー。
#[must_use = ".options(..) で部品になります"]
pub struct ComponentSelect {
    bot: Bot,
    name: String,
    key: String,
    range: (usize, usize),
    placeholder: Option<String>,
}

impl ComponentSelect {
    /// 選べる個数(指定しなければ1個)
    pub fn range(mut self, range: RangeInclusive<usize>) -> Self {
        self.range = (*range.start(), *range.end());
        self
    }

    pub fn placeholder(mut self, text: impl Into<String>) -> Self {
        self.placeholder = Some(text.into());
        self
    }

    /// 選ばれた値は `press.values` に入る。25件まで。
    pub fn options<T, C: Into<SelectOption>>(
        self,
        items: &[T],
        choice: impl Fn(&T) -> C,
    ) -> Result<Value, ApiError> {
        if items.is_empty() || items.len() > PAGE {
            return Err(ApiError::Invalid(format!("選択肢は1〜{PAGE}件にしてください: {}件", items.len())));
        }
        let mut seen = BTreeSet::new();
        let mut options = Vec::with_capacity(items.len());
        for item in items {
            let SelectOption { label, value } = choice(item).into();
            if value.is_empty() || value.chars().count() > 100 || !seen.insert(value.clone()) {
                return Err(ApiError::Invalid(format!(
                    "選択肢の値は重複しない1〜100文字にしてください: {value}"
                )));
            }
            let label: String = label.chars().take(100).collect();
            options.push(json!({"label": label, "value": value}));
        }
        let (min, max) = self.range;
        let mut menu = json!({
            "type": 3, "custom_id": component_id(self.bot, &self.name, &self.key, false)?,
            "min_values": min.min(options.len()), "max_values": max.min(options.len()), "options": options,
        });
        if let Some(text) = self.placeholder {
            menu["placeholder"] = json!(text);
        }
        Ok(json!({"type": 1, "components": [menu]}))
    }
}

fn component_id(bot: Bot, name: &str, key: &str, modal: bool) -> Result<String, ApiError> {
    if name.contains(':') {
        return Err(ApiError::Invalid(format!("名前に ':' は使えません: {name}")));
    }
    let flags = if modal { "cm" } else { "c" };
    let id = format!("{}:{flags}:{name}:{key}", bot.ctx()?.name());
    if id.chars().count() > 100 {
        return Err(ApiError::Invalid(format!("名前とキーが長すぎます(custom_id は100文字まで): {id}")));
    }
    Ok(id)
}

// ───────────── 振り分け ─────────────

pub(crate) type PanelHandler =
    Arc<dyn Fn(Press, String) -> Option<BoxFuture<'static, anyhow::Result<()>>> + Send + Sync>;

/// パネル用ボタンの登録。
#[must_use = ".handle(f) で登録します"]
pub struct Panel<T> {
    bot: Bot,
    buttons: Vec<T>,
    allow: Allow,
}

impl<T: PanelButton> Panel<T> {
    fn allow_mut(&mut self) -> &mut Allow {
        &mut self.allow
    }
    allow_setters!();

    pub fn handle<F, Fut, Er>(self, f: F)
    where
        F: Fn(Press, T) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<(), Er>> + Send + 'static,
        Er: Into<anyhow::Error>,
    {
        let (buttons, allow) = (self.buttons, self.allow);
        self.bot.state().panels.lock().unwrap().push(Arc::new(move |press, id| {
            let button = buttons.iter().find(|b| b.id() == id)?.clone();
            if !allow.allows(&press) {
                return Some(refuse(press).boxed());
            }
            let fut = f(press, button);
            Some(async move { fut.await.map_err(Into::into) }.boxed())
        }));
    }
}

impl Bot {
    /// 再起動後も動くボタンや選択メニューの処理。[`Component`] を参照。
    ///
    /// # Panics
    /// 名前に `:` がある場合。
    pub fn component(self, name: impl Into<String>) -> Component {
        let name = name.into();
        assert!(!name.contains(':'), "名前に ':' は使えません: {name}");
        Component { bot: self, name, allow: Allow::default() }
    }

    /// `name` の処理を呼ぶボタン。[`Bot::row`] に入れて送る。
    pub fn button(self, name: &str, key: impl ToString, button: Button) -> Result<Value, ApiError> {
        let id = component_id(self, name, &key.to_string(), button.modal)?;
        Ok(button.json(id))
    }

    /// ボタンを並べる。5個ごとに改行する(1通に25個、5行まで)。
    pub fn row(self, buttons: impl IntoIterator<Item = Value>) -> Value {
        rows(buttons.into_iter().collect()).into()
    }

    /// `name` の処理を呼ぶ選択メニュー。
    pub fn select(self, name: &str, key: impl ToString) -> ComponentSelect {
        ComponentSelect {
            bot: self,
            name: name.to_string(),
            key: key.to_string(),
            range: (1, 1),
            placeholder: None,
        }
    }

    /// パネル用のボタンを登録する。
    pub fn buttons<T: PanelButton>(self, buttons: impl IntoIterator<Item = T>) -> Panel<T> {
        Panel { bot: self, buttons: buttons.into_iter().collect(), allow: Allow::default() }
    }

    /// パネル用のボタンの部品。`ch.send("..").components(BOT.panel(ALL)?)`
    pub fn panel<T: PanelButton>(self, buttons: impl IntoIterator<Item = T>) -> Result<Vec<Value>, ApiError> {
        let service = self.ctx()?.name().to_string();
        let buttons = buttons
            .into_iter()
            .map(|b| {
                let button = b.button();
                let flags = if button.modal { "bm" } else { "b" };
                button.json(format!("{service}:{flags}:{}", b.id()))
            })
            .collect();
        Ok(rows(buttons))
    }

    pub(crate) async fn run_component(self, data: Value, deferred: Deferred) {
        let press = Press::new(self, &data, deferred);
        let mut parts = press.custom_id.splitn(3, ':');
        let (Some(_), Some(flags), Some(rest)) = (parts.next(), parts.next(), parts.next()) else {
            return;
        };

        if flags.starts_with('w') {
            let nonce = rest.split(':').next().unwrap_or_default();
            let waiter =
                self.state().waiters.lock().unwrap().get(nonce).map(|w| (w.tx.clone(), w.allow.clone()));
            let notice = match waiter {
                Some((_, allow)) if !allow.allows(&press) => "操作できません",
                Some((tx, _)) if tx.send((data, deferred)).is_ok() => return,
                _ => "期限切れです",
            };
            let _ = press.reply_private(notice).await;
            return;
        }

        if flags.starts_with('c') {
            let (name, key) = rest.split_once(':').unwrap_or((rest, ""));
            let handler = self.state().components.lock().unwrap().get(name).cloned();
            let Some(handler) = handler else {
                let _ = press.reply_private("この操作は使えません").await;
                return;
            };
            let run = handler(press.clone(), key.to_string());
            self.run_registered(name.to_string(), run, data, deferred).await;
            return;
        }

        let id = rest.to_string();
        let panels = self.state().panels.lock().unwrap().clone();
        let Some(run) = panels.iter().find_map(|p| p(press.clone(), id.clone())) else {
            let _ = press.reply_private("このボタンは使えません").await;
            return;
        };
        self.run_registered(id, run, data, deferred).await;
    }

    /// 登録した処理を実行し、失敗は `on_error` に渡す。
    async fn run_registered(
        self,
        name: String,
        run: BoxFuture<'static, anyhow::Result<()>>,
        data: Value,
        deferred: Deferred,
    ) {
        let error = match tokio::spawn(run).await {
            Ok(Ok(())) => return,
            Ok(Err(e)) => e,
            Err(e) => anyhow::anyhow!("panic: {e}"),
        };
        let cx = Cmd::new(self, data, deferred);
        self.report(HandlerError { name, error, interaction: Some(cx) }).await;
    }
}
