//! ホストが自動で作る `/help`。どのサービスのコマンドも載る。

use serde_json::{Value, json};

use crate::{Guard, Permissions, command::CommandSpec, respond::EPHEMERAL};

/// コマンド名。ボタンの宛先にも使うので、この名前のサービスは作れない。
pub(crate) const HELP: &str = "help";
/// 1つの埋め込みに入れる文字数(Discord の上限は 4096)
const PAGE: usize = 3800;

pub(crate) struct Entry {
    pub service: String,
    pub spec: CommandSpec,
    /// 登録したときに Discord が付けた ID。押せる形で書くのに使う
    pub id: Option<String>,
}

impl Entry {
    /// `bank admin reset`
    fn path(&self) -> String {
        format!("{} {}", self.service, self.spec.path())
    }

    /// このコマンドが入っているグループ。`bank admin`
    fn section(&self) -> String {
        match &self.spec.group {
            Some((group, _)) => format!("{} {group}", self.service),
            None => self.service.clone(),
        }
    }

    fn mention(&self) -> String {
        match &self.id {
            Some(id) => format!("</{}:{id}>", self.path()),
            None => format!("`/{}`", self.path()),
        }
    }
}

pub(crate) fn body() -> Value {
    json!({
        "type": 1,
        "name": HELP,
        "description": "使えるコマンドの一覧",
        "options": [
            {
                "type": 3, "name": "command", "required": false, "autocomplete": true,
                "description": "調べるコマンドかグループ(例: bank create)",
            },
            {
                "type": 5, "name": "public", "required": false,
                "description": "全員に見える形で、全部のコマンドと権限を出す(管理者のみ)",
            },
        ],
        "contexts": [0, 1],
    })
}

/// `/bank  Create` → `bank create`
fn normalize(query: &str) -> String {
    query.trim().trim_start_matches('/').split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// 指定したコマンドか、それより下にあるものだけを残す。
fn under(path: &str, query: &str) -> bool {
    path.strip_prefix(query).is_some_and(|rest| query.is_empty() || rest.is_empty() || rest.starts_with(' '))
}

/// 返すメッセージ。長ければ分ける。`public` なら、使う条件と、自分の分を見るボタンも付ける。
pub(crate) fn messages(mut entries: Vec<Entry>, query: &str, public: bool) -> Vec<Value> {
    let flags = if public { 0 } else { EPHEMERAL };
    let query = normalize(query);
    entries.retain(|e| under(&e.path(), &query));
    if entries.is_empty() {
        let text = if query.is_empty() {
            "使えるコマンドがありません".to_string()
        } else {
            format!("`/{}` に当てはまる、使えるコマンドがありません", query.replace('`', ""))
        };
        return vec![json!({"content": text, "flags": EPHEMERAL, "allowed_mentions": {"parse": []}})];
    }

    let (title, pages) = match &entries[..] {
        [one] if one.path() == query => (format!("/{query}"), vec![detail(one)]),
        _ if query.is_empty() => ("コマンド一覧".to_string(), list(&entries, public)),
        _ => (format!("/{query} のコマンド"), list(&entries, public)),
    };
    let last = pages.len() - 1;
    let mut messages: Vec<Value> = pages
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            let mut embed = json!({"description": text});
            if i == 0 {
                embed["title"] = json!(title);
            }
            json!({"embeds": [embed], "flags": flags})
        })
        .collect();
    if public {
        let id = format!("{HELP}:n:{query}");
        // 入りきらなければ、絞り込まずに出す
        let id = if id.chars().count() <= 100 { id } else { format!("{HELP}:n:") };
        messages[last]["components"] = json!([{"type": 1, "components": [
            {"type": 2, "style": 2, "label": "自分が使えるコマンドを見る", "custom_id": id},
        ]}]);
    }
    messages
}

fn list(entries: &[Entry], conditions: bool) -> Vec<String> {
    let mut pages = vec![String::new()];
    let mut section = None;
    for entry in entries {
        let mut text = String::new();
        if section.as_ref() != Some(&entry.section()) {
            section = Some(entry.section());
            text += &format!("\n**{}**", entry.section());
            if let Some((_, description)) = &entry.spec.group {
                text += &format!(" {description}");
            }
            text += "\n";
        }
        text += &format!("{} {}", entry.mention(), entry.spec.description);
        let needed = requirements(&entry.spec);
        if conditions && !needed.is_empty() {
            text += &format!("\n　🔒 {}", needed.join("、"));
        }
        text += "\n";
        let page = pages.last_mut().unwrap();
        if !page.is_empty() && page.chars().count() + text.chars().count() > PAGE {
            pages.push(text);
        } else {
            *page += &text;
        }
    }
    pages
}

fn detail(entry: &Entry) -> String {
    let mut text = format!("{}\n{}", entry.mention(), entry.spec.description);
    let args: Vec<Value> = serde_json::from_str(&entry.spec.options).unwrap_or_default();
    if !args.is_empty() {
        text += "\n\n**引数**";
    }
    for arg in &args {
        let optional = if arg["required"] == true { "" } else { "(省略可)" };
        let of = |key: &str| arg[key].as_str().unwrap_or_default().to_string();
        text += &format!("\n`{}` {}{optional}", of("name"), of("description"));
    }
    let needed = requirements(&entry.spec);
    if !needed.is_empty() {
        text += &format!("\n\n**使う条件**\n{}", needed.join("\n"));
    }
    text
}

/// 使うのに必要な権限と、付いている制限。
fn requirements(spec: &CommandSpec) -> Vec<String> {
    let mut all = Vec::new();
    let names = Permissions(spec.permission.unwrap_or(0)).labels();
    if !names.is_empty() {
        all.push(format!("権限: {}", names.join(" と ")));
    }
    for guard in [&spec.guard, &spec.group_guard] {
        let Guard { users, roles, channels, categories, not_users, not_roles, not_channels, not_categories, .. } =
            guard;
        let who = |users: &[crate::UserId], roles: &[crate::RoleId]| {
            let roles = roles.iter().map(|r| format!("<@&{}>", r.0));
            roles.chain(users.iter().map(|u| format!("<@{}>", u.0))).collect::<Vec<_>>().join(" ")
        };
        let place = |a: &[crate::ChannelId], b: &[crate::ChannelId]| {
            a.iter().chain(b).map(|c| format!("<#{}>", c.0)).collect::<Vec<_>>().join(" ")
        };
        for (label, text) in [
            ("使える人", who(users, roles)),
            ("使えない人", who(not_users, not_roles)),
            ("使える場所", place(channels, categories)),
            ("使えない場所", place(not_channels, not_categories)),
        ] {
            let text = format!("{label}: {text}");
            if !text.ends_with(": ") && !all.contains(&text) {
                all.push(text);
            }
        }
    }
    all
}

/// 入力中の候補。途中のグループも選べる。
pub(crate) fn choices(entries: &[Entry], typed: &str) -> Value {
    let typed = normalize(typed);
    let mut found: Vec<(String, String)> = Vec::new();
    for entry in entries {
        let group = entry.spec.group.as_ref().map(|(_, d)| d.clone()).unwrap_or_default();
        for (path, description) in [
            (entry.service.clone(), String::new()),
            (entry.section(), group),
            (entry.path(), entry.spec.description.clone()),
        ] {
            if path.contains(&typed) && !found.iter().any(|(p, _)| *p == path) {
                found.push((path, description));
            }
        }
    }
    let choices: Vec<Value> = found
        .into_iter()
        .take(25)
        .map(|(path, description)| {
            let name = if description.is_empty() { path.clone() } else { format!("{path} - {description}") };
            json!({"name": name.chars().take(100).collect::<String>(), "value": path})
        })
        .collect();
    json!({"choices": choices})
}
