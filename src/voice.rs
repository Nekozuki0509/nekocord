//! 音声と Gateway の操作。
//!
//! 音声の接続と再生はホストで行う。受信した音声は転送しない。

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Bot, ChannelId, GuildId, GuildRef, UserId,
    req::{Custom, Req, parse_json},
    wire::Method,
};

/// 再生が終わるまで待つ場合の上限(`.timeout()` で変更できる)。
const WAIT_END: Duration = Duration::from_secs(24 * 3600);
const PLAY: Duration = Duration::from_secs(30);

// ───────────── ホストに送る型 ─────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum VoiceOp {
    Join { guild: GuildId, channel: ChannelId },
    Leave { guild: GuildId },
    Mute { guild: GuildId, mute: bool },
    Deafen { guild: GuildId, deaf: bool },
    Play { guild: GuildId, source: Source, queue: bool },
    Skip { guild: GuildId },
    Stop { guild: GuildId },
    Queue { guild: GuildId },
    Track { id: String, op: TrackOp },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Source {
    Bytes(Vec<u8>),
    Url(String),
    /// ホストのマシンにあるファイル
    File(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TrackOp {
    Pause,
    Resume,
    Stop,
    Volume(f32),
    Seek(Duration),
    Repeat,
    Info,
    WaitEnd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlayState {
    Playing,
    Paused,
    Stopped,
    Ended,
    Errored,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct TrackInfo {
    pub state: PlayState,
    pub volume: f32,
    pub position: Duration,
}

// ───────────── 呼び出し側 ─────────────

fn voice<T: 'static>(bot: Bot, op: VoiceOp, parse: crate::req::Parse<T>) -> Req<T> {
    let mut req = Req::with(bot, Method::Post, "", parse);
    req.custom = Some(Custom::Voice(op));
    req
}

fn unit(bot: Bot, op: VoiceOp) -> Req<()> {
    voice(bot, op, Box::new(|_| Ok(())))
}

/// サーバーの音声接続。`guild.voice()`
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Voice {
    bot: Bot,
    guild: GuildId,
}

/// 再生中または待機中の音声。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    bot: Bot,
    pub id: String,
}

impl GuildRef {
    pub fn voice(&self) -> Voice {
        Voice { bot: self.bot, guild: self.id }
    }
}

impl Voice {
    pub fn join(&self, channel: impl Into<ChannelId>) -> Req<()> {
        unit(self.bot, VoiceOp::Join { guild: self.guild, channel: channel.into() })
    }
    pub fn leave(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Leave { guild: self.guild })
    }
    pub fn mute(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Mute { guild: self.guild, mute: true })
    }
    pub fn unmute(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Mute { guild: self.guild, mute: false })
    }
    pub fn deafen(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Deafen { guild: self.guild, deaf: true })
    }
    pub fn undeafen(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Deafen { guild: self.guild, deaf: false })
    }

    fn start(&self, source: Source, queue: bool) -> Req<Track> {
        let bot = self.bot;
        voice(
            bot,
            VoiceOp::Play { guild: self.guild, source, queue },
            Box::new(move |json| Ok(Track { bot, id: parse_json(json)? })),
        )
        .timeout(PLAY)
    }
    /// 音声データを再生する。NATS 経由では 1MB まで。
    pub fn play_bytes(&self, data: impl Into<Vec<u8>>) -> Req<Track> {
        self.start(Source::Bytes(data.into()), false)
    }
    /// 音声ファイルの URL か、yt-dlp が扱えるページ(ホストに yt-dlp が必要)。
    pub fn play_url(&self, url: impl Into<String>) -> Req<Track> {
        self.start(Source::Url(url.into()), false)
    }
    /// ホストのマシンにあるファイルを再生する。
    pub fn play_file(&self, path: impl Into<String>) -> Req<Track> {
        self.start(Source::File(path.into()), false)
    }
    pub fn enqueue_bytes(&self, data: impl Into<Vec<u8>>) -> Req<Track> {
        self.start(Source::Bytes(data.into()), true)
    }
    pub fn enqueue_url(&self, url: impl Into<String>) -> Req<Track> {
        self.start(Source::Url(url.into()), true)
    }
    pub fn enqueue_file(&self, path: impl Into<String>) -> Req<Track> {
        self.start(Source::File(path.into()), true)
    }

    /// 待ち行列の次の曲へ。
    pub fn skip(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Skip { guild: self.guild })
    }
    /// すべて止めて、待ち行列も空にする。
    pub fn stop(&self) -> Req<()> {
        unit(self.bot, VoiceOp::Stop { guild: self.guild })
    }
    /// 待ち行列(先頭が再生中)。
    pub fn queue(&self) -> Req<Vec<Track>> {
        let bot = self.bot;
        voice(
            bot,
            VoiceOp::Queue { guild: self.guild },
            Box::new(move |json| {
                let ids: Vec<String> = parse_json(json)?;
                Ok(ids.into_iter().map(|id| Track { bot, id }).collect())
            }),
        )
    }
}

impl Track {
    fn op(&self, op: TrackOp) -> Req<()> {
        unit(self.bot, VoiceOp::Track { id: self.id.clone(), op })
    }
    pub fn pause(&self) -> Req<()> {
        self.op(TrackOp::Pause)
    }
    pub fn resume(&self) -> Req<()> {
        self.op(TrackOp::Resume)
    }
    pub fn stop(&self) -> Req<()> {
        self.op(TrackOp::Stop)
    }
    /// 1.0 が元の音量。
    pub fn set_volume(&self, volume: f32) -> Req<()> {
        self.op(TrackOp::Volume(volume))
    }
    pub fn seek(&self, position: Duration) -> Req<()> {
        self.op(TrackOp::Seek(position))
    }
    /// 止めるまで繰り返す。
    pub fn repeat(&self) -> Req<()> {
        self.op(TrackOp::Repeat)
    }
    pub fn info(&self) -> Req<TrackInfo> {
        voice(self.bot, VoiceOp::Track { id: self.id.clone(), op: TrackOp::Info }, Box::new(parse_json))
    }
    /// 再生が終わる(止められる)まで待つ。
    pub fn wait_end(&self) -> Req<()> {
        self.op(TrackOp::WaitEnd).timeout(WAIT_END)
    }
}

// ───────────── Gateway の操作 ─────────────

/// bot の状態表示。
#[derive(Debug, Clone, Copy)]
pub enum Status {
    Online,
    Idle,
    Dnd,
    Invisible,
}

fn gateway<K>(bot: Bot, op: u8) -> Req<(), K> {
    let mut req = Req::with(bot, Method::Post, "", Box::new(|_| Ok(())));
    req.custom = Some(Custom::Gateway(op));
    req
}

const PRESENCE: u8 = 3;
const REQUEST_MEMBERS: u8 = 8;

impl Bot {
    pub fn set_status(self, status: Status) -> Req<()> {
        let status = match status {
            Status::Online => "online",
            Status::Idle => "idle",
            Status::Dnd => "dnd",
            Status::Invisible => "invisible",
        };
        gateway(self, PRESENCE).set("status", status)
    }
    pub fn set_online(self) -> Req<()> {
        self.set_status(Status::Online)
    }
    pub fn set_idle(self) -> Req<()> {
        self.set_status(Status::Idle)
    }
    pub fn set_dnd(self) -> Req<()> {
        self.set_status(Status::Dnd)
    }
    pub fn set_invisible(self) -> Req<()> {
        self.set_status(Status::Invisible)
    }
    /// 「〇〇 をプレイ中」。`None` で消す。
    pub fn set_playing(self, name: impl crate::OptStr) -> Req<()> {
        let activities: Vec<Value> =
            name.opt().into_iter().map(|name| json!({"name": name, "type": 0})).collect();
        gateway(self, PRESENCE).set("activities", activities)
    }
}

/// メンバー一覧を Gateway で要求する目印。
pub struct RequestMembers;

impl GuildRef {
    /// 結果は `GuildMembersChunk` イベントで届く。全員の場合は `.members()` が必要。
    pub fn request_members(&self) -> Req<(), RequestMembers> {
        gateway(self.bot, REQUEST_MEMBERS).set("guild_id", self.id).set("query", "").set("limit", 0)
    }
}

impl Req<(), RequestMembers> {
    /// 名前の先頭が一致するメンバー。
    pub fn query(self, query: &str) -> Self {
        self.set("query", query)
    }
    pub fn limit(self, limit: u16) -> Self {
        self.set("limit", limit)
    }
    /// ID で指定する。
    pub fn users<I: Into<UserId>>(mut self, ids: impl IntoIterator<Item = I>) -> Self {
        self.body.remove("query");
        self.body.remove("limit");
        self.set("user_ids", ids.into_iter().map(Into::into).collect::<Vec<UserId>>())
    }
    pub fn presences(self) -> Self {
        self.set("presences", true)
    }
}
