//! テスト用の偽 Discord(REST と Gateway)。
#![allow(dead_code)]

use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

use futures::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::{broadcast, mpsc},
    time::timeout,
};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: String,
    pub body: String,
}

impl Request {
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

type Responder = Box<dyn Fn(&Request) -> Option<(u16, Value)> + Send + Sync>;

pub struct Mock {
    pub http: String,
    pub gateway: String,
    requests: mpsc::UnboundedReceiver<Request>,
    events: broadcast::Sender<String>,
    ready: mpsc::UnboundedReceiver<()>,
    pub commands: mpsc::UnboundedReceiver<Value>,
    overrides: Arc<Mutex<Vec<Responder>>>,
    /// 最後に届いた接続時の情報
    pub identify: Arc<Mutex<Value>>,
}

pub fn message(id: u64, channel: u64, content: &str) -> Value {
    json!({"id": id.to_string(), "channel_id": channel.to_string(), "content": content,
        "author": {"id": "1", "username": "bot", "bot": true}})
}

impl Mock {
    pub async fn start() -> Self {
        let http = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let ws = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let http_addr = http.local_addr().unwrap().to_string();
        let ws_url = format!("ws://{}", ws.local_addr().unwrap());
        let (req_tx, requests) = mpsc::unbounded_channel();
        let (events, _) = broadcast::channel::<String>(64);
        let (ready_tx, ready) = mpsc::unbounded_channel();
        let (cmd_tx, commands) = mpsc::unbounded_channel();
        let overrides: Arc<Mutex<Vec<Responder>>> = Arc::default();

        let o = overrides.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = http.accept().await {
                tokio::spawn(serve_http(stream, req_tx.clone(), o.clone()));
            }
        });
        let ev = events.clone();
        let identify: Arc<Mutex<Value>> = Arc::default();
        let id = identify.clone();
        tokio::spawn(async move {
            while let Ok((stream, _)) = ws.accept().await {
                tokio::spawn(serve_ws(stream, ev.subscribe(), ready_tx.clone(), cmd_tx.clone(), id.clone()));
            }
        });
        Self { http: http_addr, gateway: ws_url, requests, events, ready, commands, overrides, identify }
    }

    /// 特定のリクエストへの返事を差し替える。
    pub fn on(&self, f: impl Fn(&Request) -> Option<(u16, Value)> + Send + Sync + 'static) {
        self.overrides.lock().unwrap().push(Box::new(f));
    }

    pub async fn connected(&mut self) {
        timeout(Duration::from_secs(10), self.ready.recv()).await.expect("gateway").unwrap();
    }

    pub fn event(&self, kind: &str, data: Value) {
        self.events.send(json!({"op": 0, "s": 2, "t": kind, "d": data}).to_string()).unwrap();
    }

    pub async fn request(&mut self) -> Request {
        timeout(Duration::from_secs(10), self.requests.recv()).await.expect("request").unwrap()
    }

    pub async fn try_request(&mut self) -> Option<Request> {
        timeout(Duration::from_millis(500), self.requests.recv()).await.ok().flatten()
    }

    /// 条件に合うリクエストが来るまで読み飛ばす。
    pub async fn expect(&mut self, method: &str, path: &str) -> Request {
        loop {
            let r = self.request().await;
            if r.method == method && r.path.starts_with(path) {
                return r;
            }
        }
    }

    pub async fn quiet(&mut self) {
        let r = timeout(Duration::from_millis(300), self.requests.recv()).await;
        assert!(r.is_err(), "unexpected request: {r:?}");
    }
}

fn default_response(r: &Request) -> (u16, Value) {
    let path = r.path.split('?').next().unwrap();
    let content = r.json()["content"].as_str().unwrap_or("").to_string();
    if path == "oauth2/applications/@me" {
        (200, json!({"id": "999"}))
    } else if path.ends_with("/callback") {
        let content = r.json()["data"]["content"].as_str().unwrap_or("").to_string();
        (200, json!({"resource": {"message": message(100, 5, &content)}}))
    } else if r.method != "DELETE"
        && (path.ends_with("/messages") || path.contains("/messages/") || path.starts_with("webhooks/"))
    {
        (200, message(100, 5, &content))
    } else {
        (204, Value::Null)
    }
}

async fn serve_http(
    mut stream: TcpStream,
    tx: mpsc::UnboundedSender<Request>,
    overrides: Arc<Mutex<Vec<Responder>>>,
) {
    let mut buf = Vec::new();
    loop {
        let (head_end, length) = loop {
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..i]).to_lowercase();
                let length = head
                    .lines()
                    .find_map(|l| l.strip_prefix("content-length:"))
                    .map_or(0, |v| v.trim().parse().unwrap());
                break (i + 4, length);
            }
            let mut chunk = [0; 4096];
            match stream.read(&mut chunk).await {
                Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                _ => return,
            }
        };
        while buf.len() < head_end + length {
            let mut chunk = [0; 4096];
            match stream.read(&mut chunk).await {
                Ok(n) if n > 0 => buf.extend_from_slice(&chunk[..n]),
                _ => return,
            }
        }
        let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
        let body = String::from_utf8_lossy(&buf[head_end..head_end + length]).to_string();
        buf.drain(..head_end + length);
        let mut first = head.split_whitespace();
        let method = first.next().unwrap().to_string();
        let target = first.next().unwrap();
        let path = target.split("/api/v10/").nth(1).unwrap_or(target).to_string();
        let request = Request { method, path, headers: head.to_lowercase(), body };

        // 自動で登録される /help と、そのためのアプリの ID の取得は、どのテストにも出るので記録しない
        let help = request.path == "oauth2/applications/@me"
            || request.path.ends_with("/commands") && request.json()["name"] == "help";
        let custom = overrides.lock().unwrap().iter().find_map(|f| f(&request));
        let (status, value) = custom.unwrap_or_else(|| default_response(&request));
        let text = if status == 204 { String::new() } else { value.to_string() };
        if !help {
            let _ = tx.send(request);
        }
        let response = format!(
            "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{text}",
            text.len()
        );
        if stream.write_all(response.as_bytes()).await.is_err() {
            return;
        }
    }
}

async fn serve_ws(
    stream: TcpStream,
    mut events: broadcast::Receiver<String>,
    ready: mpsc::UnboundedSender<()>,
    commands: mpsc::UnboundedSender<Value>,
    identify: Arc<Mutex<Value>>,
) {
    let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else { return };
    let hello = json!({"op": 10, "d": {"heartbeat_interval": 45000}});
    ws.send(Message::text(hello.to_string())).await.unwrap();
    loop {
        tokio::select! {
            incoming = ws.next() => {
                let Some(Ok(Message::Text(text))) = incoming else { return };
                let value: Value = serde_json::from_str(&text).unwrap();
                match value["op"].as_u64() {
                    Some(1) => ws.send(Message::text(json!({"op": 11}).to_string())).await.unwrap(),
                    Some(2) => {
                        *identify.lock().unwrap() = value["d"].clone();
                        let data = json!({"v": 10, "user": {"id": "1", "username": "bot",
                            "discriminator": "0", "avatar": null, "mfa_enabled": false},
                            "session_id": "s", "resume_gateway_url": "ws://127.0.0.1:1",
                            "guilds": [], "application": {"id": "999", "flags": 0}});
                        let r = json!({"op": 0, "s": 1, "t": "READY", "d": data});
                        ws.send(Message::text(r.to_string())).await.unwrap();
                        let _ = ready.send(());
                    }
                    _ => { let _ = commands.send(value); }
                }
            }
            event = events.recv() => {
                let Ok(event) = event else { return };
                ws.send(Message::text(event)).await.unwrap();
            }
        }
    }
}
