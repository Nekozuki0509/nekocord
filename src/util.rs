//! 時間、画像などの小さな道具。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::{Engine, engine::general_purpose::STANDARD};

pub fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}
pub fn mins(n: u64) -> Duration {
    Duration::from_secs(n * 60)
}
pub fn hours(n: u64) -> Duration {
    Duration::from_secs(n * 3600)
}
pub fn days(n: u64) -> Duration {
    Duration::from_secs(n * 86400)
}

/// ISO 8601 の日時。`SystemTime` か文字列から作れる。
#[derive(Clone, Debug, serde::Serialize)]
pub struct Timestamp(pub String);

impl From<&str> for Timestamp {
    fn from(s: &str) -> Self {
        Self(s.to_string())
    }
}
impl From<String> for Timestamp {
    fn from(s: String) -> Self {
        Self(s)
    }
}
impl From<SystemTime> for Timestamp {
    fn from(t: SystemTime) -> Self {
        let secs = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
        // days から年月日を求める(グレゴリオ暦)
        let (days, rest) = (secs.div_euclid(86400), secs.rem_euclid(86400));
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = doy - (153 * mp + 2) / 5 + 1;
        let month = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = yoe + era * 400 + i64::from(month <= 2);
        Self(format!(
            "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
            rest / 3600,
            rest % 3600 / 60,
            rest % 60
        ))
    }
}

/// 画像のバイト列を、Discord が受け取る data URI にする。
pub(crate) fn data_uri(image: &[u8]) -> String {
    let mime = match image {
        [0x89, b'P', b'N', b'G', ..] => "image/png",
        [0xff, 0xd8, ..] => "image/jpeg",
        [b'G', b'I', b'F', ..] => "image/gif",
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => "image/webp",
        _ => "application/octet-stream",
    };
    format!("data:{mime};base64,{}", STANDARD.encode(image))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp() {
        let t = UNIX_EPOCH + secs(1_709_164_799);
        assert_eq!(Timestamp::from(t).0, "2024-02-28T23:59:59Z");
    }
}
