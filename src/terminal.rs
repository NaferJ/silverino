use crate::event::{ChatMessage, Event};

/// Chat is hostile input: strip all control characters (C0, DEL, C1
/// including ESC) and bidi override/isolate marks. Newline/tab become space.
/// Removing ESC neuters ANSI sequences; the remaining "[31m" text stays
/// visible because a moderation tool must never hide message content.
pub fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\t' | '\r' => ' ',
            c if c.is_control() => '\u{0}',
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => '\u{0}',
            c => c,
        })
        .filter(|c| *c != '\u{0}')
        .collect()
}

pub fn format_message(m: &ChatMessage) -> String {
    let ts = jiff::ZonedDateTime::now().strftime("%H:%M:%S");
    format!(
        "{} [{}/{}] {}: {}",
        ts,
        m.platform.name(),
        sanitize(&m.channel),
        sanitize(&m.sender),
        sanitize(&m.text)
    )
}

pub fn print_event(ev: &Event) {
    match ev {
        Event::Message(m) => println!("{}", format_message(m)),
        Event::Removed {
            platform,
            channel,
            what,
        } => {
            let ts = jiff::ZonedDateTime::now().strftime("%H:%M:%S");
            eprintln!(
                "{ts} [{}/{}] -- removed: {}",
                platform.name(),
                sanitize(channel),
                sanitize(what)
            );
        }
        Event::Status { platform, text } => {
            let ts = jiff::ZonedDateTime::now().strftime("%H:%M:%S");
            eprintln!("{ts} [{}] -- {}", platform.name(), sanitize(text));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_ansi_and_bidi() {
        // ESC is removed (it is a control char); the rest of the sequence
        // stays visible — a moderation tool must never hide text.
        let hostile = "\u{1b}[31mHELLO\u{1b}[0m \u{202e}evil\u{202c} done";
        assert_eq!(sanitize(hostile), "[31mHELLO[0m evil done");
    }

    #[test]
    fn esc_before_nonlatin_text_keeps_text() {
        assert_eq!(sanitize("\u{1b}[31m漢字テキスト"), "[31m漢字テキスト");
    }

    #[test]
    fn newline_tab_become_space() {
        assert_eq!(sanitize("a\nb\tc\rd"), "a b c d");
    }

    #[test]
    fn strips_c1_and_isolates() {
        assert_eq!(sanitize("x\u{85}y\u{2066}z\u{2069}w"), "xyzw");
        assert_eq!(sanitize("a\u{7f}b"), "ab");
        // the C1 CSI byte is removed; its parameters stay visible
        assert_eq!(sanitize("x\u{9b}31my"), "x31my");
    }
}
