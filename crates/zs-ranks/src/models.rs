use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zs_core::{AccountId, AuthorityTier};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerRankAssignment {
    pub assignment_id: Uuid,
    pub account_id: AccountId,
    pub rank_id: String,
    pub granted_by: Option<AccountId>,
    pub reason: String,
    pub granted_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub revoked_at: Option<DateTime<Utc>>,
    pub scope_server_id: Option<String>,
}

impl PlayerRankAssignment {
    pub fn is_active_at(&self, now: DateTime<Utc>, server_id: &str) -> bool {
        if self.revoked_at.is_some() {
            return false;
        }
        if let Some(exp) = self.expires_at {
            if exp <= now {
                return false;
            }
        }
        match &self.scope_server_id {
            Some(scoped) => scoped == server_id,
            None => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankDisplayBadge {
    pub rank_id: String,
    pub display_name: String,
    pub short_tag: String,
    pub color_hex: String,
    pub badge: String,
    pub authority_tier: AuthorityTier,
    pub priority: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EffectiveIdentity {
    pub account_id: AccountId,
    /// Primary player-facing identity badge (highest priority PlayerIdentity rank).
    pub primary_identity: Option<RankDisplayBadge>,
    /// All active player identity ranks (supporter, tactical, seasonal, etc.).
    pub player_ranks: Vec<RankDisplayBadge>,
    /// Separate staff authority role badges (if any).
    pub staff_roles: Vec<RankDisplayBadge>,
    /// Unlocked combination synergies between player identity ranks.
    pub unlocked_synergies: Vec<String>,
    /// Cosmetic loadout tags unlocked via synergies/ranks.
    pub cosmetic_tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RankAuditEntry {
    pub id: Uuid,
    pub target_account_id: AccountId,
    pub actor_account_id: Option<AccountId>,
    pub action: String,
    pub rank_id: String,
    pub scope_server_id: Option<String>,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}
