use anyhow::{Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use silverino::event::{Event, Platform, Stats};
use silverino::record::{self, Recorder};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "silverino",
    version,
    about = "Chat client for moderators (spike)"
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, ValueEnum)]
enum PlatformArg {
    Twitch,
    Kick,
}

impl From<PlatformArg> for Platform {
    fn from(p: PlatformArg) -> Self {
        match p {
            PlatformArg::Twitch => Platform::Twitch,
            PlatformArg::Kick => Platform::Kick,
        }
    }
}

#[derive(Subcommand)]
enum Cmd {
    /// Read chat from one or more channels and print it interleaved.
    Read {
        /// Kick channel slug; repeatable.
        #[arg(long)]
        kick: Vec<String>,
        /// Twitch channel login; repeatable.
        #[arg(long)]
        twitch: Vec<String>,
        /// Stop after N minutes (default: run until Ctrl+C).
        #[arg(long)]
        minutes: Option<u64>,
        /// Record inbound frames to a JSONL file.
        #[arg(long)]
        record: Option<PathBuf>,
    },
    /// Sign in on a platform (OAuth + PKCE, token stored in the OS keychain).
    Login { platform: PlatformArg },
    /// Send a message as the signed-in user.
    Send {
        platform: PlatformArg,
        channel: String,
        message: String,
    },
}

struct Counters {
    kick_msgs: AtomicU64,
    twitch_msgs: AtomicU64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Read {
            kick,
            twitch,
            minutes,
            record,
        } => read(kick, twitch, minutes, record).await,
        Cmd::Login { platform } => {
            let _ = dotenvy::dotenv();
            silverino::auth::login(platform.into()).await
        }
        Cmd::Send {
            platform,
            channel,
            message,
        } => {
            let _ = dotenvy::dotenv();
            silverino::send::send_message(platform.into(), &channel, &message).await
        }
    }
}

async fn read(
    kick_slugs: Vec<String>,
    twitch_logins: Vec<String>,
    minutes: Option<u64>,
    record_path: Option<PathBuf>,
) -> Result<()> {
    if kick_slugs.is_empty() && twitch_logins.is_empty() {
        bail!("give at least one channel: --kick <slug> or --twitch <login>");
    }
    let mut flusher = None;
    let rec: Option<Arc<Recorder>> = match record_path.as_ref() {
        Some(p) => {
            let r = Recorder::create(p)?;
            eprintln!("recording to {}", p.display());
            flusher = Some(record::spawn_flusher(r.clone()));
            Some(r)
        }
        None => None,
    };

    let (tx, mut rx) = tokio::sync::mpsc::channel::<Event>(1024);
    let counters = Arc::new(Counters {
        kick_msgs: AtomicU64::new(0),
        twitch_msgs: AtomicU64::new(0),
    });
    let kick_stats = Arc::new(Stats {
        reconnects: AtomicU64::new(0),
    });
    let twitch_stats = Arc::new(Stats {
        reconnects: AtomicU64::new(0),
    });

    let mut handles = Vec::new();
    if !kick_slugs.is_empty() {
        let tx = tx.clone();
        let rec = rec.clone();
        let st = kick_stats.clone();
        handles.push(tokio::spawn(silverino::kick::run(
            kick_slugs,
            tx,
            rec,
            st,
            silverino::kick::KickConfig::default(),
        )));
    }
    if !twitch_logins.is_empty() {
        let tx = tx.clone();
        let rec = rec.clone();
        let st = twitch_stats.clone();
        handles.push(tokio::spawn(silverino::twitch::run(
            twitch_logins,
            tx,
            rec,
            st,
            silverino::twitch::TwitchConfig::default(),
        )));
    }
    drop(tx); // channel closes when all tasks exit

    let deadline = minutes.map(|m| tokio::time::Instant::now() + Duration::from_secs(m * 60));
    let counted = counters.clone();

    let printer = tokio::spawn(async move {
        while let Some(ev) = rx.recv().await {
            match &ev {
                Event::Message(m) => match m.platform {
                    Platform::Kick => counted.kick_msgs.fetch_add(1, Ordering::Relaxed),
                    Platform::Twitch => counted.twitch_msgs.fetch_add(1, Ordering::Relaxed),
                },
                _ => 0,
            };
            silverino::terminal::print_event(&ev);
        }
    });

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            eprintln!("ctrl-c, shutting down");
        }
        _ = async {
            match deadline {
                Some(d) => tokio::time::sleep_until(d).await,
                None => std::future::pending::<()>().await,
            }
        } => {
            eprintln!("time limit reached");
        }
    }

    for h in &handles {
        h.abort();
    }
    printer.abort();
    if let Some(f) = flusher {
        f.abort();
    }
    if let Some(r) = &rec {
        r.flush();
    }

    println!("--- summary ---");
    println!(
        "kick: {} messages, {} reconnects",
        counters.kick_msgs.load(Ordering::Relaxed),
        kick_stats.reconnects.load(Ordering::Relaxed)
    );
    println!(
        "twitch: {} messages, {} reconnects",
        counters.twitch_msgs.load(Ordering::Relaxed),
        twitch_stats.reconnects.load(Ordering::Relaxed)
    );
    Ok(())
}
