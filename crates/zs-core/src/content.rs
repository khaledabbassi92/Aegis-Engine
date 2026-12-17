use crate::error::{CoreError, CoreResult};
use crate::types::{AuthorityTier, DamageType, PermissionEffect};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankPermissionRule {
    pub node: String,
    #[serde(default = "default_allow")]
    pub effect: PermissionEffect,
    pub scope_server_id: Option<String>,
}

fn default_allow() -> PermissionEffect {
    PermissionEffect::Allow
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankDefinition {
    pub id: String,
    pub display_name: String,
    pub short_tag: String,
    pub color_hex: String,
    pub badge: String,
    pub authority_tier: AuthorityTier,
    pub priority: i32,
    #[serde(default)]
    pub inherits_from: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<RankPermissionRule>,
    #[serde(default)]
    pub min_level_requirement: Option<u32>,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankSynergyDefinition {
    pub id: String,
    pub display_name: String,
    pub short_tag: String,
    pub color_hex: String,
    pub required_ranks: Vec<String>,
    pub cosmetic_loadout_tag: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RanksContentFile {
    #[serde(default)]
    pub player_identity_ranks: Vec<RankDefinition>,
    #[serde(default)]
    pub staff_authority_roles: Vec<RankDefinition>,
    #[serde(default)]
    pub rank_synergies: Vec<RankSynergyDefinition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ZombieTacticalRole {
    Swarm,
    Flanker,
    Vanguard,
    Artillery,
    Coordinator,
    ApexBoss,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZombieArchetypeDef {
    pub id: String,
    pub codename: String,
    pub role: ZombieTacticalRole,
    pub base_hp: f32,
    pub move_speed: f32,
    pub attack_damage: f32,
    pub attack_range: f32,
    pub attack_cooldown_ms: u64,
    pub spawn_cost: u32,
    pub min_wave: u32,
    pub xp_reward: u64,
    pub armor_rating: f32,
    pub alert_radius: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MutationDefinition {
    pub id: String,
    pub codename: String,
    pub trigger_dominant_damage: Option<DamageType>,
    pub trigger_camping_threshold: Option<f32>,
    pub hp_multiplier: f32,
    pub speed_multiplier: f32,
    pub damage_resistance_type: Option<DamageType>,
    pub damage_resistance_factor: f32,
    pub xp_bonus_multiplier: f32,
    pub broadcast_warning: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZombiesContentFile {
    pub archetypes: Vec<ZombieArchetypeDef>,
    #[serde(default)]
    pub mutations: Vec<MutationDefinition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WaveEventDefinition {
    pub id: String,
    pub codename: String,
    pub min_wave: u32,
    pub weight: u32,
    pub spawn_rate_multiplier: f32,
    pub xp_multiplier: f32,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WavesContentFile {
    pub base_budget: u32,
    pub budget_per_wave: u32,
    pub budget_per_player: u32,
    pub max_concurrent_zombies: usize,
    pub boss_wave_interval: u32,
    #[serde(default)]
    pub events: Vec<WaveEventDefinition>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeaponDefinition {
    pub id: String,
    pub display_name: String,
    pub damage_type: DamageType,
    pub base_damage: f32,
    pub headshot_multiplier: f32,
    pub fire_interval_ms: u64,
    pub max_range: f32,
    pub unlock_level: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeaponsContentFile {
    pub weapons: Vec<WeaponDefinition>,
}

#[derive(Debug, Clone)]
pub struct ContentPack {
    pub ranks: Vec<RankDefinition>,
    pub synergies: Vec<RankSynergyDefinition>,
    pub zombies: HashMap<String, ZombieArchetypeDef>,
    pub mutations: Vec<MutationDefinition>,
    pub waves: WavesContentFile,
    pub weapons: HashMap<String, WeaponDefinition>,
}

impl ContentPack {
    pub fn load_from_dir(dir: impl AsRef<Path>) -> CoreResult<Self> {
        let dir = dir.as_ref();

        let ranks_file: RanksContentFile = load_toml(dir.join("ranks.toml"))?;
        let zombies_file: ZombiesContentFile = load_toml(dir.join("zombies.toml"))?;
        let waves_file: WavesContentFile = load_toml(dir.join("waves.toml"))?;
        let weapons_file: WeaponsContentFile = load_toml(dir.join("weapons.toml"))?;

        let mut ranks = Vec::new();
        for mut r in ranks_file.player_identity_ranks {
            r.authority_tier = AuthorityTier::PlayerIdentity;
            ranks.push(r);
        }
        for mut r in ranks_file.staff_authority_roles {
            r.authority_tier = AuthorityTier::Staff;
            ranks.push(r);
        }

        let zombies = zombies_file
            .archetypes
            .into_iter()
            .map(|z| (z.id.clone(), z))
            .collect();
        let weapons = weapons_file
            .weapons
            .into_iter()
            .map(|w| (w.id.clone(), w))
            .collect();

        let pack = Self {
            ranks,
            synergies: ranks_file.rank_synergies,
            zombies,
            mutations: zombies_file.mutations,
            waves: waves_file,
            weapons,
        };
        pack.validate()?;
        Ok(pack)
    }

    pub fn validate(&self) -> CoreResult<()> {
        if self.zombies.is_empty() {
            return Err(CoreError::Config(
                "zombies.toml must define at least one archetype".into(),
            ));
        }
        if self.weapons.is_empty() {
            return Err(CoreError::Config(
                "weapons.toml must define at least one weapon".into(),
            ));
        }
        Ok(())
    }
}

fn load_toml<T: serde::de::DeserializeOwned>(path: impl AsRef<Path>) -> CoreResult<T> {
    let p = path.as_ref();
    let raw = std::fs::read_to_string(p)
        .map_err(|e| CoreError::Config(format!("failed reading {}: {e}", p.display())))?;
    toml::from_str(&raw)
        .map_err(|e| CoreError::Config(format!("failed parsing {}: {e}", p.display())))
}
