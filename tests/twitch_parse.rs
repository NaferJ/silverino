use silverino::event::{Event, Platform};
use silverino::twitch::{parse_line, to_event, unescape_tag};

#[test]
fn tag_unescapes() {
    assert_eq!(unescape_tag(r"hello\sworld"), "hello world");
    assert_eq!(unescape_tag(r"a\:b"), "a;b");
    assert_eq!(unescape_tag(r"c\\d"), "c\\d");
    assert_eq!(unescape_tag(r"e\nf\rg"), "e\nf\rg");
}

#[test]
fn privmsg_basic() {
    let m = parse_line(
        "@id=abc-1;display-name=TesterOne;tmi-sent-ts=1700000000123 \
         :testerone!testerone@testerone.tmi.twitch.tv PRIVMSG #chan :hi there",
    )
    .unwrap();
    match to_event(&m).unwrap() {
        Event::Message(msg) => {
            assert_eq!(msg.platform, Platform::Twitch);
            assert_eq!(msg.channel, "chan");
            assert_eq!(msg.id, "abc-1");
            assert_eq!(msg.sender, "TesterOne");
            assert_eq!(msg.text, "hi there");
            assert_eq!(msg.sent_at_ms, 1700000000123);
        }
        _ => panic!("expected message"),
    }
}

#[test]
fn batched_lines_each_parse() {
    let frame = "@id=a;display-name=A :a!a@a.tmi.twitch.tv PRIVMSG #c :one\r\n@id=b;display-name=B :b!b@b.tmi.twitch.tv PRIVMSG #c :two\r\n";
    let msgs: Vec<_> = frame
        .split("\r\n")
        .filter_map(parse_line)
        .filter_map(|m| to_event(&m))
        .collect();
    assert_eq!(msgs.len(), 2);
}

#[test]
fn missing_display_name_falls_back_to_prefix_nick() {
    let m = parse_line(":someone!someone@someone.tmi.twitch.tv PRIVMSG #chan :hey").unwrap();
    match to_event(&m).unwrap() {
        Event::Message(msg) => assert_eq!(msg.sender, "someone"),
        _ => panic!("expected message"),
    }
}

#[test]
fn me_action_wrapper_stripped() {
    let m = parse_line("@id=x :u!u@u.tmi.twitch.tv PRIVMSG #chan :\u{1}ACTION waves\u{1}").unwrap();
    match to_event(&m).unwrap() {
        Event::Message(msg) => assert_eq!(msg.text, "waves"),
        _ => panic!("expected message"),
    }
}

#[test]
fn colon_inside_text_survives() {
    let m = parse_line("@id=x;display-name=D :d!d@d.tmi.twitch.tv PRIVMSG #chan :a:b:c").unwrap();
    match to_event(&m).unwrap() {
        Event::Message(msg) => assert_eq!(msg.text, "a:b:c"),
        _ => panic!("expected message"),
    }
}

#[test]
fn clearchat_maps_to_removed() {
    let m = parse_line("@ban-duration=5 :tmi.twitch.tv CLEARCHAT #chan :targetuser").unwrap();
    match to_event(&m).unwrap() {
        Event::Removed {
            platform,
            channel,
            what,
        } => {
            assert_eq!(platform, Platform::Twitch);
            assert_eq!(channel, "chan");
            assert_eq!(what, "clearchat");
        }
        _ => panic!("expected removed"),
    }
}

#[test]
fn empty_and_garbage_lines() {
    assert!(parse_line("").is_none());
    assert!(parse_line("@lonely-tags=no-command").is_none());
    // a line that parses but carries no event is fine too
    let m = parse_line("PING :tmi.twitch.tv").unwrap();
    assert_eq!(m.command, "PING");
    assert!(to_event(&m).is_none());
}

#[test]
fn unknown_escape_and_trailing_backslash_drop_the_backslash() {
    assert_eq!(unescape_tag(r"a\xb"), "axb");
    assert_eq!(unescape_tag("trail\\"), "trail");
    assert_eq!(unescape_tag(r"keep\sthis"), "keep this");
}

#[test]
fn login_validation() {
    use silverino::twitch::valid_login;
    assert!(valid_login("xqc"));
    assert!(valid_login("some_mod_1"));
    assert!(valid_login("XQC")); // case-insensitive
    assert!(!valid_login(""));
    assert!(!valid_login("bad-dash"));
    assert!(!valid_login("bad space"));
    assert!(!valid_login("nönascii"));
    assert!(!valid_login(&"a".repeat(26)));
}
