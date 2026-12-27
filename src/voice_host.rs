//! ホスト側の音声処理(songbird)。

use std::{
    collections::HashMap,
    num::NonZeroU64,
    sync::{Arc, Mutex, OnceLock, Weak},
};

use async_trait::async_trait;
use songbird::{
    Call, Event, EventContext, EventHandler, Songbird, TrackEvent,
    input::{File, HttpRequest, Input, YoutubeDl},
    shards::TwilightMap,
    tracks::{PlayMode, TrackHandle},
};
use tokio::sync::oneshot;
use twilight_gateway::{EventTypeFlags, MessageSender};

use crate::{
    ApiError, GuildId,
    voice::{PlayState, Source, TrackInfo, TrackOp, VoiceOp},
    wire::ActionReply,
};

/// 読み込みを待つ時間。
const LOAD: std::time::Duration = std::time::Duration::from_secs(25);

type Tracks = Mutex<HashMap<String, (GuildId, TrackHandle)>>;

#[derive(Default)]
pub(crate) struct VoiceHost {
    songbird: OnceLock<Songbird>,
    tracks: Arc<Tracks>,
    http: reqwest::Client,
}

fn failed(e: impl std::fmt::Display) -> ApiError {
    ApiError::Invalid(format!("音声の操作に失敗: {e}"))
}

fn id(v: u64) -> Result<NonZeroU64, ApiError> {
    NonZeroU64::new(v).ok_or_else(|| ApiError::Invalid("ID が 0 です".into()))
}

/// 曲が終わったら一覧から外す。
struct Forget(Weak<Tracks>, String);

#[async_trait]
impl EventHandler for Forget {
    async fn act(&self, _: &EventContext<'_>) -> Option<Event> {
        if let Some(tracks) = self.0.upgrade() {
            tracks.lock().unwrap().remove(&self.1);
        }
        None
    }
}

struct Ended(Arc<Mutex<Option<oneshot::Sender<()>>>>);

#[async_trait]
impl EventHandler for Ended {
    async fn act(&self, _: &EventContext<'_>) -> Option<Event> {
        if let Some(tx) = self.0.lock().unwrap().take() {
            let _ = tx.send(());
        }
        None
    }
}

/// 音声ファイルそのものを指す URL か。
fn is_audio_file(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    [".mp3", ".wav", ".ogg", ".opus", ".flac", ".m4a", ".aac", ".mp4", ".webm", ".mkv"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

impl VoiceHost {
    /// READY を受けたら呼ぶ。
    pub fn ready(&self, sender: MessageSender, user_id: u64) {
        let Ok(user_id) = id(user_id) else { return };
        let map = Arc::new(TwilightMap::new(HashMap::from([(0, sender)])));
        let _ = self.songbird.set(Songbird::twilight(map, user_id));
    }

    /// VOICE_STATE_UPDATE と VOICE_SERVER_UPDATE を songbird に渡す。
    pub async fn gateway_event(&self, text: &str) {
        let Some(songbird) = self.songbird.get() else { return };
        let flags = EventTypeFlags::VOICE_STATE_UPDATE | EventTypeFlags::VOICE_SERVER_UPDATE;
        match twilight_gateway::parse(text.to_string(), flags) {
            Ok(Some(event)) => songbird.process(&twilight_gateway::Event::from(event)).await,
            Ok(None) => {}
            Err(e) => eprintln!("音声のイベントを読めません: {e}"),
        }
    }

    fn songbird(&self) -> Result<&Songbird, ApiError> {
        self.songbird
            .get()
            .ok_or_else(|| ApiError::Transport("Gateway に接続していません".into()))
    }

    fn call(&self, guild: GuildId) -> Result<Arc<tokio::sync::Mutex<Call>>, ApiError> {
        self.songbird()?
            .get(id(guild.0)?)
            .ok_or_else(|| ApiError::Invalid("ボイスチャンネルに参加していません".into()))
    }

    fn input(&self, source: Source) -> Input {
        match source {
            Source::Bytes(data) => data.into(),
            Source::File(path) => File::new(path).into(),
            Source::Url(url) if is_audio_file(&url) => HttpRequest::new(self.http.clone(), url).into(),
            Source::Url(url) => YoutubeDl::new(self.http.clone(), url).into(),
        }
    }

    pub async fn execute(&self, op: VoiceOp) -> ActionReply {
        let done = || Ok(String::new());
        match op {
            VoiceOp::Join { guild, channel } => {
                self.songbird()?.join(id(guild.0)?, id(channel.0)?).await.map_err(failed)?;
                done()
            }
            VoiceOp::Leave { guild } => {
                self.call(guild)?;
                self.songbird()?.remove(id(guild.0)?).await.map_err(failed)?;
                self.tracks.lock().unwrap().retain(|_, (g, _)| *g != guild);
                done()
            }
            VoiceOp::Mute { guild, mute } => {
                self.call(guild)?.lock().await.mute(mute).await.map_err(failed)?;
                done()
            }
            VoiceOp::Deafen { guild, deaf } => {
                self.call(guild)?.lock().await.deafen(deaf).await.map_err(failed)?;
                done()
            }
            VoiceOp::Play { guild, source, queue } => {
                let call = self.call(guild)?;
                let input = self.input(source);
                let handle = {
                    let mut call = call.lock().await;
                    // 切断されたまま再生すると、いつまでも始まらない
                    if call.current_connection().is_none() {
                        return Err(ApiError::Invalid("ボイスチャンネルに参加していません".into()));
                    }
                    if queue { call.enqueue_input(input).await } else { call.play_input(input) }
                };
                let key = handle.uuid().to_string();
                self.tracks.lock().unwrap().insert(key.clone(), (guild, handle.clone()));
                let forget = Forget(Arc::downgrade(&self.tracks), key.clone());
                if handle.add_event(Event::Track(TrackEvent::End), forget).is_err() {
                    self.tracks.lock().unwrap().remove(&key);
                }
                // 読み込めない場合はここで分かる(待ち行列の曲は順番が来るまで確認しない)
                if !queue {
                    tokio::time::timeout(LOAD, handle.make_playable_async())
                        .await
                        .map_err(|_| ApiError::Timeout)?
                        .map_err(failed)?;
                }
                json(&key)
            }
            VoiceOp::Skip { guild } => {
                self.call(guild)?.lock().await.queue().skip().map_err(failed)?;
                done()
            }
            VoiceOp::Stop { guild } => {
                let call = self.call(guild)?;
                let mut call = call.lock().await;
                call.queue().stop();
                call.stop();
                done()
            }
            VoiceOp::Queue { guild } => {
                let call = self.call(guild)?;
                let queue = call.lock().await.queue().current_queue();
                json(&queue.iter().map(|t| t.uuid().to_string()).collect::<Vec<_>>())
            }
            VoiceOp::Track { id, op } => {
                let handle = self.tracks.lock().unwrap().get(&id).map(|(_, h)| h.clone());
                match (handle, op) {
                    // 終わった曲を待つのはすぐ戻る
                    (None, TrackOp::WaitEnd) => done(),
                    (None, _) => Err(ApiError::Invalid("その曲はもう終わっています".into())),
                    (Some(handle), op) => track(handle, op).await,
                }
            }
        }
    }
}

fn json(value: &impl serde::Serialize) -> ActionReply {
    serde_json::to_string(value).map_err(|e| ApiError::Transport(e.to_string()))
}

async fn track(handle: TrackHandle, op: TrackOp) -> ActionReply {
    match op {
        TrackOp::Pause => handle.pause().map_err(failed)?,
        TrackOp::Resume => handle.play().map_err(failed)?,
        TrackOp::Stop => handle.stop().map_err(failed)?,
        TrackOp::Volume(v) => handle.set_volume(v).map_err(failed)?,
        TrackOp::Seek(position) => {
            handle.seek(position).result_async().await.map_err(failed)?;
        }
        TrackOp::Repeat => handle.enable_loop().map_err(failed)?,
        TrackOp::Info => {
            let state = handle.get_info().await.map_err(failed)?;
            return json(&TrackInfo {
                state: match state.playing {
                    PlayMode::Play => PlayState::Playing,
                    PlayMode::Pause => PlayState::Paused,
                    PlayMode::Stop => PlayState::Stopped,
                    PlayMode::End => PlayState::Ended,
                    _ => PlayState::Errored,
                },
                volume: state.volume,
                position: state.position,
            });
        }
        TrackOp::WaitEnd => {
            let (tx, rx) = oneshot::channel();
            let tx = Arc::new(Mutex::new(Some(tx)));
            let added = handle.add_event(Event::Track(TrackEvent::End), Ended(tx.clone()));
            if added.is_ok() && handle.add_event(Event::Track(TrackEvent::Error), Ended(tx)).is_ok() {
                // 送り手が破棄された場合も終了とみなす
                let _ = rx.await;
            }
        }
    }
    Ok(String::new())
}

#[cfg(test)]
mod tests {
    use songbird::input::codecs::{get_codec_registry, get_probe};

    use super::*;

    /// 16bit モノラル 48kHz の無音。
    fn wav(seconds: u32) -> Vec<u8> {
        let data = seconds * 48_000 * 2;
        let mut out = Vec::new();
        out.extend(b"RIFF");
        out.extend((36 + data).to_le_bytes());
        out.extend(b"WAVEfmt ");
        out.extend(16u32.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(1u16.to_le_bytes());
        out.extend(48_000u32.to_le_bytes());
        out.extend(96_000u32.to_le_bytes());
        out.extend(2u16.to_le_bytes());
        out.extend(16u16.to_le_bytes());
        out.extend(b"data");
        out.extend(data.to_le_bytes());
        out.resize(out.len() + data as usize, 0);
        out
    }

    /// 再生には音声サーバーが必要なので、読み込みまでを確かめる。
    #[tokio::test(flavor = "multi_thread")]
    async fn inputs_are_decodable() {
        let host = VoiceHost::default();
        let load = |source| host.input(source).make_playable_async(get_codec_registry(), get_probe());
        assert!(load(Source::Bytes(wav(1))).await.is_ok());
        let path = std::env::temp_dir().join(format!("nekocord-{}.wav", std::process::id()));
        std::fs::write(&path, wav(1)).unwrap();
        assert!(load(Source::File(path.to_string_lossy().into_owned())).await.is_ok());
        std::fs::remove_file(path).unwrap();
        assert!(load(Source::File("/no/such/file.mp3".into())).await.is_err());
        assert!(load(Source::Bytes(b"not audio".to_vec())).await.is_err());
    }

    #[test]
    fn audio_urls() {
        assert!(is_audio_file("https://example.com/a.MP3?x=1"));
        assert!(!is_audio_file("https://www.youtube.com/watch?v=abc"));
    }
}
