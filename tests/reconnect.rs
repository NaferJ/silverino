mod common;

use futures_util::{SinkExt, StreamExt};
use silverino::event::Event;
use silverino::kick::KickConfig;
use silverino::twitch::TwitchConfig;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

const T: Duration = Duration::from_secs(20);

/// Local ws server delivers one message, drops the connection; the client
/// must reconnect, re-JOIN/re-subscribe, and deliver a second message.
#[tokio::test]
async fn twitch_reconnects_and_redelivers() {
    let (listener, port) = common::listen().await;
    let joins = Arc::new(AtomicUsize::new(0));
    let joins2 = joins.clone();

    let server = tokio::spawn(async move {
        for round in 0..2u32 {
            let (stream, _) = listener.accept().await.expect("accept");
            let mut ws = common::accept_ws(stream).await;
            // read registration until JOIN
            loop {
                match ws.next().await {
                    Some(Ok(Message::Text(t))) => {
                        if t.split("\r\n").any(|l| l.starts_with("JOIN")) {
                            joins2.fetch_add(1, Ordering::Relaxed);
                            break;
                        }
                    }
                    _ => return,
                }
            }
            ws.send(Message::text(
                "@room-id=9 :tmi.twitch.tv ROOMSTATE #testchan\r\n".to_string(),
            ))
            .await
            .expect("send roomstate");
            ws.send(Message::text(format!(
                "@id=m{round};display-name=Tester;tmi-sent-ts=1 \
                 :tester!tester@tester.tmi.twitch.tv PRIVMSG #testchan :hello {round}\r\n"
            )))
            .await
            .expect("send privmsg");
            tokio::time::sleep(Duration::from_millis(50)).await;
            // drop: ws closes when it goes out of scope
        }
        // keep listener alive so a third connect doesn't error
        tokio::time::sleep(T).await;
    });

    let (tx, mut rx) = mpsc::channel::<Event>(64);
    let stats = Arc::new(silverino::event::Stats {
        reconnects: AtomicU64::new(0),
    });
    let cfg = TwitchConfig {
        ws_url: format!("ws://127.0.0.1:{port}"),
        subscribe_timeout: Duration::from_secs(5),
        liveness_timeout: Duration::from_secs(30),
        pong_timeout: Duration::from_secs(5),
    };
    let client = tokio::spawn(silverino::twitch::run(
        vec!["testchan".into()],
        tx,
        None,
        stats.clone(),
        cfg,
    ));

    let mut texts = Vec::new();
    while texts.len() < 2 {
        match timeout(T, rx.recv()).await {
            Ok(Some(Event::Message(m))) => texts.push(m.text),
            Ok(Some(_)) => {}
            Ok(None) => panic!("event channel closed"),
            Err(_) => panic!("timed out waiting for messages; got {texts:?}"),
        }
    }
    client.abort();
    server.abort();

    assert_eq!(texts, vec!["hello 0", "hello 1"]);
    assert!(stats.reconnects.load(Ordering::Relaxed) >= 1);
    assert!(joins.load(Ordering::Relaxed) >= 2);
}

/// Kick end-to-end against a local HTTP + ws pair: credentials POST,
/// guest-token POST, connect/subscribe handshake, `{}` ping pong, a guest
/// token refresh with small ttl, then a drop -> reconnect -> second message.
#[tokio::test]
async fn kick_reconnects_refreshes_and_redelivers() {
    let (http_listener, http_port) = common::listen().await;
    let (ws_listener, ws_port) = common::listen().await;

    let auth_calls = Arc::new(AtomicUsize::new(0));
    let auth_calls2 = auth_calls.clone();

    // HTTP side: channel lookup + realtime credentials + token endpoint
    let http = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = http_listener.accept().await else {
                return;
            };
            let req = common::read_request(&mut stream).await;
            let (method, path) = common::request_line_parts(&req);
            let body = if method == "GET" && path.starts_with("/api/v2/channels/") {
                r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.to_string()
            } else if method == "POST" && path == "/realtime/connection" {
                format!(
                    r#"{{"data":{{"connections":[{{"provider":"centrifugo","credentials":{{"url":"ws://127.0.0.1:{ws_port}"}}}}]}}}}"#
                )
            } else if method == "POST" && path == "/realtime/auth/connection" {
                auth_calls2.fetch_add(1, Ordering::Relaxed);
                r#"{"data":{"token":"guest-token"}}"#.to_string()
            } else {
                common::respond_json(&mut stream, 404, "{}").await;
                continue;
            };
            common::respond_json(&mut stream, 200, &body).await;
        }
    });

    let client_pongs = Arc::new(AtomicUsize::new(0));
    let client_pongs2 = client_pongs.clone();
    let saw_refresh = Arc::new(AtomicUsize::new(0));
    let saw_refresh2 = saw_refresh.clone();

    // WS side: handshake, subscribe, then per-connection script
    let ws_server = tokio::spawn(async move {
        for conn_idx in 0..2u32 {
            let (stream, _) = ws_listener.accept().await.expect("ws accept");
            let mut ws = common::accept_ws(stream).await;

            // read {"id":1,"connect":...} -> reply (subscribe may arrive in
            // the same frame; it is answered in the loop below)
            let mut next_push_id = 100u32;
            let mut subscribed = false;
            match timeout(Duration::from_secs(5), ws.next()).await {
                Ok(Some(Ok(Message::Text(t)))) => {
                    for line in t.split('\n') {
                        if line.contains("\"connect\"") && line.contains("\"id\":1") {
                            ws.send(Message::text(
                                r#"{"id":1,"connect":{"client":"c","version":"1","expires":true,"ttl":5,"ping":1,"pong":true}}"#
                                    .to_string(),
                            ))
                            .await
                            .expect("send connect reply");
                        } else if line.contains("\"subscribe\"") {
                            let v: serde_json::Value =
                                serde_json::from_str(line).unwrap_or_default();
                            let id = v.get("id").and_then(|i| i.as_i64()).unwrap_or(2);
                            ws.send(Message::text(format!(r#"{{"id":{id},"subscribe":{{}}}}"#)))
                                .await
                                .expect("send subscribe reply");
                            subscribed = true;
                        }
                    }
                }
                _ => return,
            }
            // subscribe normally arrives in a second frame — keep reading
            // until we've answered it
            while !subscribed {
                match timeout(Duration::from_secs(5), ws.next()).await {
                    Ok(Some(Ok(Message::Text(t)))) => {
                        for line in t.split('\n') {
                            if line.contains("\"subscribe\"") {
                                let v: serde_json::Value =
                                    serde_json::from_str(line).unwrap_or_default();
                                let id = v.get("id").and_then(|i| i.as_i64()).unwrap_or(2);
                                ws.send(Message::text(format!(
                                    r#"{{"id":{id},"subscribe":{{}}}}"#
                                )))
                                .await
                                .expect("send subscribe reply");
                                subscribed = true;
                            }
                        }
                    }
                    _ => return,
                }
            }

            // push a chat message
            let inner = format!(
                "{{\"id\":\"k{conn_idx}\",\"chatroom_id\":42,\"content\":\"kick msg {conn_idx}\",\"type\":\"message\",\"created_at\":\"2026-12-30T21:27:03+00:00\",\"sender\":{{\"id\":7,\"username\":\"KTester\"}}}}"
            );
            let inner_json = serde_json::to_string(&inner).unwrap_or_default();
            ws.send(Message::text(format!(
                "{{\"push\":{{\"channel\":\"chatrooms.42.v2\",\"pub\":{{\"data\":{{\"event\":\"App\\\\Events\\\\ChatMessageEvent\",\"data\":{inner_json}}}}}}}}}"
            )))
            .await
            .expect("send push");

            if conn_idx == 0 {
                // keep alive with {} pings while waiting for the client's
                // refresh request (ttl 5s, test margin -> ~1s)
                let mut got_refresh = false;
                let mut pinger = tokio::time::interval(Duration::from_millis(150));
                pinger.tick().await;
                for _ in 0..80 {
                    tokio::select! {
                        _ = pinger.tick() => {
                            if ws.send(Message::text("{}".to_string())).await.is_err() {
                                return;
                            }
                        }
                        frame = ws.next() => {
                            match frame {
                                Some(Ok(Message::Text(t))) => {
                                    for line in t.split('\n') {
                                        let l = line.trim();
                                        if l == "{}" {
                                            client_pongs2.fetch_add(1, Ordering::Relaxed);
                                        } else if l.contains("\"refresh\"") {
                                            got_refresh = true;
                                            let v: serde_json::Value = serde_json::from_str(l).unwrap_or_default();
                                            let id = v.get("id").and_then(|i| i.as_i64()).unwrap_or(next_push_id as i64);
                                            next_push_id += 1;
                                            saw_refresh2.fetch_add(1, Ordering::Relaxed);
                                            if ws.send(Message::text(format!(
                                                r#"{{"id":{id},"refresh":{{"expires":true,"ttl":2700}}}}"#
                                            ))).await.is_err() {
                                                return;
                                            }
                                        }
                                    }
                                    if got_refresh && client_pongs2.load(Ordering::Relaxed) >= 1 {
                                        break;
                                    }
                                }
                                _ => return,
                            }
                        }
                    }
                }
                // let the refreshed state settle, then drop the socket
                tokio::time::sleep(Duration::from_millis(300)).await;
            } else {
                // conn 2: just let the client read its message
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            // drop ws
        }
        tokio::time::sleep(T).await;
    });

    let (tx, mut rx) = mpsc::channel::<Event>(64);
    let stats = Arc::new(silverino::event::Stats {
        reconnects: AtomicU64::new(0),
    });
    let cfg = KickConfig {
        api_base: format!("http://127.0.0.1:{http_port}/api/v2"),
        realtime_base: format!("http://127.0.0.1:{http_port}/realtime"),
        allow_insecure_ws: true,
        refresh_margin: Duration::from_secs(4),
        silence_margin: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(15),
        subscribe_timeout: Duration::from_secs(15),
        lookup_attempts: 3,
        lookup_base_delay: Duration::from_millis(10),
    };
    let client = tokio::spawn(silverino::kick::run(
        vec!["testchan".into()],
        tx,
        None,
        stats.clone(),
        cfg,
    ));

    let mut texts = Vec::new();
    while texts.len() < 2 {
        match timeout(T, rx.recv()).await {
            Ok(Some(Event::Message(m))) => texts.push(m.text),
            Ok(Some(_)) => {}
            Ok(None) => panic!("event channel closed"),
            Err(_) => panic!("timed out waiting for messages; got {texts:?}"),
        }
    }
    client.abort();
    ws_server.abort();
    http.abort();

    assert_eq!(texts, vec!["kick msg 0", "kick msg 1"]);
    assert!(stats.reconnects.load(Ordering::Relaxed) >= 1);
    assert!(
        saw_refresh.load(Ordering::Relaxed) >= 1,
        "client never sent a refresh"
    );
    assert!(
        client_pongs.load(Ordering::Relaxed) >= 1,
        "client never answered a server {{}} ping"
    );
    assert!(
        auth_calls.load(Ordering::Relaxed) >= 2,
        "expected initial + refresh token calls"
    );
}

// --- review round 2 additions ---

/// HTTP side shared by the new tests: channel lookup + realtime endpoints.
fn spawn_kick_http(
    listener: tokio::net::TcpListener,
    ws_port: u16,
    auth_calls: Arc<AtomicUsize>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let req = common::read_request(&mut stream).await;
            let (method, path) = common::request_line_parts(&req);
            let body = if method == "GET" && path.ends_with("/channels/testchan") {
                r#"{"chatroom":{"id":42},"user_id":77,"slug":"testchan"}"#.to_string()
            } else if method == "GET" && path.ends_with("/channels/otherchan") {
                r#"{"chatroom":{"id":43},"user_id":78,"slug":"otherchan"}"#.to_string()
            } else if method == "GET" && path.starts_with("/api/v2/channels/") {
                common::respond_json(&mut stream, 404, "{}").await;
                continue;
            } else if method == "POST" && path == "/realtime/connection" {
                format!(
                    r#"{{"data":{{"connections":[{{"provider":"centrifugo","credentials":{{"url":"ws://127.0.0.1:{ws_port}"}}}}]}}}}"#
                )
            } else if method == "POST" && path == "/realtime/auth/connection" {
                auth_calls.fetch_add(1, Ordering::Relaxed);
                r#"{"data":{"token":"guest-token"}}"#.to_string()
            } else {
                common::respond_json(&mut stream, 404, "{}").await;
                continue;
            };
            common::respond_json(&mut stream, 200, &body).await;
        }
    })
}

/// Minimal handshake: read connect -> reply ttl/ping, read subscribes ->
/// reply ok or a scripted error per channel name. on_subscribe returns
/// Some(error-json) to refuse that channel.
async fn kick_handshake(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
    ttl: i64,
    ping: i64,
    on_subscribe: impl Fn(&str) -> Option<String>,
) -> bool {
    let mut connected = false;
    loop {
        // after the connect reply, keep reading until the client goes
        // quiet (subscribes may arrive in the same frame or several)
        let limit = if connected {
            Duration::from_millis(300)
        } else {
            Duration::from_secs(5)
        };
        match timeout(limit, ws.next()).await {
            Ok(Some(Ok(Message::Text(t)))) => {
                for line in t.split('\n') {
                    if line.trim().is_empty() {
                        continue;
                    }
                    let v: serde_json::Value = serde_json::from_str(line).unwrap_or_default();
                    if line.contains("\"connect\"") && line.contains("\"id\":1") {
                        if ws
                            .send(Message::text(format!(
                                r#"{{"id":1,"connect":{{"client":"c","version":"1","expires":true,"ttl":{ttl},"ping":{ping},"pong":true}}}}"#
                            )))
                            .await
                            .is_err()
                        {
                            return false;
                        }
                        connected = true;
                    } else if line.contains("\"subscribe\"") {
                        let id = v.get("id").and_then(|i| i.as_i64()).unwrap_or(2);
                        let chan = v
                            .pointer("/subscribe/channel")
                            .and_then(|c| c.as_str())
                            .unwrap_or("")
                            .to_string();
                        let reply = match on_subscribe(&chan) {
                            Some(err) => format!(r#"{{"id":{id},"error":{err}}}"#),
                            None => format!(r#"{{"id":{id},"subscribe":{{}}}}"#),
                        };
                        if ws.send(Message::text(reply)).await.is_err() {
                            return false;
                        }
                    }
                }
            }
            _ => return connected,
        }
    }
}

/// Server sends a websocket Close frame with a 4xxx code: the client must
/// apply the 5-minute rule instead of reconnecting immediately.
#[tokio::test]
async fn kick_close_frame_code_applies_five_minute_rule() {
    let (http_listener, http_port) = common::listen().await;
    let (ws_listener, ws_port) = common::listen().await;
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let http = spawn_kick_http(http_listener, ws_port, auth_calls.clone());

    let conns = Arc::new(AtomicUsize::new(0));
    let conns2 = conns.clone();

    let ws_server = tokio::spawn(async move {
        loop {
            let (stream, _) = ws_listener.accept().await.expect("ws accept");
            conns2.fetch_add(1, Ordering::Relaxed);
            let mut ws = common::accept_ws(stream).await;
            let ok = kick_handshake(&mut ws, 2700, 25, |_| None).await;
            if !ok {
                return;
            }
            let _ = ws
                .send(Message::Close(Some(
                    tokio_tungstenite::tungstenite::protocol::CloseFrame {
                        code: 4501u16.into(),
                        reason: "server going away".into(),
                    },
                )))
                .await;
            tokio::time::sleep(T).await;
        }
    });

    let (tx, mut rx) = mpsc::channel::<Event>(64);
    let stats = Arc::new(silverino::event::Stats {
        reconnects: AtomicU64::new(0),
    });
    let cfg = KickConfig {
        api_base: format!("http://127.0.0.1:{http_port}/api/v2"),
        realtime_base: format!("http://127.0.0.1:{http_port}/realtime"),
        allow_insecure_ws: true,
        refresh_margin: Duration::from_secs(60),
        silence_margin: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(15),
        subscribe_timeout: Duration::from_secs(15),
        lookup_attempts: 2,
        lookup_base_delay: Duration::from_millis(10),
    };
    let client = tokio::spawn(silverino::kick::run(
        vec!["testchan".into()],
        tx,
        None,
        stats.clone(),
        cfg,
    ));

    let mut saw_wait = false;
    let deadline = std::time::Instant::now() + Duration::from_secs(4);
    while std::time::Instant::now() < deadline {
        match timeout(Duration::from_millis(500), rx.recv()).await {
            Ok(Some(Event::Status { text, .. })) if text.contains("300") => {
                saw_wait = true;
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("event channel closed"),
            Err(_) => {}
        }
    }
    client.abort();
    ws_server.abort();
    http.abort();
    assert!(saw_wait, "expected a status about the 5-minute wait");
    assert_eq!(
        conns.load(Ordering::Relaxed),
        1,
        "client must not reconnect before the 5-minute wait"
    );
}

/// A refused subscribe produces a Status naming the channel; the other
/// channel still delivers.
#[tokio::test]
async fn kick_refused_subscribe_keeps_others() {
    let (http_listener, http_port) = common::listen().await;
    let (ws_listener, ws_port) = common::listen().await;
    let auth_calls = Arc::new(AtomicUsize::new(0));
    let http = spawn_kick_http(http_listener, ws_port, auth_calls.clone());

    let ws_server = tokio::spawn(async move {
        let (stream, _) = ws_listener.accept().await.expect("ws accept");
        let mut ws = common::accept_ws(stream).await;
        kick_handshake(&mut ws, 2700, 25, |chan| {
            if chan == "chatrooms.43.v2" {
                Some(r#"{"code":4000,"message":"denied"}"#.into())
            } else {
                None
            }
        })
        .await;
        // deliver a message on the surviving channel
        let inner = serde_json::to_string(
            r#"{"id":"k1","chatroom_id":42,"content":"still here","type":"message","created_at":"2026-12-30T21:27:03+00:00","sender":{"id":7,"username":"KTester"}}"#,
        )
        .unwrap_or_default();
        let _ = ws
            .send(Message::text(format!(
                "{{\"push\":{{\"channel\":\"chatrooms.42.v2\",\"pub\":{{\"data\":{{\"event\":\"App\\\\Events\\\\ChatMessageEvent\",\"data\":{inner}}}}}}}}}"
            )))
            .await;
        tokio::time::sleep(T).await;
    });

    let (tx, mut rx) = mpsc::channel::<Event>(64);
    let stats = Arc::new(silverino::event::Stats {
        reconnects: AtomicU64::new(0),
    });
    let cfg = KickConfig {
        api_base: format!("http://127.0.0.1:{http_port}/api/v2"),
        realtime_base: format!("http://127.0.0.1:{http_port}/realtime"),
        allow_insecure_ws: true,
        refresh_margin: Duration::from_secs(60),
        silence_margin: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(15),
        subscribe_timeout: Duration::from_secs(15),
        lookup_attempts: 2,
        lookup_base_delay: Duration::from_millis(10),
    };
    let client = tokio::spawn(silverino::kick::run(
        vec!["testchan".into(), "otherchan".into()],
        tx,
        None,
        stats,
        cfg,
    ));

    let mut msg = false;
    let mut refused = false;
    let deadline = std::time::Instant::now() + T;
    while !(msg && refused) && std::time::Instant::now() < deadline {
        match timeout(Duration::from_secs(2), rx.recv()).await {
            Ok(Some(Event::Message(m))) if m.text == "still here" => msg = true,
            Ok(Some(Event::Status { text, .. })) if text.contains("otherchan") => refused = true,
            Ok(Some(_)) => {}
            Ok(None) => panic!("event channel closed"),
            Err(_) => break,
        }
    }
    client.abort();
    ws_server.abort();
    http.abort();
    assert!(msg, "surviving channel must still deliver");
    assert!(refused, "expected a Status naming the refused channel");
}

/// Transient lookup failures retry; 404/invalid are final. A failing
/// channel must not keep the good one offline.
#[tokio::test]
async fn kick_lookup_retries_transient_and_survives_bad_slug() {
    let (http_listener, http_port) = common::listen().await;
    let (ws_listener, ws_port) = common::listen().await;
    let auth_calls = Arc::new(AtomicUsize::new(0));

    let slow_hits = Arc::new(AtomicUsize::new(0));
    let slow_hits2 = slow_hits.clone();
    let http = tokio::spawn(async move {
        let listener = http_listener;
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let req = common::read_request(&mut stream).await;
            let (method, path) = common::request_line_parts(&req);
            let (status, body) = if method == "GET" && path.ends_with("/channels/slowchan") {
                if slow_hits2.fetch_add(1, Ordering::Relaxed) < 2 {
                    (500, "{}".to_string())
                } else {
                    (
                        200,
                        r#"{"chatroom":{"id":42},"user_id":77,"slug":"slowchan"}"#.to_string(),
                    )
                }
            } else if method == "GET" && path.ends_with("/channels/badchan") {
                (404, "{}".to_string())
            } else if method == "POST" && path == "/realtime/connection" {
                (
                    200,
                    format!(
                        r#"{{"data":{{"connections":[{{"provider":"centrifugo","credentials":{{"url":"ws://127.0.0.1:{ws_port}"}}}}]}}}}"#
                    ),
                )
            } else if method == "POST" && path == "/realtime/auth/connection" {
                auth_calls.fetch_add(1, Ordering::Relaxed);
                (200, r#"{"data":{"token":"t"}}"#.to_string())
            } else {
                (404, "{}".to_string())
            };
            common::respond_json(&mut stream, status, &body).await;
        }
    });

    let ws_server = tokio::spawn(async move {
        let (stream, _) = ws_listener.accept().await.expect("ws accept");
        let mut ws = common::accept_ws(stream).await;
        kick_handshake(&mut ws, 2700, 25, |_| None).await;
        let inner = serde_json::to_string(
            r#"{"id":"k1","chatroom_id":42,"content":"slow but here","type":"message","created_at":"2026-12-30T21:27:03+00:00","sender":{"id":7,"username":"KTester"}}"#,
        )
        .unwrap_or_default();
        let _ = ws
            .send(Message::text(format!(
                "{{\"push\":{{\"channel\":\"chatrooms.42.v2\",\"pub\":{{\"data\":{{\"event\":\"App\\\\Events\\\\ChatMessageEvent\",\"data\":{inner}}}}}}}}}"
            )))
            .await;
        tokio::time::sleep(T).await;
    });

    let (tx, mut rx) = mpsc::channel::<Event>(64);
    let stats = Arc::new(silverino::event::Stats {
        reconnects: AtomicU64::new(0),
    });
    let cfg = KickConfig {
        api_base: format!("http://127.0.0.1:{http_port}/api/v2"),
        realtime_base: format!("http://127.0.0.1:{http_port}/realtime"),
        allow_insecure_ws: true,
        refresh_margin: Duration::from_secs(60),
        silence_margin: Duration::from_secs(10),
        connect_timeout: Duration::from_secs(15),
        subscribe_timeout: Duration::from_secs(15),
        lookup_attempts: 4,
        lookup_base_delay: Duration::from_millis(20),
    };
    let client = tokio::spawn(silverino::kick::run(
        vec!["badchan".into(), "slowchan".into()],
        tx,
        None,
        stats,
        cfg,
    ));

    let mut msg = false;
    let mut bad_status = false;
    let deadline = std::time::Instant::now() + T;
    while !(msg && bad_status) && std::time::Instant::now() < deadline {
        match timeout(Duration::from_secs(2), rx.recv()).await {
            Ok(Some(Event::Message(m))) if m.text == "slow but here" => msg = true,
            Ok(Some(Event::Status { text, .. })) if text.contains("badchan") => {
                bad_status = true;
            }
            Ok(Some(_)) => {}
            Ok(None) => panic!("event channel closed"),
            Err(_) => break,
        }
    }
    client.abort();
    ws_server.abort();
    http.abort();
    assert!(bad_status, "expected a Status about the failed slug");
    assert!(msg, "transient failure must be retried, not dropped");
    assert_eq!(
        slow_hits.load(Ordering::Relaxed),
        3,
        "expected 2 failures + 1 success"
    );
}
