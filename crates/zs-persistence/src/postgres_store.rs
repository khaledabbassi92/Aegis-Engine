use crate::models::{
    AccountRecord, CommandAuditRecord, PlayerProfileRecord, PunishmentRecord, PunishmentType,
    ServerInstanceRecord,
};
use crate::store::PlatformStore;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sqlx::{postgres::PgPoolOptions, PgPool, Row};
use uuid::Uuid;
use zs_core::{AccountId, CoreError, CoreResult, SessionId};
use zs_progression::{PlayerInventoryFoundation, PlayerStats, XpSource};
use zs_ranks::{PlayerRankAssignment, RankAuditEntry};

const PG_MIGRATION_0001: &str = include_str!("../migrations_postgres/0001_init.sql");
const PG_MIGRATION_0002: &str = include_str!("../migrations_postgres/0002_admin_integrity.sql");

#[derive(Clone)]
pub struct PostgresStore {
    pool: PgPool,
}

impl PostgresStore {
    pub async fn connect(url: &str, max_connections: u32) -> CoreResult<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .connect(url)
            .await
            .map_err(|e| CoreError::Persistence(format!("postgres connect failed: {e}")))?;

        let store = Self { pool };
        store.migrate().await?;
        Ok(store)
    }
}

fn map_err(e: sqlx::Error) -> CoreError {
    CoreError::Persistence(e.to_string())
}

#[async_trait]
impl PlatformStore for PostgresStore {
    async fn migrate(&self) -> CoreResult<()> {
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        for migration in [PG_MIGRATION_0001, PG_MIGRATION_0002] {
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
        let mut tx = self.pool.begin().await.map_err(map_err)?;

        let res = sqlx::query(
            "INSERT INTO accounts (id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at)
             VALUES ($1, $2, $3, $4, FALSE, $5, $6)",
        )
        .bind(id)
        .bind(username.trim())
        .bind(&normalized)
        .bind(password_hash)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await;

        if let Err(e) = res {
            let msg = e.to_string();
            if msg.contains("unique") || msg.contains("duplicate") {
                return Err(CoreError::Conflict("username is already registered".into()));
            }
            return Err(CoreError::Persistence(msg));
        }

        sqlx::query(
            "INSERT INTO player_profiles (account_id, display_name, bio, preferred_title_rank_id, updated_at)
             VALUES ($1, $2, '', $3, $4)",
        )
        .bind(id)
        .bind(username.trim())
        .bind(default_rank_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO player_progression (account_id, total_xp, level, kills, headshots, deaths, waves_survived, objectives_completed, damage_dealt, playtime_secs, updated_at)
             VALUES ($1, 0, 1, 0, 0, 0, 0, 0, 0, 0, $2)",
        )
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let inv = PlayerInventoryFoundation::default_for(id, now);
        let weapons_val = serde_json::to_value(&inv.unlocked_weapons)
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO player_inventory (account_id, unlocked_weapons_json, equipped_primary, equipped_secondary, loadout_slots, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(weapons_val)
        .bind(&inv.equipped_primary)
        .bind(&inv.equipped_secondary)
        .bind(inv.loadout_slots as i16)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES ($1, $2, $3, NULL, 'initial deployment clearance', $4, NULL, NULL, NULL)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(default_rank_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES ($1, $2, NULL, 'grant', $3, NULL, 'initial deployment clearance', $4)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(default_rank_id)
        .bind(now)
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
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // Lock the singleton bootstrap row so concurrent claims serialize across processes.
        let lock = sqlx::query("SELECT lock_id FROM system_locks WHERE lock_id = 'authority-bootstrap' FOR UPDATE")
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_err)?;
        if lock.is_none() {
            return Err(CoreError::Persistence("authority bootstrap lock is missing".into()));
        }
        let existing: i64 = sqlx::query_scalar(
            "SELECT COUNT(1) FROM player_ranks
             WHERE rank_id = $1 AND scope_server_id IS NULL AND revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > NOW())",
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
             VALUES ($1, $2, $3, $4, FALSE, $5, $6)",
        )
        .bind(id)
        .bind(username.trim())
        .bind(&normalized)
        .bind(password_hash)
        .bind(now)
        .bind(now)
        .execute(&mut *tx)
        .await;

        if let Err(e) = res {
            let msg = e.to_string();
            if msg.contains("unique") || msg.contains("duplicate") {
                return Err(CoreError::Conflict("username is already registered".into()));
            }
            return Err(CoreError::Persistence(msg));
        }

        sqlx::query(
            "INSERT INTO player_profiles (account_id, display_name, bio, preferred_title_rank_id, updated_at)
             VALUES ($1, $2, '', $3, $4)",
        )
        .bind(id)
        .bind(username.trim())
        .bind(default_rank_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO player_progression (account_id, total_xp, level, kills, headshots, deaths, waves_survived, objectives_completed, damage_dealt, playtime_secs, updated_at)
             VALUES ($1, 0, 1, 0, 0, 0, 0, 0, 0, 0, $2)",
        )
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let inv = PlayerInventoryFoundation::default_for(id, now);
        let weapons_val = serde_json::to_value(&inv.unlocked_weapons)
            .map_err(|e| CoreError::Internal(e.to_string()))?;
        sqlx::query(
            "INSERT INTO player_inventory (account_id, unlocked_weapons_json, equipped_primary, equipped_secondary, loadout_slots, updated_at)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(weapons_val)
        .bind(&inv.equipped_primary)
        .bind(&inv.equipped_secondary)
        .bind(inv.loadout_slots as i16)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES ($1, $2, $3, NULL, 'initial deployment clearance', $4, NULL, NULL, NULL)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(default_rank_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES ($1, $2, NULL, 'grant', $3, NULL, 'initial deployment clearance', $4)",
        )
        .bind(Uuid::now_v7())
        .bind(id)
        .bind(default_rank_id)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        let overseer_assignment_id = Uuid::now_v7();
        let overseer_audit_id = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES ($1, $2, $3, NULL, $4, $5, NULL, NULL, NULL)",
        )
        .bind(overseer_assignment_id)
        .bind(id)
        .bind(overseer_rank_id)
        .bind(reason)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES ($1, $2, NULL, 'grant', $3, NULL, $4, $5)",
        )
        .bind(overseer_audit_id)
        .bind(id)
        .bind(overseer_rank_id)
        .bind(reason)
        .bind(now)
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
             FROM accounts WHERE normalized_username = $1",
        )
        .bind(&norm)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(row.map(|r| AccountRecord {
            id: r.get("id"),
            username: r.get("username"),
            normalized_username: r.get("normalized_username"),
            password_hash: r.get("password_hash"),
            is_disabled: r.get("is_disabled"),
            created_at: r.get("created_at"),
            last_seen_at: r.get("last_seen_at"),
        }))
    }

    async fn get_account_by_id(&self, id: AccountId) -> CoreResult<Option<AccountRecord>> {
        let row = sqlx::query(
            "SELECT id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at
             FROM accounts WHERE id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(row.map(|r| AccountRecord {
            id: r.get("id"),
            username: r.get("username"),
            normalized_username: r.get("normalized_username"),
            password_hash: r.get("password_hash"),
            is_disabled: r.get("is_disabled"),
            created_at: r.get("created_at"),
            last_seen_at: r.get("last_seen_at"),
        }))
    }

    async fn touch_last_seen(&self, id: AccountId, now: DateTime<Utc>) -> CoreResult<()> {
        sqlx::query("UPDATE accounts SET last_seen_at = $1 WHERE id = $2")
            .bind(now)
            .bind(id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn get_profile(&self, id: AccountId) -> CoreResult<Option<PlayerProfileRecord>> {
        let row = sqlx::query(
            "SELECT account_id, display_name, bio, preferred_title_rank_id, updated_at
             FROM player_profiles WHERE account_id = $1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(row.map(|r| PlayerProfileRecord {
            account_id: r.get("account_id"),
            display_name: r.get("display_name"),
            bio: r.get("bio"),
            preferred_title_rank_id: r.get("preferred_title_rank_id"),
            updated_at: r.get("updated_at"),
        }))
    }

    async fn update_profile(
        &self,
        id: AccountId,
        display_name: &str,
        bio: &str,
        preferred_title_rank_id: Option<&str>,
    ) -> CoreResult<()> {
        sqlx::query(
            "UPDATE player_profiles SET display_name = $1, bio = $2, preferred_title_rank_id = $3, updated_at = $4 WHERE account_id = $5",
        )
        .bind(display_name.trim())
        .bind(bio.trim())
        .bind(preferred_title_rank_id)
        .bind(Utc::now())
        .bind(id)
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
        sqlx::query(
            "INSERT INTO sessions (id, account_id, token_hash, current_server_id, created_at, expires_at, revoked_at)
             VALUES ($1, $2, $3, $4, $5, $6, NULL)",
        )
        .bind(session_id)
        .bind(account_id)
        .bind(token_hash)
        .bind(server_id)
        .bind(Utc::now())
        .bind(expires_at)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn is_session_valid(&self, token_hash: &str, now: DateTime<Utc>) -> CoreResult<Option<AccountId>> {
        let row = sqlx::query(
            "SELECT account_id, expires_at, revoked_at FROM sessions WHERE token_hash = $1",
        )
        .bind(token_hash)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?;

        if let Some(r) = row {
            let revoked: Option<DateTime<Utc>> = r.get("revoked_at");
            let exp: DateTime<Utc> = r.get("expires_at");
            if revoked.is_none() && exp > now {
                return Ok(Some(r.get("account_id")));
            }
        }
        Ok(None)
    }

    async fn revoke_session(&self, session_id: SessionId) -> CoreResult<()> {
        sqlx::query("UPDATE sessions SET revoked_at = $1 WHERE id = $2")
            .bind(Utc::now())
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(map_err)?;
        Ok(())
    }

    async fn list_player_ranks(&self, account_id: AccountId) -> CoreResult<Vec<PlayerRankAssignment>> {
        let rows = sqlx::query(
            "SELECT assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id
             FROM player_ranks WHERE account_id = $1 ORDER BY granted_at DESC",
        )
        .bind(account_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(rows
            .into_iter()
            .map(|r| PlayerRankAssignment {
                assignment_id: r.get("assignment_id"),
                account_id: r.get("account_id"),
                rank_id: r.get("rank_id"),
                granted_by: r.get("granted_by"),
                reason: r.get("reason"),
                granted_at: r.get("granted_at"),
                expires_at: r.get("expires_at"),
                revoked_at: r.get("revoked_at"),
                scope_server_id: r.get("scope_server_id"),
            })
            .collect())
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
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        // Serialize rank mutations for this account, then enforce one active assignment per scope.
        let locked: Option<Uuid> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(target_account_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_err)?;
        if locked.is_none() {
            return Err(CoreError::NotFound("target account not found".into()));
        }
        let existing: Option<Uuid> = sqlx::query_scalar(
            "SELECT assignment_id FROM player_ranks
             WHERE account_id = $1 AND rank_id = $2 AND scope_server_id IS NOT DISTINCT FROM $3
               AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > $4)
             ORDER BY granted_at DESC LIMIT 1",
        )
        .bind(target_account_id)
        .bind(rank_id)
        .bind(scope_server_id)
        .bind(now)
        .fetch_optional(&mut *tx)
        .await
        .map_err(map_err)?;
        if let Some(existing_id) = existing {
            return Err(CoreError::Conflict(format!("an active rank assignment already exists in this scope (assignment_id={})", existing_id)));
        }

        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES ($1, $2, $3, $4, $5, $6, $7, NULL, $8)",
        )
        .bind(assignment_id)
        .bind(target_account_id)
        .bind(rank_id)
        .bind(granted_by)
        .bind(reason)
        .bind(now)
        .bind(expires_at)
        .bind(scope_server_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        sqlx::query(
            "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
             VALUES ($1, $2, $3, 'grant', $4, $5, $6, $7)",
        )
        .bind(Uuid::now_v7())
        .bind(target_account_id)
        .bind(granted_by)
        .bind(rank_id)
        .bind(scope_server_id)
        .bind(reason)
        .bind(now)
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
        let now = Utc::now();
        let mut tx = self.pool.begin().await.map_err(map_err)?;
        let locked: Option<Uuid> = sqlx::query_scalar("SELECT id FROM accounts WHERE id = $1 FOR UPDATE")
            .bind(target_account_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(map_err)?;
        if locked.is_none() {
            return Err(CoreError::NotFound("target account not found".into()));
        }
        let scopes: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT DISTINCT scope_server_id FROM player_ranks
             WHERE account_id = $1 AND rank_id = $2 AND revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > $3)
               AND ($4 OR scope_server_id IS NOT DISTINCT FROM $5)",
        )
        .bind(target_account_id)
        .bind(rank_id)
        .bind(now)
        .bind(all_scopes)
        .bind(scope_server_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(map_err)?;
        let res = sqlx::query(
            "UPDATE player_ranks SET revoked_at = $1
             WHERE account_id = $2 AND rank_id = $3 AND revoked_at IS NULL
               AND (expires_at IS NULL OR expires_at > $1)
               AND ($4 OR scope_server_id IS NOT DISTINCT FROM $5)",
        )
        .bind(now)
        .bind(target_account_id)
        .bind(rank_id)
        .bind(all_scopes)
        .bind(scope_server_id)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;
        let count = res.rows_affected();
        for scope in scopes {
            sqlx::query(
                "INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
                 VALUES ($1, $2, $3, 'revoke', $4, $5, $6, $7)",
            )
            .bind(Uuid::now_v7())
            .bind(target_account_id)
            .bind(revoked_by)
            .bind(rank_id)
            .bind(scope)
            .bind(reason)
            .bind(now)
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
             FROM rank_audit_log WHERE target_account_id = $1 ORDER BY created_at DESC LIMIT $2",
        )
        .bind(target_account_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(rows
            .into_iter()
            .map(|r| RankAuditEntry {
                id: r.get("id"),
                target_account_id: r.get("target_account_id"),
                actor_account_id: r.get("actor_account_id"),
                action: r.get("action"),
                rank_id: r.get("rank_id"),
                scope_server_id: r.get("scope_server_id"),
                reason: r.get("reason"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    async fn get_progression(&self, account_id: AccountId) -> CoreResult<PlayerStats> {
        let row = sqlx::query(
            "SELECT total_xp, level, kills, headshots, deaths, waves_survived, objectives_completed, damage_dealt, playtime_secs
             FROM player_progression WHERE account_id = $1",
        )
        .bind(account_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?
        .ok_or_else(|| CoreError::NotFound("player progression missing".into()))?;

        Ok(PlayerStats {
            total_xp: row.get::<i64, _>("total_xp").max(0) as u64,
            level: row.get::<i32, _>("level").max(1) as u32,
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
             FROM player_inventory WHERE account_id = $1",
        )
        .bind(account_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_err)?
        .ok_or_else(|| CoreError::NotFound("player inventory missing".into()))?;

        let val: serde_json::Value = row.get("unlocked_weapons_json");
        let unlocked_weapons: Vec<String> = serde_json::from_value(val)
            .map_err(|e| CoreError::Persistence(format!("invalid inventory json: {e}")))?;

        Ok(PlayerInventoryFoundation {
            account_id,
            unlocked_weapons,
            equipped_primary: row.get("equipped_primary"),
            equipped_secondary: row.get("equipped_secondary"),
            loadout_slots: row.get::<i16, _>("loadout_slots").clamp(1, 16) as u8,
            updated_at: row.get("updated_at"),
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
        let now = Utc::now();
        let source_str = serde_json::to_string(&source)
            .unwrap_or_else(|_| "\"zombie_kill\"".into())
            .trim_matches('"')
            .to_string();

        let mut tx = self.pool.begin().await.map_err(map_err)?;

        let res = sqlx::query(
            "INSERT INTO xp_ledger (event_id, account_id, server_id, source, delta_xp, multiplier_applied, anti_farm_factor, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
             ON CONFLICT (event_id) DO NOTHING",
        )
        .bind(event_id)
        .bind(account_id)
        .bind(server_id)
        .bind(&source_str)
        .bind(delta_xp)
        .bind(multiplier_applied)
        .bind(anti_farm_factor)
        .bind(now)
        .execute(&mut *tx)
        .await
        .map_err(map_err)?;

        if res.rows_affected() == 0 {
            tx.rollback().await.map_err(map_err)?;
            return Ok(false);
        }

        sqlx::query(
            "UPDATE player_progression
             SET total_xp = GREATEST(0, total_xp + $1),
                 level = $2,
                 kills = kills + $3,
                 headshots = headshots + $4,
                 deaths = deaths + $5,
                 waves_survived = waves_survived + $6,
                 objectives_completed = objectives_completed + $7,
                 damage_dealt = damage_dealt + $8,
                 playtime_secs = playtime_secs + $9,
                 updated_at = $10
             WHERE account_id = $11",
        )
        .bind(delta_xp)
        .bind(new_level as i32)
        .bind(stats_delta.kills as i64)
        .bind(stats_delta.headshots as i64)
        .bind(stats_delta.deaths as i64)
        .bind(stats_delta.waves_survived as i64)
        .bind(stats_delta.objectives_completed as i64)
        .bind(stats_delta.damage_dealt as i64)
        .bind(stats_delta.playtime_secs as i64)
        .bind(now)
        .bind(account_id)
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
            "UPDATE player_progression SET total_xp = $1, level = $2, updated_at = $3 WHERE account_id = $4",
        )
        .bind(total_xp as i64)
        .bind(level as i32)
        .bind(Utc::now())
        .bind(account_id)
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
        sqlx::query(
            "INSERT INTO punishments (id, target_account_id, issuer_account_id, punishment_type, scope_server_id, reason, created_at, expires_at, lifted_at, lifted_by, lift_reason)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, NULL, NULL, NULL)",
        )
        .bind(id)
        .bind(target_account_id)
        .bind(issuer_account_id)
        .bind(punishment_type.as_str())
        .bind(scope_server_id)
        .bind(reason)
        .bind(now)
        .bind(expires_at)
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
            "UPDATE punishments SET lifted_at = $1, lifted_by = $2, lift_reason = $3
             WHERE target_account_id = $4 AND punishment_type = $5 AND lifted_at IS NULL",
        )
        .bind(Utc::now())
        .bind(lifted_by)
        .bind(lift_reason)
        .bind(target_account_id)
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
             FROM punishments WHERE target_account_id = $1 ORDER BY created_at DESC LIMIT $2",
        )
        .bind(target_account_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;

        Ok(rows
            .into_iter()
            .map(|r| {
                let pt: String = r.get("punishment_type");
                PunishmentRecord {
                    id: r.get("id"),
                    target_account_id: r.get("target_account_id"),
                    issuer_account_id: r.get("issuer_account_id"),
                    punishment_type: PunishmentType::parse(&pt).unwrap_or(PunishmentType::Warn),
                    scope_server_id: r.get("scope_server_id"),
                    reason: r.get("reason"),
                    created_at: r.get("created_at"),
                    expires_at: r.get("expires_at"),
                    lifted_at: r.get("lifted_at"),
                    lifted_by: r.get("lifted_by"),
                    lift_reason: r.get("lift_reason"),
                }
            })
            .collect())
    }

    async fn list_accounts(&self, limit: i64) -> CoreResult<Vec<AccountRecord>> {
        let rows = sqlx::query(
            "SELECT id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at
             FROM accounts ORDER BY created_at DESC LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(rows
            .into_iter()
            .map(|r| AccountRecord {
                id: r.get("id"),
                username: r.get("username"),
                normalized_username: r.get("normalized_username"),
                password_hash: r.get("password_hash"),
                is_disabled: r.get("is_disabled"),
                created_at: r.get("created_at"),
                last_seen_at: r.get("last_seen_at"),
            })
            .collect())
    }

    async fn list_recent_command_audits(&self, limit: i64) -> CoreResult<Vec<CommandAuditRecord>> {
        let rows = sqlx::query(
            "SELECT id, actor_account_id, actor_label, source, server_id, raw_command, succeeded, outcome_summary, created_at
             FROM command_audit_log ORDER BY created_at DESC LIMIT $1",
        )
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(rows
            .into_iter()
            .map(|r| CommandAuditRecord {
                id: r.get("id"),
                actor_account_id: r.get("actor_account_id"),
                actor_label: r.get("actor_label"),
                source: r.get("source"),
                server_id: r.get("server_id"),
                raw_command: r.get("raw_command"),
                succeeded: r.get("succeeded"),
                outcome_summary: r.get("outcome_summary"),
                created_at: r.get("created_at"),
            })
            .collect())
    }

    async fn has_active_staff_role(&self, rank_id: &str) -> CoreResult<bool> {
        let now = Utc::now();
        let row = sqlx::query(
            "SELECT COUNT(1) AS cnt FROM player_ranks
             WHERE rank_id = $1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > $2)",
        )
        .bind(rank_id)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(row.get::<i64, _>("cnt") > 0)
    }

    async fn has_active_global_staff_role(&self, rank_id: &str) -> CoreResult<bool> {
        let now = Utc::now();
        let row = sqlx::query(
            "SELECT COUNT(1) AS cnt FROM player_ranks
             WHERE rank_id = $1 AND scope_server_id IS NULL AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > $2)",
        )
        .bind(rank_id)
        .bind(now)
        .fetch_one(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(row.get::<i64, _>("cnt") > 0)
    }

    async fn log_command(&self, entry: &CommandAuditRecord) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO command_audit_log (id, actor_account_id, actor_label, source, server_id, raw_command, succeeded, outcome_summary, created_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(entry.id)
        .bind(entry.actor_account_id)
        .bind(&entry.actor_label)
        .bind(&entry.source)
        .bind(&entry.server_id)
        .bind(&entry.raw_command)
        .bind(entry.succeeded)
        .bind(&entry.outcome_summary)
        .bind(entry.created_at)
        .execute(&self.pool)
        .await
        .map_err(map_err)?;
        Ok(())
    }

    async fn upsert_server_instance(&self, record: &ServerInstanceRecord) -> CoreResult<()> {
        sqlx::query(
            "INSERT INTO server_instances (server_id, display_name, region, mode, map_name, endpoint, current_players, max_players, status, last_heartbeat_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)
             ON CONFLICT (server_id) DO UPDATE SET
               display_name = EXCLUDED.display_name,
               region = EXCLUDED.region,
               mode = EXCLUDED.mode,
               map_name = EXCLUDED.map_name,
               endpoint = EXCLUDED.endpoint,
               current_players = EXCLUDED.current_players,
               max_players = EXCLUDED.max_players,
               status = EXCLUDED.status,
               last_heartbeat_at = EXCLUDED.last_heartbeat_at",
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
        .bind(record.last_heartbeat_at)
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

        Ok(rows
            .into_iter()
            .map(|r| ServerInstanceRecord {
                server_id: r.get("server_id"),
                display_name: r.get("display_name"),
                region: r.get("region"),
                mode: r.get("mode"),
                map_name: r.get("map_name"),
                endpoint: r.get("endpoint"),
                current_players: r.get("current_players"),
                max_players: r.get("max_players"),
                status: r.get("status"),
                last_heartbeat_at: r.get("last_heartbeat_at"),
            })
            .collect())
    }
}
