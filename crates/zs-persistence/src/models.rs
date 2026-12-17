use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use zs_core::AccountId;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountRecord {
    pub id: AccountId,
    pub username: String,
    pub normalized_username: String,
    pub password_hash: String,
    pub is_disabled: bool,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerProfileRecord {
    pub account_id: AccountId,
    pub display_name: String,
    pub bio: String,
    pub preferred_title_rank_id: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PunishmentType {
    Warn,
    Mute,
    Kick,
    TempBan,
    PermBan,
}

impl PunishmentType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Warn => "warn",
            Self::Mute => "mute",
            Self::Kick => "kick",
            Self::TempBan => "temp_ban",
            Self::PermBan => "perm_ban",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "warn" => Some(Self::Warn),
            "mute" => Some(Self::Mute),
            "kick" => Some(Self::Kick),
            "temp_ban" => Some(Self::TempBan),
            "perm_ban" => Some(Self::PermBan),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PunishmentRecord {
    pub id: Uuid,
    pub target_account_id: AccountId,
    pub issuer_account_id: Option<AccountId>,
    pub punishment_type: PunishmentType,
    pub scope_server_id: Option<String>,
    pub reason: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub lifted_at: Option<DateTime<Utc>>,
    pub lifted_by: Option<AccountId>,
    pub lift_reason: Option<String>,
}

impl PunishmentRecord {
    pub fn is_active_at(&self, now: DateTime<Utc>, server_id: &str) -> bool {
        if self.lifted_at.is_some() {
            return false;
        }
        if let Some(exp) = self.expires_at {
            if exp <= now {
                return false;
            }
        }
        match &self.scope_server_id {
            Some(s) => s == server_id,
            None => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandAuditRecord {
    pub id: Uuid,
    pub actor_account_id: Option<AccountId>,
    pub actor_label: String,
    pub source: String,
    pub server_id: String,
    pub raw_command: String,
    pub succeeded: bool,
    pub outcome_summary: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInstanceRecord {
    pub server_id: String,
    pub display_name: String,
    pub region: String,
    pub mode: String,
    pub map_name: String,
    pub endpoint: String,
    pub current_players: i32,
    pub max_players: i32,
    pub status: String,
    pub last_heartbeat_at: DateTime<Utc>,
}
