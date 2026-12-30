use std::time::Duration;

/// Exponential backoff 1s -> 30s with +/-25% jitter. Reset only after a
/// successful subscription (callers own that rule), never on socket open.
pub struct Backoff {
    attempts: u32,
}

impl Default for Backoff {
    fn default() -> Self {
        Self::new()
    }
}

impl Backoff {
    pub fn new() -> Self {
        Self { attempts: 0 }
    }

    pub fn next_delay(&mut self) -> Duration {
        let base_ms = 1000u64.saturating_mul(1u64 << self.attempts.min(5));
        self.attempts = self.attempts.saturating_add(1);
        let capped = base_ms.min(30_000);
        // jitter: multiply by uniform in [0.75, 1.25]
        let jitter = 0.75 + rand::random::<f64>() * 0.5;
        Duration::from_millis((capped as f64 * jitter) as u64)
    }

    pub fn reset(&mut self) {
        self.attempts = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_then_caps() {
        let mut b = Backoff::new();
        // collect many delays, all must stay within [750ms, 37.5s]
        let mut seen_small = false;
        for _ in 0..12 {
            let d = b.next_delay();
            assert!(d.as_millis() >= 750, "delay {d:?} below jittered minimum");
            assert!(d.as_millis() <= 37_500, "delay {d:?} above jittered cap");
            if d.as_millis() < 2_000 {
                seen_small = true;
            }
        }
        assert!(seen_small, "expected early small delays");
    }

    #[test]
    fn reset_restarts() {
        let mut b = Backoff::new();
        for _ in 0..8 {
            b.next_delay();
        }
        b.reset();
        let d = b.next_delay();
        assert!(d.as_millis() < 2_000, "after reset delay should be ~1s");
    }
}
