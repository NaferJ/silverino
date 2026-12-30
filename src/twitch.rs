use anyhow::{Context, Result};
use futures_util::{SinkExt, StreamExt};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::Sender;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

use crate::backoff::Backoff;
use crate::event::{ChatMessage, Event, Platform, Stats};
use crate::record::Recorder;

/// Twitch logins: ^[a-z0-9_]{1,25}$ (after lowercasing).
pub fn valid_login(login: &str) -> bool {
    let l = login.to_lowercase();
    !l.is_empty()
        && l.len() <= 25
        && l.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

#[derive(Clone)]
pub struct TwitchConfig {
    pub ws_url: String,
    /// Override for the roomstate wait in tests.
    pub subscribe_timeout: Duration,
    pub liveness_timeout: Duration,
    pub pong_timeout: Duration,
}

impl Default for TwitchConfig {
    fn default() -> Self {
        Self {
            ws_url: "wss://irc-ws.chat.twitch.tv:443".into(),
            subscribe_timeout: Duration::from_secs(15),
            liveness_timeout: Duration::from_secs(60),
            pong_timeout: Duration::from_secs(10),
        }
    }
}

/// One parsed IRCv3 line.
#[derive(Debug)]
pub struct IrcMsg {
    pub tags: HashMap<String, String>,
    pub prefix: Option<String>,
    pub command: String,
    pub params: Vec<String>,
}

/// IRCv3 tag unescape: \: -> ; , \s -> space, \\ -> \, \r -> CR, \n -> LF.
/// An unknown escape drops the backslash and keeps the character; a lone
/// trailing backslash is dropped.
pub fn unescape_tag(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    let mut it = v.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some(':') => out.push(';'),
                Some('s') => out.push(' '),
                Some('\\') => out.push('\\'),
                Some('r') => out.push('\r'),
                Some('n') => out.push('\n'),
                // IRCv3: an unknown escape or a lone trailing backslash
                // drops the backslash
                Some(other) => out.push(other),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Parse one IRC line: optional @tags, optional :prefix, command, params,
/// trailing. Returns None for empty/garbage lines.
pub fn parse_line(line: &str) -> Option<IrcMsg> {
    let mut rest = line;
    let mut tags = HashMap::new();
    let mut prefix = None;

    if let Some(r) = rest.strip_prefix('@') {
        let (tag_str, r2) = r.split_once(' ').unwrap_or((r, ""));
        for kv in tag_str.split(';') {
            if kv.is_empty() {
                continue;
            }
            match kv.split_once('=') {
                Some((k, v)) => {
                    tags.insert(k.to_string(), unescape_tag(v));
                }
                None => {
                    tags.insert(kv.to_string(), String::new());
                }
            }
        }
        rest = r2.trim_start();
    }

    if let Some(r) = rest.strip_prefix(':') {
        match r.split_once(' ') {
            Some((p, r2)) => {
                prefix = Some(p.to_string());
                rest = r2.trim_start();
            }
            None => return None,
        }
    }

    if rest.is_empty() {
        return None;
    }

    // command + params; " :" starts the trailing parameter
    let (head, trailing) = match rest.split_once(" :") {
        Some((h, t)) => (h, Some(t.to_string())),
        None => (rest, None),
    };
    let mut parts = head.split_whitespace();
    let command = parts.next()?.to_string();
    let mut params: Vec<String> = parts.map(|p| p.to_string()).collect();
    if let Some(t) = trailing {
        params.push(t);
    }

    Some(IrcMsg {
        tags,
        prefix,
        command,
        params,
    })
}

fn nick_from_prefix(prefix: &str) -> &str {
    prefix.split('!').next().unwrap_or(prefix)
}

/// Turn a parsed IRC line into an Event, if it carries one.
pub fn to_event(m: &IrcMsg) -> Option<Event> {
    match m.command.as_str() {
        "PRIVMSG" => {
            let channel = m.params.first()?.trim_start_matches('#').to_string();
            let text = m.params.get(1).cloned().unwrap_or_default();
            // /me arrives as \x01ACTION text\x01 — strip the wrapper
            let text = text
                .strip_prefix("\u{1}ACTION ")
                .and_then(|t| t.strip_suffix('\u{1}'))
                .unwrap_or(&text)
                .to_string();
            let sender = m
                .tags
                .get("display-name")
                .filter(|s| !s.is_empty())
                .cloned()
                .or_else(|| m.prefix.as_deref().map(|p| nick_from_prefix(p).to_string()))
                .unwrap_or_else(|| "unknown".into());
            let sent_at_ms = m
                .tags
                .get("tmi-sent-ts")
                .and_then(|t| t.parse::<i64>().ok())
                .unwrap_or(0);
            Some(Event::Message(ChatMessage {
                platform: Platform::Twitch,
                channel,
                id: m.tags.get("id").cloned().unwrap_or_default(),
                sender,
                text,
                sent_at_ms,
            }))
        }
        "CLEARCHAT" => Some(Event::Removed {
            platform: Platform::Twitch,
            channel: m
                .params
                .first()
                .map(|c| c.trim_start_matches('#').to_string())
                .unwrap_or_default(),
            what: "clearchat".into(),
        }),
        "CLEARMSG" => Some(Event::Removed {
            platform: Platform::Twitch,
            channel: m
                .params
                .first()
                .map(|c| c.trim_start_matches('#').to_string())
                .unwrap_or_default(),
            what: "clearmsg".into(),
        }),
        "NOTICE" => {
            let channel = m
                .params
                .first()
                .map(|c| c.trim_start_matches('#').to_string())
                .unwrap_or_default();
            Some(Event::Status {
                platform: Platform::Twitch,
                text: format!(
                    "notice {channel}: {}",
                    m.params.get(1).cloned().unwrap_or_default()
                ),
            })
        }
        _ => None,
    }
}

fn anon_nick() -> String {
    format!("justinfan{:05}", rand::random_range(10000..99999u32))
}

async fn send_text<S>(ws: &mut S, s: &str) -> Result<()>
where
    S: futures_util::Sink<Message, Error = tokio_tungstenite::tungstenite::Error> + Unpin,
{
    ws.send(Message::text(s.to_string()))
        .await
        .context("ws send")?;
    Ok(())
}

/// One connection attempt: handshake, then read until disconnect.
async fn run_once(
    channels: &[String],
    tx: &Sender<Event>,
    rec: &Option<Arc<Recorder>>,
    cfg: &TwitchConfig,
    backoff: &mut Backoff,
) -> Result<()> {
    let (mut ws, _resp) = timeout(
        Duration::from_secs(15),
        tokio_tungstenite::connect_async(&cfg.ws_url),
    )
    .await
    .with_context(|| format!("connect {} timed out", cfg.ws_url))?
    .with_context(|| format!("connect {}", cfg.ws_url))?;
    rec_lifecycle(rec, "connected", &cfg.ws_url);

    send_text(&mut ws, "CAP REQ :twitch.tv/tags twitch.tv/commands").await?;
    send_text(&mut ws, &format!("NICK {}", anon_nick())).await?;
    let join = format!(
        "JOIN {}",
        channels
            .iter()
            .map(|c| format!("#{c}"))
            .collect::<Vec<_>>()
            .join(",")
    );
    send_text(&mut ws, &join).await?;

    let mut pending: HashSet<String> = channels.iter().map(|c| c.to_lowercase()).collect();
    let join_deadline = Instant::now() + cfg.subscribe_timeout;
    let mut warned_pending = false;
    let mut last_recv = Instant::now();
    let mut pong_wait: Option<Instant> = None;

    loop {
        let now = Instant::now();
        let mut wait = match pong_wait {
            Some(sent_at) => cfg.pong_timeout.saturating_sub(now.duration_since(sent_at)),
            None => cfg
                .liveness_timeout
                .saturating_sub(now.duration_since(last_recv)),
        };
        // the join deadline only caps the wait while we still expect ROOMSTATEs
        if !pending.is_empty() && !warned_pending {
            wait = wait.min(join_deadline.saturating_duration_since(now));
        }
        let wait = wait.max(Duration::from_millis(1));

        match timeout(wait, ws.next()).await {
            Ok(Some(Ok(msg))) => {
                last_recv = Instant::now();
                pong_wait = None;
                if let Message::Text(t) = msg {
                    rec_frame(rec, &t);
                    for line in t.split("\r\n") {
                        if line.is_empty() {
                            continue;
                        }
                        let Some(parsed) = parse_line(line) else {
                            continue;
                        };
                        match parsed.command.as_str() {
                            "PING" => {
                                let payload = parsed.params.first().cloned().unwrap_or_default();
                                send_text(&mut ws, &format!("PONG :{payload}")).await?;
                            }
                            "RECONNECT" => {
                                rec_lifecycle(rec, "disconnected", "server RECONNECT");
                                return Ok(());
                            }
                            "ROOMSTATE" => {
                                if let Some(ch) = parsed.params.first() {
                                    let ch = ch.trim_start_matches('#').to_lowercase();
                                    if pending.remove(&ch) {
                                        rec_lifecycle(rec, "subscribed", &ch);
                                        // reset on the first successful
                                        // subscription, not the last
                                        backoff.reset();
                                        let _ = tx
                                            .send(Event::Status {
                                                platform: Platform::Twitch,
                                                text: format!("reading {ch}"),
                                            })
                                            .await;
                                    }
                                }
                            }
                            _ => {
                                if let Some(ev) = to_event(&parsed)
                                    && tx.send(ev).await.is_err()
                                {
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
            }
            Ok(Some(Err(e))) => {
                rec_lifecycle(rec, "disconnected", &format!("ws error: {e}"));
                return Err(e).context("twitch ws error");
            }
            Ok(None) => {
                rec_lifecycle(rec, "disconnected", "socket closed");
                return Ok(());
            }
            Err(_elapsed) => {
                let now = Instant::now();
                if !warned_pending && !pending.is_empty() && now >= join_deadline {
                    warned_pending = true;
                    let names = pending.iter().cloned().collect::<Vec<_>>().join(", ");
                    let _ = tx
                        .send(Event::Status {
                            platform: Platform::Twitch,
                            text: format!("no ROOMSTATE for: {names}"),
                        })
                        .await;
                    continue;
                }
                if pong_wait.is_some() {
                    rec_lifecycle(rec, "gap", "no PONG within 10s");
                    return Ok(());
                }
                // liveness: nothing received for the full timeout -> PING
                send_text(&mut ws, "PING :silverino").await?;
                pong_wait = Some(Instant::now());
            }
        }
    }
}

fn rec_frame(rec: &Option<Arc<Recorder>>, raw: &str) {
    if let Some(r) = rec {
        r.frame("twitch", raw);
    }
}

fn rec_lifecycle(rec: &Option<Arc<Recorder>>, event: &str, detail: &str) {
    if let Some(r) = rec {
        r.lifecycle("twitch", event, detail);
    }
}

/// Reconnect loop: exponential backoff, reset on successful subscribe.
/// Never returns unless the event channel is closed. Invalid logins are
/// rejected with a Status before anything goes on the wire.
pub async fn run(
    channels: Vec<String>,
    tx: Sender<Event>,
    rec: Option<Arc<Recorder>>,
    stats: Arc<Stats>,
    cfg: TwitchConfig,
) {
    let (channels, invalid): (Vec<String>, Vec<String>) = channels
        .into_iter()
        .map(|c| c.to_lowercase())
        .partition(|c| valid_login(c));
    for login in invalid {
        let _ = tx
            .send(Event::Status {
                platform: Platform::Twitch,
                text: format!("invalid login {login:?}, skipped"),
            })
            .await;
    }
    if channels.is_empty() {
        let _ = tx
            .send(Event::Status {
                platform: Platform::Twitch,
                text: "no valid twitch logins".into(),
            })
            .await;
        return;
    }
    let mut backoff = Backoff::new();
    loop {
        match run_once(&channels, &tx, &rec, &cfg, &mut backoff).await {
            Ok(()) => {
                let _ = tx
                    .send(Event::Status {
                        platform: Platform::Twitch,
                        text: "connection dropped".into(),
                    })
                    .await;
            }
            Err(e) => {
                let _ = tx
                    .send(Event::Status {
                        platform: Platform::Twitch,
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
                platform: Platform::Twitch,
                text: format!("reconnecting in {:.1}s", d.as_secs_f64()),
            })
            .await;
        tokio::time::sleep(d).await;
        if tx.is_closed() {
            return;
        }
    }
}
