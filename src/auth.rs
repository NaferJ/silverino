use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::event::Platform;

const CALLBACK_PORT: u16 = 38417;
pub const REDIRECT_URI: &str = "http://localhost:38417/callback";

fn unix_s() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// A token value whose Debug output never leaks the secret.
#[derive(Clone)]
pub struct Secret(String);

impl Secret {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[doc(hidden)]
    pub fn new_for_test(s: &str) -> Self {
        Secret(s.to_string())
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl serde::Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(Secret(String::deserialize(d)?))
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Tokens {
    pub access_token: Secret,
    pub refresh_token: Option<Secret>,
    /// unix seconds
    pub expires_at: i64,
}

impl Tokens {
    fn expires_soon(&self) -> bool {
        self.expires_at <= unix_s() + 60
    }
}

// Keyring calls are synchronous and can block; they run on the blocking pool.
// The service name is injectable so tests can use their own namespace.
pub(crate) const SERVICE: &str = "silverino";

/// The platform credential store is registered once, on first use.
/// Linux has no store yet, so sign-in is not available there.
static STORE_INIT: std::sync::LazyLock<Result<()>> = std::sync::LazyLock::new(|| {
    #[cfg(target_os = "macos")]
    keyring_core::set_default_store(apple_native_keyring_store::keychain::Store::new()?);
    #[cfg(windows)]
    keyring_core::set_default_store(windows_native_keyring_store::Store::new()?);
    #[cfg(not(any(target_os = "macos", windows)))]
    bail!("sign-in is not supported on this system yet: no credential store");
    #[cfg(any(target_os = "macos", windows))]
    Ok(())
});

fn keyring_entry(service: &str, platform: Platform) -> Result<keyring_core::Entry> {
    STORE_INIT
        .as_ref()
        .map_err(|e| anyhow!("keyring store init: {e}"))?;
    keyring_core::Entry::new(service, platform.name())
        .map_err(|e| anyhow!("keyring unavailable: {e}"))
}

#[doc(hidden)]
pub fn load_tokens_sync(service: &str, platform: Platform) -> Result<Option<Tokens>> {
    match keyring_entry(service, platform)?.get_password() {
        Ok(json) => {
            let t: Tokens = serde_json::from_str(&json).context("parse stored tokens")?;
            Ok(Some(t))
        }
        Err(keyring_core::Error::NoEntry) => Ok(None),
        Err(e) => Err(anyhow!("keyring read: {e}")),
    }
}

#[doc(hidden)]
pub fn store_tokens_sync(service: &str, platform: Platform, tokens: &Tokens) -> Result<()> {
    let json = serde_json::to_string(tokens).context("serialize tokens")?;
    keyring_entry(service, platform)?
        .set_password(&json)
        .map_err(|e| anyhow!("keyring write: {e}"))
}

#[doc(hidden)]
pub fn delete_tokens_sync(service: &str, platform: Platform) -> Result<()> {
    keyring_entry(service, platform)?
        .delete_credential()
        .map_err(|e| anyhow!("keyring delete: {e}"))
}

pub async fn load_tokens(platform: Platform) -> Result<Option<Tokens>> {
    tokio::task::spawn_blocking(move || load_tokens_sync(SERVICE, platform))
        .await
        .context("keyring task")?
}

async fn store_tokens(platform: Platform, tokens: Tokens) -> Result<()> {
    tokio::task::spawn_blocking(move || store_tokens_sync(SERVICE, platform, &tokens))
        .await
        .context("keyring task")?
}

// --- PKCE ------------------------------------------------------------------

fn random_string(len: usize) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    (0..len)
        .map(|_| {
            let i = rand::random_range(0..ALPHABET.len());
            ALPHABET[i] as char
        })
        .collect()
}

/// RFC 7636: BASE64URL-ENCODE(SHA256(ASCII(verifier)))
pub fn challenge_from_verifier(verifier: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

struct Pkce {
    verifier: String,
    challenge: String,
    state: String,
}

fn new_pkce() -> Pkce {
    let verifier = random_string(64);
    Pkce {
        challenge: challenge_from_verifier(&verifier),
        verifier,
        state: random_string(24),
    }
}

// --- loopback callback ------------------------------------------------------

#[derive(Debug)]
pub enum CallbackParse {
    Code {
        code: String,
        state: String,
    },
    /// error= came back; state is checked before it can end the wait
    Error {
        error: String,
        state: Option<String>,
    },
    NotCallback,
}

/// Parse the request path of `GET /callback?...`. Anything not under
/// /callback is a stray request (favicon etc).
pub fn parse_callback_path(path: &str) -> CallbackParse {
    let (p, query) = match path.split_once('?') {
        Some((p, q)) => (p, q),
        None => (path, ""),
    };
    if p != "/callback" {
        return CallbackParse::NotCallback;
    }
    let mut code = None;
    let mut state = None;
    let mut err = None;
    for (k, v) in url::form_urlencoded::parse(query.as_bytes()) {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => err = Some(v.into_owned()),
            _ => {}
        }
    }
    if let Some(e) = err {
        return CallbackParse::Error { error: e, state };
    }
    match (code, state) {
        (Some(code), Some(state)) => CallbackParse::Code { code, state },
        (_, st) => CallbackParse::Error {
            error: "missing code or state".into(),
            state: st,
        },
    }
}

const OK_BODY: &str = "<!doctype html><title>silverino</title><p>You can close this tab.</p>";
const FAIL_BODY: &str =
    "<!doctype html><title>silverino</title><p>Sign-in failed. Check the terminal.</p>";

pub fn http_response(status: u16, body: &str) -> String {
    let status_text = match status {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Error",
    };
    format!(
        "HTTP/1.1 {status} {status_text}\r\ncontent-type: text/html\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

enum CallbackOutcome {
    Code(String),
    Failed(String),
}

/// Handle one connection: read until the end of the request line (capped
/// at 8 KB, 5 s), respond, and report an outcome only when a callback
/// carries our state.
async fn handle_connection(mut sock: TcpStream, expected_state: &str) -> Option<CallbackOutcome> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let found = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let n = sock.read(&mut chunk).await.ok()?;
            if n == 0 {
                return Some(());
            }
            buf.extend_from_slice(&chunk[..n]);
            if buf.windows(2).any(|w| w == b"\r\n") || buf.len() > 8192 {
                return Some(());
            }
        }
    })
    .await;
    if found.is_err() {
        // silent preconnect or too slow — close and keep waiting
        return None;
    }
    let req = String::from_utf8_lossy(&buf);
    let mut parts = req.split_whitespace();
    let method = parts.next().unwrap_or("");
    let path = parts.next().unwrap_or("");
    if method != "GET" {
        let _ = sock.write_all(http_response(404, "").as_bytes()).await;
        return None;
    }
    match parse_callback_path(path) {
        CallbackParse::NotCallback => {
            let _ = sock.write_all(http_response(404, "").as_bytes()).await;
            None
        }
        CallbackParse::Code { code, state } => {
            if state == expected_state {
                let _ = sock.write_all(http_response(200, OK_BODY).as_bytes()).await;
                Some(CallbackOutcome::Code(code))
            } else {
                let _ = sock
                    .write_all(http_response(400, FAIL_BODY).as_bytes())
                    .await;
                None
            }
        }
        CallbackParse::Error { error, state } => {
            if state.as_deref() == Some(expected_state) {
                let _ = sock
                    .write_all(http_response(400, FAIL_BODY).as_bytes())
                    .await;
                Some(CallbackOutcome::Failed(error))
            } else {
                let _ = sock
                    .write_all(http_response(400, FAIL_BODY).as_bytes())
                    .await;
                None
            }
        }
    }
}

/// Wait for the OAuth callback. Only a GET /callback whose state equals
/// ours can end the wait (code -> success, error -> failure); every other
/// connection — stray path, wrong state, silent preconnect — is answered
/// or dropped and the wait continues.
pub async fn wait_for_callback(listener: TcpListener, expected_state: &str) -> Result<String> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    let (done_tx, mut done_rx) = tokio::sync::mpsc::channel::<CallbackOutcome>(8);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => {
                bail!("timed out waiting for the OAuth callback (3 min)");
            }
            outcome = done_rx.recv() => match outcome {
                Some(CallbackOutcome::Code(c)) => return Ok(c),
                Some(CallbackOutcome::Failed(e)) => bail!("authorization failed: {e}"),
                None => bail!("callback worker channel closed"),
            },
            accepted = listener.accept() => {
                let (sock, _) = accepted.context("accept callback connection")?;
                let state = expected_state.to_string();
                let tx = done_tx.clone();
                tokio::spawn(async move {
                    if let Some(outcome) = handle_connection(sock, &state).await {
                        let _ = tx.send(outcome).await;
                    }
                });
            }
        }
    }
}

// --- provider specifics ------------------------------------------------------

fn client_id(platform: Platform) -> Result<String> {
    let key = match platform {
        Platform::Twitch => "TWITCH_CLIENT_ID",
        Platform::Kick => "KICK_CLIENT_ID",
    };
    std::env::var(key).with_context(|| {
        format!("{key} is not set — register the app and put it in .env (see .env.example)")
    })
}

fn kick_secret() -> Result<String> {
    std::env::var("KICK_CLIENT_SECRET").context("KICK_CLIENT_SECRET is not set (see .env.example)")
}

fn authorize_url(platform: Platform, pkce: &Pkce, client_id: &str) -> Result<String> {
    let (base, scope) = match platform {
        Platform::Twitch => ("https://id.twitch.tv/oauth2/authorize", "user:write:chat"),
        Platform::Kick => ("https://id.kick.com/oauth/authorize", "chat:write"),
    };
    let mut u = url::Url::parse(base).context("authorize url")?;
    u.query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", client_id)
        .append_pair("redirect_uri", REDIRECT_URI)
        .append_pair("scope", scope)
        .append_pair("state", &pkce.state)
        .append_pair("code_challenge", &pkce.challenge)
        .append_pair("code_challenge_method", "S256");
    Ok(u.to_string())
}

fn token_url(platform: Platform) -> &'static str {
    match platform {
        Platform::Twitch => "https://id.twitch.tv/oauth2/token",
        Platform::Kick => "https://id.kick.com/oauth/token",
    }
}

fn tokens_from_response(v: &Value) -> Result<Tokens> {
    let access = v
        .get("access_token")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("token response without access_token"))?;
    let refresh = v
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::to_string);
    let expires_in = v.get("expires_in").and_then(Value::as_i64).unwrap_or(3600);
    Ok(Tokens {
        access_token: Secret(access.to_string()),
        refresh_token: refresh.map(Secret),
        expires_at: unix_s() + expires_in,
    })
}

/// On a failed token call, report the HTTP status plus only the
/// `error`, `error_description` and `message` fields — never the raw body.
async fn token_response_json(resp: reqwest::Response, what: &str) -> Result<Value> {
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        let v: Value = serde_json::from_str(&body).unwrap_or_default();
        let mut parts = Vec::new();
        for k in ["error", "error_description", "message"] {
            if let Some(s) = v.get(k).and_then(Value::as_str) {
                parts.push(format!("{k}: {s}"));
            }
        }
        bail!(
            "{what}: HTTP {status}{}",
            if parts.is_empty() {
                String::new()
            } else {
                format!(" — {}", parts.join("; "))
            }
        );
    }
    resp.json()
        .await
        .with_context(|| format!("parse {what} response"))
}

async fn exchange_code(
    client: &reqwest::Client,
    platform: Platform,
    code: &str,
    pkce: &Pkce,
) -> Result<Tokens> {
    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "authorization_code".into()),
        ("code", code.to_string()),
        ("code_verifier", pkce.verifier.clone()),
        ("redirect_uri", REDIRECT_URI.into()),
        ("client_id", client_id(platform)?),
    ];
    if platform == Platform::Kick {
        form.push(("client_secret", kick_secret()?));
    }
    let resp = client
        .post(token_url(platform))
        .form(&form)
        .send()
        .await
        .context("token exchange")?;
    let v = token_response_json(resp, "token exchange").await?;
    tokens_from_response(&v)
}

/// Refresh tokens: always store the new refresh token (Twitch public-client
/// refresh tokens are single use).
pub async fn refresh_tokens(
    client: &reqwest::Client,
    platform: Platform,
    tokens: &Tokens,
) -> Result<Tokens> {
    let refresh = tokens
        .refresh_token
        .as_ref()
        .ok_or_else(|| anyhow!("no refresh token stored"))?;
    let mut form: Vec<(&str, String)> = vec![
        ("grant_type", "refresh_token".into()),
        ("refresh_token", refresh.as_str().to_string()),
        ("client_id", client_id(platform)?),
    ];
    if platform == Platform::Kick {
        form.push(("client_secret", kick_secret()?));
    }
    let resp = client
        .post(token_url(platform))
        .form(&form)
        .send()
        .await
        .context("token refresh")?;
    let v = token_response_json(resp, "token refresh").await?;
    let mut t = tokens_from_response(&v)?;
    if t.refresh_token.is_none() {
        t.refresh_token = tokens.refresh_token.clone();
    }
    store_tokens(platform, t.clone()).await?;
    Ok(t)
}

/// A valid access token, refreshing when it expires within 60 s.
pub async fn get_access_token(platform: Platform) -> Result<String> {
    let client = crate::http::client()?;
    let mut tokens = load_tokens(platform)
        .await?
        .ok_or_else(|| crate::send::not_logged_in(platform))?;
    if tokens.expires_soon() {
        tokens = refresh_tokens(&client, platform, &tokens).await?;
    }
    Ok(tokens.access_token.as_str().to_string())
}

/// Full login flow: PKCE + state, listener bound before the browser opens,
/// token exchange, store in the OS keychain.
pub async fn login(platform: Platform) -> Result<()> {
    let cid = client_id(platform)?;
    if platform == Platform::Kick {
        kick_secret()?;
    }
    let pkce = new_pkce();
    let listener = TcpListener::bind(("127.0.0.1", CALLBACK_PORT))
        .await
        .with_context(|| format!("bind 127.0.0.1:{CALLBACK_PORT}"))?;
    let url = authorize_url(platform, &pkce, &cid)?;
    eprintln!("Opening the browser for {} authorization…", platform.name());
    eprintln!("If it does not open, visit:\n{url}");
    if let Err(e) = open::that(&url) {
        eprintln!("(could not open the browser: {e})");
    }
    let code = wait_for_callback(listener, &pkce.state).await?;
    let client = crate::http::client()?;
    let tokens = exchange_code(&client, platform, &code, &pkce).await?;
    store_tokens(platform, tokens).await?;
    eprintln!("Signed in to {}.", platform.name());
    Ok(())
}
