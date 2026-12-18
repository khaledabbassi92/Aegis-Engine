use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};
use zs_core::AccountId;

/// Tracks per-player recent kills within a sliding window to dampen AFK/spawn-trap XP farming.
#[derive(Debug)]
pub struct AntiFarmTracker {
    window: Duration,
    soft_cap_kills: u32,
    kill_timestamps: HashMap<AccountId, VecDeque<Instant>>,
}

impl AntiFarmTracker {
    pub fn new(window_secs: u64, soft_cap_kills: u32) -> Self {
        Self {
            window: Duration::from_secs(window_secs.max(10)),
            soft_cap_kills: soft_cap_kills.max(5),
            kill_timestamps: HashMap::new(),
        }
    }

    /// Records a kill and returns the anti-farming XP scaling factor in `[0.15, 1.0]`.
    pub fn record_kill_and_factor(&mut self, account_id: AccountId) -> f32 {
        let now = Instant::now();
        let queue = self.kill_timestamps.entry(account_id).or_default();
        while let Some(&oldest) = queue.front() {
            if now.duration_since(oldest) > self.window {
                queue.pop_front();
            } else {
                break;
            }
        }
        queue.push_back(now);

        let count = queue.len() as u32;
        if count <= self.soft_cap_kills {
            1.0
        } else {
            let excess = (count - self.soft_cap_kills) as f32;
            (1.0 - excess * 0.05).max(0.15)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    #[test]
    fn diminishing_returns_kick_in_above_soft_cap() {
        let mut tracker = AntiFarmTracker::new(60, 5);
        let id = Uuid::new_v4();
        for _ in 0..5 {
            assert_eq!(tracker.record_kill_and_factor(id), 1.0);
        }
        let sixth = tracker.record_kill_and_factor(id);
        assert!(sixth < 1.0 && (0.15..1.0).contains(&sixth));
    }
}
