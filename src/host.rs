//! Discord に接続する部品。トークンを持つのはこのプロセスだけ。

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::StreamExt;
use nekobus::{CallError, Ctx, Module, Report, SERVICE_REPORT, Service};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde::Deserialize;
use serde_json::{Value, json, value::RawValue};
use tokio::sync::{OnceCell, mpsc};
use twilight_gateway::{ConfigBuilder, Intents, Message, MessageSender, Shard, ShardId};
use twilight_http::{
    Client,
    error::ErrorType,
    request::{Form, Method as HttpMethod, RequestBuilder},
};

use crate::{
    ApiError, ChannelId, GuildId, Permissions, RoleId, Scope, UserId,
    bot::{default_host, op, set_host},
    command::{CommandSpec, invoked},
    help::{self, HELP},
    module::Registration,
    report::{Recent, ReportTo},
    respond::EPHEMERAL,
    wire::{Action, ActionReply, Deferred, FilePart, HttpRequest, InteractionCall, Method},
};

pub struct Discord;

impl Discord {
    /// Discord に接続する部品。`service.add(Discord::host(token))`
    pub fn host(token: impl Into<String>) -> Host {
        Host {
            token: token.into(),
            bot: "",
            intents: Intents::all()
                - (Intents::GUILD_MEMBERS | Intents::GUILD_PRESENCES | Intents::MESSAGE_CONTENT),
            api_proxy: None,
            gateway_url: None,
            reports: None,
        }
    }
}

pub struct Host {
    token: String,
    bot: &'static str,
    intents: Intents,
    api_proxy: Option<String>,
    gateway_url: Option<String>,
    reports: Option<ReportTo>,
}

impl Host {
    /// 2つ目以降のbot。[`Bot::named`](crate::Bot::named) に対応する。
    pub fn named(mut self, name: &'static str) -> Self {
        self.bot = name;
        self
    }

    /// 既定で受け取らない、特権 Intent を足す(Developer Portal でも有効にする)。
    ///
    /// `GUILD_MEMBERS` はメンバーの出入り、`GUILD_PRESENCES` はプレゼンス、`MESSAGE_CONTENT` は本文。
    /// それ以外は最初から受け取る。
    pub fn intents(mut self, intents: Intents) -> Self {
        self.intents |= intents;
        self
    }

    /// 全サービスの警告、エラー、`ctx.notify` を、このチャンネルに投稿する。
    ///
    /// ```no_run
    /// # use nekocord::{Discord, ReportTo};
    /// Discord::host("token").report_to(ReportTo::channel(1u64).user(2u64).role(3u64));
    /// ```
    pub fn report_to(mut self, to: ReportTo) -> Self {
        self.reports = Some(to);
        self
    }

    /// REST API の接続先を差し替える(テストやプロキシ用。`host:port`、HTTP)。
    pub fn api_proxy(mut self, address: impl Into<String>) -> Self {
        self.api_proxy = Some(address.into());
        self
    }

    /// Gateway の接続先を差し替える(テスト用)。
    pub fn gateway_url(mut self, url: impl Into<String>) -> Self {
        self.gateway_url = Some(url.into());
        self
    }
}

struct Shared {
    bot: &'static str,
    http: Client,
    app_id: OnceCell<u64>,
    regs: Mutex<HashMap<String, Registration>>,
    /// 取りこぼせないイベントとして流す (topic, 中身)。受け手がいなければ NATS が捨てる
    durable: mpsc::UnboundedSender<(String, String)>,
    sender: Mutex<Option<MessageSender>>,
    presence: Mutex<Option<Value>>,
    #[cfg(feature = "voice")]
    voice: crate::voice_host::VoiceHost,
    /// 登録済みの内容(同じなら送り直さない)
    uploaded: tokio::sync::Mutex<HashMap<(String, Option<GuildId>), String>>,
    /// Discord が付けたコマンドの ID
    ids: Mutex<HashMap<(String, Option<GuildId>), String>>,
}

impl Module for Host {
    fn install(self, service: &mut Service) {
        let bot = self.bot;
        set_host(bot, service.name());

        let mut builder = Client::builder().token(self.token.clone()).timeout(Duration::from_secs(30));
        if let Some(proxy) = &self.api_proxy {
            builder = builder.proxy(proxy.clone(), true).ratelimiter(None);
        }
        let (durable, mut kept) = mpsc::unbounded_channel::<(String, String)>();
        let shared = Arc::new(Shared {
            bot,
            http: builder.build(),
            app_id: OnceCell::new(),
            regs: Mutex::default(),
            durable,
            sender: Mutex::new(None),
            presence: Mutex::new(None),
            #[cfg(feature = "voice")]
            voice: Default::default(),
            uploaded: Default::default(),
            ids: Default::default(),
        });

        let s = shared.clone();
        service.handle(&op(bot, "action"), move |_, action: Action| {
            let s = s.clone();
            async move {
                let reply: ActionReply = s.execute(action).await;
                Ok(reply)
            }
        });
        let s = shared.clone();
        service.handle_job(&op(bot, "job"), move |_, action: Action| {
            let s = s.clone();
            async move {
                match s.execute(action).await {
                    Ok(_) => Ok(()),
                    // 通信の失敗だけ再試行する(他は繰り返すと二重実行になる)
                    Err(e @ ApiError::Transport(_)) => Err(e.into()),
                    Err(e) => {
                        tracing::error!("queued の操作に失敗: {e}");
                        Ok(())
                    }
                }
            }
        });
        let s = shared.clone();
        service.handle(&op(bot, "register"), move |_, registration: Registration| {
            let s = s.clone();
            async move { Ok(s.register(registration).await.map_err(|e| e.to_string())) }
        });
        let s = shared.clone();
        service.spawn(move |_| async move {
            s.register_help().await;
            Ok(())
        });
        // 専用プロセスの場合は queued の順番を保つ(他の名前なら、使う側で `ordered_jobs` を呼ぶ)
        if service.name() == default_host(bot) {
            service.ordered_jobs();
        }

        if let Some(to) = self.reports {
            let s = shared.clone();
            let recent = Arc::new(Recent::default());
            service.on_durable_event(SERVICE_REPORT, move |_, report: Report| {
                let (s, recent, to) = (s.clone(), recent.clone(), to.clone());
                async move {
                    if !recent.is_new(&report) {
                        return Ok(());
                    }
                    let path = format!("channels/{}/messages", to.channel);
                    match s.call(Method::Post, path, Some(to.message(&report))).await {
                        Ok(_) => Ok(()),
                        Err(e @ (ApiError::Transport(_) | ApiError::Timeout)) => {
                            recent.forget(&report);
                            Err(e.into())
                        }
                        // 繰り返しても直らない。知らせると、また失敗する
                        Err(e) => {
                            eprintln!("管理者への知らせを投稿できません: {e}\n{report:?}");
                            Ok(())
                        }
                    }
                }
            });
        }

        // 保存の確認を待つ間も、イベントの受信は止めない
        service.spawn(move |ctx| async move {
            while let Some((topic, data)) = kept.recv().await {
                if let Err(e) = ctx.emit_durable(&topic, &data).await {
                    tracing::warn!("イベント {topic} を保存できません: {e}");
                }
            }
            Ok(())
        });

        let (token, intents, gateway_url) = (self.token, self.intents, self.gateway_url);
        service.spawn(move |ctx| async move {
            let mut config = ConfigBuilder::new(token, intents);
            if let Some(url) = gateway_url {
                config = config.proxy_url(url);
            }
            let mut shard = Shard::with_config(ShardId::ONE, config.build());
            *shared.sender.lock().unwrap() = Some(shard.sender());
            while let Some(item) = shard.next().await {
                match item {
                    Ok(Message::Text(text)) => shared.clone().receive(&ctx, &text).await,
                    Ok(Message::Close(frame)) => tracing::info!("Gateway が切断されました: {frame:?}"),
                    Err(e) => tracing::warn!("Gateway の受信に失敗: {e}"),
                }
            }
            anyhow::bail!("Gateway への接続が終了しました(トークンと特権 Intent を確認してください)")
        });
    }
}

#[derive(Deserialize)]
struct Envelope<'a> {
    op: u8,
    t: Option<String>,
    #[serde(borrow)]
    d: Option<&'a RawValue>,
}

fn method(m: Method) -> HttpMethod {
    match m {
        Method::Get => HttpMethod::Get,
        Method::Post => HttpMethod::Post,
        Method::Put => HttpMethod::Put,
        Method::Patch => HttpMethod::Patch,
        Method::Delete => HttpMethod::Delete,
    }
}

fn form(body: Option<&Value>, files: &[FilePart], fields: bool) -> Result<Form, ApiError> {
    let mut form = Form::new();
    if let Some(body) = body {
        if fields {
            let Value::Object(map) = body else {
                return Err(ApiError::Invalid("フォームの本文はオブジェクトにしてください".into()));
            };
            for (key, value) in map.clone() {
                let text = match value {
                    Value::String(s) => s,
                    other => other.to_string(),
                };
                form = form.part(key.as_bytes(), text.as_bytes());
            }
        } else {
            form = form.json_part(b"payload_json", body.to_string().as_bytes());
        }
    }
    for (i, file) in files.iter().enumerate() {
        let name = file.name.replace(['"', '\r', '\n'], "_");
        let field = if fields { "file".to_string() } else { format!("files[{i}]") };
        form = form.file_part(field.as_bytes(), name.as_bytes(), &file.data);
    }
    Ok(form)
}

fn http_error(e: twilight_http::Error) -> ApiError {
    match e.kind() {
        ErrorType::Response { status, body, .. } => {
            let value: Value = serde_json::from_slice(body).unwrap_or_default();
            let mut message = value["message"].as_str().unwrap_or_default().to_string();
            if !value["errors"].is_null() {
                message = format!("{message} {}", value["errors"]);
            }
            ApiError::Api { status: status.get(), code: value["code"].as_u64().unwrap_or(0), message }
        }
        ErrorType::Unauthorized => {
            ApiError::Api { status: 401, code: 0, message: "トークンが無効です".into() }
        }
        ErrorType::RequestTimedOut => ApiError::Timeout,
        _ => ApiError::Transport(e.to_string()),
    }
}

impl Shared {
    async fn raw(&self, request: HttpRequest) -> ActionReply {
        let mut builder = RequestBuilder::raw(method(request.method), request.path);
        if !request.files.is_empty() {
            builder = builder.form(form(request.body.as_ref(), &request.files, request.form_fields)?);
        } else if let Some(body) = request.body {
            builder = builder.body(body.to_string().into_bytes());
        }
        if let Some(reason) = &request.reason {
            let encoded = utf8_percent_encode(reason, NON_ALPHANUMERIC).to_string();
            let value = encoded.parse().map_err(|_| ApiError::Invalid("reason".into()))?;
            let name = "x-audit-log-reason".parse().map_err(|_| ApiError::Invalid("reason".into()))?;
            builder = builder.headers([(name, value)].into_iter());
        }
        let request = builder.build().map_err(http_error)?;
        let response = self.http.request::<()>(request).await.map_err(http_error)?;
        let bytes = response.bytes().await.map_err(|e| ApiError::Transport(e.to_string()))?;
        String::from_utf8(bytes).map_err(|e| ApiError::Transport(e.to_string()))
    }

    async fn call(&self, method: Method, path: String, body: Option<Value>) -> ActionReply {
        self.raw(HttpRequest { method, path, body, files: Vec::new(), form_fields: false, reason: None })
            .await
    }

    async fn app_id(&self) -> Result<u64, ApiError> {
        self.app_id
            .get_or_try_init(|| async {
                let json = self.call(Method::Get, "oauth2/applications/@me".into(), None).await?;
                let value: Value = crate::req::parse_json(&json)?;
                value["id"]
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| ApiError::Transport("アプリの情報を取得できません".into()))
            })
            .await
            .copied()
    }

    async fn execute(&self, action: Action) -> ActionReply {
        match action {
            Action::Http(mut request) => {
                if request.path.contains("{app}") {
                    let id = self.app_id().await?.to_string();
                    request.path = request.path.replace("{app}", &id);
                }
                self.raw(request).await
            }
            Action::Gateway(payload) => {
                let payload = self.merge_presence(payload)?;
                self.send_gateway(payload)?;
                Ok(String::new())
            }
            #[cfg(feature = "voice")]
            Action::Voice(op) => self.voice.execute(op).await,
            #[cfg(not(feature = "voice"))]
            Action::Voice(_) => Err(ApiError::Invalid("ホストが voice 機能なしでビルドされています".into())),
        }
    }

    fn send_gateway(&self, payload: String) -> Result<(), ApiError> {
        self.sender
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| ApiError::Transport("Gateway に接続していません".into()))?
            .send(payload)
            .map_err(|e| ApiError::Transport(e.to_string()))
    }

    /// 状態表示は全部の項目を送る必要があるので、前の内容と合わせる。
    fn merge_presence(&self, payload: String) -> Result<String, ApiError> {
        let mut value: Value = crate::req::parse_json(&payload)?;
        if value["op"] != 3 {
            return Ok(payload);
        }
        let mut presence = self.presence.lock().unwrap();
        let merged = presence.get_or_insert_with(
            || json!({"since": null, "activities": [], "status": "online", "afk": false}),
        );
        if let (Some(merged), Some(new)) = (merged.as_object_mut(), value["d"].as_object()) {
            merged.extend(new.clone());
        }
        value["d"] = merged.clone();
        Ok(value.to_string())
    }

    /// 接続し直した場合に備えて、状態表示を送り直し、音声の準備をする。
    fn on_ready(&self, data: &str) {
        let presence = self.presence.lock().unwrap().clone();
        if let Some(d) = presence
            && let Err(e) = self.send_gateway(json!({"op": 3, "d": d}).to_string())
        {
            tracing::warn!("状態表示を送れません: {e}");
        }
        #[cfg(feature = "voice")]
        {
            let data: Value = serde_json::from_str(data).unwrap_or_default();
            let user = data["user"]["id"].as_str().and_then(|s| s.parse().ok());
            let sender = self.sender.lock().unwrap().clone();
            if let (Some(user), Some(sender)) = (user, sender) {
                self.voice.ready(sender, user);
            }
        }
        #[cfg(not(feature = "voice"))]
        let _ = data;
    }

    async fn register(&self, registration: Registration) -> Result<(), ApiError> {
        let service = registration.service.clone();
        let commands = registration.commands.clone();
        if service == HELP && !commands.is_empty() {
            return Err(ApiError::Invalid(format!("/{HELP} は自動で作られるので、サービス名には使えません")));
        }
        self.regs.lock().unwrap().insert(service.clone(), registration);
        if commands.is_empty() {
            return Ok(());
        }

        let mut scopes: BTreeMap<Option<GuildId>, Vec<CommandSpec>> = BTreeMap::new();
        for command in commands {
            scopes.entry(command.guild).or_default().push(command);
        }
        let app = self.app_id().await?;
        for (guild, commands) in scopes {
            let body = command_body(&service, &commands)?;
            let text = body.to_string();
            let mut uploaded = self.uploaded.lock().await;
            if uploaded.get(&(service.clone(), guild)) == Some(&text) {
                continue;
            }
            let path = match guild {
                Some(g) => format!("applications/{app}/guilds/{g}/commands"),
                None => format!("applications/{app}/commands"),
            };
            // 同じ名前のコマンドだけを作成か上書きする
            let reply = self.call(Method::Post, path, Some(body)).await?;
            let id = serde_json::from_str::<Value>(&reply).ok().and_then(|v| Some(v["id"].as_str()?.to_string()));
            if let Some(id) = id {
                self.ids.lock().unwrap().insert((service.clone(), guild), id);
            }
            uploaded.insert((service.clone(), guild), text);
        }
        Ok(())
    }

    async fn register_help(&self) {
        loop {
            let result = async {
                let app = self.app_id().await?;
                self.call(Method::Post, format!("applications/{app}/commands"), Some(help::body())).await
            };
            match result.await {
                Ok(_) => return,
                Err(e @ (ApiError::Transport(_) | ApiError::Timeout)) => {
                    tracing::warn!("/{HELP} の登録をやり直します: {e}");
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                Err(e) => return tracing::error!("/{HELP} の登録に失敗: {e}"),
            }
        }
    }

    /// `/help` に載せるコマンド。`usable` なら、実行した人がその場で使えるものだけ。
    fn help_entries(&self, data: &Value, usable: bool) -> Vec<help::Entry> {
        let guild = data["guild_id"].as_str().and_then(|s| s.parse().ok()).map(GuildId);
        let ids = self.ids.lock().unwrap();
        let regs: BTreeMap<_, _> =
            self.regs.lock().unwrap().iter().map(|(name, r)| (name.clone(), r.commands.clone())).collect();
        let mut entries = Vec::new();
        for (service, mut commands) in regs {
            // 直下のものを先に、同じグループは続けて出す
            commands.sort_by_key(|c| c.group.as_ref().map(|(name, _)| name.clone()));
            for spec in commands {
                if spec.guild.is_some() && spec.guild != guild || usable && rejection(&spec, data).is_some() {
                    continue;
                }
                let id = ids.get(&(service.clone(), spec.guild)).cloned();
                entries.push(help::Entry { service: service.clone(), spec, id });
            }
        }
        entries
    }

    async fn help(&self, data: &Value, query: &str, public: bool, callback: String) -> Result<(), ApiError> {
        let mut messages = help::messages(self.help_entries(data, !public), query, public).into_iter();
        let first = json!({"type": 4, "data": messages.next()});
        self.call(Method::Post, callback, Some(first)).await?;
        let app = data["application_id"].as_str().unwrap_or_default();
        let token = data["token"].as_str().unwrap_or_default();
        for message in messages {
            self.call(Method::Post, format!("webhooks/{app}/{token}"), Some(message)).await?;
        }
        Ok(())
    }

    async fn help_command(&self, data: &Value, callback: String) -> Result<(), ApiError> {
        let option = |name: &str| {
            data["data"]["options"].as_array().and_then(|o| o.iter().find(|o| o["name"] == name)).map(|o| &o["value"])
        };
        let query = option("command").and_then(Value::as_str).unwrap_or_default();
        if data["type"] == 4 {
            let body = json!({"type": 8, "data": help::choices(&self.help_entries(data, true), query)});
            return self.call(Method::Post, callback, Some(body)).await.map(drop);
        }
        let public = option("public").and_then(Value::as_bool).unwrap_or(false);
        let have = data["member"]["permissions"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0);
        if public && !Permissions(have).contains(Permissions::ADMINISTRATOR) {
            let text = "public は管理者だけが使えます";
            let body = json!({"type": 4, "data": {"content": text, "flags": EPHEMERAL}});
            return self.call(Method::Post, callback, Some(body)).await.map(drop);
        }
        self.help(data, query, public, callback).await
    }

    fn spec(&self, service: &str, path: &str) -> Option<CommandSpec> {
        self.regs.lock().unwrap().get(service)?.commands.iter().find(|c| c.path() == path).cloned()
    }

    /// 登録内容を聞いて覚える。Discord への送り直しは裏で行う(3秒以内に返事が要るため)。
    async fn ask_registration(self: &Arc<Self>, ctx: &Ctx, service: &str) -> Result<(), CallError> {
        let registration: Registration = ctx
            .call_timeout(service, &op(self.bot, "registration"), &(), Duration::from_millis(1500))
            .await?;
        self.regs.lock().unwrap().insert(service.to_string(), registration.clone());
        let shared = self.clone();
        tokio::spawn(async move {
            if let Err(e) = shared.register(registration).await {
                tracing::warn!("コマンドの登録に失敗: {e}");
            }
        });
        Ok(())
    }

    async fn receive(self: Arc<Self>, ctx: &Ctx, text: &str) {
        let Ok(envelope) = serde_json::from_str::<Envelope>(text) else { return };
        let (0, Some(kind), Some(data)) = (envelope.op, envelope.t, envelope.d) else { return };
        let data = data.get().to_string();

        if kind == "READY" {
            self.on_ready(&data);
        }
        #[cfg(feature = "voice")]
        if kind == "VOICE_STATE_UPDATE" || kind == "VOICE_SERVER_UPDATE" {
            self.voice.gateway_event(text).await;
        }

        if kind == "INTERACTION_CREATE" {
            let shared = self.clone();
            let ctx = ctx.clone();
            let data = data.clone();
            tokio::spawn(async move {
                if let Err(e) = shared.interaction(&ctx, data).await {
                    tracing::warn!("interaction の処理に失敗: {e}");
                }
            });
        }

        let topic = op(self.bot, &format!("ev.{kind}"));
        match ctx.emit(&topic, &data).await {
            Ok(()) => _ = self.durable.send((topic, data)),
            Err(e) => tracing::warn!("イベント {kind} を配れません: {e}"),
        }
    }

    async fn interaction(self: &Arc<Self>, ctx: &Ctx, json: String) -> Result<(), ApiError> {
        let data: Value = crate::req::parse_json(&json)?;
        let id = data["id"].as_str().unwrap_or_default().to_string();
        let token = data["token"].as_str().unwrap_or_default().to_string();
        let callback = format!("interactions/{id}/{token}/callback");
        let notice = |text: &str| json!({"type": 4, "data": {"content": text, "flags": EPHEMERAL}});

        match data["type"].as_u64() {
            Some(2 | 4) if data["data"]["name"] == HELP => self.help_command(&data, callback).await,
            // コマンド
            Some(2) => {
                let service = data["data"]["name"].as_str().unwrap_or_default().to_string();
                let (path, _) = invoked(&data);
                let spec = match self.spec(&service, &path) {
                    Some(spec) => spec,
                    // 登録が届いていないだけかもしれないので、本人に聞く
                    None => {
                        let missing = match self.ask_registration(ctx, &service).await {
                            Ok(()) => "このコマンドは使えません",
                            Err(e) => {
                                tracing::warn!("{service} の登録内容を聞けません: {e}");
                                "停止中です"
                            }
                        };
                        let Some(spec) = self.spec(&service, &path) else {
                            self.call(Method::Post, callback, Some(notice(missing))).await?;
                            return Ok(());
                        };
                        spec
                    }
                };
                if let Some(text) = rejection(&spec, &data) {
                    self.call(Method::Post, callback, Some(notice(text))).await?;
                    return Ok(());
                }
                let deferred = if spec.no_defer {
                    Deferred::None
                } else {
                    let flags = if spec.private { EPHEMERAL } else { 0 };
                    let body = json!({"type": 5, "data": {"flags": flags}});
                    self.call(Method::Post, callback.clone(), Some(body)).await?;
                    Deferred::Reply { private: spec.private }
                };
                self.forward(ctx, &service, json, deferred, &data, &callback).await
            }
            // ボタン、選択メニュー、モーダル: custom_id は `サービス名:種類:…`
            Some(kind @ (3 | 5)) => {
                let custom = data["data"]["custom_id"].as_str().unwrap_or_default();
                let mut parts = custom.splitn(3, ':');
                let (Some(service), Some(flags), Some(_)) = (parts.next(), parts.next(), parts.next()) else {
                    return Ok(());
                };
                if service == HELP {
                    let query = custom.splitn(3, ':').nth(2).unwrap_or_default();
                    return self.help(&data, query, false, callback).await;
                }
                let service = service.to_string();
                let deferred = if kind == 3 && flags.ends_with('m') {
                    Deferred::None
                } else if kind == 3 || data["message"].is_object() {
                    self.call(Method::Post, callback.clone(), Some(json!({"type": 6}))).await?;
                    Deferred::Update
                } else {
                    self.call(Method::Post, callback.clone(), Some(json!({"type": 5}))).await?;
                    Deferred::Reply { private: false }
                };
                self.forward(ctx, &service, json, deferred, &data, &callback).await
            }
            // 入力補完
            Some(4) => {
                let service = data["data"]["name"].as_str().unwrap_or_default().to_string();
                let choices: Vec<(String, Value)> = ctx
                    .call_timeout(&service, &op(self.bot, "autocomplete"), &json, Duration::from_millis(2500))
                    .await
                    .unwrap_or_default();
                let choices: Vec<Value> =
                    choices.into_iter().map(|(name, value)| json!({"name": name, "value": value})).collect();
                let body = json!({"type": 8, "data": {"choices": choices}});
                self.call(Method::Post, callback, Some(body)).await.map(drop)
            }
            _ => Ok(()),
        }
    }

    async fn forward(
        &self,
        ctx: &Ctx,
        service: &str,
        json: String,
        deferred: Deferred,
        data: &Value,
        callback: &str,
    ) -> Result<(), ApiError> {
        let call = InteractionCall { json, deferred };
        let result: Result<(), _> =
            ctx.call_timeout(service, &op(self.bot, "interaction"), &call, Duration::from_secs(3)).await;
        let Err(e) = result else { return Ok(()) };
        tracing::warn!("{service} に届きません: {e}");
        let app = data["application_id"].as_str().unwrap_or_default();
        let token = data["token"].as_str().unwrap_or_default();
        let followup = format!("webhooks/{app}/{token}");
        let body = json!({"content": "停止中です", "flags": EPHEMERAL});
        match deferred {
            Deferred::None => {
                let body = json!({"type": 4, "data": body});
                self.call(Method::Post, callback.to_string(), Some(body)).await
            }
            Deferred::Reply { .. } => {
                self.call(Method::Patch, format!("{followup}/messages/@original"), Some(body)).await
            }
            Deferred::Update => self.call(Method::Post, followup, Some(body)).await,
        }
        .map(drop)
    }
}

/// コマンドを使えない場合の理由。
fn rejection(spec: &CommandSpec, data: &Value) -> Option<&'static str> {
    let id = |v: &Value| v.as_str().and_then(|s| s.parse::<u64>().ok());
    let member = &data["member"];
    let in_guild = member.is_object();
    if !in_guild && !spec.allow_dm {
        return Some("サーバー内で使ってください");
    }
    if let Some(needed) = spec.permission
        && in_guild
    {
        let have = Permissions(id(&member["permissions"]).unwrap_or(0));
        if !have.contains(Permissions::ADMINISTRATOR) && !have.contains(Permissions(needed)) {
            return Some("権限がありません");
        }
    }
    let user = if in_guild { &member["user"] } else { &data["user"] };
    let scope = Scope {
        user: id(&user["id"]).map(UserId),
        roles: member["roles"]
            .as_array()
            .map(|a| a.iter().filter_map(&id).map(RoleId).collect())
            .unwrap_or_default(),
        channel: id(&data["channel_id"]).map(ChannelId),
        category: id(&data["channel"]["parent_id"]).map(ChannelId),
        is_bot: false,
    };
    (!spec.guard.allows(&scope) || !spec.group_guard.allows(&scope)).then_some("このコマンドは使えません")
}

/// `/サービス名` の下にサブコマンドを並べる。
fn command_body(service: &str, commands: &[CommandSpec]) -> Result<Value, ApiError> {
    let mut options: Vec<Value> = Vec::new();
    for c in commands {
        let args: Value = crate::req::parse_json(&c.options)?;
        let command = json!({"type": 1, "name": c.name, "description": c.description, "options": args});
        let Some((name, description)) = &c.group else {
            options.push(command);
            continue;
        };
        let known = options.iter_mut().find(|o| o["type"] == 2 && o["name"] == name.as_str());
        match known.and_then(|o| o["options"].as_array_mut()) {
            Some(list) => list.push(command),
            None => options
                .push(json!({"type": 2, "name": name, "description": description, "options": [command]})),
        }
    }
    // Discord の権限設定はコマンド全体にしか付かないので、全部に必要な権限だけを付ける
    let permission = commands
        .iter()
        .map(|c| c.permission)
        .collect::<Option<Vec<_>>>()
        .map(|all| all.into_iter().fold(u64::MAX, |a, b| a & b))
        .filter(|p| *p != 0);
    let dm = commands.iter().any(|c| c.allow_dm);
    Ok(json!({
        "type": 1,
        "name": service,
        "description": format!("{service} のコマンド"),
        "options": options,
        "default_member_permissions": permission.map(|p| p.to_string()),
        "contexts": if dm { vec![0, 1] } else { vec![0] },
    }))
}
