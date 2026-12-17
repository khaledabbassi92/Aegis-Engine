use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Per-client/per-IP token bucket rate limiter.
#[derive(Debug)]
pub struct TokenBucket {
    rate_per_sec: f64,
    burst: f64,
    buckets: HashMap<String, (f64, Instant)>,
}

impl TokenBucket {
    pub fn new(rate_per_sec: f64, burst: f64) -> Self {
        Self {
            rate_per_sec: rate_per_sec.max(0.1),
            burst: burst.max(1.0),
            buckets: HashMap::new(),
        }
    }

    pub fn check(&mut self, key: &str, cost: f64) -> Result<(), u64> {
        let now = Instant::now();
        let (tokens, last) = self
            .buckets
            .entry(key.to_string())
            .or_insert((self.burst, now));
        let elapsed = now.duration_since(*last).as_secs_f64();
        *tokens = (*tokens + elapsed * self.rate_per_sec).min(self.burst);
        *last = now;

        if *tokens >= cost {
            *tokens -= cost;
            Ok(())
        } else {
            let needed = cost - *tokens;
            let wait_ms = ((needed / self.rate_per_sec) * 1000.0).ceil() as u64;
            Err(wait_ms.max(1))
        }
    }
}

/// Bounded sliding-window nonce guard preventing replay attacks on combat/XP/session intents.
#[derive(Debug)]
pub struct NonceReplayGuard {
    capacity: usize,
    ttl: Duration,
    seen: HashMap<String, Instant>,
    order: VecDeque<(String, Instant)>,
}

impl NonceReplayGuard {
    pub fn new(capacity: usize, ttl: Duration) -> Self {
        Self {
            capacity: capacity.max(64),
            ttl,
            seen: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    /// Returns `true` if nonce is fresh and recorded; `false` if replayed.
    pub fn check_and_record(&mut self, nonce: &str) -> bool {
        let now = Instant::now();
        while let Some((old_key, ts)) = self.order.front() {
            if now.duration_since(*ts) > self.ttl || self.seen.len() >= self.capacity {
                let key = old_key.clone();
                self.order.pop_front();
                self.seen.remove(&key);
            } else {
                break;
            }
        }
        if self.seen.contains_key(nonce) {
            return false;
        }
        self.seen.insert(nonce.to_string(), now);
        self.order.push_back((nonce.to_string(), now));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_bucket_enforces_burst() {
        let mut tb = TokenBucket::new(5.0, 2.0);
        assert!(tb.check("127.0.0.1", 1.0).is_ok());
        assert!(tb.check("127.0.0.1", 1.0).is_ok());
        assert!(tb.check("127.0.0.1", 1.0).is_err());
    }

    #[test]
    fn nonce_guard_blocks_replay() {
        let mut guard = NonceReplayGuard::new(128, Duration::from_secs(60));
        assert!(guard.check_and_record("shot-1"));
        assert!(!guard.check_and_record("shot-1"));
        assert!(guard.check_and_record("shot-2"));
    }
}
