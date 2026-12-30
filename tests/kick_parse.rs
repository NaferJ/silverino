use silverino::event::{Event, Platform};
use silverino::kick::{KickLine, ReplyKind, parse_line, push_to_event};
use std::collections::HashMap;

fn map() -> HashMap<i64, String> {
    HashMap::from([(42, "testchan".to_string())])
}

#[test]
fn bare_object_is_ping() {
    assert!(matches!(parse_line("{}"), KickLine::Ping));
}

#[test]
fn multi_line_frame_ping_plus_push() {
    let frame = "{}\n{\"push\":{\"channel\":\"chatrooms.42.v2\",\"pub\":{\"data\":{\"event\":\"App\\\\Events\\\\ChatMessageEvent\",\"data\":\"{\\\"id\\\":\\\"m1\\\",\\\"chatroom_id\\\":42,\\\"content\\\":\\\"hey\\\",\\\"type\\\":\\\"message\\\",\\\"created_at\\\":\\\"2026-12-30T21:27:03+00:00\\\",\\\"sender\\\":{\\\"id\\\":7,\\\"username\\\":\\\"TesterOne\\\"}}\"}}}}";
    let lines: Vec<_> = frame.split('\n').map(parse_line).collect();
    assert!(matches!(lines[0], KickLine::Ping));
    let KickLine::Push { channel, event } = &lines[1] else {
        panic!("expected push");
    };
    match push_to_event(channel, event, &map()).unwrap() {
        Event::Message(m) => {
            assert_eq!(m.platform, Platform::Kick);
            assert_eq!(m.channel, "testchan");
            assert_eq!(m.id, "m1");
            assert_eq!(m.sender, "TesterOne");
            assert_eq!(m.text, "hey");
            assert!(m.sent_at_ms > 0);
        }
        _ => panic!("expected message"),
    }
}

#[test]
fn object_data_not_double_encoded() {
    let frame = "{\"push\":{\"channel\":\"chatrooms.42.v2\",\"pub\":{\"data\":{\"event\":\"App\\\\Events\\\\ChatMessageEvent\",\"data\":{\"id\":\"m2\",\"chatroom_id\":42,\"content\":\"obj\",\"sender\":{\"username\":\"TesterTwo\"}}}}}}";
    let KickLine::Push { channel, event } = parse_line(frame) else {
        panic!("expected push");
    };
    match push_to_event(&channel, &event, &map()).unwrap() {
        Event::Message(m) => {
            assert_eq!(m.sender, "TesterTwo");
            assert_eq!(m.text, "obj");
        }
        _ => panic!("expected message"),
    }
}

#[test]
fn unknown_event_ignored() {
    let frame = "{\"push\":{\"channel\":\"chatrooms.42.v2\",\"pub\":{\"data\":{\"event\":\"App\\\\Events\\\\PinnedMessageCreatedEvent\",\"data\":{\"id\":\"x\"}}}}}";
    let KickLine::Push { channel, event } = parse_line(frame) else {
        panic!("expected push");
    };
    assert!(push_to_event(&channel, &event, &map()).is_none());
}

#[test]
fn malformed_inner_json_does_not_kill() {
    let frame = "{\"push\":{\"channel\":\"chatrooms.42.v2\",\"pub\":{\"data\":{\"event\":\"App\\\\Events\\\\ChatMessageEvent\",\"data\":\"{not json\"}}}}";
    let KickLine::Push { channel, event } = parse_line(frame) else {
        panic!("expected push");
    };
    assert!(push_to_event(&channel, &event, &map()).is_none());
    // and the frame itself never errors
    assert!(matches!(parse_line("garbage"), KickLine::Unknown));
}

#[test]
fn deletion_event_maps_to_removed() {
    for name in [
        "App\\\\Events\\\\MessageDeletedEvent",
        "App\\\\Events\\\\UserBannedEvent",
        "App\\\\Events\\\\ChatroomClearEvent",
    ] {
        let frame = format!(
            "{{\"push\":{{\"channel\":\"chatrooms.42.v2\",\"pub\":{{\"data\":{{\"event\":\"{name}\",\"data\":\"{{}}\"}}}}}}}}"
        );
        let KickLine::Push { channel, event } = parse_line(&frame) else {
            panic!("expected push for {name}");
        };
        match push_to_event(&channel, &event, &map()).unwrap() {
            Event::Removed { platform, .. } => assert_eq!(platform, Platform::Kick),
            _ => panic!("expected removed for {name}"),
        }
    }
}

#[test]
fn subscribe_and_error_replies() {
    assert!(matches!(
        parse_line("{\"id\":7,\"subscribe\":{}}"),
        KickLine::Reply {
            kind: ReplyKind::Subscribe,
            id: 7
        }
    ));
    match parse_line("{\"id\":3,\"error\":{\"code\":1002,\"message\":\"bad channel\"}}") {
        KickLine::Reply {
            kind: ReplyKind::Error { code, message },
            ..
        } => {
            assert_eq!(code, 1002);
            assert_eq!(message, "bad channel");
        }
        _ => panic!("expected error reply"),
    }
}

#[test]
fn connect_reply_extracts_ttl_and_ping() {
    match parse_line(
        "{\"id\":1,\"connect\":{\"client\":\"c1\",\"version\":\"1\",\"expires\":true,\"ttl\":2699,\"ping\":25,\"pong\":true}}",
    ) {
        KickLine::Reply {
            kind: ReplyKind::Connect { ttl, ping },
            id: 1,
        } => {
            assert_eq!(ttl, 2699);
            assert_eq!(ping, 25);
        }
        _ => panic!("expected connect reply"),
    }
}

#[test]
fn disconnect_push_maps_to_variant() {
    match parse_line("{\"push\":{\"disconnect\":{\"code\":4501,\"reason\":\"bye\"}}}") {
        KickLine::Disconnect { code, reason } => {
            assert_eq!(code, 4501);
            assert_eq!(reason, "bye");
        }
        _ => panic!("expected disconnect"),
    }
}

#[test]
fn removed_event_channel_resolves_to_slug() {
    let frame = "{\"push\":{\"channel\":\"chatrooms.42.v2\",\"pub\":{\"data\":{\"event\":\"App\\\\Events\\\\MessageDeletedEvent\",\"data\":\"{}\"}}}}";
    let KickLine::Push { channel, event } = parse_line(frame) else {
        panic!("expected push");
    };
    match push_to_event(&channel, &event, &map()).unwrap() {
        Event::Removed { channel, .. } => assert_eq!(channel, "testchan"),
        _ => panic!("expected removed"),
    }
}
