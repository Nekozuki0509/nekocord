//! ボタン、選択メニュー、モーダル。

use serde_json::Value;

use crate::{Bot, wire::Deferred};

impl Bot {
    pub(crate) async fn run_component(self, _data: Value, _deferred: Deferred) {}
}
