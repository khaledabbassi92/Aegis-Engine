use crate::error::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GameMode {
    OutbreakSurvival,
    SectorDefense,
    BlackoutExtraction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DifficultyPreset {
    Containment,
    Hazard,
    ProtocolZero,
    Extinction,
}

impl DifficultyPreset {
    pub fn hp_multiplier(&self) -> f32 {
        match self {
            Self::Containment => 0.85,
            Self::Hazard => 1.0,
            Self::ProtocolZero => 1.35,
            Self::Extinction => 1.75,
        }
    }

    pub fn speed_multiplier(&self) -> f32 {
        match self {
            Self::Containment => 0.92,
            Self::Hazard => 1.0,
            Self::ProtocolZero => 1.12,
            Self::Extinction => 1.24,
        }
    }

    pub fn spawn_budget_multiplier(&self) -> f32 {
        match self {
            Self::Containment => 0.8,
            Self::Hazard => 1.0,
            Self::ProtocolZero => 1.25,
            Self::Extinction => 1.55,
        }
    }

    pub fn xp_multiplier(&self) -> f32 {
        match self {
            Self::Containment => 0.9,
            Self::Hazard => 1.0,
            Self::ProtocolZero => 1.25,
            Self::Extinction => 1.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatabaseBackend {
    Sqlite,
    Postgres,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    pub server_id: String,
    pub display_name: String,
    pub region: String,
    pub mode: GameMode,
    pub map_name: String,
    pub max_players: usize,
    pub tick_rate_hz: u32,
    pub reconnect_grace_secs: u64,
    pub content_dir: String,
    pub database: DatabaseConfig,
    pub network: NetworkConfig,
    pub gameplay: GameplayConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DatabaseConfig {
    pub backend: DatabaseBackend,
    /// e.g. "sqlite://data/aegis_quarantine.db?mode=rwc" or PostgreSQL URL.
    /// Can be overridden at runtime with `DATABASE_URL`.
    pub url: String,
    pub max_connections: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetworkConfig {
    pub http_bind: String,
    pub quic_bind: String,
    pub hub_url: Option<String>,
    /// HMAC secret for session/transfer tokens; overridden via `AEGIS_TOKEN_SECRET` env var.
    /// Leave empty in config to auto-generate an ephemeral cryptographic key at boot.
    pub token_secret_env: String,
    pub session_ttl_secs: u64,
    pub rate_limit_per_sec: f64,
    pub rate_limit_burst: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameplayConfig {
    pub difficulty: DifficultyPreset,
    pub global_xp_multiplier: f32,
    pub max_xp_multiplier_cap: f32,
    pub xp_base: f64,
    pub xp_exponent: f64,
    pub xp_linear_step: f64,
    pub headshot_xp_bonus: u64,
    pub wave_completion_base_xp: u64,
    pub objective_base_xp: u64,
    pub anti_farm_window_secs: u64,
    pub anti_farm_soft_cap_kills: u32,
    pub intermission_secs: u32,
    pub enable_hive_mind_adaptation: bool,
}

impl Default for GameplayConfig {
    fn default() -> Self {
        Self {
            difficulty: DifficultyPreset::Hazard,
            global_xp_multiplier: 1.0,
            max_xp_multiplier_cap: 4.0,
            xp_base: 120.0,
            xp_exponent: 1.55,
            xp_linear_step: 45.0,
            headshot_xp_bonus: 25,
            wave_completion_base_xp: 180,
            objective_base_xp: 150,
            anti_farm_window_secs: 60,
            anti_farm_soft_cap_kills: 45,
            intermission_secs: 15,
            enable_hive_mind_adaptation: true,
        }
    }
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            server_id: "sector-01-alpha".to_string(),
            display_name: "SECTOR-01 // CONTAINMENT ALPHA".to_string(),
            region: "eu-west".to_string(),
            mode: GameMode::OutbreakSurvival,
            map_name: "quarantine_yard_04".to_string(),
            max_players: 32,
            tick_rate_hz: 20,
            reconnect_grace_secs: 90,
            content_dir: "config/content".to_string(),
            database: DatabaseConfig {
                backend: DatabaseBackend::Sqlite,
                url: "sqlite://data/aegis_quarantine.db?mode=rwc".to_string(),
                max_connections: 16,
            },
            network: NetworkConfig {
                http_bind: "0.0.0.0:8090".to_string(),
                quic_bind: "0.0.0.0:9000".to_string(),
                hub_url: None,
                token_secret_env: "AEGIS_TOKEN_SECRET".to_string(),
                session_ttl_secs: 86_400,
                rate_limit_per_sec: 30.0,
                rate_limit_burst: 60.0,
            },
            gameplay: GameplayConfig::default(),
        }
    }
}

impl ServerConfig {
    pub fn load_from_file(path: impl AsRef<Path>) -> CoreResult<Self> {
        let raw = std::fs::read_to_string(path.as_ref())
            .map_err(|e| CoreError::Config(format!("failed to read server config: {e}")))?;
        let mut cfg: ServerConfig = toml::from_str(&raw)
            .map_err(|e| CoreError::Config(format!("invalid server TOML: {e}")))?;
        if let Ok(db_url) = std::env::var("DATABASE_URL") {
            if !db_url.trim().is_empty() {
                if db_url.starts_with("postgres://") || db_url.starts_with("postgresql://") {
                    cfg.database.backend = DatabaseBackend::Postgres;
                }
                cfg.database.url = db_url;
            }
        }
        if let Ok(http_bind) = std::env::var("AEGIS_HTTP_BIND") {
            if !http_bind.trim().is_empty() {
                cfg.network.http_bind = http_bind;
            }
        }
        if let Ok(quic_bind) = std::env::var("AEGIS_QUIC_BIND") {
            if !quic_bind.trim().is_empty() {
                cfg.network.quic_bind = quic_bind;
            }
        }
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn validate(&self) -> CoreResult<()> {
        if self.server_id.trim().is_empty() {
            return Err(CoreError::Config("server_id must not be empty".into()));
        }
        if self.max_players == 0 || self.max_players > 512 {
            return Err(CoreError::Config(
                "max_players must be between 1 and 512".into(),
            ));
        }
        if self.tick_rate_hz == 0 || self.tick_rate_hz > 128 {
            return Err(CoreError::Config(
                "tick_rate_hz must be between 1 and 128".into(),
            ));
        }
        if self.gameplay.global_xp_multiplier <= 0.0
            || self.gameplay.global_xp_multiplier > self.gameplay.max_xp_multiplier_cap
        {
            return Err(CoreError::Config(
                "global_xp_multiplier must be > 0 and <= max_xp_multiplier_cap".into(),
            ));
        }
        Ok(())
    }
}
