use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use zs_core::{AccountId, CoreResult, DifficultyPreset};
use zs_zombie::WorldSnapshot;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlinePlayerSummary {
    pub account_id: AccountId,
    pub username: String,
    pub primary_tag: Option<String>,
    pub staff_tag: Option<String>,
    pub level: u32,
    pub hp: f32,
    pub alive: bool,
}

/// Bridge allowing commands to inspect and control the live authoritative server & simulation.
#[async_trait]
pub trait ServerControlBridge: Send + Sync {
    fn server_id(&self) -> &str;
    fn server_display_name(&self) -> &str;
    async fn list_online_players(&self) -> Vec<OnlinePlayerSummary>;
    async fn kick_online_player(&self, account_id: AccountId, reason: &str) -> bool;
    async fn broadcast_announcement(&self, actor: &str, message: &str);
    async fn set_difficulty(&self, preset: DifficultyPreset) -> CoreResult<()>;
    async fn set_global_xp_multiplier(&self, mult: f32) -> CoreResult<()>;
    async fn force_start_next_wave(&self) -> CoreResult<(u32, Option<String>)>;
    async fn spawn_zombie(&self, archetype_id: &str, count: usize) -> CoreResult<usize>;
    async fn world_snapshot(&self) -> WorldSnapshot;
    async fn reload_content(&self) -> CoreResult<String>;
    async fn request_shutdown(&self, reason: &str);
}
