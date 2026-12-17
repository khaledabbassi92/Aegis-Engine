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

/// Key in `platform_state` recording that the one-time web bootstrap claim has been used.
pub const INITIAL_OVERSEER_MARKER_KEY: &str = "initial_overseer_claimed";

/// Which assignments of a rank a revocation applies to.
///
/// Revoking `OVERSEER` "everywhere" and revoking it only on one shard are different operations;
/// callers must say which they mean.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RankScopeFilter {
    /// Every active assignment of the rank, whatever its scope.
    Any,
    /// Only the global (all-servers) assignment.
    Global,
    /// Only the assignment scoped to this server id.
    Server(String),
}

impl RankScopeFilter {
    pub fn matches(&self, scope: Option<&str>) -> bool {
        match self {
            Self::Any => true,
            Self::Global => scope.is_none(),
            Self::Server(s) => scope == Some(s.as_str()),
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Any => "any scope".into(),
            Self::Global => "global scope".into(),
            Self::Server(s) => format!("server `{s}`"),
        }
    }
}

/// State of the one-time web bootstrap ("claim the initial Overseer account").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct BootstrapState {
    /// The claim marker exists: the bootstrap endpoint is permanently closed.
    pub claim_recorded: bool,
    pub claimed_by: Option<AccountId>,
    /// Currently effective assignments of the bootstrap rank (any account, any scope).
    pub active_holders: u64,
}

impl BootstrapState {
    /// The web bootstrap may be used only while nothing has ever claimed it and nobody holds the
    /// rank. Once claimed, recovery from a lockout goes through the server console, which is a
    /// stronger credential than network reachability.
    pub fn is_open(&self) -> bool {
        !self.claim_recorded && self.active_holders == 0
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RankIntegrityIssueKind {
    /// Two or more active assignments for the same account, rank and scope.
    DuplicateActiveAssignment,
    /// Past its expiry but never closed.
    ExpiredNotClosed,
    /// Assignment references an account that does not exist.
    OrphanedAssignment,
    /// `expires_at` is not after `granted_at`.
    InvertedLifetime,
    /// OVERSEER assignments exist but the bootstrap claim was never recorded.
    BootstrapMarkerMissing,
    /// An active assignment references a rank id absent from the loaded rank registry.
    UnknownRank,
    /// A PlayerIdentity rank is configured with staff-restricted permissions (firewall breach).
    FirewallViolation,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RankIntegrityIssue {
    pub kind: RankIntegrityIssueKind,
    pub account_id: Option<AccountId>,
    pub rank_id: Option<String>,
    pub scope_server_id: Option<String>,
    pub detail: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RankIntegrityReport {
    pub total_assignments: u64,
    /// Effective right now: not revoked and not past expiry.
    pub active_assignments: u64,
    /// `(rank_id, holders)` for every rank with at least one effective assignment.
    pub active_rank_holders: Vec<(String, u64)>,
    pub issues: Vec<RankIntegrityIssue>,
}

impl RankIntegrityReport {
    pub fn is_consistent(&self) -> bool {
        self.issues.is_empty()
    }
}
