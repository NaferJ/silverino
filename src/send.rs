use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::fmt;

use crate::event::Platform;
use crate::kick::{ChannelInfo, KickConfig, lookup_channel};

const MAX_CHARS: usize = 500;
const KICK_MAX_BYTES: usize = 2048;

/// Marker error: the platform answered 401. Found with downcast_ref so the
/// outer retry does not have to grep rendered error text.
#[derive(Debug)]
pub struct Unauthorized;

impl fmt::Display for Unauthorized {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HTTP 401 unauthorized")
    }
}

impl std::error::Error for Unauthorized {}

pub fn not_logged_in(platform: Platform) -> anyhow::Error {
    anyhow!("not logged in — run `silverino login {}`", platform.name())
}

/// Injectable endpoints so tests can point everything at a local server.
#[derive(Clone)]
pub struct SendConfig {
    /// GET -> {"user_id": "..."}
    pub twitch_validate_url: String,
    /// e.g. https://api.twitch.tv/helix
    pub twitch_helix_base: String,
    /// e.g. https://api.kick.com/public/v1
    pub kick_public_base: String,
    pub kick: KickConfig,
    pub twitch_client_id: String,
}

impl SendConfig {
    /// Requires only the env vars the chosen platform actually needs.
    pub fn production(platform: Platform) -> Result<Self> {
        match platform {
            Platform::Twitch => {}
            // the refresh path needs the Kick app credentials
            Platform::Kick => {
                std::env::var("KICK_CLIENT_ID")
                    .context("KICK_CLIENT_ID is not set (see .env.example)")?;
                std::env::var("KICK_CLIENT_SECRET")
                    .context("KICK_CLIENT_SECRET is not set (see .env.example)")?;
            }
        }
        Ok(Self {
            twitch_validate_url: "https://id.twitch.tv/oauth2/validate".into(),
            twitch_helix_base: "https://api.twitch.tv/helix".into(),
            kick_public_base: "https://api.kick.com/public/v1".into(),
            kick: KickConfig::default(),
            twitch_client_id: match platform {
                Platform::Twitch => std::env::var("TWITCH_CLIENT_ID")
                    .context("TWITCH_CLIENT_ID is not set (see .env.example)")?,
                Platform::Kick => String::new(),
            },
        })
    }
}

fn rate_limit_note(resp: &reqwest::Response) -> String {
    let mut parts = Vec::new();
    for h in [
        "ratelimit-limit",
        "ratelimit-remaining",
        "ratelimit-reset",
        "retry-after",
        "x-ratelimit-limit",
        "x-ratelimit-remaining",
        "x-ratelimit-reset",
    ] {
        if let Some(v) = resp.headers().get(h).and_then(|v| v.to_str().ok()) {
            parts.push(format!("{h}={v}"));
        }
    }
    parts.join(" ")
}

async fn twitch_send(
    client: &reqwest::Client,
    cfg: &SendConfig,
    token: &str,
    channel: &str,
    message: &str,
) -> Result<()> {
    if !crate::twitch::valid_login(channel) {
        bail!("invalid twitch channel {channel:?}");
    }
    // validate -> user_id
    let resp = client
        .get(&cfg.twitch_validate_url)
        .header("Authorization", format!("OAuth {token}"))
        .send()
        .await
        .context("GET oauth2/validate")?;
    if resp.status() == 401 {
        return Err(Unauthorized.into());
    }
    let v: Value = resp
        .error_for_status()
        .context("GET oauth2/validate (token rejected)")?
        .json()
        .await
        .context("parse validate response")?;
    let sender_id = v
        .get("user_id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("validate: no user_id"))?
        .to_string();

    // channel login -> broadcaster_id
    let url = format!("{}/users?login={channel}", cfg.twitch_helix_base);
    let v: Value = client
        .get(&url)
        .header("Client-Id", &cfg.twitch_client_id)
        .bearer_auth(token)
        .send()
        .await
        .with_context(|| format!("GET {url}"))?
        .error_for_status()
        .with_context(|| format!("GET {url}"))?
        .json()
        .await
        .context("parse helix/users")?;
    let broadcaster_id = v
        .pointer("/data/0/id")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("no twitch user {channel:?}"))?
        .to_string();

    let url = format!("{}/chat/messages", cfg.twitch_helix_base);
    let resp = client
        .post(&url)
        .header("Client-Id", &cfg.twitch_client_id)
        .bearer_auth(token)
        .json(&json!({
            "broadcaster_id": broadcaster_id,
            "sender_id": sender_id,
            "message": message,
        }))
        .send()
        .await
        .context("POST helix/chat/messages")?;
    let status = resp.status();
    if status.as_u16() == 401 {
        return Err(Unauthorized.into());
    }
    if status.as_u16() == 429 {
        bail!("rate limited (429) {}", rate_limit_note(&resp));
    }
    let v: Value = resp
        .error_for_status()
        .context("POST helix/chat/messages")?
        .json()
        .await
        .context("parse chat/messages response")?;
    let first = v
        .pointer("/data/0")
        .ok_or_else(|| anyhow!("chat/messages: empty data"))?;
    if first.get("is_sent").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    let reason = first
        .pointer("/drop_reason/message")
        .or_else(|| first.pointer("/drop_reason/code"))
        .and_then(Value::as_str)
        .unwrap_or("unknown reason");
    bail!("message dropped: {reason}");
}

async fn kick_send(
    client: &reqwest::Client,
    cfg: &SendConfig,
    token: &str,
    info: &ChannelInfo,
    message: &str,
) -> Result<()> {
    let url = format!("{}/chat", cfg.kick_public_base);
    let resp = client
        .post(&url)
        .bearer_auth(token)
        .json(&json!({
            "broadcaster_user_id": info.broadcaster_user_id,
            "content": message,
            "type": "user",
        }))
        .send()
        .await
        .context("POST public/v1/chat")?;
    let status = resp.status();
    if status.as_u16() == 401 {
        return Err(Unauthorized.into());
    }
    if status.as_u16() == 429 {
        bail!("rate limited (429) {}", rate_limit_note(&resp));
    }
    let v: Value = resp
        .error_for_status()
        .context("POST public/v1/chat")?
        .json()
        .await
        .context("parse kick chat response")?;
    if v.pointer("/data/is_sent").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    bail!("kick did not confirm the send (is_sent != true)");
}

/// Send once with the given access token. Never retried on timeout (a
/// retry could double-post); the 401 retry lives in `send_flow`.
pub async fn send_with_token(
    platform: Platform,
    channel: &str,
    message: &str,
    token: &str,
    cfg: &SendConfig,
) -> Result<()> {
    if message.chars().count() > MAX_CHARS {
        bail!(
            "message is {} chars, max {MAX_CHARS}",
            message.chars().count()
        );
    }
    if platform == Platform::Kick && message.len() > KICK_MAX_BYTES {
        bail!(
            "kick message is {} bytes, max {KICK_MAX_BYTES}",
            message.len()
        );
    }
    let client = crate::http::client()?;
    match platform {
        Platform::Twitch => twitch_send(&client, cfg, token, channel, message).await,
        Platform::Kick => {
            let info = lookup_channel(&client, &cfg.kick, channel).await?;
            kick_send(&client, cfg, token, &info, message).await
        }
    }
}

/// Send with one refresh+resend on 401. `refresh` is injectable so tests
/// can count calls without the OS keychain.
pub async fn send_flow(
    platform: Platform,
    channel: &str,
    message: &str,
    cfg: &SendConfig,
    token: String,
    mut refresh: impl AsyncFnMut() -> Result<String>,
) -> Result<()> {
    match send_with_token(platform, channel, message, &token, cfg).await {
        Ok(()) => Ok(()),
        Err(e) => {
            if e.downcast_ref::<Unauthorized>().is_some() {
                let t2 = refresh().await?;
                send_with_token(platform, channel, message, &t2, cfg).await
            } else {
                Err(e)
            }
        }
    }
}

/// Refresh the token if it expires within 60 s, send, and retry once
/// after a 401 with a freshly refreshed token.
pub async fn send_message(platform: Platform, channel: &str, message: &str) -> Result<()> {
    let cfg = SendConfig::production(platform)?;
    let token = crate::auth::get_access_token(platform).await?;
    send_flow(platform, channel, message, &cfg, token, async move || {
        let client = crate::http::client()?;
        let tokens = crate::auth::load_tokens(platform)
            .await?
            .ok_or_else(|| not_logged_in(platform))?;
        let t = crate::auth::refresh_tokens(&client, platform, &tokens).await?;
        Ok(t.access_token.as_str().to_string())
    })
    .await?;
    eprintln!("sent to {} {channel}", platform.name());
    Ok(())
}
