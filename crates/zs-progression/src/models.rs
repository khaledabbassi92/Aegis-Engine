use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use zs_core::AccountId;
use zs_ranks::EffectiveIdentity;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PlayerStats {
    pub total_xp: u64,
    pub level: u32,
    pub kills: u64,
    pub headshots: u64,
    pub deaths: u64,
    pub waves_survived: u64,
    pub objectives_completed: u64,
    pub damage_dealt: u64,
    pub playtime_secs: u64,
}

impl PlayerStats {
    pub fn kd_ratio(&self) -> f64 {
        if self.deaths == 0 {
            self.kills as f64
        } else {
            self.kills as f64 / self.deaths as f64
        }
    }

    pub fn headshot_rate(&self) -> f64 {
        if self.kills == 0 {
            0.0
        } else {
            (self.headshots as f64 / self.kills as f64) * 100.0
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerInventoryFoundation {
    pub account_id: AccountId,
    pub unlocked_weapons: Vec<String>,
    pub equipped_primary: String,
    pub equipped_secondary: String,
    pub loadout_slots: u8,
    pub updated_at: DateTime<Utc>,
}

impl PlayerInventoryFoundation {
    pub fn default_for(account_id: AccountId, now: DateTime<Utc>) -> Self {
        Self {
            account_id,
            unlocked_weapons: vec![
                "M9_SIDEARM".to_string(),
                "MK18_CARBINE".to_string(),
                "COMBAT_KNIFE".to_string(),
            ],
            equipped_primary: "MK18_CARBINE".to_string(),
            equipped_secondary: "M9_SIDEARM".to_string(),
            loadout_slots: 1,
            updated_at: now,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum XpSource {
    ZombieKill,
    HeadshotBonus,
    WaveCompletion,
    Objective,
    AdminAdjustment,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct XpAwardOutcome {
    pub base_xp: u64,
    pub multiplier_applied: f32,
    pub anti_farm_factor: f32,
    pub granted_xp: u64,
    pub new_total_xp: u64,
    pub old_level: u32,
    pub new_level: u32,
    pub leveled_up: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressionSnapshot {
    pub stats: PlayerStats,
    pub xp_into_level: u64,
    pub xp_for_next_level: u64,
}

/// Client-ready profile/scoreboard/chat projection prepared by the authoritative server.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerCard {
    pub account_id: AccountId,
    pub username: String,
    pub display_name: String,
    pub bio: String,
    pub identity: EffectiveIdentity,
    pub progression: ProgressionSnapshot,
    pub inventory: PlayerInventoryFoundation,
}
