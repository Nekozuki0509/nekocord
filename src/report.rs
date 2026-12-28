//! 警告やエラーを、管理者のチャンネルに投稿する。

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use nekobus::{Report, Severity};
use serde_json::{Value, json};

use crate::{ChannelId, RoleId, UserId};

/// 投稿先とメンションする相手。[`Host::report_to`](crate::Host::report_to) に渡す。
#[derive(Debug, Clone)]
pub struct ReportTo {
    pub(crate) channel: ChannelId,
    users: Vec<UserId>,
    roles: Vec<RoleId>,
}

/// 送る側が10分間まとめているので、それより少し短くする。
const SAME: Duration = Duration::from_secs(9 * 60);
/// 本文の長さ。全体の上限は2000文字で、メンションと見出しの分を残す。
const BODY: usize = 1500;

impl ReportTo {
    pub fn channel(channel: impl Into<ChannelId>) -> Self {
        Self { channel: channel.into(), users: Vec::new(), roles: Vec::new() }
    }

    /// メンションするユーザー。何人でも足せる。
    pub fn user(mut self, user: impl Into<UserId>) -> Self {
        self.users.push(user.into());
        self
    }

    /// メンションするロール。いくつでも足せる。
    pub fn role(mut self, role: impl Into<RoleId>) -> Self {
        self.roles.push(role.into());
        self
    }

    pub(crate) fn message(&self, report: &Report) -> Value {
        let users = self.users.iter().map(|u| format!("<@{u}>"));
        let mentions: Vec<_> = users.chain(self.roles.iter().map(|r| format!("<@&{r}>"))).collect();
        let kind = match report.severity {
            Severity::Error => "🔴 エラー",
            Severity::Warning => "🟡 警告",
            Severity::Info => "🔵 お知らせ",
        };
        let mut text: String = report.text.chars().take(BODY).collect();
        if text.len() < report.text.len() {
            text.push_str("…(続きはログ)");
        }
        // コードブロックを途中で閉じさせない
        let text = text.replace("```", "`\u{200b}``");
        let repeated = match report.repeated {
            0 => String::new(),
            n => format!(" (同じ内容がほかに {n} 件)"),
        };
        let content = format!(
            "{} {kind} **{}** <t:{}:T>{repeated}\n```\n{text}\n```",
            mentions.join(" "),
            report.service,
            report.at
        );
        // 本文に @everyone などが混ざっていても、指定した相手だけに届く
        json!({"content": content.trim_start(), "allowed_mentions": {"users": self.users, "roles": self.roles}})
    }
}

/// 再起動を繰り返すサービスから、同じ内容が何度も届くのを防ぐ。
#[derive(Default)]
pub(crate) struct Recent(Mutex<HashMap<(String, String), Instant>>);

impl Recent {
    pub fn is_new(&self, report: &Report) -> bool {
        // 数をまとめて伝える分と、明示的なお知らせは省かない
        if report.repeated > 0 || report.severity == Severity::Info {
            return true;
        }
        let mut recent = self.0.lock().unwrap();
        recent.retain(|_, at| at.elapsed() < SAME);
        recent.insert((report.service.clone(), report.text.clone()), Instant::now()).is_none()
    }

    pub fn forget(&self, report: &Report) {
        self.0.lock().unwrap().remove(&(report.service.clone(), report.text.clone()));
    }
}
