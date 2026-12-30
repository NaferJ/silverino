#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Kick,
    Twitch,
}

impl Platform {
    pub fn name(self) -> &'static str {
        match self {
            Platform::Kick => "kick",
            Platform::Twitch => "twitch",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatMessage {
    pub platform: Platform,
    /// Channel slug (Kick) or login (Twitch).
    pub channel: String,
    pub id: String,
    /// Sender display name.
    pub sender: String,
    pub text: String,
    pub sent_at_ms: i64,
}

/// Per-platform runtime counters shared between connection tasks and the
/// CLI summary.
pub struct Stats {
    pub reconnects: std::sync::atomic::AtomicU64,
}

#[derive(Debug)]
pub enum Event {
    Message(ChatMessage),
    Removed {
        platform: Platform,
        channel: String,
        what: String,
    },
    Status {
        platform: Platform,
        text: String,
    },
}
