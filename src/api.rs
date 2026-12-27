//! 管理操作。

use crate::{
    Channel, ChannelRef,
    model::Bind,
    req::{Req, model},
    wire::Method,
};

impl ChannelRef {
    pub fn fetch(&self) -> Req<Channel> {
        model(Bind::new(self.bot), Method::Get, format!("channels/{}", self.id))
    }
}
