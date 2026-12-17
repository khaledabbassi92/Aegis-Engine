use crate::anti_farm::AntiFarmTracker;
use crate::curve::XpCurve;
use crate::models::{PlayerStats, ProgressionSnapshot, XpAwardOutcome, XpSource};
use std::sync::Mutex;
use zs_core::{AccountId, GameplayConfig};

/// Server-authoritative progression and XP award engine.
#[derive(Debug)]
pub struct ProgressionEngine {
    curve: XpCurve,
    max_multiplier_cap: f32,
    headshot_bonus_xp: u64,
    wave_completion_base_xp: u64,
    objective_base_xp: u64,
    anti_farm: Mutex<AntiFarmTracker>,
}

impl ProgressionEngine {
    pub fn from_config(cfg: &GameplayConfig) -> Self {
        Self {
            curve: XpCurve::from_config(cfg),
            max_multiplier_cap: cfg.max_xp_multiplier_cap,
            headshot_bonus_xp: cfg.headshot_xp_bonus,
            wave_completion_base_xp: cfg.wave_completion_base_xp,
            objective_base_xp: cfg.objective_base_xp,
            anti_farm: Mutex::new(AntiFarmTracker::new(
                cfg.anti_farm_window_secs,
                cfg.anti_farm_soft_cap_kills,
            )),
        }
    }

    pub fn curve(&self) -> &XpCurve {
        &self.curve
    }

    pub fn snapshot(&self, stats: &PlayerStats) -> ProgressionSnapshot {
        let (level, xp_into_level, xp_for_next_level) = self.curve.level_progress(stats.total_xp);
        let mut s = stats.clone();
        s.level = level;
        ProgressionSnapshot {
            stats: s,
            xp_into_level,
            xp_for_next_level,
        }
    }

    pub fn calculate_kill_reward(
        &self,
        account_id: AccountId,
        archetype_xp: u64,
        headshot: bool,
        mutation_xp_mult: f32,
        difficulty_xp_mult: f32,
        global_xp_mult: f32,
    ) -> (u64, f32, f32) {
        let base = archetype_xp + if headshot { self.headshot_bonus_xp } else { 0 };
        let combined_mult = (mutation_xp_mult * difficulty_xp_mult * global_xp_mult)
            .clamp(0.1, self.max_multiplier_cap);
        let anti_farm = self
            .anti_farm
            .lock()
            .expect("anti_farm mutex")
            .record_kill_and_factor(account_id);
        let granted = ((base as f32) * combined_mult * anti_farm).round().max(1.0) as u64;
        (granted, combined_mult, anti_farm)
    }

    pub fn calculate_wave_reward(
        &self,
        wave_number: u32,
        event_xp_mult: f32,
        difficulty_xp_mult: f32,
        global_xp_mult: f32,
    ) -> (u64, f32) {
        let base = self.wave_completion_base_xp + (wave_number as u64 * 35);
        let combined_mult = (event_xp_mult * difficulty_xp_mult * global_xp_mult)
            .clamp(0.1, self.max_multiplier_cap);
        let granted = ((base as f32) * combined_mult).round().max(1.0) as u64;
        (granted, combined_mult)
    }

    pub fn calculate_objective_reward(
        &self,
        difficulty_xp_mult: f32,
        global_xp_mult: f32,
    ) -> (u64, f32) {
        let combined_mult =
            (difficulty_xp_mult * global_xp_mult).clamp(0.1, self.max_multiplier_cap);
        let granted = ((self.objective_base_xp as f32) * combined_mult)
            .round()
            .max(1.0) as u64;
        (granted, combined_mult)
    }

    pub fn apply_xp(
        &self,
        stats: &mut PlayerStats,
        base_xp: u64,
        granted_xp: u64,
        multiplier_applied: f32,
        anti_farm_factor: f32,
        _source: XpSource,
    ) -> XpAwardOutcome {
        let old_level = self.curve.level_for_total_xp(stats.total_xp);
        stats.total_xp = stats.total_xp.saturating_add(granted_xp);
        let new_level = self.curve.level_for_total_xp(stats.total_xp);
        stats.level = new_level;

        XpAwardOutcome {
            base_xp,
            multiplier_applied,
            anti_farm_factor,
            granted_xp,
            new_total_xp: stats.total_xp,
            old_level,
            new_level,
            leveled_up: new_level > old_level,
        }
    }
}
