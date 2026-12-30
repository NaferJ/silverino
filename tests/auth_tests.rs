use silverino::auth::{CallbackParse, Secret, parse_callback_path};

#[test]
fn pkce_rfc7636_appendix_b() {
    // RFC 7636 appendix B test vector
    let verifier = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    assert_eq!(
        silverino::auth::challenge_from_verifier(verifier),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
}

#[test]
fn callback_code_and_state() {
    match parse_callback_path("/callback?code=abc123&state=xyz") {
        CallbackParse::Code { code, state } => {
            assert_eq!(code, "abc123");
            assert_eq!(state, "xyz");
        }
        _ => panic!("expected code"),
    }
}

#[test]
fn callback_stray_path() {
    assert!(matches!(
        parse_callback_path("/favicon.ico"),
        CallbackParse::NotCallback
    ));
    assert!(matches!(
        parse_callback_path("/callback2?code=x&state=y"),
        CallbackParse::NotCallback
    ));
}

#[test]
fn callback_error_param() {
    match parse_callback_path("/callback?error=access_denied&state=xyz") {
        CallbackParse::Error { error, .. } => assert_eq!(error, "access_denied"),
        _ => panic!("expected error"),
    }
}

#[test]
fn callback_missing_state() {
    match parse_callback_path("/callback?code=abc") {
        CallbackParse::Error { .. } => {}
        _ => panic!("expected error"),
    }
}

#[test]
fn secret_debug_is_redacted() {
    let s = Secret::new_for_test("hunter2");
    let dbg = format!("{s:?}");
    assert_eq!(dbg, "<redacted>");
    assert!(!dbg.contains("hunter2"));
    let disp = format!("{s}");
    assert_eq!(disp, "<redacted>");
}

// --- review round 2 additions ---

#[test]
fn percent_decoding_and_garbage_does_not_panic() {
    match parse_callback_path("/callback?code=a%20b&state=c%2Bd") {
        CallbackParse::Code { code, state } => {
            assert_eq!(code, "a b");
            assert_eq!(state, "c+d");
        }
        _ => panic!("expected code"),
    }
    // malformed percent encoding must not panic
    let _ = parse_callback_path("/callback?code=%é&state=x");
}

#[test]
fn ok_response_content_length_matches_body() {
    let resp = silverino::auth::http_response(
        200,
        "<!doctype html><title>silverino</title><p>You can close this tab.</p>",
    );
    let cl: usize = resp
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
        .unwrap()
        .split(':')
        .nth(1)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let body = resp.split("\r\n\r\n").nth(1).unwrap();
    assert_eq!(cl, body.len(), "content-length must equal body bytes");
    assert_eq!(cl, 69);
}

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn callback_client(port: u16, req: &str) -> String {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    s.write_all(req.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    loop {
        let n = s.read(&mut chunk).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if buf.len() > 4096 {
            break;
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

#[tokio::test]
async fn silent_preconnect_does_not_block_real_callback() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(silverino::auth::wait_for_callback(listener, "STATE"));
    // browser-style preconnect that sends nothing
    let _silent = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let resp = callback_client(
        port,
        "GET /callback?code=THECODE&state=STATE HTTP/1.1\r\nhost: x\r\n\r\n",
    )
    .await;
    let code = task.await.unwrap().expect("callback failed");
    assert_eq!(code, "THECODE");
    assert!(resp.contains("200"));
}

#[tokio::test]
async fn wrong_state_does_not_end_the_wait() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(silverino::auth::wait_for_callback(listener, "RIGHT"));
    let bad = callback_client(port, "GET /callback?code=X&state=WRONG HTTP/1.1\r\n\r\n").await;
    assert!(
        bad.contains("400") || bad.contains("404") || bad.contains("fail"),
        "{bad}"
    );
    let good = callback_client(port, "GET /callback?code=OK&state=RIGHT HTTP/1.1\r\n\r\n").await;
    assert!(good.contains("200"));
    let code = task.await.unwrap().expect("callback failed");
    assert_eq!(code, "OK");
}

#[tokio::test]
async fn error_callback_with_matching_state_fails() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(silverino::auth::wait_for_callback(listener, "S"));
    let resp = callback_client(
        port,
        "GET /callback?error=access_denied&state=S HTTP/1.1\r\n\r\n",
    )
    .await;
    let err = task.await.unwrap().expect_err("expected failure");
    assert!(format!("{err:#}").contains("access_denied"), "{err:#}");
    assert!(resp.contains("fail") || resp.contains("400"), "{resp}");
}

#[tokio::test]
async fn stray_path_gets_404_and_wait_continues() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(silverino::auth::wait_for_callback(listener, "S"));
    let stray = callback_client(port, "GET /favicon.ico HTTP/1.1\r\n\r\n").await;
    assert!(stray.contains("404"), "{stray}");
    let good = callback_client(port, "GET /callback?code=C2&state=S HTTP/1.1\r\n\r\n").await;
    assert!(good.contains("200"));
    assert_eq!(task.await.unwrap().unwrap(), "C2");
}

/// Exercises the real OS keychain: store a ~1000-char token pair under a
/// test-only service name, read it back, delete it, confirm it is gone.
/// Run with: cargo test --test auth_tests -- --ignored
#[test]
#[ignore = "hits the real OS keychain"]
fn keychain_roundtrip_windows() {
    use silverino::auth::{Tokens, delete_tokens_sync, load_tokens_sync, store_tokens_sync};
    use silverino::event::Platform;

    let service = "silverino-test-keychain";
    let tokens = Tokens {
        access_token: silverino::auth::Secret::new_for_test(&"a".repeat(500)),
        refresh_token: Some(silverino::auth::Secret::new_for_test(&"r".repeat(500))),
        expires_at: 1_800_000_000,
    };

    store_tokens_sync(service, Platform::Twitch, &tokens).expect("store");
    let back = load_tokens_sync(service, Platform::Twitch)
        .expect("load")
        .expect("entry missing after store");
    assert_eq!(back.access_token.as_str().len(), 500);
    assert_eq!(
        back.refresh_token.as_ref().map(|r| r.as_str().len()),
        Some(500)
    );
    assert_eq!(back.expires_at, 1_800_000_000);

    delete_tokens_sync(service, Platform::Twitch).expect("delete");
    let gone = load_tokens_sync(service, Platform::Twitch).expect("load after delete");
    assert!(gone.is_none(), "entry still present after delete");
}
