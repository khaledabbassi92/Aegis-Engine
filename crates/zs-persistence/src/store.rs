use crate::models::{
    AccountRecord, BootstrapState, CommandAuditRecord, PlayerProfileRecord, PunishmentRecord,
    PunishmentType, RankIntegrityReport, RankScopeFilter, ServerInstanceRecord,
};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use uuid::Uuid;
use zs_core::{AccountId, CoreResult, SessionId};
use zs_progression::{PlayerInventoryFoundation, PlayerStats, XpSource};
use zs_ranks::{PlayerRankAssignment, RankAuditEntry};

// `record_xp_and_stats` mirrors one ledger row plus stat deltas; grouping its arguments into a
// struct is a worthwhile follow-up but would change every call site.
#[allow(clippy::too_many_arguments)]
#[async_trait]
pub trait PlatformStore: Send + Sync {
    async fn migrate(&self) -> CoreResult<()>;

    async fn create_account(
        &self,
        username: &str,
        password_hash: &str,
        default_rank_id: &str,
    ) -> CoreResult<AccountRecord>;

    async fn get_account_by_username(&self, username: &str) -> CoreResult<Option<AccountRecord>>;
    async fn get_account_by_id(&self, id: AccountId) -> CoreResult<Option<AccountRecord>>;
    async fn touch_last_seen(&self, id: AccountId, now: DateTime<Utc>) -> CoreResult<()>;

    async fn get_profile(&self, id: AccountId) -> CoreResult<Option<PlayerProfileRecord>>;
    async fn update_profile(
        &self,
        id: AccountId,
        display_name: &str,
        bio: &str,
        preferred_title_rank_id: Option<&str>,
    ) -> CoreResult<()>;

    async fn create_session(
        &self,
        session_id: SessionId,
        account_id: AccountId,
        token_hash: &str,
        server_id: Option<&str>,
        expires_at: DateTime<Utc>,
    ) -> CoreResult<()>;
    async fn is_session_valid(
        &self,
        token_hash: &str,
        now: DateTime<Utc>,
    ) -> CoreResult<Option<AccountId>>;
    async fn revoke_session(&self, session_id: SessionId) -> CoreResult<()>;

    async fn list_player_ranks(
        &self,
        account_id: AccountId,
    ) -> CoreResult<Vec<PlayerRankAssignment>>;

    /// Grants `rank_id` to an account.
    ///
    /// At most one assignment per (account, rank, scope) can be active. Granting a rank the
    /// account already holds in that scope fails with [`zs_core::CoreError::Conflict`] rather
    /// than creating a second row; revoke first to change a lifetime. Assignments that have
    /// expired are closed (and audited) as part of the grant, so an expired temporary rank never
    /// blocks a fresh grant. The grant, any closures and the audit rows commit atomically.
    async fn grant_rank(
        &self,
        target_account_id: AccountId,
        rank_id: &str,
        granted_by: Option<AccountId>,
        reason: &str,
        expires_at: Option<DateTime<Utc>>,
        scope_server_id: Option<&str>,
    ) -> CoreResult<PlayerRankAssignment>;

    /// Revokes every active assignment of `rank_id` matching `scope`. Returns how many were
    /// closed. Each closed assignment gets its own audit row carrying its real scope.
    async fn revoke_rank_scoped(
        &self,
        target_account_id: AccountId,
        rank_id: &str,
        scope: &RankScopeFilter,
        revoked_by: Option<AccountId>,
        reason: &str,
    ) -> CoreResult<u64>;

    /// Revokes the rank in every scope. Prefer [`PlatformStore::revoke_rank_scoped`].
    async fn revoke_rank(
        &self,
        target_account_id: AccountId,
        rank_id: &str,
        revoked_by: Option<AccountId>,
        reason: &str,
    ) -> CoreResult<u64> {
        self.revoke_rank_scoped(
            target_account_id,
            rank_id,
            &RankScopeFilter::Any,
            revoked_by,
            reason,
        )
        .await
    }

    /// Closes every assignment past its expiry (sets `revoked_at = expires_at` and writes an
    /// `expire` audit row). Idempotent. Returns the number closed.
    async fn expire_stale_ranks(&self) -> CoreResult<u64>;

    /// Atomically creates the first administrative account.
    ///
    /// In a single transaction this (1) claims the one-time bootstrap marker, (2) verifies no
    /// account holds `overseer_rank_id`, (3) creates the account with its default rank, and
    /// (4) grants `overseer_rank_id`, auditing both grants. Concurrent callers cannot both
    /// succeed, and a failure at any step leaves no account, rank or marker behind.
    async fn claim_initial_overseer(
        &self,
        username: &str,
        password_hash: &str,
        default_rank_id: &str,
        overseer_rank_id: &str,
    ) -> CoreResult<AccountRecord>;

    async fn bootstrap_state(&self, overseer_rank_id: &str) -> CoreResult<BootstrapState>;

    /// Read-only consistency scan over rank assignments and the bootstrap marker.
    async fn check_rank_integrity(&self) -> CoreResult<RankIntegrityReport>;

    async fn list_rank_audit(
        &self,
        target_account_id: AccountId,
        limit: i64,
    ) -> CoreResult<Vec<RankAuditEntry>>;

    async fn get_progression(&self, account_id: AccountId) -> CoreResult<PlayerStats>;
    async fn get_inventory(&self, account_id: AccountId) -> CoreResult<PlayerInventoryFoundation>;
    async fn record_xp_and_stats(
        &self,
        event_id: Uuid,
        account_id: AccountId,
        server_id: &str,
        source: XpSource,
        delta_xp: i64,
        new_level: u32,
        multiplier_applied: f32,
        anti_farm_factor: f32,
        stats_delta: &PlayerStats,
    ) -> CoreResult<bool>;
    async fn set_progression_level_xp(
        &self,
        account_id: AccountId,
        total_xp: u64,
        level: u32,
    ) -> CoreResult<()>;

    async fn issue_punishment(
        &self,
        target_account_id: AccountId,
        issuer_account_id: Option<AccountId>,
        punishment_type: PunishmentType,
        scope_server_id: Option<&str>,
        reason: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> CoreResult<PunishmentRecord>;
    async fn lift_punishments(
        &self,
        target_account_id: AccountId,
        punishment_type: PunishmentType,
        lifted_by: Option<AccountId>,
        lift_reason: &str,
    ) -> CoreResult<u64>;
    async fn list_punishments(
        &self,
        target_account_id: AccountId,
        limit: i64,
    ) -> CoreResult<Vec<PunishmentRecord>>;

    async fn list_accounts(&self, limit: i64) -> CoreResult<Vec<AccountRecord>>;
    async fn list_recent_command_audits(&self, limit: i64) -> CoreResult<Vec<CommandAuditRecord>>;
    async fn has_active_staff_role(&self, rank_id: &str) -> CoreResult<bool>;

    async fn log_command(&self, entry: &CommandAuditRecord) -> CoreResult<()>;

    async fn upsert_server_instance(&self, record: &ServerInstanceRecord) -> CoreResult<()>;
    async fn list_server_instances(&self) -> CoreResult<Vec<ServerInstanceRecord>>;
}
