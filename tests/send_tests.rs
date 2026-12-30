mod common;

use silverino::event::Platform;
use silverino::kick::KickConfig;
use silverino::send::{SendConfig, send_with_token};
use std::time::Duration;
use tokio::sync::mpsc;

fn cfg(port: u16) -> SendConfig {
    SendConfig {
        twitch_validate_url: format!("http://127.0.0.1:{port}/validate"),
        twitch_helix_base: format!("http://127.0.0.1:{port}/helix"),
        kick_public_base: format!("http://127.0.0.1:{port}/public/v1"),
        kick: KickConfig {
            api_base: format!("http://127.0.0.1:{port}/api/v2"),
            realtime_base: format!("http://127.0.0.1:{port}/realtime"),
            allow_insecure_ws: true,
            refresh_margin: Duration::from_secs(60),
            silence_margin: Duration::from_secs(10),
            connect_timeout: Duration::from_secs(15),
            subscribe_timeout: Duration::from_secs(15),
            lookup_attempts: 2,
            lookup_base_delay: Duration::from_millis(10),
        },
        twitch_client_id: "test-client-id".into(),
    }
}

/// Server records (method, path, body) for every request.
async fn serve<F>(responses: F) -> (u16, mpsc::Receiver<(String, String, String)>)
where
    F: Fn(&str, &str) -> (u16, String) + Send + Sync + 'static,
{
    let (listener, port) = common::listen().await;
    let (tx, rx) = mpsc::channel(64);
    tokio::spawn(async move {
        let responses = responses;
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let req = common::read_request(&mut stream).await;
            let (method, path) = common::request_line_parts(&req);
            let body = common::request_body(&req);
            let (status, resp) = responses(&method, &path);
            let _ = tx.send((method, path, body)).await;
            common::respond_json(&mut stream, status, &resp).await;
        }
    });
    (port, rx)
}

#[tokio::test]
async fn twitch_send_posts_correct_body() {
    let (port, mut seen) = serve(|method, path| match (method, path) {
        ("GET", "/validate") => (200, r#"{"user_id":"111"}"#.into()),
        (m, p) if m == "GET" && p.starts_with("/helix/users") => {
            (200, r#"{"data":[{"id":"222"}]}"#.into())
        }
        ("POST", "/helix/chat/messages") => (200, r#"{"data":[{"is_sent":true}]}"#.into()),
        _ => (404, "{}".into()),
    })
    .await;

    send_with_token(
        Platform::Twitch,
        "testchan",
        "hello mods",
        "tok",
        &cfg(port),
    )
    .await
    .expect("send failed");

    let mut post_body = None;
    while let Ok((m, p, b)) = seen.try_recv() {
        if m == "POST" {
            post_body = Some(b);
            assert_eq!(p, "/helix/chat/messages");
        }
    }
    let v: serde_json::Value = serde_json::from_str(&post_body.expect("no POST")).unwrap();
    assert_eq!(v["broadcaster_id"], "222");
    assert_eq!(v["sender_id"], "111");
    assert_eq!(v["message"], "hello mods");
}

#[tokio::test]
async fn twitch_is_sent_false_reports_drop_reason() {
    let (port, _seen) = serve(|method, path| {
        match (method, path) {
            ("GET", "/validate") => (200, r#"{"user_id":"111"}"#.into()),
            (m, p) if m == "GET" && p.starts_with("/helix/users") => {
                (200, r#"{"data":[{"id":"222"}]}"#.into())
            }
            ("POST", "/helix/chat/messages") => (
                200,
                r#"{"data":[{"is_sent":false,"drop_reason":{"code":"msg_rejected","message":"banned word"}}]}"#.into(),
            ),
            _ => (404, "{}".into()),
        }
    })
    .await;

    let err = send_with_token(Platform::Twitch, "testchan", "hi", "tok", &cfg(port))
        .await
        .expect_err("expected failure");
    assert!(
        format!("{err:#}").contains("banned word"),
        "error should carry drop_reason: {err:#}"
    );
}

#[tokio::test]
async fn kick_send_posts_correct_body() {
    let (port, mut seen) = serve(|method, path| match (method, path) {
        (m, p) if m == "GET" && p.starts_with("/api/v2/channels/") => (
            200,
            r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.into(),
        ),
        ("POST", "/public/v1/chat") => (200, r#"{"data":{"is_sent":true}}"#.into()),
        _ => (404, "{}".into()),
    })
    .await;

    send_with_token(Platform::Kick, "testchan", "hi kick", "tok", &cfg(port))
        .await
        .expect("send failed");

    let mut post_body = None;
    while let Ok((m, p, b)) = seen.try_recv() {
        if m == "POST" {
            post_body = Some(b);
            assert_eq!(p, "/public/v1/chat");
        }
    }
    let v: serde_json::Value = serde_json::from_str(&post_body.expect("no POST")).unwrap();
    assert_eq!(v["broadcaster_user_id"], 77);
    assert_eq!(v["content"], "hi kick");
    assert_eq!(v["type"], "user");
}

#[tokio::test]
async fn kick_is_sent_false_fails() {
    let (port, _seen) = serve(|method, path| match (method, path) {
        (m, p) if m == "GET" && p.starts_with("/api/v2/channels/") => (
            200,
            r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.into(),
        ),
        ("POST", "/public/v1/chat") => (200, r#"{"data":{"is_sent":false}}"#.into()),
        _ => (404, "{}".into()),
    })
    .await;

    let err = send_with_token(Platform::Kick, "testchan", "hi", "tok", &cfg(port))
        .await
        .expect_err("expected failure");
    assert!(format!("{err:#}").contains("is_sent"), "{err:#}");
}

#[tokio::test]
async fn over_500_chars_rejected() {
    let long = "x".repeat(501);
    let (port, _seen) = serve(|_, _| (404, "{}".into())).await;
    let err = send_with_token(Platform::Kick, "c", &long, "tok", &cfg(port))
        .await
        .expect_err("expected failure");
    assert!(format!("{err:#}").contains("500"));
}

#[tokio::test]
async fn ws_url_validation_production_rules() {
    use silverino::kick::validate_ws_url;
    assert!(validate_ws_url("wss://kick.com/socket", false).is_ok());
    assert!(validate_ws_url("wss://ws-us1.pusher.kick.com/x", false).is_ok());
    assert!(validate_ws_url("ws://kick.com/x", false).is_err());
    assert!(validate_ws_url("wss://evil.com/x", false).is_err());
    assert!(validate_ws_url("wss://kick.com.evil.com/x", false).is_err());
    assert!(validate_ws_url("ws://127.0.0.1:9/x", true).is_ok());
}

// --- review round 2 additions ---

#[tokio::test]
async fn unicode_chars_under_500_pass() {
    let msg = "ñ".repeat(300); // 300 chars, 600 bytes
    let (port, mut seen) = serve(|method, path| match (method, path) {
        (m, p) if m == "GET" && p.starts_with("/api/v2/channels/") => (
            200,
            r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.into(),
        ),
        ("POST", "/public/v1/chat") => (200, r#"{"data":{"is_sent":true}}"#.into()),
        _ => (404, "{}".into()),
    })
    .await;
    send_with_token(Platform::Kick, "testchan", &msg, "tok", &cfg(port))
        .await
        .expect("300 unicode chars must be accepted");
    let mut posts = 0;
    while let Ok((m, _, _)) = seen.try_recv() {
        if m == "POST" {
            posts += 1;
        }
    }
    assert_eq!(posts, 1);
}

#[tokio::test]
async fn over_500_chars_still_rejected() {
    let msg = "ñ".repeat(501);
    let (port, _seen) = serve(|_, _| (404, "{}".into())).await;
    let err = send_with_token(Platform::Kick, "c", &msg, "tok", &cfg(port))
        .await
        .expect_err("expected failure");
    assert!(format!("{err:#}").contains("500"));
}

/// 401 on the first send -> one refresh, one resend, success.
#[tokio::test]
async fn unauthorized_triggers_single_refresh_and_resend() {
    let posts = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let posts2 = posts.clone();
    let (port, mut seen) = serve(move |method, path| match (method, path) {
        (m, p) if m == "GET" && p.starts_with("/api/v2/channels/") => (
            200,
            r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.into(),
        ),
        ("POST", "/public/v1/chat") => {
            if posts2.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 0 {
                (401, r#"{"error":"unauthorized"}"#.into())
            } else {
                (200, r#"{"data":{"is_sent":true}}"#.into())
            }
        }
        _ => (404, "{}".into()),
    })
    .await;

    let refreshes = std::cell::Cell::new(0u32);
    let refresh = async || {
        refreshes.set(refreshes.get() + 1);
        Ok("fresh-tok".to_string())
    };
    silverino::send::send_flow(
        Platform::Kick,
        "testchan",
        "hi",
        &cfg(port),
        "tok".into(),
        refresh,
    )
    .await
    .expect("send failed");
    assert_eq!(refreshes.get(), 1);
    let mut n = 0;
    while let Ok((m, _, _)) = seen.try_recv() {
        if m == "POST" {
            n += 1;
        }
    }
    assert_eq!(n, 2, "expected initial POST + one resend");
}

/// 401 twice -> error, no third attempt.
#[tokio::test]
async fn double_unauthorized_fails() {
    let (port, mut seen) = serve(|method, path| match (method, path) {
        (m, p) if m == "GET" && p.starts_with("/api/v2/channels/") => (
            200,
            r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.into(),
        ),
        ("POST", "/public/v1/chat") => (401, r#"{"error":"unauthorized"}"#.into()),
        _ => (404, "{}".into()),
    })
    .await;
    let refresh = async || Ok("tok2".to_string());
    let err =
        silverino::send::send_flow(Platform::Kick, "c", "hi", &cfg(port), "t".into(), refresh)
            .await
            .expect_err("expected failure");
    assert!(
        format!("{err:#}").contains("401") || format!("{err:#}").contains("unauthor"),
        "{err:#}"
    );
    let mut n = 0;
    while let Ok((m, _, _)) = seen.try_recv() {
        if m == "POST" {
            n += 1;
        }
    }
    assert_eq!(n, 2);
}

/// 500 -> error, no refresh, no resend.
#[tokio::test]
async fn server_error_not_retried() {
    let (port, mut seen) = serve(|method, path| match (method, path) {
        (m, p) if m == "GET" && p.starts_with("/api/v2/channels/") => (
            200,
            r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.into(),
        ),
        ("POST", "/public/v1/chat") => (500, r#"{"error":"boom"}"#.into()),
        _ => (404, "{}".into()),
    })
    .await;
    let refresh = async || panic!("refresh must not run on 500");
    let err =
        silverino::send::send_flow(Platform::Kick, "c", "hi", &cfg(port), "t".into(), refresh)
            .await
            .expect_err("expected failure");
    assert!(
        format!("{err:#}").contains("500") || format!("{err:#}").contains("status"),
        "{err:#}"
    );
    let mut n = 0;
    while let Ok((m, _, _)) = seen.try_recv() {
        if m == "POST" {
            n += 1;
        }
    }
    assert_eq!(n, 1);
}

/// Kick send config must not require TWITCH_CLIENT_ID.
#[test]
fn production_config_kick_needs_no_twitch_env() {
    unsafe {
        std::env::remove_var("TWITCH_CLIENT_ID");
        std::env::set_var("KICK_CLIENT_ID", "kid");
        std::env::set_var("KICK_CLIENT_SECRET", "ksec");
    }
    let c = SendConfig::production(Platform::Kick).expect("kick config failed");
    assert!(c.kick_public_base.contains("kick.com"));
    // and without kick env it must fail
    unsafe {
        std::env::remove_var("KICK_CLIENT_ID");
    }
    assert!(SendConfig::production(Platform::Kick).is_err());
    unsafe {
        std::env::set_var("KICK_CLIENT_ID", "kid");
    }
}

/// The not-logged-in message must name the login command.
#[test]
fn missing_login_names_the_command() {
    let e = silverino::send::not_logged_in(Platform::Twitch);
    let s = format!("{e:#}");
    assert!(s.contains("silverino login twitch"), "{s}");
}

#[tokio::test]
async fn twitch_channel_is_validated_before_any_request() {
    let (port, mut seen) = serve(|_, _| (200, "{}".into())).await;
    let err = send_with_token(Platform::Twitch, "a&login=b", "hi", "tok", &cfg(port))
        .await
        .expect_err("expected failure");
    assert!(format!("{err:#}").contains("invalid twitch channel"));
    assert!(seen.try_recv().is_err(), "no request should be sent");
}
