//! サービスとホストの間で送る型(postcard)。

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Method {
    Get,
    Post,
    Put,
    Patch,
    Delete,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilePart {
    pub name: String,
    pub data: Vec<u8>,
}

/// Discord の REST API 1回分。パスの `{app}` はホストがアプリ ID に置き換える。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: Method,
    /// 先頭の `/` なし。クエリを含む。
    pub path: String,
    /// JSON
    pub body: Option<String>,
    pub files: Vec<FilePart>,
    /// 添付があるときのフォーム形式。true なら `body` の項目を直接フォームの欄にする
    pub form_fields: bool,
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Action {
    Http(HttpRequest),
    /// Gateway に送る JSON
    Gateway(String),
    Voice(crate::voice::VoiceOp),
}

/// 成功は Discord が返した JSON(空のこともある)。
pub type ActionReply = Result<String, crate::ApiError>;

/// ホストから担当サービスへ渡す操作(interaction)。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InteractionCall {
    pub json: String,
    pub deferred: Deferred,
}

/// ホストが先に返した応答。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Deferred {
    None,
    /// 「考え中」を出した
    Reply {
        private: bool,
    },
    /// 元のメッセージを後で更新する
    Update,
}
