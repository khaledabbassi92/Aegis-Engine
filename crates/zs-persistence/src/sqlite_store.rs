use crate::models::{
    AccountRecord, CommandAuditRecord, PlayerProfileRecord, PunishmentRecord, PunishmentType,
    ServerInstanceRecord,
};
use crate::store::PlatformStore;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{sqlite::SqlitePoolOptions, Row, SqlitePool};
use std::path::Path;
use uuid::Uuid;
use zs_core::{AccountId, CoreError, CoreResult, SessionId};
use zs_progression::{PlayerInventoryFoundation, PlayerStats, XpSource};
use zs_ranks::{PlayerRankAssignment, RankAuditEntry};

const SQLITE_MIGRATION_0001: &str = include_str!("../migrations_sqlite/0001_init.sql");
const SQLITE_MIGRATION_0002: &str = include_str!("../migrations_sqlite/0002_admin_integrity.sql");

#[derive(Clone)]
pub struct SqliteStore {
    pool: SqlitePool,
}

impl SqliteStore {
    pub async fn connect(url: &str, max_connections: u32) -> CoreResult<Self> {
        if let Some(file_part) = url.strip_prefix("sqlite://") {
            let clean = file_part.split('?').next().unwrap_or(file_part);
            if clean != ":memory:" && !clean.is_empty() {
                if let Some(parent) = Path::new(clean).parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent).map_err(|e| {
                            CoreError::Persistence(format!("failed creating db dir: {e}"))
                        })?;
                    }
                }
            }
        }
        let pool = SqlitePoolOptions::new()
            .max_connections(max_connections)
            .connect(url)
            .await
            .map_err(|e| CoreError::Persistence(format!("sqlite connect failed: {e}")))?;

        sqlx::query("PRAGMA foreign_keys = ON;")
            .execute(&pool)
            .await
            .map_err(|e| CoreError::Persistence(format!("pragma failed: {e}")))?;

        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }
}

fn map_err(e: sqlx::Error) -> CoreError {
    CoreError::Persistence(e.to_string())
}

fn parse_uuid(s: &str) -> CoreResult<Uuid> {
    Uuid::parse_str(s).map_err(|e| CoreError::Persistence(format!("invalid uuid `{s}`: {e}")))
}

fn parse_dt(s: &str) -> CoreResult<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(|e| CoreError::Persistence(format!("invalid datetime `{s}`: {e}")))
}

#[async_trait]
impl PlatformStore for SqliteStore {
    async fn migrate(&self) -> CoreResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        for migration in [SQLITE_MIGRATION_0001, SQLITE_MIGRATION_0002] {
            for stmt in migration.split(';') {
                let trimmed = stmt.trim();
                if trimmed.is_empty() {
                    continue;
                }
                sqlx::query(trimmed).execute(&mut *tx).await.map_err(map_err)?;
            }
        }
        tx.commit().await.map_err(map_err)?;
        Ok(())
    }

    async fn create_account(
        &self,
        username: &str,
        password_hash: &str,
        default_rank_id: &str,
    ) -> CoreResult<AccountRecord> {
        let normalized = username.trim().to_ascii_lowercase();
        if normalized.len() < 3 || normalized.len() > 24 {
            return Err(CoreError::Validation(
                "username must be 3..=24 characters".into(),
            ));
        }

        let id = Uuid::now_v7();
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let id_str = id.to_string();

        let mut tx = self.pool.begin().await.map_err(map_err)?;

        let res = sqlx::query(
            "INSERT INTO accounts (id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at)
             VALUES (?, ?, ?, ?, 0, ?, ?)",
        )
        .bind(&id_str)
        .bind(username.trim())
        .bind(&normalized)
        .bind(password_hash)
        .bind(&now_str)
        .bind(&now_str)
        .execute(&mut *tx)
        .await;

        if let Err(e) = res {
            let msg = e.to_string();
            if msg.contains("UNIQUE") {
                return Err(CoreError::Conflict("username is already registered".into()));
            }
            return Err(CoreError::Persistence(msg));
        }

        sqlx::query(
            "INSERT INTO player_profiles (account_id, display_name, bio, preferred_title_rank_id, updated_at)
             VALUES (?, ?, '', ?, ?)",
        )
        .bind(&id_str)
        .bind(username.trim())
        .bind(default_rank_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO player_progression (account_id, total_xp, level, kills, headshots, deaths, waves_survived, objectives_completed, damage_dealt, playtime_secs, updated_at)
             VALUES (?, 0, 1, 0, 0, 0, 0, 0, 0, 0, ?)",
        )
        .bind(&id_str)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let inv = PlayerInventoryFoundation::default_for(id, now);
        let weapons_json = serde_json::to_string(&inv.unlocked_weapons)
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO player_inventory (account_id, unlocked_weapons_json, equipped_primary, equipped_secondary, loadout_slots, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id_str)
        .bind(&weapons_json)
        .bind(&inv.equipped_primary)
        .bind(&inv.equipped_secondary)
        .bind(inv.loadout_slots as i64)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let assignment_id = Uuid::now_v7().to_string();
        let audit_id = Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES (?, ?, ?, NULL, 'initial deployment clearance', ?, NULL, NULL, NULL)",
        )
        .bind(&assignment_id)
        .bind(&id_str)
        .bind(default_rank_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES (?, ?, NULL, 'grant', ?, NULL, 'initial deployment clearance', ?)",
        )
        .bind(&audit_id)
        .bind(&id_str)
        .bind(default_rank_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        tx.commit().await.map_err(map_err)?;

        Ok(AccountRecord {
            id,
            username: username.trim().to_string(),
            normalized_username: normalized,
            password_hash: password_hash.to_string(),
            is_disabled: false,
            created_at: now,
            last_seen_at: now,
        })
    }

    async fn claim_initial_overseer(
        &self,
        username: &str,
        password_hash: &str,
        default_rank_id: &str,
        overseer_rank_id: &str,
        reason: &str,
    ) -> CoreResult<AccountRecord> {
        let normalized = username.trim().to_ascii_lowercase();
        if normalized.len() < 3 || normalized.len() > 24 {
            return Err(CoreError::Validation(
                "username must be 3..=24 characters".into(),
            ));
        }

        let id = Uuid::now_v7();
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let id_str = id.to_string();

        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // A write to this singleton row serializes initial claims across server processes.
        let lock = sqlx::query("UPDATE system_locks SET lock_version = lock_version + 1 WHERE lock_id = 'authority-bootstrap'")
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        if lock.rows_affected() != 1 {
            return Err(CoreError::Persistence("authority bootstrap lock is missing".into()));
        }
        let existing: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM player_ranks
             WHERE rank_id = ? AND scope_server_id IS NULL AND revoked_at IS NULL
               AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))",
        )
        .bind(overseer_rank_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(map_err)?;
        if existing > 0 {
            return Err(CoreError.Conflict("initial global OVERSEER has already been claimed".into()));
        }

        let res = sqlx::query(
            "INSERT INTO accounts (id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at)
             VALUES (?, ?, ?, ?, 0, ?, ?)",
        )
        .bind(&id_str)
        .bind(username.trim())
        .bind(&normalized)
        .bind(password_hash)
        .bind(&now_str)
        .bind(&now_str)
        .execute(&mut *tx)
        .await;

        if let Err(e) = res {
            let msg = e.to_string();
            if msg.contains("UNIQUE") {
                return Err(CoreError::Conflict("username is already registered".into()));
            }
            return Err(CoreError::Persistence(msg));
        }

        sqlx::query(
            "INSERT INTO player_profiles (account_id, display_name, bio, preferred_title_rank_id, updated_at)
             VALUES (?, ?, '', ?, ?)",
        )
        .bind(&id_str)
        .bind(username.trim())
        .bind(default_rank_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO player_progression (account_id, total_xp, level, kills, headshots, deaths, waves_survived, objectives_completed, damage_dealt, playtime_secs, updated_at)
             VALUES (?, 0, 1, 0, 0, 0, 0, 0, 0, 0, ?)",
        )
        .bind(&id_str)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let inv = PlayerInventoryFoundation::default_for(id, now);
        let weapons_json = serde_json::to_string(&inv.unlocked_weapons)
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO player_inventory (account_id, unlocked_weapons_json, equipped_primary, equipped_secondary, loadout_slots, updated_at)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id_str)
        .bind(&weapons_json)
        .bind(&inv.equipped_primary)
        .bind(&inv.equipped_secondary)
        .bind(inv.loadout_slots as i64)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let assignment_id = Uuid::now_v7().to_string();
        let audit_id = Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES (?, ?, ?, NULL, 'initial deployment clearance', ?, NULL, NULL, NULL)",
        )
        .bind(&assignment_id)
        .bind(&id_str)
        .bind(default_rank_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES (?, ?, NULL, 'grant', ?, NULL, 'initial deployment clearance', ?)",
        )
        .bind(&audit_id)
        .bind(&id_str)
        .bind(default_rank_id)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let overseer_assignment_id = Uuid::now_v7().to_string();
        let overseer_audit_id = Uuid::now_v7().to_string();
        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES (?, ?, ?, NULL, ?, ?, NULL, NULL, NULL)",
        )
        .bind(&overseer_assignment_id)
        .bind(&id_str)
        .bind(overseer_rank_id)
        .bind(reason)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES (?, ?, NULL, 'grant', ?, NULL, ?, ?)",
        )
        .bind(&overseer_audit_id)
        .bind(&id_str)
        .bind(overseer_rank_id)
        .bind(reason)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        tx.commit().await.map_err(map_err)?;

        Ok(AccountRecord {
            id,
            username: username.trim().to_string(),
            normalized_username: normalized,
            password_hash: password_hash.to_string(),
            is_disabled: false,
            created_at: now,
            last_seen_at: now,
        })
    }

    async fn get_account_by_username(&self, username: &str) -> CoreResult<Option<AccountRecord>> {
        let norm = username.trim().to_ascii_lowercase();
        let row = sqlx::query(
            "SELECT id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at
             FROM accounts WHERE normalized_username = ?",
        )
        .bind(&norm)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        row.map(|r| row_to_account(&r)).transpose()
    }

    async fn get_account_by_id(&self, id: AccountId) -> CoreResult<Option<AccountRecord>> {
        let row = sqlx::query(
            "SELECT id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at
             FROM accounts WHERE id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        row.map(|r| row_to_account(&r)).transpose()
    }

    async fn touch_last_seen(&self, id: AccountId, now: DateTime<Utc>) -> CoreResult<()> {
        sqlx::query("UPDATE accounts SET last_seen_at = ? WHERE id = ?")
            .bind(now.to_rfc3339())
            .bind(id.to_string())
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn get_profile(&self, id: AccountId) -> CoreResult<Option<PlayerProfileRecord>> {
        let row = sqlx::query(
            "SELECT account_id, display_name, bio, preferred_title_rank_id, updated_at
             FROM player_profiles WHERE account_id = ?",
        )
        .bind(id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        row.map(|r| -> CoreResult<PlayerProfileRecord> {
            Ok(PlayerProfileRecord {
                account_id: parse_uuid(r.get("account_id"))?,
                display_name: r.get("display_name"),
                bio: r.get("bio"),
                preferred_title_rank_id: r.get("preferred_title_rank_id"),
                updated_at: parse_dt(r.get("updated_at"))?,
            })
        })
        .transpose()
    }

    async fn update_profile(
        &self,
        id: AccountId,
        display_name: &str,
        bio: &str,
        preferred_title_rank_id: Option<&str>,
    ) -> CoreResult<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "UPDATE player_profiles SET display_name = ?, bio = ?, preferred_title_rank_id = ?, updated_at = ? WHERE account_id = ?",
        )
        .bind(display_name.trim())
        .bind(bio.trim())
        .bind(preferred_title_rank_id)
        .bind(&now)
        .bind(id.to_string())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn create_session(
        &self,
        session_id: SessionId,
        account_id: AccountId,
        token_hash: &str,
        server_id: Option<&str>,
        expires_at: DateTime<Utc>,
    ) -> CoreResult<()> {
        let now = Utc::now().to_rfc3339();
        sqlx::query(
            "INSERT INTO sessions (id, account_id, token_hash, current_server_id, created_at, expires_at, revoked_at)
             VALUES (?, ?, ?, ?, ?, ?, NULL)",
        )
        .bind(session_id.to_string())
        .bind(account_id.to_string())
        .bind(token_hash)
        .bind(server_id)
        .bind(&now)
        .bind(expires_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn is_session_valid(&self, token_hash: &str, now: DateTime<Utc>) -> CoreResult<Option<AccountId>> {
        let row = sqlx::query(
            "SELECT account_id, expires_at, revoked_at FROM sessions WHERE token_hash = ?",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        if let Some(r) = row {
            let revoked: Option<String> = r.get("revoked_at");
            if revoked.is_some() {
                return Ok(None);
            }
            let exp = parse_dt(r.get("expires_at"))?;
            if exp <= now {
                return Ok(None);
            }
            return Ok(Some(parse_uuid(r.get("account_id"))?));
        }
        Ok(None)
    }

    async fn revoke_session(&self, session_id: SessionId) -> CoreResult<()> {
        sqlx::query("UPDATE sessions SET revoked_at = ? WHERE id = ?")
            .bind(Utc::now().to_rfc3339())
            .bind(session_id.to_string())
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn list_player_ranks(&self, account_id: AccountId) -> CoreResult<Vec<PlayerRankAssignment>> {
        let rows = sqlx::query(
            "SELECT assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id
             FROM player_ranks WHERE account_id = ? ORDER BY granted_at DESC",
        )
        .bind(account_id.to_string())
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let granted_by_s: Option<String> = r.get("granted_by");
            let expires_s: Option<String> = r.get("expires_at");
            let revoked_s: Option<String> = r.get("revoked_at");
            out.push(PlayerRankAssignment {
                assignment_id: parse_uuid(r.get("assignment_id"))?,
                account_id: parse_uuid(r.get("account_id"))?,
                rank_id: r.get("rank_id"),
                granted_by: granted_by_s.as_deref().map(parse_uuid).transpose()?,
                reason: r.get("reason"),
                granted_at: parse_dt(r.get("granted_at"))?,
                expires_at: expires_s.as_deref().map(parse_dt).transpose()?,
                revoked_at: revoked_s.as_deref().map(parse_dt).transpose()?,
                scope_server_id: r.get("scope_server_id"),
            });
        }
        Ok(out)
    }

    async fn grant_rank(
        &self,
        target_account_id: AccountId,
        rank_id: &str,
        granted_by: Option<AccountId>,
        reason: &str,
        expires_at: Option<DateTime<Utc>>,
        scope_server_id: Option<&str>,
    ) -> CoreResult<PlayerRankAssignment> {
        let assignment_id = Uuid::now_v7();
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let exp_str = expires_at.map(|d| d.to_rfc3339());
        let actor_str = granted_by.map(|u| u.to_string());

        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // Serialize rank mutations for this account, then enforce one active assignment per scope.
        let locked = sqlx::query("UPDATE accounts SET is_disabled = is_disabled WHERE id = ?")
            .bind(target_account_id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        if locked.rows_affected() == 0 {
            return Err(CoreError::NotFound("target account not found".into()));
        }
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT assignment_id FROM player_ranks
             WHERE account_id = ? AND rank_id = ? AND scope_server_id IS ?
               AND revoked_at IS NULL
               AND (expires_at IS NULL OR julianday(expires_at) > julianday(?))
             ORDER BY granted_at DESC LIMIT 1",
        )
        .bind(target_account_id.to_string())
        .bind(rank_id)
        .bind(scope_server_id)
        .bind(&now_str)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        if let Some(existing_id) = existing {
            return Err(CoreError::Conflict(format!("an active rank assignment already exists in this scope (assignment_id={})", existing_id)));
        }

        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES (?, ?, ?, ?, ?, ?, ?, NULL, ?)",
        )
        .bind(assignment_id.to_string())
        .bind(target_account_id.to_string())
        .bind(rank_id)
        .bind(&actor_str)
        .bind(reason)
        .bind(&now_str)
        .bind(&exp_str)
        .bind(scope_server_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES (?, ?, ?, 'grant', ?, ?, ?, ?)",
        )
        .bind(Uuid::now_v7().to_string())
        .bind(target_account_id.to_string())
        .bind(&actor_str)
        .bind(rank_id)
        .bind(scope_server_id)
        .bind(reason)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        tx.commit().await.map_err(map_err)?;

        Ok(PlayerRankAssignment {
            assignment_id,
            account_id: target_account_id,
            rank_id: rank_id.to_string(),
            granted_by,
            reason: reason.to_string(),
            granted_at: now,
            expires_at,
            revoked_at: None,
            scope_server_id: scope_server_id.map(str::to_string),
        })
    }

    async fn revoke_rank(
        &self,
        target_account_id: AccountId,
        rank_id: &str,
        revoked_by: Option<AccountId>,
        reason: &str,
        scope_server_id: Option<&str>,
        all_scopes: bool,
    ) -> CoreResult<u64> {
        let now_str = Utc::now().to_rfc3339();
        let actor_str = revoked_by.map(|u| u.to_string());

        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let locked = sqlx::query("UPDATE accounts SET is_disabled = is_disabled WHERE id = ?")
            .bind(target_account_id.to_string())
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        if locked.rows_affected() == 0 {
            return Err(CoreError::NotFound("target account not found".into()));
        }
        let scopes: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT DISTINCT scope_server_id FROM player_ranks
             WHERE account_id = ? AND rank_id = ? AND revoked_at IS NULL
               AND (expires_at IS NULL OR julianday(expires_at) > julianday(?))
               AND (? = 1 OR scope_server_id IS ?)",
        )
        .bind(target_account_id.to_string())
        .bind(rank_id)
        .bind(&now_str)
        .bind(if all_scopes { 1i64 } else { 0i64 })
        .bind(scope_server_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_err)?;

        let res = sqlx::query(
            "UPDATE player_ranks SET revoked_at = ?
             WHERE account_id = ? AND rank_id = ? AND revoked_at IS NULL
               AND (expires_at IS NULL OR julianday(expires_at) > julianday(?))
               AND (? = 1 OR scope_server_id IS ?)",
        )
        .bind(&now_str)
        .bind(target_account_id.to_string())
        .bind(rank_id)
        .bind(&now_str)
        .bind(if all_scopes { 1i64 } else { 0i64 })
        .bind(scope_server_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        let count = res.rows_affected();
        for scope in scopes {
            sqlx::query(
                "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
                 VALUES (?, ?, ?, 'revoke', ?, ?, ?, ?)",
            )
            .bind(Uuid::now_v7().to_string())
            .bind(target_account_id.to_string())
            .bind(&actor_str)
            .bind(rank_id)
            .bind(scope)
            .bind(reason)
            .bind(&now_str)
            .execute(&mut *tx)
            .await
            .map_err(map_err)?;
        }

        tx.commit().await.map_err(map_err)?;
        Ok(count)
    }

    async fn list_rank_audit(
        &self,
        target_account_id: AccountId,
        limit: i64,
    ) -> CoreResult<Vec<RankAuditEntry>> {
        let rows = sqlx::query(
            "SELECT id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at
             FROM rank_audit_log WHERE target_account_id = ? ORDER BY created_at DESC LIMIT ?",
        )
        .bind(target_account_id.to_string())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let actor_s: Option<String> = r.get("actor_account_id");
            out.push(RankAuditEntry {
                id: parse_uuid(r.get("id"))?,
                target_account_id: parse_uuid(r.get("target_account_id"))?,
                actor_account_id: actor_s.as_deref().map(parse_uuid).transpose()?,
                action: r.get("action"),
                rank_id: r.get("rank_id"),
                scope_server_id: r.get("scope_server_id"),
                reason: r.get("reason"),
                created_at: parse_dt(r.get("created_at"))?,
            });
        }
        Ok(out)
    }

    async fn get_progression(&self, account_id: AccountId) -> CoreResult<PlayerStats> {
        let row = sqlx::query(
            "SELECT total_xp, level, kills, headshots, deaths, waves_survived, objectives_completed, damage_dealt, playtime_secs
             FROM player_progression WHERE account_id = ?",
        )
        .bind(account_id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?
        .ok_or_else(|| CoreError::NotFound("player progression missing".into()))?;

        Ok(PlayerStats {
            total_xp: row.get::<i64, _>("total_xp").max(0) as u64,
            level: row.get::<i64, _>("level").max(1) as u32,
            kills: row.get::<i64, _>("kills").max(0) as u64,
            headshots: row.get::<i64, _>("headshots").max(0) as u64,
            deaths: row.get::<i64, _>("deaths").max(0) as u64,
            waves_survived: row.get::<i64, _>("waves_survived").max(0) as u64,
            objectives_completed: row.get::<i64, _>("objectives_completed").max(0) as u64,
            damage_dealt: row.get::<i64, _>("damage_dealt").max(0) as u64,
            playtime_secs: row.get::<i64, _>("playtime_secs").max(0) as u64,
        })
    }

    async fn get_inventory(&self, account_id: AccountId) -> CoreResult<PlayerInventoryFoundation> {
        let row = sqlx::query(
            "SELECT unlocked_weapons_json, equipped_primary, equipped_secondary, loadout_slots, updated_at
             FROM player_inventory WHERE account_id = ?",
        )
        .bind(account_id.to_string())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?
        .ok_or_else(|| CoreError::NotFound("player inventory missing".into()))?;

        let raw_json: String = row.get("unlocked_weapons_json");
        let unlocked_weapons: Vec<String> = serde_json::from_str(&raw_json)
            .map_err(|e| CoreError::Persistence(format!("invalid inventory json: {e}")))?;

        Ok(PlayerInventoryFoundation {
            account_id,
            unlocked_weapons,
            equipped_primary: row.get("equipped_primary"),
            equipped_secondary: row.get("equipped_secondary"),
            loadout_slots: row.get::<i64, _>("loadout_slots").clamp(1, 16) as u8,
            updated_at: parse_dt(row.get("updated_at"))?,
        })
    }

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
    ) -> CoreResult<bool> {
        let now_str = Utc::now().to_rfc3339();
        let source_str = serde_json::to_string(&source)
            .unwrap_or_else(|_| "\"zombie_kill\"".into())
            .trim_matches('"')
            .to_string();

        let mut tx = self.pool.begin().await.map_err(map_err)?;

        // Idempotent ledger insert: blocks duplicate/replayed XP events
        let ledger_res = sqlx::query(
            "INSERT OR IGNORE INTO xp_ledger (event_id, account_id, server_id, source, delta_xp, multiplier_applied, anti_farm_factor, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(event_id.to_string())
        .bind(account_id.to_string())
        .bind(server_id)
        .bind(&source_str)
        .bind(delta_xp)
        .bind(multiplier_applied as f64)
        .bind(anti_farm_factor as f64)
        .bind(&now_str)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        if ledger_res.rows_affected() == 0 {
            tx.rollback().await.map_err(map_err)?;
            return Ok(false);
        }

        sqlx::query(
            "UPDATE player_progression
             SET total_xp = MAX(0, total_xp + ?),
                 level = ?,
                 kills = kills + ?,
                 headshots = headshots + ?,
                 deaths = deaths + ?,
                 waves_survived = waves_survived + ?,
                 objectives_completed = objectives_completed + ?,
                 damage_dealt = damage_dealt + ?,
                 playtime_secs = playtime_secs + ?,
                 updated_at = ?
             WHERE account_id = ?",
        )
        .bind(delta_xp)
        .bind(new_level as i64)
        .bind(stats_delta.kills as i64)
        .bind(stats_delta.headshots as i64)
        .bind(stats_delta.deaths as i64)
        .bind(stats_delta.waves_survived as i64)
        .bind(stats_delta.objectives_completed as i64)
        .bind(stats_delta.damage_dealt as i64)
        .bind(stats_delta.playtime_secs as i64)
        .bind(&now_str)
        .bind(account_id.to_string())
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        tx.commit().await.map_err(map_err)?;
        Ok(true)
    }

    async fn set_progression_level_xp(
        &self,
        account_id: AccountId,
        total_xp: u64,
        level: u32,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE player_progression SET total_xp = ?, level = ?, updated_at = ? WHERE account_id = ?",
        )
        .bind(total_xp as i64)
        .bind(level as i64)
        .bind(Utc::now().to_rfc3339())
        .bind(account_id.to_string())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn issue_punishment(
        &self,
        target_account_id: AccountId,
        issuer_account_id: Option<AccountId>,
        punishment_type: PunishmentType,
        scope_server_id: Option<&str>,
        reason: &str,
        expires_at: Option<DateTime<Utc>>,
    ) -> CoreResult<PunishmentRecord> {
        let id = Uuid::now_v7();
        let now = Utc::now();
        let now_str = now.to_rfc3339();
        let exp_str = expires_at.map(|d| d.to_rfc3339());
        let issuer_str = issuer_account_id.map(|u| u.to_string());

        sqlx::query(
            "INSERT INTO punishments (id, target_account_id, issuer_account_id, punishment_type, scope_server_id, reason, created_at, expires_at, lifted_at, lifted_by, lift_reason)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, NULL)",
        )
        .bind(id.to_string())
        .bind(target_account_id.to_string())
        .bind(&issuer_str)
        .bind(punishment_type.as_str())
        .bind(scope_server_id)
        .bind(reason)
        .bind(&now_str)
        .bind(&exp_str)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(PunishmentRecord {
            id,
            target_account_id,
            issuer_account_id,
            punishment_type,
            scope_server_id: scope_server_id.map(str::to_string),
            reason: reason.to_string(),
            created_at: now,
            expires_at,
            lifted_at: None,
            lifted_by: None,
            lift_reason: None,
        })
    }

    async fn lift_punishments(
        &self,
        target_account_id: AccountId,
        punishment_type: PunishmentType,
        lifted_by: Option<AccountId>,
        lift_reason: &str,
    ) -> CoreResult<u64> {
        let res = sqlx::query(
            "UPDATE punishments SET lifted_at = ?, lifted_by = ?, lift_reason = ?
             WHERE target_account_id = ? AND punishment_type = ? AND lifted_at IS NULL",
        )
        .bind(Utc::now().to_rfc3339())
        .bind(lifted_by.map(|u| u.to_string()))
        .bind(lift_reason)
        .bind(target_account_id.to_string())
        .bind(punishment_type.as_str())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(res.rows_affected())
    }

    async fn list_punishments(
        &self,
        target_account_id: AccountId,
        limit: i64,
    ) -> CoreResult<Vec<PunishmentRecord>> {
        let rows = sqlx::query(
            "SELECT id, target_account_id, issuer_account_id, punishment_type, scope_server_id, reason, created_at, expires_at, lifted_at, lifted_by, lift_reason
             FROM punishments WHERE target_account_id = ? ORDER BY created_at DESC LIMIT ?",
        )
        .bind(target_account_id.to_string())
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let issuer_s: Option<String> = r.get("issuer_account_id");
            let exp_s: Option<String> = r.get("expires_at");
            let lifted_s: Option<String> = r.get("lifted_at");
            let lifted_by_s: Option<String> = r.get("lifted_by");
            let p_type_str: String = r.get("punishment_type");
            let p_type = PunishmentType::parse(&p_type_str).unwrap_or(PunishmentType::Warn);

            out.push(PunishmentRecord {
                id: parse_uuid(r.get("id"))?,
                target_account_id: parse_uuid(r.get("target_account_id"))?,
                issuer_account_id: issuer_s.as_deref().map(parse_uuid).transpose()?,
                punishment_type: p_type,
                scope_server_id: r.get("scope_server_id"),
                reason: r.get("reason"),
                created_at: parse_dt(r.get("created_at"))?,
                expires_at: exp_s.as_deref().map(parse_dt).transpose()?,
                lifted_at: lifted_s.as_deref().map(parse_dt).transpose()?,
                lifted_by: lifted_by_s.as_deref().map(parse_uuid).transpose()?,
                lift_reason: r.get("lift_reason"),
            });
        }
        Ok(out)
    }

    async fn list_accounts(&self, limit: i64) -> CoreResult<Vec<AccountRecord>> {
        let rows = sqlx::query(
            "SELECT id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at
             FROM accounts ORDER BY created_at DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(row_to_account(&r)?);
        }
        Ok(out)
    }

    async fn list_recent_command_audits(&self, limit: i64) -> CoreResult<Vec<CommandAuditRecord>> {
        let rows = sqlx::query(
            "SELECT id, actor_account_id, actor_label, source, server_id, raw_command, succeeded, outcome_summary, created_at
             FROM command_audit_log ORDER BY created_at DESC LIMIT ?",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            let actor_s: Option<String> = r.get("actor_account_id");
            out.push(CommandAuditRecord {
                id: parse_uuid(r.get("id"))?,
                actor_account_id: actor_s.as_deref().map(parse_uuid).transpose()?,
                actor_label: r.get("actor_label"),
                source: r.get("source"),
                server_id: r.get("server_id"),
                raw_command: r.get("raw_command"),
                succeeded: r.get::<i64, _>("succeeded") != 0,
                outcome_summary: r.get("outcome_summary"),
                created_at: parse_dt(r.get("created_at"))?,
            });
        }
        Ok(out)
    }

    async fn has_active_staff_role(&self, rank_id: &str) -> CoreResult<bool> {
        let now_str = Utc::now().to_rfc3339();
        let row = sqlx::query(
            "SELECT COUNT(1) AS cnt FROM player_ranks
             WHERE rank_id = ? AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?)",
        )
        .bind(rank_id)
        .bind(&now_str)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(row.get::<i64, _>("cnt") > 0)
    }

    async fn has_active_global_staff_role(&self, rank_id: &str) -> CoreResult<bool> {
        let now_str = Utc::now().to_rfc3339();
        let row = sqlx::query(
            "SELECT COUNT(1) AS cnt FROM player_ranks
             WHERE rank_id = ? AND scope_server_id IS NULL AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > ?)",
        )
        .bind(rank_id)
        .bind(&now_str)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(row.get::<i64, _>("cnt") > 0)
    }

    async fn log_command(&self, entry: &CommandAuditRecord) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO command_audit_log (id, actor_account_id, actor_label, source, server_id, raw_command, succeeded, outcome_summary, created_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(entry.id.to_string())
        .bind(entry.actor_account_id.map(|u| u.to_string()))
        .bind(&entry.actor_label)
        .bind(&entry.source)
        .bind(&entry.server_id)
        .bind(&entry.raw_command)
        .bind(if entry.succeeded { 1i64 } else { 0i64 })
        .bind(&entry.outcome_summary)
        .bind(entry.created_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn upsert_server_instance(&self, record: &ServerInstanceRecord) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO server_instances (server_id, display_name, region, mode, map_name, endpoint, current_players, max_players, status, last_heartbeat_at)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
             ON CONFLICT(server_id) DO UPDATE SET
               display_name = excluded.display_name,
               region = excluded.region,
               mode = excluded.mode,
               map_name = excluded.map_name,
               endpoint = excluded.endpoint,
               current_players = excluded.current_players,
               max_players = excluded.max_players,
               status = excluded.status,
               last_heartbeat_at = excluded.last_heartbeat_at",
        )
        .bind(&record.server_id)
        .bind(&record.display_name)
        .bind(&record.region)
        .bind(&record.mode)
        .bind(&record.map_name)
        .bind(&record.endpoint)
        .bind(record.current_players)
        .bind(record.max_players)
        .bind(&record.status)
        .bind(record.last_heartbeat_at.to_rfc3339())
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn list_server_instances(&self) -> CoreResult<Vec<ServerInstanceRecord>> {
        let rows = sqlx::query(
            "SELECT server_id, display_name, region, mode, map_name, endpoint, current_players, max_players, status, last_heartbeat_at
             FROM server_instances ORDER BY server_id ASC",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        let mut out = Vec::with_capacity(rows.len());
        for r in rows {
            out.push(ServerInstanceRecord {
                server_id: r.get("server_id"),
                display_name: r.get("display_name"),
                region: r.get("region"),
                mode: r.get("mode"),
                map_name: r.get("map_name"),
                endpoint: r.get("endpoint"),
                current_players: r.get("current_players"),
                max_players: r.get("max_players"),
                status: r.get("status"),
                last_heartbeat_at: parse_dt(r.get("last_heartbeat_at"))?,
            });
        }
        Ok(out)
    }
}

fn row_to_account(r: &sqlx::sqlite::SqliteRow) -> CoreResult<AccountRecord> {
    Ok(AccountRecord {
        id: parse_uuid(r.get("id"))?,
        username: r.get("username"),
        normalized_username: r.get("normalized_username"),
        password_hash: r.get("password_hash"),
        is_disabled: r.get::<i64, _>("is_disabled") != 0,
        created_at: parse_dt(r.get("created_at"))?,
        last_seen_at: parse_dt(r.get("last_seen_at"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::hash_password;

    #[tokio::test]
    async fn sqlite_transactional_account_ranks_and_idempotent_xp() {
        let store = SqliteStore::connect("sqlite::memory:", 1).await.unwrap();
        let pw = hash_password("SecurePass99!").unwrap();
        let acct = store.create_account("OperativeAlpha", &pw, "RECON-ASSET").await.unwrap();

        let ranks = store.list_player_ranks(acct.id).await.unwrap();
        assert_eq!(ranks.len(), 1);
        assert_eq!(ranks[0].rank_id, "RECON-ASSET");

        // Grant additional rank and verify audit log
        store
            .grant_rank(acct.id, "BIO-PATRON", None, "Supporter pack", None, None)
            .await
            .unwrap();
        let ranks_after = store.list_player_ranks(acct.id).await.unwrap();
        assert_eq!(ranks_after.len(), 2);

        let audit = store.list_rank_audit(acct.id, 10).await.unwrap();
        assert_eq!(audit.len(), 2);

        // Idempotent XP ledger prevents duplicate replay
        let event_id = Uuid::now_v7();
        let delta = PlayerStats {
            kills: 1,
            headshots: 1,
            damage_dealt: 120,
            ..Default::default()
        };
        let first = store
            .record_xp_and_stats(
                event_id,
                acct.id,
                "sector-01-alpha",
                XpSource::ZombieKill,
                50,
                1,
                1.0,
                1.0,
                &delta,
            )
            .await
            .unwrap();
        let replay = store
            .record_xp_and_stats(
                event_id,
                acct.id,
                "sector-01-alpha",
                XpSource::ZombieKill,
                50,
                1,
                1.0,
                1.0,
                &delta,
            )
            .await
            .unwrap();
        assert!(first);
        assert!(!replay);

        let stats = store.get_progression(acct.id).await.unwrap();
        assert_eq!(stats.total_xp, 50);
        assert_eq!(stats.kills, 1);
        assert_eq!(stats.headshots, 1);
    }

    #[tokio::test]
    async fn admin_rank_lifecycle_rejects_duplicates_and_audits_each_scope() {
        use zs_core::CoreError;

        let store = SqliteStore::connect("sqlite::memory:", 1).await.unwrap();
        let password_hash = hash_password("SecurePass99!").unwrap();
        let account = store
            .create_account("RankAdmin", &password_hash, "RECON-ASSET")
            .await
            .unwrap();

        store
            .grant_rank(account.id, "WATCH-OFFICER", None, "global assignment", None, None)
            .await
            .unwrap();

        let duplicate = store
            .grant_rank(account.id, "WATCH-OFFICER", None, "duplicate", None, None)
            .await;
        assert!(matches!(duplicate, Err(CoreError::Conflict(_))));

        store
            .grant_rank(
                account.id,
                "WATCH-OFFICER",
                None,
                "sector alpha assignment",
                None,
                Some("sector-alpha"),
            )
            .await
            .unwrap();
        store
            .grant_rank(
                account.id,
                "WATCH-OFFICER",
                None,
                "sector beta assignment",
                None,
                Some("sector-beta"),
            )
            .await
            .unwrap();

        let scoped_revocation = store
            .revoke_rank(
                account.id,
                "WATCH-OFFICER",
                None,
                "remove sector alpha clearance",
                Some("sector-alpha"),
                false,
            )
            .await
            .unwrap();
        assert_eq!(scoped_revocation, 1);

        let remaining_revocations = store
            .revoke_rank(account.id, "WATCH-OFFICER", None, "full rotation", None, true)
            .await
            .unwrap();
        assert_eq!(remaining_revocations, 2);

        let audit = store.list_rank_audit(account.id, 20).await.unwrap();
        let revocations: Vec<_> = audit.iter().filter(|entry| entry.action == "revoke").collect();
        assert_eq!(revocations.len(), 3);
        assert!(revocations.iter().any(|entry| entry.scope_server_id.is_none()));
        assert!(revocations.iter().any(|entry| entry.scope_server_id.as_deref() == Some("sector-alpha")));
        assert!(revocations.iter().any(|entry| entry.scope_server_id.as_deref() == Some("sector-beta")));
    }

    #[tokio::test]
    async fn initial_overseer_claim_is_atomic_and_global() {
        use zs_core::CoreError;

        let store = SqliteStore::connect("sqlite::memory:", 1).await.unwrap();
        let password_hash = hash_password("SecurePass99!").unwrap();

        let account = store
            .claim_initial_overseer(
                "FirstOverseer",
                &password_hash,
                "RECON-ASSET",
                "OVERSEER",
                "initial bootstrap",
            )
            .await
            .unwrap();

        assert!(store.has_active_global_staff_role("OVERSEER").await.unwrap());

        let duplicate_claim = store
            .claim_initial_overseer(
                "SecondOverseer",
                &password_hash,
                "RECON-ASSET",
                "OVERSEER",
                "second bootstrap",
            )
            .await;
        assert!(matches!(duplicate_claim, Err(CoreError::Conflict(_))));

        let assignments = store.list_player_ranks(account.id).await.unwrap();
        assert!(assignments.iter().any(|row| row.rank_id == "RECON-ASSET"));
        assert!(assignments.iter().any(|row| row.rank_id == "OVERSEER" && row.scope_server_id.is_none()));

        let audit = store.list_rank_audit(account.id, 10).await.unwrap();
        assert_eq!(audit.len(), 2);
    }

}
