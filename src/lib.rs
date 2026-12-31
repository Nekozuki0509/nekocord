//! nekobus の上で動く Discord ライブラリ。
//!
//! 入口は [`Bot::new`]。Discord に接続するプロセスだけが [`Discord::host`] を載せる。

mod api;
mod bot;
mod call;
mod command;
mod error;
mod event;
mod guard;
mod help;
mod host;
mod id;
mod model;
mod module;
mod page;
mod req;
mod report;
mod respond;
mod send;
mod types;
mod ui;
mod util;
pub mod voice;
#[cfg(feature = "voice")]
mod voice_host;
pub mod wire;

pub use api::*;
pub use bot::Bot;
pub use command::{
    ArgType, Autocomplete, Choice, CommandBuilder, CommandHandler, CommandNode, CommandSink, FromArg,
    GroupBuilder, IntoChoice, Mentionable, Type, command, group,
};
pub use error::ApiError;
pub use event::*;
pub use guard::{Guard, Narrow, Narrowed, Scope, Scoped};
pub use host::{Discord, Host};
pub use id::*;
pub use model::*;
pub use page::Paged;
pub use report::ReportTo;
pub use req::{OptStr, Queued, Req};
pub use respond::Cmd;
pub use send::{AllowedMentions, Composes, HookSend, Send as Sending};
pub use twilight_gateway::Intents;
pub use types::*;
pub use ui::*;
pub use util::{Timestamp, days, hours, mins, secs};
pub use voice::{PlayState, Status, Track, TrackInfo, Voice};
pub use wire::Method;

pub use nekobus;
