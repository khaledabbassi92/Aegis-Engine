use crate::error::{CoreError, CoreResult};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Maximum number of distinct keys a [`TokenBucket`] tracks at once. Keys can be derived from
/// attacker-controlled input (usernames, addresses), so the map must not grow without bound.
pub const MAX_TRACKED_BUCKET_KEYS: usize = 20_000;

/// Per-key token bucket rate limiter with bounded memory.
///
/// When the number of tracked keys reaches [`MAX_TRACKED_BUCKET_KEYS`], buckets that have fully
/// refilled (i.e. are indistinguishable from a fresh bucket) are discarded first; if that is not
/// enough the least recently used tenth of the keys is evicted.
#[derive(Debug)]
pub struct TokenBucket {
    rate_per_sec: f64,
    burst: f64,
    max_keys: usize,
    buckets: HashMap<String, (f64, Instant)>,
}

impl TokenBucket {
    pub fn new(rate_per_sec: f64, burst: f64) -> Self {
        Self::with_capacity_limit(rate_per_sec, burst, MAX_TRACKED_BUCKET_KEYS)
    }

    pub fn with_capacity_limit(rate_per_sec: f64, burst: f64, max_keys: usize) -> Self {
        Self {
            rate_per_sec: rate_per_sec.max(0.1),
            burst: burst.max(1.0),
            max_keys: max_keys.max(8),
            buckets: HashMap::new(),
        }
    }

    /// Number of keys currently tracked (exposed for diagnostics and tests).
    pub fn tracked_keys(&self) -> usize {
        self.buckets.len()
    }

    fn prune(&mut self, now: Instant) {
        let rate = self.rate_per_sec;
        let burst = self.burst;
        self.buckets.retain(|_, (tokens, last)| {
            let projected = *tokens + now.duration_since(*last).as_secs_f64() * rate;
            projected < burst
        });
        if self.buckets.len() >= self.max_keys {
            let mut by_age: Vec<(Instant, String)> = self
                .buckets
                .iter()
                .map(|(k, (_, last))| (*last, k.clone()))
                .collect();
            by_age.sort_by_key(|(last, _)| *last);
            let evict = (self.max_keys / 10).max(1);
            for (_, key) in by_age.into_iter().take(evict) {
                self.buckets.remove(&key);
            }
        }
    }

    pub fn check(&mut self, key: &str, cost: f64) -> Result<(), u64> {
        let now = Instant::now();
        if !self.buckets.contains_key(key) && self.buckets.len() >= self.max_keys {
            self.prune(now);
        }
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

/// Longest password accepted. Bounds the work an unauthenticated request can demand of Argon2.
pub const MAX_PASSWORD_LEN: usize = 128;
pub const MIN_PASSWORD_LEN: usize = 8;
pub const MIN_USERNAME_LEN: usize = 3;
pub const MAX_USERNAME_LEN: usize = 24;

/// Validates and canonicalizes a *new* account username.
///
/// Usernames are addressed from the command line (`/rank grant <user> ...`), where whitespace
/// splits arguments, and are rendered in logs and in the web console. They are therefore limited
/// to ASCII letters, digits, `_` and `-`. Returns the trimmed username.
///
/// This is applied at account creation only; accounts created before this rule keep working.
pub fn validate_new_username(raw: &str) -> CoreResult<String> {
    let name = raw.trim();
    let len = name.chars().count();
    if !(MIN_USERNAME_LEN..=MAX_USERNAME_LEN).contains(&len) {
        return Err(CoreError::Validation(format!(
            "username must be {MIN_USERNAME_LEN}..={MAX_USERNAME_LEN} characters"
        )));
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(CoreError::Validation(
            "username may only contain letters, digits, `_` and `-`".into(),
        ));
    }
    Ok(name.to_string())
}

/// Validates password length bounds (bytes). Content rules are intentionally not imposed.
pub fn validate_password_len(password: &str) -> CoreResult<()> {
    if password.len() < MIN_PASSWORD_LEN {
        return Err(CoreError::Validation(format!(
            "password must be at least {MIN_PASSWORD_LEN} characters"
        )));
    }
    if password.len() > MAX_PASSWORD_LEN {
        return Err(CoreError::Validation(format!(
            "password must be at most {MAX_PASSWORD_LEN} bytes"
        )));
    }
    Ok(())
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
    fn token_bucket_memory_is_bounded() {
        let mut tb = TokenBucket::with_capacity_limit(1.0, 5.0, 100);
        for i in 0..10_000 {
            let _ = tb.check(&format!("attacker-{i}"), 1.0);
        }
        assert!(
            tb.tracked_keys() <= 100,
            "tracked {} keys, limit 100",
            tb.tracked_keys()
        );
    }

    #[test]
    fn token_bucket_keys_are_independent() {
        let mut tb = TokenBucket::new(0.1, 1.0);
        assert!(tb.check("login:alice", 1.0).is_ok());
        assert!(tb.check("login:alice", 1.0).is_err());
        assert!(tb.check("login:bob", 1.0).is_ok());
    }

    #[test]
    fn username_validation_rules() {
        assert_eq!(validate_new_username("  Voss_01 ").unwrap(), "Voss_01");
        assert!(validate_new_username("ab").is_err());
        assert!(validate_new_username("a b c").is_err());
        assert!(validate_new_username("evil\nname").is_err());
        assert!(validate_new_username("héllo").is_err());
        assert!(validate_new_username(&"x".repeat(25)).is_err());
    }

    #[test]
    fn password_length_bounds() {
        assert!(validate_password_len("short").is_err());
        assert!(validate_password_len("long-enough-pw").is_ok());
        assert!(validate_password_len(&"p".repeat(MAX_PASSWORD_LEN + 1)).is_err());
    }

    #[test]
    fn nonce_guard_blocks_replay() {
        let mut guard = NonceReplayGuard::new(128, Duration::from_secs(60));
        assert!(guard.check_and_record("shot-1"));
        assert!(!guard.check_and_record("shot-1"));
        assert!(guard.check_and_record("shot-2"));
    }
}
