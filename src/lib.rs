//! nekobus の上で動く Discord ライブラリ。
//!
//! 入口は [`BOT`]。Discord に接続するプロセスだけが [`Discord::host`] を載せる。

mod api;
mod bot;
mod command;
mod error;
mod event;
mod guard;
mod host;
mod id;
mod model;
mod module;
mod req;
mod respond;
mod send;
mod ui;
pub mod voice;
pub mod wire;

pub use bot::{BOT, Bot};
pub use command::{
    ArgType, Autocomplete, Choice, CommandBuilder, CommandHandler, FromArg, IntoChoice,
    Mentionable, Type,
};
pub use error::ApiError;
pub use event::*;
pub use guard::{Guard, Scope};
pub use host::{Discord, Host};
pub use id::*;
pub use model::*;
pub use req::{OptStr, Queued, Req};
pub use respond::Cmd;
pub use send::{AllowedMentions, Send as Sending};
pub use twilight_gateway::Intents;
pub use ui::*;

pub use nekobus;
