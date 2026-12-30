use anyhow::{Context, Result};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

fn unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// JSONL recorder: one line per inbound websocket frame, plus lifecycle
/// lines. Inbound only — never outbound frames, never tokens.
pub struct Recorder {
    w: Mutex<BufWriter<File>>,
}

impl Recorder {
    pub fn create(path: &Path) -> Result<Arc<Self>> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("create {}", parent.display()))?;
        }
        let f = File::create(path).with_context(|| format!("create {}", path.display()))?;
        Ok(Arc::new(Self {
            w: Mutex::new(BufWriter::new(f)),
        }))
    }

    fn write(&self, v: serde_json::Value) {
        if let Ok(mut w) = self.w.lock() {
            // Recording is best-effort; a disk error must not kill chat.
            let _ = serde_json::to_writer(&mut *w, &v);
            let _ = w.write_all(b"\n");
        }
    }

    /// One inbound websocket frame, recorded before parsing.
    pub fn frame(&self, src: &str, raw: &str) {
        self.write(serde_json::json!({"t": unix_ms(), "src": src, "raw": raw}));
    }

    /// connected | subscribed | disconnected | refreshed | gap
    pub fn lifecycle(&self, src: &str, event: &str, detail: &str) {
        self.write(serde_json::json!({
            "t": unix_ms(),
            "src": src,
            "event": event,
            "detail": detail,
        }));
    }

    pub fn flush(&self) {
        if let Ok(mut w) = self.w.lock() {
            let _ = w.flush();
        }
    }
}

/// Flush at least once per second for the lifetime of the task.
pub fn spawn_flusher(rec: Arc<Recorder>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            rec.flush();
        }
    })
}
