use anyhow::{Context, Result, anyhow, bail};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use crate::backoff::Backoff;
use crate::event::{ChatMessage, Event, Platform, Stats};
use crate::record::Recorder;

#[derive(Clone)]
pub struct KickConfig {
    /// e.g. https://kick.com/api/v2
    pub api_base: String,
    /// e.g. https://web.kick.com/api/v1/realtime
    pub realtime_base: String,
    /// Tests allow ws://127.0.0.1; production requires wss + kick.com.
    pub allow_insecure_ws: bool,
    /// Refresh the guest token this long before it expires.
    pub refresh_margin: Duration,
    /// Treat silence longer than ping + this as a dead socket.
    pub silence_margin: Duration,
    /// WebSocket connect handshake budget.
    pub connect_timeout: Duration,
    /// A subscribe reply must arrive within this, else reconnect.
    pub subscribe_timeout: Duration,
    /// Transient channel-lookup failures are retried this many times.
    pub lookup_attempts: u32,
    /// First lookup retry delay (doubles each attempt).
    pub lookup_base_delay: Duration,
}

impl Default for KickConfig {
    fn default() -> Self {
        Self {
            api_base: "https://kick.com/api/v2".into(),
            realtime_base: "https://web.kick.com/api/v1/realtime".into(),
            allow_insecure_ws: false,
            refresh_margin: Duration::from_secs(60),
            silence_margin: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(15),
            subscribe_timeout: Duration::from_secs(15),
            lookup_attempts: 6,
            lookup_base_delay: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChannelInfo {
    pub slug: String,
    pub chatroom_id: i64,
    pub broadcaster_user_id: i64,
}

/// Lookup failures that are not worth retrying: bad slug or 404.
#[derive(Debug)]
struct FinalLookup(String);

impl fmt::Display for FinalLookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for FinalLookup {}

pub fn valid_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug.len() <= 64
        && slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// GET /api/v2/channels/<slug> -> chatroom id + broadcaster user id.
pub async fn lookup_channel(
    client: &reqwest::Client,
    cfg: &KickConfig,
    slug: &str,
) -> Result<ChannelInfo> {
    if !valid_slug(slug) {
        return Err(FinalLookup(format!("invalid kick slug {slug:?}")).into());
    }
    // slug is restricted to [a-zA-Z0-9_-]; encode anyway for safety
    let url = format!("{}/channels/{}", cfg.api_base, slug);
    let resp = client
        .get(&url)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(FinalLookup(format!("{url}: 404 not found")).into());
    }
    let v: Value = resp
        .error_for_status()
        .with_context(|| format!("GET {url}"))?
        .json()
        .await
        .with_context(|| format!("parse {url}"))?;
    let chatroom_id = v
        .pointer("/chatroom/id")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("{url}: no chatroom.id"))?;
    let broadcaster_user_id = v
        .get("user_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| anyhow!("{url}: no user_id"))?;
    Ok(ChannelInfo {
        slug: v
            .get("slug")
            .and_then(Value::as_str)
            .unwrap_or(slug)
            .to_string(),
        chatroom_id,
        broadcaster_user_id,
    })
}

/// Production rule: realtime credentials URL must be wss on kick.com.
/// Tests set allow_insecure_ws to reach a local server.
pub fn validate_ws_url(url: &str, allow_insecure: bool) -> Result<()> {
    if allow_insecure {
        return Ok(());
    }
    let parsed = url::Url::parse(url).context("parse ws url")?;
    if parsed.scheme() != "wss" {
        bail!("realtime url scheme {:?} is not wss", parsed.scheme());
    }
    let host = parsed.host_str().unwrap_or("");
    if host != "kick.com" && !host.ends_with(".kick.com") {
        bail!("realtime url host {host:?} is not kick.com");
    }
    Ok(())
}

struct Credentials {
    ws_url: String,
    token: String,
    client_uuid: String,
}

/// Steps 2+3 of the handshake: realtime connection credentials + guest JWT.
async fn get_credentials(client: &reqwest::Client, cfg: &KickConfig) -> Result<Credentials> {
    let client_uuid = uuid::Uuid::new_v4().to_string();

    let v: Value = client
        .post(format!("{}/connection", cfg.realtime_base))
        .json(&json!({
            "client": {"id": client_uuid, "type": "web"},
            "capabilities": {"accepted_providers": [{"provider": "centrifugo"}]}
        }))
        .send()
        .await
        .context("POST realtime/connection")?
        .error_for_status()
        .context("POST realtime/connection")?
        .json()
        .await
        .context("parse realtime/connection")?;

    let ws_url = v
        .pointer("/data/connections")
        .and_then(Value::as_array)
        .and_then(|arr| {
            arr.iter()
                .find(|c| c.get("provider").and_then(Value::as_str) == Some("centrifugo"))
        })
        .and_then(|c| c.pointer("/credentials/url"))
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("realtime/connection: no centrifugo credentials.url"))?
        .to_string();
    validate_ws_url(&ws_url, cfg.allow_insecure_ws)?;

    let v: Value = client
        .post(format!("{}/auth/connection", cfg.realtime_base))
        .json(&json!({"client_id": client_uuid}))
        .send()
        .await
        .context("POST realtime/auth/connection")?
        .error_for_status()
        .context("POST realtime/auth/connection")?
        .json()
        .await
        .context("parse realtime/auth/connection")?;
    let token = v
        .pointer("/data/token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("realtime/auth/connection: no data.token"))?
        .to_string();

    Ok(Credentials {
        ws_url,
        token,
        client_uuid,
    })
}

/// Kick sent us a disconnect (push or close frame): codes 3500-3999 and
/// 4500-4999 mean a five-minute wait, everything else is a normal reconnect.
#[derive(Debug)]
pub enum Disconnect {
    Server { code: i64, reason: String },
    SocketClosed,
    Silence,
}

impl Disconnect {
    pub fn wait(&self) -> Option<Duration> {
        match self {
            Disconnect::Server { code, .. }
                if (3500..4000).contains(code) || (4500..5000).contains(code) =>
            {
                Some(Duration::from_secs(300))
            }
            _ => None,
        }
    }
}

/// Parse one JSON line from a Kick frame into the pieces the loop needs.
/// Malformed/unknown input yields Unknown — never an error.
#[derive(Debug)]
pub enum KickLine {
    Ping,
    Reply { id: i64, kind: ReplyKind },
    Disconnect { code: i64, reason: String },
    Push { channel: String, event: Value },
    Unknown,
}

#[derive(Debug)]
pub enum ReplyKind {
    Connect { ttl: i64, ping: i64 },
    Subscribe,
    Refresh { ttl: i64 },
    Error { code: i64, message: String },
    Other,
}

pub fn parse_line(line: &str) -> KickLine {
    let line = line.trim();
    if line == "{}" {
        return KickLine::Ping;
    }
    let Ok(v) = serde_json::from_str::<Value>(line) else {
        return KickLine::Unknown;
    };
    if let Some(push) = v.get("push") {
        if let Some(dis) = push.get("disconnect") {
            return KickLine::Disconnect {
                code: dis.get("code").and_then(Value::as_i64).unwrap_or(0),
                reason: dis
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
            };
        }
        let data = push.get("pub").and_then(|p| p.get("data"));
        if let Some(data) = data {
            let channel = push
                .get("channel")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            return KickLine::Push {
                channel,
                event: data.clone(),
            };
        }
        return KickLine::Unknown;
    }
    if let Some(id) = v.get("id").and_then(Value::as_i64) {
        if let Some(err) = v.get("error") {
            return KickLine::Reply {
                id,
                kind: ReplyKind::Error {
                    code: err.get("code").and_then(Value::as_i64).unwrap_or(0),
                    message: err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                },
            };
        }
        if let Some(c) = v.get("connect") {
            return KickLine::Reply {
                id,
                kind: ReplyKind::Connect {
                    ttl: c.get("ttl").and_then(Value::as_i64).unwrap_or(2700),
                    ping: c.get("ping").and_then(Value::as_i64).unwrap_or(25),
                },
            };
        }
        if v.get("subscribe").is_some() {
            return KickLine::Reply {
                id,
                kind: ReplyKind::Subscribe,
            };
        }
        if let Some(r) = v.get("refresh") {
            return KickLine::Reply {
                id,
                kind: ReplyKind::Refresh {
                    ttl: r.get("ttl").and_then(Value::as_i64).unwrap_or(2700),
                },
            };
        }
        return KickLine::Reply {
            id,
            kind: ReplyKind::Other,
        };
    }
    KickLine::Unknown
}

/// The inner "data" of a push may be a JSON string or already an object.
fn decode_inner(data: &Value) -> Option<Value> {
    match data {
        Value::String(s) => serde_json::from_str(s).ok(),
        Value::Object(_) => Some(data.clone()),
        _ => None,
    }
}

fn event_short(event: &str) -> &str {
    event.rsplit('\\').next().unwrap_or(event)
}

/// Convert a push's inner data value into an Event, if it carries one.
/// `chatroom_map` resolves chatroom id -> slug for the channel field.
pub fn push_to_event(
    channel: &str,
    event: &Value,
    chatroom_map: &HashMap<i64, String>,
) -> Option<Event> {
    let name = event.get("event").and_then(Value::as_str).unwrap_or("");
    let inner = event.get("data").and_then(decode_inner);
    let short = event_short(name);
    // "chatrooms.<id>.v2" -> slug when we know it
    let chan_of = |channel: &str| {
        channel
            .strip_prefix("chatrooms.")
            .and_then(|s| s.strip_suffix(".v2"))
            .and_then(|s| s.parse::<i64>().ok())
            .and_then(|id| chatroom_map.get(&id).cloned())
            .unwrap_or_else(|| channel.to_string())
    };

    if short.contains("MessageDeleted")
        || short.contains("UserBanned")
        || short.contains("ChatroomClear")
    {
        return Some(Event::Removed {
            platform: Platform::Kick,
            channel: chan_of(channel),
            what: short.to_string(),
        });
    }
    if !short.contains("ChatMessage") {
        return None;
    }
    let inner = inner?;
    let chan = inner
        .get("chatroom_id")
        .and_then(Value::as_i64)
        .and_then(|id| chatroom_map.get(&id).cloned())
        .unwrap_or_else(|| chan_of(channel));
    let sent_at_ms = inner
        .get("created_at")
        .and_then(Value::as_str)
        .and_then(|s| s.parse::<jiff::Timestamp>().ok())
        .map(|t| t.as_millisecond())
        .unwrap_or(0);
    Some(Event::Message(ChatMessage {
        platform: Platform::Kick,
        channel: chan,
        id: inner
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sender: inner
            .pointer("/sender/username")
            .or_else(|| inner.pointer("/sender/slug"))
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string(),
        text: inner
            .get("content")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        sent_at_ms,
    }))
}

/// Sentinel error meaning "server asked us to reconnect".
struct WantsReconnect(Option<Disconnect>);
impl std::fmt::Debug for WantsReconnect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "reconnect requested")
    }
}
impl std::fmt::Display for WantsReconnect {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "reconnect requested")
    }
}
impl std::error::Error for WantsReconnect {}

async fn send_text<S>(ws: &mut S, s: &str) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    ws.send(Message::text(s.to_string()))
        .await
        .context("ws send")
}

async fn refresh_token(
    client: &reqwest::Client,
    cfg: &KickConfig,
    client_uuid: &str,
) -> Result<String> {
    let v: Value = client
        .post(format!("{}/auth/connection", cfg.realtime_base))
        .json(&json!({"client_id": client_uuid}))
        .send()
        .await
        .context("POST realtime/auth/connection (refresh)")?
        .error_for_status()
        .context("POST realtime/auth/connection (refresh)")?
        .json()
        .await
        .context("parse refresh response")?;
    v.pointer("/data/token")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| anyhow!("refresh: no data.token"))
}

async fn run_once(
    channels: &[ChannelInfo],
    tx: &Sender<Event>,
    rec: &Option<Arc<Recorder>>,
    cfg: &KickConfig,
    backoff: &mut Backoff,
) -> Result<()> {
    let client = crate::http::client()?;
    let creds = get_credentials(&client, cfg).await?;

    let (mut ws, _resp) = timeout(
        cfg.connect_timeout,
        tokio_tungstenite::connect_async(&creds.ws_url),
    )
    .await
    .context("ws connect timeout")?
    .context("connect realtime ws")?;
    rec_lifecycle(rec, "connected", &creds.ws_url);

    send_text(
        &mut ws,
        &json!({"id": 1, "connect": {"token": creds.token, "name": "js"}}).to_string(),
    )
    .await?;

    let chatroom_map: HashMap<i64, String> = channels
        .iter()
        .map(|c| (c.chatroom_id, c.slug.clone()))
        .collect();
    let refresh_in =
        |t: i64| Duration::from_secs((t - cfg.refresh_margin.as_secs() as i64).max(1) as u64);

    let mut connected = false;
    let connect_deadline = Instant::now() + cfg.connect_timeout;
    let mut ttl = 2700i64;
    let mut ping = 25i64;
    let mut next_id = 2i64;
    let mut pending_subs: HashMap<i64, String> = HashMap::new();
    let mut sub_deadline: Option<Instant> = None;
    let mut active_subs = 0usize;
    let mut last_recv = Instant::now();
    let mut refresh_at: Option<Instant> = None;

    loop {
        // token refresh check first — it must not depend on read timing
        let now = Instant::now();
        if refresh_at.is_some_and(|at| now >= at) {
            match refresh_token(&client, cfg, &creds.client_uuid).await {
                Ok(token) => {
                    send_text(
                        &mut ws,
                        &json!({"id": next_id, "refresh": {"token": token}}).to_string(),
                    )
                    .await?;
                    next_id += 1;
                    refresh_at = Some(now + refresh_in(ttl));
                }
                Err(e) => {
                    rec_lifecycle(rec, "gap", &format!("refresh failed: {e:#}"));
                    return Err(e).context("token refresh failed");
                }
            }
        }

        let now = Instant::now();
        let silence_limit = Duration::from_secs(ping.max(1) as u64) + cfg.silence_margin;
        let mut wait = if connected {
            silence_limit.saturating_sub(now.duration_since(last_recv))
        } else {
            connect_deadline.saturating_duration_since(now)
        };
        if !connected {
            wait = wait.min(connect_deadline.saturating_duration_since(now));
        }
        let sub_cap = if pending_subs.is_empty() {
            None
        } else {
            sub_deadline
        };
        if let Some(d) = sub_cap {
            wait = wait.min(d.saturating_duration_since(now));
        }
        if let Some(at) = refresh_at {
            wait = wait.min(at.saturating_duration_since(now));
        }
        let wait = wait.max(Duration::from_millis(1));

        match timeout(wait, ws.next()).await {
            Ok(Some(Ok(msg))) => {
                last_recv = Instant::now();
                match msg {
                    Message::Text(t) => {
                        rec_frame(rec, &t);
                        for line in t.split('\n') {
                            if line.trim().is_empty() {
                                continue;
                            }
                            match parse_line(line) {
                                KickLine::Ping => {
                                    send_text(&mut ws, "{}").await?;
                                }
                                KickLine::Reply {
                                    kind: ReplyKind::Connect { ttl: t2, ping: p },
                                    ..
                                } => {
                                    ttl = t2;
                                    ping = p;
                                    connected = true;
                                    refresh_at = Some(Instant::now() + refresh_in(ttl));
                                    // subscribe each chatroom; a frame may
                                    // carry more lines after this one, and
                                    // they are still processed by this loop
                                    for ch in channels {
                                        let chan = format!("chatrooms.{}.v2", ch.chatroom_id);
                                        send_text(
                                            &mut ws,
                                            &json!({"id": next_id, "subscribe": {"channel": chan}})
                                                .to_string(),
                                        )
                                        .await?;
                                        pending_subs.insert(next_id, ch.slug.clone());
                                        next_id += 1;
                                    }
                                    sub_deadline = Some(Instant::now() + cfg.subscribe_timeout);
                                }
                                KickLine::Reply {
                                    kind: ReplyKind::Subscribe,
                                    id,
                                } => {
                                    if let Some(slug) = pending_subs.remove(&id) {
                                        active_subs += 1;
                                        rec_lifecycle(rec, "subscribed", &slug);
                                        // reset on the first successful
                                        // subscription, not the last
                                        backoff.reset();
                                        let _ = tx
                                            .send(Event::Status {
                                                platform: Platform::Kick,
                                                text: format!("reading {slug}"),
                                            })
                                            .await;
                                    }
                                }
                                KickLine::Reply {
                                    kind: ReplyKind::Refresh { ttl: t },
                                    ..
                                } => {
                                    rec_lifecycle(rec, "refreshed", "");
                                    refresh_at = Some(Instant::now() + refresh_in(t));
                                }
                                KickLine::Reply {
                                    kind: ReplyKind::Error { code, message },
                                    id,
                                } => {
                                    if let Some(slug) = pending_subs.remove(&id) {
                                        // refused subscribe: warn, keep the rest
                                        let _ = tx
                                            .send(Event::Status {
                                                platform: Platform::Kick,
                                                text: format!(
                                                    "subscribe refused for {slug}: {code} {message}"
                                                ),
                                            })
                                            .await;
                                        if pending_subs.is_empty() && active_subs == 0 {
                                            rec_lifecycle(
                                                rec,
                                                "disconnected",
                                                "all subscribes refused",
                                            );
                                            return Ok(());
                                        }
                                    } else {
                                        bail!("server error {code}: {message}");
                                    }
                                }
                                KickLine::Disconnect { code, reason } => {
                                    rec_lifecycle(
                                        rec,
                                        "disconnected",
                                        &format!("code {code}: {reason}"),
                                    );
                                    let disc = Disconnect::Server { code, reason };
                                    return Err(anyhow!(WantsReconnect(Some(disc))));
                                }
                                KickLine::Push { channel, event } => {
                                    if let Some(ev) = push_to_event(&channel, &event, &chatroom_map)
                                        && tx.send(ev).await.is_err()
                                    {
                                        return Ok(());
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    Message::Close(frame) => {
                        let (code, reason) = match frame {
                            Some(f) => (f.code.into(), f.reason.to_string()),
                            None => (0, String::new()),
                        };
                        rec_lifecycle(
                            rec,
                            "disconnected",
                            &format!("close frame code {code}: {reason}"),
                        );
                        let disc = Disconnect::Server {
                            code: i64::from(code),
                            reason,
                        };
                        return Err(anyhow!(WantsReconnect(Some(disc))));
                    }
                    _ => {}
                }
            }
            Ok(Some(Err(e))) => {
                rec_lifecycle(rec, "disconnected", &format!("ws error: {e}"));
                return Err(e).context("kick ws error");
            }
            Ok(None) => {
                rec_lifecycle(rec, "disconnected", "socket closed");
                return Err(anyhow!(WantsReconnect(Some(Disconnect::SocketClosed))));
            }
            Err(_elapsed) => {
                // The wait is the minimum of several deadlines, so a timeout
                // does not by itself mean silence — check each real cause
                // and otherwise loop (the refresh check at the top fires).
                let now = Instant::now();
                if !connected && now >= connect_deadline {
                    bail!("no connect reply within {}s", cfg.connect_timeout.as_secs());
                }
                if !pending_subs.is_empty() && sub_deadline.is_some_and(|d| now >= d) {
                    rec_lifecycle(rec, "disconnected", "subscribe reply timeout");
                    return Err(anyhow!(WantsReconnect(Some(Disconnect::Silence))));
                }
                if last_recv.elapsed() >= silence_limit {
                    rec_lifecycle(rec, "gap", "silence past ping window");
                    return Err(anyhow!(WantsReconnect(Some(Disconnect::Silence))));
                }
            }
        }
    }
}

fn rec_frame(rec: &Option<Arc<Recorder>>, raw: &str) {
    if let Some(r) = rec {
        r.frame("kick", raw);
    }
}

fn rec_lifecycle(rec: &Option<Arc<Recorder>>, event: &str, detail: &str) {
    if let Some(r) = rec {
        r.lifecycle("kick", event, detail);
    }
}

/// Resolve all slugs concurrently; transient failures retry with backoff,
/// only an invalid slug or a 404 is final. One failing channel must not
/// delay the others.
async fn resolve_channels(
    slugs: Vec<String>,
    cfg: &KickConfig,
    tx: &Sender<Event>,
) -> Vec<ChannelInfo> {
    let client = match crate::http::client() {
        Ok(c) => c,
        Err(e) => {
            let _ = tx
                .send(Event::Status {
                    platform: Platform::Kick,
                    text: format!("http client failed: {e:#}"),
                })
                .await;
            return Vec::new();
        }
    };
    let mut tasks = Vec::new();
    for slug in slugs {
        let client = client.clone();
        let cfg = cfg.clone();
        let tx = tx.clone();
        tasks.push(tokio::spawn(async move {
            let mut delay = cfg.lookup_base_delay;
            for attempt in 1..=cfg.lookup_attempts {
                match lookup_channel(&client, &cfg, &slug).await {
                    Ok(info) => return Some(info),
                    Err(e) => {
                        let final_err = e.downcast_ref::<FinalLookup>().is_some()
                            || attempt == cfg.lookup_attempts;
                        if final_err {
                            let _ = tx
                                .send(Event::Status {
                                    platform: Platform::Kick,
                                    text: format!("lookup {slug:?} failed: {e:#}"),
                                })
                                .await;
                            return None;
                        }
                        tokio::time::sleep(delay).await;
                        delay = (delay * 2).min(Duration::from_secs(30));
                    }
                }
            }
            None
        }));
    }
    let mut channels = Vec::new();
    for task in tasks {
        if let Ok(Some(info)) = task.await {
            channels.push(info);
        }
    }
    channels
}

/// Reconnect loop. Lookup results are cached; one dropped connection or a
/// failed channel never affects the other platform.
pub async fn run(
    slugs: Vec<String>,
    tx: Sender<Event>,
    rec: Option<Arc<Recorder>>,
    stats: Arc<Stats>,
    cfg: KickConfig,
) {
    let channels = resolve_channels(slugs, &cfg, &tx).await;
    if channels.is_empty() {
        let _ = tx
            .send(Event::Status {
                platform: Platform::Kick,
                text: "no channels could be resolved".into(),
            })
            .await;
        return;
    }

    let mut backoff = Backoff::new();
    loop {
        match run_once(&channels, &tx, &rec, &cfg, &mut backoff).await {
            Ok(()) => {}
            Err(e) => {
                let wait = e
                    .downcast_ref::<WantsReconnect>()
                    .and_then(|w| w.0.as_ref())
                    .and_then(|d| d.wait());
                if let Some(wait) = wait {
                    let _ = tx
                        .send(Event::Status {
                            platform: Platform::Kick,
                            text: format!("server disconnect, waiting {}s", wait.as_secs()),
                        })
                        .await;
                    stats.reconnects.fetch_add(1, Ordering::Relaxed);
                    tokio::time::sleep(wait).await;
                    continue;
                }
                let _ = tx
                    .send(Event::Status {
                        platform: Platform::Kick,
                        text: format!("connection dropped: {e:#}"),
                    })
                    .await;
            }
        }
        if tx.is_closed() {
            return;
        }
        stats.reconnects.fetch_add(1, Ordering::Relaxed);
        let d = backoff.next_delay();
        let _ = tx
            .send(Event::Status {
                platform: Platform::Kick,
                text: format!("reconnecting in {:.1}s", d.as_secs_f64()),
            })
            .await;
        tokio::time::sleep(d).await;
        if tx.is_closed() {
            return;
        }
    }
}
