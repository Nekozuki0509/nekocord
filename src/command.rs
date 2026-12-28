//! スラッシュコマンドの定義と引数。

use std::{collections::BTreeMap, ops::RangeInclusive, sync::Arc};

use futures::{FutureExt, future::BoxFuture};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Attachment, Bot, Channel, ChannelId, ChannelKind, Cmd, GuildId, Member, Permissions, Role, RoleId, User,
    UserId,
    guard::{Guard, guard_setters},
    model::{Bind, Model},
};

/// 入力補完の状況。
#[derive(Clone)]
pub struct Autocomplete {
    pub bot: Bot,
    pub user: User,
    pub member: Option<Member>,
    pub guild_id: Option<GuildId>,
    pub channel_id: ChannelId,
    pub(crate) options: Vec<Value>,
    pub(crate) input: String,
}

impl Autocomplete {
    /// 今入力中の文字。
    pub fn input(&self) -> &str {
        &self.input
    }

    /// 他の引数の、今の値。
    pub fn arg(&self, name: &str) -> Option<String> {
        let value = &self.options.iter().find(|o| o["name"] == name)?["value"];
        match value {
            Value::String(s) => Some(s.clone()),
            Value::Null => None,
            other => Some(other.to_string()),
        }
    }
}

/// 候補1件。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Choice<T = String> {
    pub name: String,
    pub value: T,
}

impl Choice<String> {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self { name: name.into(), value: value.into() }
    }
}
impl From<&str> for Choice<String> {
    fn from(s: &str) -> Self {
        Self::new(s, s)
    }
}
impl From<String> for Choice<String> {
    fn from(s: String) -> Self {
        Self::new(s.clone(), s)
    }
}

type AutoFn =
    Arc<dyn Fn(Autocomplete) -> BoxFuture<'static, anyhow::Result<Vec<(String, Value)>>> + Send + Sync>;

/// 引数の型と条件。`Type::STRING.optional()` のように使う。
#[derive(Clone)]
pub struct ArgType {
    pub(crate) kind: u8,
    pub(crate) required: bool,
    range: Option<(f64, f64)>,
    choices: Vec<(String, Value)>,
    kinds: Vec<ChannelKind>,
    pub(crate) autocomplete: Option<AutoFn>,
}

/// 引数の型。
pub struct Type;

impl Type {
    pub const STRING: ArgType = ArgType::new(3);
    pub const INTEGER: ArgType = ArgType::new(4);
    pub const BOOLEAN: ArgType = ArgType::new(5);
    pub const USER: ArgType = ArgType::new(6);
    pub const MEMBER: ArgType = ArgType::new(6);
    pub const CHANNEL: ArgType = ArgType::new(7);
    pub const ROLE: ArgType = ArgType::new(8);
    pub const MENTIONABLE: ArgType = ArgType::new(9);
    pub const NUMBER: ArgType = ArgType::new(10);
    pub const ATTACHMENT: ArgType = ArgType::new(11);
}

pub trait IntoChoice {
    fn choice(self) -> (String, Value);
}
impl IntoChoice for &str {
    fn choice(self) -> (String, Value) {
        (self.to_string(), json!(self))
    }
}
impl IntoChoice for i32 {
    fn choice(self) -> (String, Value) {
        (self.to_string(), json!(self))
    }
}
impl<V: Serialize> IntoChoice for (&str, V) {
    fn choice(self) -> (String, Value) {
        (self.0.to_string(), json!(self.1))
    }
}

impl ArgType {
    const fn new(kind: u8) -> Self {
        Self { kind, required: true, range: None, choices: Vec::new(), kinds: Vec::new(), autocomplete: None }
    }

    pub fn optional(mut self) -> Self {
        self.required = false;
        self
    }

    /// 数値は値の範囲、文字列は長さの範囲。
    pub fn range<N: Into<f64> + Copy>(mut self, range: RangeInclusive<N>) -> Self {
        self.range = Some(((*range.start()).into(), (*range.end()).into()));
        self
    }

    pub fn choices<C: IntoChoice>(mut self, choices: impl IntoIterator<Item = C>) -> Self {
        self.choices = choices.into_iter().map(IntoChoice::choice).collect();
        self
    }

    pub fn include_kinds(mut self, kinds: impl IntoIterator<Item = ChannelKind>) -> Self {
        self.kinds = kinds.into_iter().collect();
        self
    }

    /// 入力中の候補を返す。25件を超える分は切り捨てる。
    pub fn autocomplete<F, Fut, T, V>(mut self, f: F) -> Self
    where
        F: Fn(Autocomplete) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<Vec<T>>> + Send + 'static,
        T: Into<Choice<V>>,
        V: Serialize + Send,
    {
        self.autocomplete = Some(Arc::new(move |ac| {
            let fut = f(ac);
            async move {
                Ok(fut
                    .await?
                    .into_iter()
                    .take(25)
                    .map(|c| {
                        let c: Choice<V> = c.into();
                        (c.name, json!(c.value))
                    })
                    .collect())
            }
            .boxed()
        }));
        self
    }

    pub(crate) fn json(&self, name: &str, description: &str) -> Value {
        let mut option = json!({
            "type": self.kind, "name": name, "description": description, "required": self.required,
        });
        if let Some((min, max)) = self.range {
            match self.kind {
                3 => {
                    option["min_length"] = json!(min as u64);
                    option["max_length"] = json!(max as u64);
                }
                4 => {
                    option["min_value"] = json!(min as i64);
                    option["max_value"] = json!(max as i64);
                }
                _ => {
                    option["min_value"] = json!(min);
                    option["max_value"] = json!(max);
                }
            }
        }
        if !self.choices.is_empty() {
            option["choices"] = self.choices.iter().map(|(n, v)| json!({"name": n, "value": v})).collect();
        }
        if !self.kinds.is_empty() {
            option["channel_types"] = self.kinds.iter().map(|k| u8::from(*k)).collect::<Vec<_>>().into();
        }
        if self.autocomplete.is_some() {
            option["autocomplete"] = json!(true);
        }
        option
    }
}

/// ハンドラの引数にできる型。
pub trait FromArg: Sized + Send {
    const OPTIONAL: bool = false;
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self>;
}

fn required(value: Option<&Value>) -> anyhow::Result<&Value> {
    value.ok_or_else(|| anyhow::anyhow!("引数がありません"))
}

fn id(value: Option<&Value>) -> anyhow::Result<u64> {
    required(value)?.as_str().and_then(|s| s.parse().ok()).ok_or_else(|| anyhow::anyhow!("IDではありません"))
}

fn resolved<T: serde::de::DeserializeOwned + Model>(cx: &Cmd, table: &str, id: u64) -> anyhow::Result<T> {
    let value = cx.data["data"]["resolved"][table][id.to_string()].clone();
    let mut model: T = serde_json::from_value(value)?;
    model.bind(Bind { bot: cx.bot, guild: cx.guild_id });
    Ok(model)
}

macro_rules! from_json {
    ($($ty:ty => $get:ident),+) => {$(
        impl FromArg for $ty {
            fn from_arg(value: Option<&Value>, _: &Cmd) -> anyhow::Result<Self> {
                required(value)?.$get().map(Into::into).ok_or_else(|| anyhow::anyhow!("型が違います"))
            }
        }
    )+};
}
from_json!(String => as_str, i64 => as_i64, f64 => as_f64, bool => as_bool);

impl FromArg for UserId {
    fn from_arg(value: Option<&Value>, _: &Cmd) -> anyhow::Result<Self> {
        id(value).map(UserId)
    }
}
impl FromArg for ChannelId {
    fn from_arg(value: Option<&Value>, _: &Cmd) -> anyhow::Result<Self> {
        id(value).map(ChannelId)
    }
}
impl FromArg for RoleId {
    fn from_arg(value: Option<&Value>, _: &Cmd) -> anyhow::Result<Self> {
        id(value).map(RoleId)
    }
}
impl FromArg for User {
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        resolved(cx, "users", id(value)?)
    }
}
impl FromArg for Member {
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        let id = id(value)?;
        // resolved の member には user が入らない
        let user: User = resolved(cx, "users", id)?;
        let mut data = cx.data["data"]["resolved"]["members"][id.to_string()].clone();
        anyhow::ensure!(data.is_object(), "サーバーのメンバーではありません");
        data["user"] = serde_json::to_value(&user)?;
        let mut member: Member = serde_json::from_value(data)?;
        member.bind(Bind { bot: cx.bot, guild: cx.guild_id });
        Ok(member)
    }
}
impl FromArg for Channel {
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        resolved(cx, "channels", id(value)?)
    }
}
impl FromArg for Role {
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        resolved(cx, "roles", id(value)?)
    }
}
impl FromArg for Attachment {
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        resolved(cx, "attachments", id(value)?)
    }
}

/// ユーザーかロール。
#[derive(Clone, Debug)]
pub enum Mentionable {
    User(User),
    Role(Role),
}
impl FromArg for Mentionable {
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        let id = id(value)?;
        match resolved(cx, "roles", id) {
            Ok(role) => Ok(Self::Role(role)),
            Err(_) => resolved(cx, "users", id).map(Self::User),
        }
    }
}

impl<T: FromArg> FromArg for Option<T> {
    const OPTIONAL: bool = true;
    fn from_arg(value: Option<&Value>, cx: &Cmd) -> anyhow::Result<Self> {
        value.map(|v| T::from_arg(Some(v), cx)).transpose()
    }
}

pub trait CommandHandler<Args>: Send + Sync + 'static {
    /// 引数ごとの「省略可能か」
    fn optional() -> Vec<bool>;
    fn call(&self, cx: Cmd, values: Vec<Option<Value>>) -> BoxFuture<'static, anyhow::Result<()>>;
}

macro_rules! handler {
    ($($A:ident),*) => {
        impl<F, Fut, Er, $($A,)*> CommandHandler<($($A,)*)> for F
        where
            F: Fn(Cmd, $($A),*) -> Fut + Send + Sync + 'static,
            Fut: Future<Output = Result<(), Er>> + Send + 'static,
            Er: Into<anyhow::Error>,
            $($A: FromArg + 'static,)*
        {
            fn optional() -> Vec<bool> {
                vec![$($A::OPTIONAL),*]
            }

            #[allow(non_snake_case, unused_mut, unused_variables)]
            fn call(&self, cx: Cmd, values: Vec<Option<Value>>) -> BoxFuture<'static, anyhow::Result<()>> {
                let mut values = values.into_iter();
                $(
                    let $A = match $A::from_arg(values.next().flatten().as_ref(), &cx) {
                        Ok(v) => v,
                        Err(e) => return futures::future::ready(Err(e)).boxed(),
                    };
                )*
                let fut = self(cx, $($A),*);
                async move { fut.await.map_err(Into::into) }.boxed()
            }
        }
    };
}
handler!();
handler!(A);
handler!(A, B);
handler!(A, B, C);
handler!(A, B, C, D);
handler!(A, B, C, D, E);
handler!(A, B, C, D, E, G);
handler!(A, B, C, D, E, G, H);
handler!(A, B, C, D, E, G, H, I);

/// ホストに登録するコマンドの情報。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CommandSpec {
    pub name: String,
    /// サブコマンドのまとまり(名前と説明)
    #[serde(default)]
    pub group: Option<(String, String)>,
    pub description: String,
    /// 引数の JSON 配列
    pub options: String,
    pub permission: Option<u64>,
    pub private: bool,
    pub no_defer: bool,
    pub allow_dm: bool,
    pub guild: Option<GuildId>,
    pub guard: Guard,
    /// グループに付けた制限。`guard` とは別に、両方を満たす必要がある
    #[serde(default)]
    pub group_guard: Guard,
}

impl CommandSpec {
    /// サービス名より後の部分。`admin reset` など。
    pub(crate) fn path(&self) -> String {
        match &self.group {
            Some((group, _)) => format!("{group} {}", self.name),
            None => self.name.clone(),
        }
    }
}

/// 実行されたコマンドの [`CommandSpec::path`] と、引数が入っている部分。
pub(crate) fn invoked(data: &Value) -> (String, &Value) {
    let first = &data["data"]["options"][0];
    let name = |v: &Value| v["name"].as_str().unwrap_or_default().to_string();
    if first["type"] == 2 {
        let sub = &first["options"][0];
        (format!("{} {}", name(first), name(sub)), sub)
    } else {
        (name(first), first)
    }
}

type Check = Arc<dyn Fn(Cmd) -> Result<(), String> + Send + Sync>;
type Run = Arc<dyn Fn(Cmd, Vec<Option<Value>>) -> BoxFuture<'static, anyhow::Result<()>> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct CommandDef {
    pub spec: CommandSpec,
    pub args: Vec<(String, ArgType)>,
    pub checks: Vec<Check>,
    pub run: Run,
}

/// 定義したコマンドの行き先。
pub trait CommandSink {
    type Out;
    #[doc(hidden)]
    fn finish(self, node: CommandNode) -> Self::Out;
}

/// [`Bot::command`]: その場で登録する。
impl CommandSink for Bot {
    type Out = ();
    fn finish(self, node: CommandNode) {
        self.commands([node]);
    }
}

/// [`command`]: [`Bot::commands`] や [`GroupBuilder::commands`] に渡す。
#[doc(hidden)]
pub struct Detached;
impl CommandSink for Detached {
    type Out = CommandNode;
    fn finish(self, node: CommandNode) -> CommandNode {
        node
    }
}

/// 定義済みのコマンド、またはグループ。
#[derive(Clone)]
#[must_use = "bot.commands([..]) に渡して登録します"]
pub struct CommandNode(Vec<CommandDef>);

#[must_use = ".handle(f) で完成します"]
pub struct CommandBuilder<S = Detached> {
    sink: S,
    spec: CommandSpec,
    args: Vec<(String, String, ArgType)>,
    checks: Vec<Check>,
}

fn valid_name(name: &str) -> bool {
    (1..=32).contains(&name.chars().count())
        && name.chars().all(|c| c == '-' || c == '_' || (c.is_alphanumeric() && !c.is_uppercase()))
}

fn builder<S>(sink: S, name: &str, description: &str) -> CommandBuilder<S> {
    assert!(valid_name(name), "コマンド名は小文字で32文字以内: {name}");
    CommandBuilder {
        sink,
        spec: CommandSpec {
            name: name.to_string(),
            group: None,
            description: description.to_string(),
            options: String::new(),
            permission: None,
            private: false,
            no_defer: false,
            allow_dm: false,
            guild: None,
            guard: Guard::new(),
            group_guard: Guard::new(),
        },
        args: Vec::new(),
        checks: Vec::new(),
    }
}

/// [`Bot::commands`] に渡すコマンドを定義する。
pub fn command(name: &str, description: &str) -> CommandBuilder {
    builder(Detached, name, description)
}

/// [`Bot::commands`] に渡す、コマンドのまとまりを定義する。中のコマンドは `/サービス名 name コマンド名` になる。
///
/// ここに付けた制限は、中のコマンドすべてに効く。
pub fn group(name: &str, description: &str) -> GroupBuilder {
    assert!(valid_name(name), "グループ名は小文字で32文字以内: {name}");
    GroupBuilder {
        name: name.to_string(),
        description: description.to_string(),
        permission: None,
        guard: Guard::new(),
        checks: Vec::new(),
    }
}

impl Bot {
    /// コマンドを1つ登録する。`/サービス名 name` になる。
    pub fn command(self, name: &str, description: &str) -> CommandBuilder<Bot> {
        builder(self, name, description)
    }

    /// コマンドをまとめて登録する。
    ///
    /// ```ignore
    /// bot.commands([
    ///     command("join", "参加する").handle(join),               // /svc join
    ///     group("dic", "辞書関係").commands([
    ///         command("show", "一覧").handle(dic_show),           // /svc dic show
    ///         command("add", "登録")                              // /svc dic add
    ///             .arg("word", Type::STRING, "単語")
    ///             .handle(dic_add),
    ///     ]),
    /// ]);
    /// ```
    pub fn commands(self, nodes: impl IntoIterator<Item = CommandNode>) {
        self.assert_open();
        let state = self.state();
        let mut commands = state.commands.lock().unwrap();
        for def in nodes.into_iter().flat_map(|node| node.0) {
            add(&mut commands, def);
        }
    }
}

/// 名前の重なりと数を確かめて足す。
fn add(commands: &mut Vec<CommandDef>, def: CommandDef) {
    let path = def.spec.path();
    assert!(commands.iter().all(|c| c.spec.path() != path), "コマンドが重複: {path}");
    commands.push(def);

    // 直下に並ぶもの(コマンドとグループ)と、グループの中は、それぞれ25個まで
    let mut top: BTreeMap<&str, Option<usize>> = BTreeMap::new();
    for spec in commands.iter().map(|c| &c.spec) {
        let (name, grouped) = match &spec.group {
            Some((group, _)) => (group.as_str(), true),
            None => (spec.name.as_str(), false),
        };
        let count = top.entry(name).or_insert(grouped.then_some(0));
        assert!(count.is_some() == grouped, "コマンドとグループに同じ名前は使えません: {name}");
        if let Some(n) = count {
            *n += 1;
            assert!(*n <= 25, "コマンドは1グループ25個まで: {name}");
        }
    }
    assert!(top.len() <= 25, "コマンドとグループは、サービス名の直下に合わせて25個まで");
}

/// [`group`] を参照。
#[must_use = ".commands([..]) で完成します"]
pub struct GroupBuilder {
    name: String,
    description: String,
    permission: Option<Permissions>,
    guard: Guard,
    checks: Vec<Check>,
}

impl GroupBuilder {
    fn guard_mut(&mut self) -> &mut Guard {
        &mut self.guard
    }
    guard_setters!();

    pub fn guard(mut self, guard: &Guard) -> Self {
        self.guard.merge(guard);
        self
    }

    /// 実行に必要な権限。
    pub fn permission(mut self, permission: Permissions) -> Self {
        self.permission = Some(permission);
        self
    }

    /// サービス側で判定する条件。`Err` の文は本人にだけ見える。
    pub fn check(mut self, f: impl Fn(Cmd) -> Result<(), String> + Send + Sync + 'static) -> Self {
        self.checks.push(Arc::new(f));
        self
    }

    /// サービス側で判定する条件。断る理由を伝えるなら [`GroupBuilder::check`] を使う。
    pub fn filter(self, f: impl Fn(&Cmd) -> bool + Send + Sync + 'static) -> Self {
        self.check(refuse_unless(f))
    }

    pub fn commands(self, nodes: impl IntoIterator<Item = CommandNode>) -> CommandNode {
        let mut defs: Vec<CommandDef> = nodes.into_iter().flat_map(|node| node.0).collect();
        for def in &mut defs {
            assert!(def.spec.group.is_none(), "グループの中にグループは置けません: {}", self.name);
            def.spec.group = Some((self.name.clone(), self.description.clone()));
            def.spec.group_guard = self.guard.clone();
            def.spec.permission = match (self.permission, def.spec.permission) {
                (Some(a), b) => Some(a.0 | b.unwrap_or(0)),
                (None, b) => b,
            };
            def.checks.splice(0..0, self.checks.iter().cloned());
        }
        CommandNode(defs)
    }
}

fn refuse_unless(
    f: impl Fn(&Cmd) -> bool + Send + Sync + 'static,
) -> impl Fn(Cmd) -> Result<(), String> + Send + Sync + 'static {
    move |cx| if f(&cx) { Ok(()) } else { Err("このコマンドは使えません".into()) }
}

impl<S: CommandSink> CommandBuilder<S> {
    fn guard_mut(&mut self) -> &mut Guard {
        &mut self.spec.guard
    }
    guard_setters!();

    pub fn arg(mut self, name: &str, ty: ArgType, description: &str) -> Self {
        assert!(valid_name(name), "引数名は小文字で32文字以内: {name}");
        assert!(
            !ty.required || self.args.iter().all(|(_, _, t)| t.required),
            "必須の引数は省略可能な引数より前に置く: {name}"
        );
        self.args.push((name.to_string(), description.to_string(), ty));
        self
    }

    /// 実行に必要な権限。
    pub fn permission(mut self, permission: Permissions) -> Self {
        self.spec.permission = Some(permission.0);
        self
    }

    pub fn guard(mut self, guard: &Guard) -> Self {
        self.spec.guard.merge(guard);
        self
    }

    /// サービス側で判定する条件。`Err` の文は本人にだけ見える。
    pub fn check(mut self, f: impl Fn(Cmd) -> Result<(), String> + Send + Sync + 'static) -> Self {
        self.checks.push(Arc::new(f));
        self
    }

    /// サービス側で判定する条件。断る理由を伝えるなら [`CommandBuilder::check`] を使う。
    pub fn filter(self, f: impl Fn(&Cmd) -> bool + Send + Sync + 'static) -> Self {
        self.check(refuse_unless(f))
    }

    /// 応答を本人にだけ見せる。
    pub fn private(mut self) -> Self {
        self.spec.private = true;
        self
    }

    /// 「考え中」を出さない(モーダルを開くコマンドに付ける)。
    pub fn no_defer(mut self) -> Self {
        self.spec.no_defer = true;
        self
    }

    /// 指定のサーバーだけに登録する。
    pub fn guild(mut self, guild: impl Into<GuildId>) -> Self {
        self.spec.guild = Some(guild.into());
        self
    }

    pub fn allow_dm(mut self) -> Self {
        self.spec.allow_dm = true;
        self
    }

    pub fn handle<Args, H: CommandHandler<Args>>(mut self, handler: H) -> S::Out {
        let name = &self.spec.name;
        let optional = H::optional();
        assert!(
            optional.len() == self.args.len(),
            "{name}: ハンドラの引数は{}個、定義は{}個",
            optional.len(),
            self.args.len()
        );
        for (is_option, (arg, _, ty)) in optional.iter().zip(&self.args) {
            assert!(*is_option != ty.required, "{name}.{arg}: 省略可能な引数だけを Option で受ける");
        }
        self.spec.options =
            Value::Array(self.args.iter().map(|(n, d, t)| t.json(n, d)).collect()).to_string();

        let handler = Arc::new(handler);
        self.sink.finish(CommandNode(vec![CommandDef {
            spec: self.spec,
            args: self.args.into_iter().map(|(n, _, t)| (n, t)).collect(),
            checks: self.checks,
            run: Arc::new(move |cx, values| handler.call(cx, values)),
        }]))
    }
}
