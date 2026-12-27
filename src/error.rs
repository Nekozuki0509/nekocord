use std::fmt;

use serde::{Deserialize, Serialize};

/// Discord 操作の失敗。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApiError {
    /// Discord が拒否した。
    Api { status: u16, code: u64, message: String },
    /// 送信前の検証で不正。
    Invalid(String),
    /// 結果が不明(実行された可能性がある)。
    Timeout,
    /// 通信の失敗。
    Transport(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Api { status, code, message } => {
                write!(f, "Discordが拒否しました({status}/{code}): {message}")
            }
            Self::Invalid(s) => write!(f, "不正な指定: {s}"),
            Self::Timeout => f.write_str("時間内に返事がありません(実行された可能性があります)"),
            Self::Transport(s) => write!(f, "通信の失敗: {s}"),
        }
    }
}

impl std::error::Error for ApiError {}

impl From<nekobus::CallError> for ApiError {
    fn from(e: nekobus::CallError) -> Self {
        match e {
            nekobus::CallError::Timeout(_) => Self::Timeout,
            other => Self::Transport(other.to_string()),
        }
    }
}
