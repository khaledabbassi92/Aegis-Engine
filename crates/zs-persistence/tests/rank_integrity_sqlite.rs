//! Rank authority integrity tests against real (file-backed) SQLite databases.
//!
//! File-backed databases with several pooled connections are used on purpose: the concurrency
//! tests would be meaningless against a single in-memory connection.

use chrono::{Duration, Utc};
use sqlx::{sqlite::SqlitePoolOptions, Row, SqlitePool};
use std::path::PathBuf;
use uuid::Uuid;
use zs_core::CoreError;
use zs_persistence::{PlatformStore, RankIntegrityIssueKind, RankScopeFilter, SqliteStore};

const OVERSEER: &str = "OVERSEER";
const LEGACY_SCHEMA: &str = include_str!("../migrations_sqlite/0001_init.sql");

struct TempDb {
    path: PathBuf,
}

impl TempDb {
    fn new() -> Self {
        Self {
            path: std::env::temp_dir().join(format!("zs-test-{}.db", Uuid::new_v4())),
        }
    }
    fn url(&self) -> String {
        format!("sqlite://{}?mode=rwc", self.path.display())
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.path.display()));
        }
    }
}

async fn open(db: &TempDb, conns: u32) -> SqliteStore {
    SqliteStore::connect(&db.url(), conns)
        .await
        .expect("open store")
}

async fn account(store: &SqliteStore, name: &str) -> Uuid {
    store
        .create_account(name, "hash", "RECON-ASSET")
        .await
        .expect("create account")
        .id
}

fn is_conflict<T: std::fmt::Debug>(r: &Result<T, CoreError>) -> bool {
    matches!(r, Err(CoreError::Conflict(_)))
}

#[tokio::test]
async fn granting_an_already_held_rank_is_rejected_not_duplicated() {
    let db = TempDb::new();
    let store = open(&db, 4).await;
    let acct = account(&store, "dup_target").await;

    store
        .grant_rank(acct, "BIO-PATRON", None, "first", None, None)
        .await
        .unwrap();
    let again = store
        .grant_rank(acct, "BIO-PATRON", None, "second", None, None)
        .await;
    assert!(is_conflict(&again), "expected Conflict, got {again:?}");

    // A different scope is a different assignment and is allowed.
    store
        .grant_rank(acct, "BIO-PATRON", None, "scoped", None, Some("sector-02"))
        .await
        .unwrap();

    let active: Vec<_> = store
        .list_player_ranks(acct)
        .await
        .unwrap()
        .into_iter()
        .filter(|a| a.rank_id == "BIO-PATRON" && a.revoked_at.is_none())
        .collect();
    assert_eq!(active.len(), 2, "one global + one scoped");

    // After revocation the rank can be granted again.
    store
        .revoke_rank(acct, "BIO-PATRON", None, "reset")
        .await
        .unwrap();
    store
        .grant_rank(acct, "BIO-PATRON", None, "again", None, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn concurrent_identical_grants_create_exactly_one_assignment() {
    let db = TempDb::new();
    let store = open(&db, 8).await;
    let acct = account(&store, "race_target").await;

    let mut tasks = Vec::new();
    for i in 0..16 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            s.grant_rank(
                acct,
                "HAZMAT-VETERAN",
                None,
                &format!("racer {i}"),
                None,
                None,
            )
            .await
        }));
    }
    let mut ok = 0;
    let mut conflicts = 0;
    for t in tasks {
        match t.await.unwrap() {
            Ok(_) => ok += 1,
            Err(CoreError::Conflict(_)) => conflicts += 1,
            Err(e) => panic!("unexpected error: {e}"),
        }
    }
    assert_eq!((ok, conflicts), (1, 15));
    let audit_grants = store
        .list_rank_audit(acct, 100)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.rank_id == "HAZMAT-VETERAN" && e.action == "grant")
        .count();
    assert_eq!(audit_grants, 1, "failed grants must not leave audit rows");
}

#[tokio::test]
async fn grant_validates_expiry_and_account() {
    let db = TempDb::new();
    let store = open(&db, 2).await;
    let acct = account(&store, "validate_me").await;

    let past = store
        .grant_rank(
            acct,
            "BIO-PATRON",
            None,
            "x",
            Some(Utc::now() - Duration::hours(1)),
            None,
        )
        .await;
    assert!(matches!(past, Err(CoreError::Validation(_))), "{past:?}");

    let ghost = store
        .grant_rank(Uuid::now_v7(), "BIO-PATRON", None, "x", None, None)
        .await;
    assert!(matches!(ghost, Err(CoreError::NotFound(_))), "{ghost:?}");
}

#[tokio::test]
async fn expired_assignment_is_closed_and_does_not_block_regrant() {
    let db = TempDb::new();
    let store = open(&db, 2).await;
    let acct = account(&store, "temp_holder").await;

    let exp = Utc::now() + Duration::milliseconds(900);
    store
        .grant_rank(acct, "BIO-PATRON", None, "temp", Some(exp), None)
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(1100)).await;

    // The expired row is still "open" in the table until maintenance or the next grant.
    let report = store.check_rank_integrity().await.unwrap();
    assert!(report
        .issues
        .iter()
        .any(|i| i.kind == RankIntegrityIssueKind::ExpiredNotClosed));

    store
        .grant_rank(acct, "BIO-PATRON", None, "renewed", None, None)
        .await
        .unwrap();

    let rows = store.list_player_ranks(acct).await.unwrap();
    let patron: Vec<_> = rows.iter().filter(|r| r.rank_id == "BIO-PATRON").collect();
    assert_eq!(patron.len(), 2, "history keeps the expired row");
    assert_eq!(patron.iter().filter(|r| r.revoked_at.is_none()).count(), 1);
    let closed = patron.iter().find(|r| r.revoked_at.is_some()).unwrap();
    assert_eq!(
        closed.revoked_at, closed.expires_at,
        "closed at its real expiry time"
    );

    let audit = store.list_rank_audit(acct, 50).await.unwrap();
    assert!(audit
        .iter()
        .any(|e| e.action == "expire" && e.rank_id == "BIO-PATRON"));
    assert!(store.check_rank_integrity().await.unwrap().is_consistent());
}

#[tokio::test]
async fn expire_stale_ranks_is_idempotent() {
    let db = TempDb::new();
    let store = open(&db, 2).await;
    let acct = account(&store, "sweep_me").await;
    store
        .grant_rank(
            acct,
            "BIO-PATRON",
            None,
            "t",
            Some(Utc::now() + Duration::milliseconds(600)),
            None,
        )
        .await
        .unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(900)).await;
    assert_eq!(store.expire_stale_ranks().await.unwrap(), 1);
    assert_eq!(store.expire_stale_ranks().await.unwrap(), 0);
}

#[tokio::test]
async fn scoped_revoke_only_touches_the_requested_scope_and_audits_it() {
    let db = TempDb::new();
    let store = open(&db, 2).await;
    let acct = account(&store, "scoped_rev").await;
    store
        .grant_rank(acct, "FIELD-OPERATIVE", None, "g", None, None)
        .await
        .unwrap();
    store
        .grant_rank(
            acct,
            "FIELD-OPERATIVE",
            None,
            "s1",
            None,
            Some("sector-01-alpha"),
        )
        .await
        .unwrap();
    store
        .grant_rank(acct, "FIELD-OPERATIVE", None, "s2", None, Some("sector-02"))
        .await
        .unwrap();

    let n = store
        .revoke_rank_scoped(
            acct,
            "FIELD-OPERATIVE",
            &RankScopeFilter::Server("sector-02".into()),
            None,
            "r",
        )
        .await
        .unwrap();
    assert_eq!(n, 1);
    let still_active: Vec<_> = store
        .list_player_ranks(acct)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.rank_id == "FIELD-OPERATIVE" && r.revoked_at.is_none())
        .map(|r| r.scope_server_id)
        .collect();
    assert_eq!(still_active.len(), 2);
    assert!(
        still_active.contains(&None) && still_active.contains(&Some("sector-01-alpha".to_string()))
    );

    // The audit row records the scope that was actually revoked (it used to be NULL).
    let audit = store.list_rank_audit(acct, 50).await.unwrap();
    let revoke = audit.iter().find(|e| e.action == "revoke").unwrap();
    assert_eq!(revoke.scope_server_id.as_deref(), Some("sector-02"));

    let n = store
        .revoke_rank_scoped(acct, "FIELD-OPERATIVE", &RankScopeFilter::Global, None, "r")
        .await
        .unwrap();
    assert_eq!(n, 1);
    let n = store
        .revoke_rank(acct, "FIELD-OPERATIVE", None, "rest")
        .await
        .unwrap();
    assert_eq!(n, 1, "unscoped revoke closes whatever remains");
    assert_eq!(
        store
            .revoke_rank(acct, "FIELD-OPERATIVE", None, "none left")
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn bootstrap_claim_succeeds_exactly_once_under_concurrency() {
    let db = TempDb::new();
    let store = open(&db, 8).await;

    let mut tasks = Vec::new();
    for i in 0..16 {
        let s = store.clone();
        tasks.push(tokio::spawn(async move {
            s.claim_initial_overseer(&format!("claimant_{i:02}"), "hash", "RECON-ASSET", OVERSEER)
                .await
        }));
    }
    let mut winners = Vec::new();
    for t in tasks {
        match t.await.unwrap() {
            Ok(acct) => winners.push(acct),
            Err(CoreError::Conflict(_)) => {}
            Err(e) => panic!("unexpected error: {e}"),
        }
    }
    assert_eq!(winners.len(), 1, "exactly one concurrent claim may win");

    // No orphan accounts from the losers, and exactly one OVERSEER assignment exists.
    let accounts = store.list_accounts(100).await.unwrap();
    assert_eq!(
        accounts.len(),
        1,
        "losing claims must not leave accounts behind"
    );
    let overseers: Vec<_> = store
        .list_player_ranks(winners[0].id)
        .await
        .unwrap()
        .into_iter()
        .filter(|r| r.rank_id == OVERSEER)
        .collect();
    assert_eq!(overseers.len(), 1);

    let state = store.bootstrap_state(OVERSEER).await.unwrap();
    assert!(state.claim_recorded && !state.is_open());
    assert_eq!(state.claimed_by, Some(winners[0].id));
    assert_eq!(state.active_holders, 1);
    assert!(store.check_rank_integrity().await.unwrap().is_consistent());
}

#[tokio::test]
async fn failed_bootstrap_claim_does_not_burn_the_marker_or_leave_orphans() {
    let db = TempDb::new();
    let store = open(&db, 4).await;
    account(&store, "already_here").await;

    // Username collision happens *inside* the claim transaction.
    let clash = store
        .claim_initial_overseer("already_here", "hash", "RECON-ASSET", OVERSEER)
        .await;
    assert!(is_conflict(&clash), "{clash:?}");
    // Invalid username too.
    let bad = store
        .claim_initial_overseer("bad name!", "hash", "RECON-ASSET", OVERSEER)
        .await;
    assert!(matches!(bad, Err(CoreError::Validation(_))), "{bad:?}");

    let state = store.bootstrap_state(OVERSEER).await.unwrap();
    assert!(
        state.is_open(),
        "a failed attempt must leave bootstrap open: {state:?}"
    );
    assert_eq!(store.list_accounts(10).await.unwrap().len(), 1);

    store
        .claim_initial_overseer("real_overseer", "hash", "RECON-ASSET", OVERSEER)
        .await
        .expect("a later valid claim still works");
}

#[tokio::test]
async fn bootstrap_stays_closed_after_the_overseer_is_revoked() {
    let db = TempDb::new();
    let store = open(&db, 4).await;
    let boss = store
        .claim_initial_overseer("first_boss", "hash", "RECON-ASSET", OVERSEER)
        .await
        .unwrap();

    store
        .revoke_rank(boss.id, OVERSEER, None, "demoted")
        .await
        .unwrap();
    let state = store.bootstrap_state(OVERSEER).await.unwrap();
    assert_eq!(state.active_holders, 0);
    assert!(
        !state.is_open(),
        "revoking the Overseer must not reopen a network-reachable claim"
    );

    let second = store
        .claim_initial_overseer("usurper", "hash", "RECON-ASSET", OVERSEER)
        .await;
    assert!(is_conflict(&second), "{second:?}");
    // Recovery path: console-level grant still works.
    store
        .grant_rank(boss.id, OVERSEER, None, "console recovery", None, None)
        .await
        .unwrap();
}

#[tokio::test]
async fn state_survives_restart_and_migrations_are_not_reapplied() {
    let db = TempDb::new();
    let acct;
    {
        let store = open(&db, 2).await;
        acct = account(&store, "persistent_one").await;
        store
            .grant_rank(acct, "BIO-PATRON", None, "p", None, None)
            .await
            .unwrap();
    }
    let audit_before;
    {
        let store = open(&db, 2).await;
        audit_before = store.list_rank_audit(acct, 100).await.unwrap().len();
        let ranks = store.list_player_ranks(acct).await.unwrap();
        assert_eq!(ranks.iter().filter(|r| r.revoked_at.is_none()).count(), 2);
    }
    let store = open(&db, 2).await;
    assert_eq!(
        store.list_rank_audit(acct, 100).await.unwrap().len(),
        audit_before
    );

    let pool = SqlitePool::connect(&db.url()).await.unwrap();
    let versions: Vec<i64> = sqlx::query("SELECT version FROM schema_migrations ORDER BY version")
        .fetch_all(&pool)
        .await
        .unwrap()
        .iter()
        .map(|r| r.get("version"))
        .collect();
    assert_eq!(versions, vec![1, 2]);
}

/// Builds a database exactly as the pre-versioning code would have left it: schema 0001 only,
/// with the duplicate-OVERSEER situation seen in production.
async fn build_legacy_db(db: &TempDb) -> (Uuid, Uuid) {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db.url())
        .await
        .unwrap();
    for stmt in LEGACY_SCHEMA
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sqlx::query(stmt).execute(&pool).await.unwrap();
    }
    let boss = Uuid::now_v7();
    let other = Uuid::now_v7();
    let t0 = (Utc::now() - Duration::days(30)).to_rfc3339();
    for (id, name) in [(boss, "legacy_boss"), (other, "legacy_other")] {
        sqlx::query(
            "INSERT INTO accounts (id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at)
             VALUES (?, ?, ?, 'h', 0, ?, ?)",
        )
        .bind(id.to_string())
        .bind(name)
        .bind(name)
        .bind(&t0)
        .bind(&t0)
        .execute(&pool)
        .await
        .unwrap();
    }
    let insert = |rank: &'static str,
                  granted_days_ago: i64,
                  expires: Option<i64>,
                  account: Uuid,
                  scope: Option<&'static str>,
                  reason: &'static str| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
                 VALUES (?, ?, ?, NULL, ?, ?, ?, NULL, ?)",
            )
            .bind(Uuid::now_v7().to_string())
            .bind(account.to_string())
            .bind(rank)
            .bind(reason)
            .bind((Utc::now() - Duration::days(granted_days_ago)).to_rfc3339())
            .bind(expires.map(|d| (Utc::now() + Duration::days(d)).to_rfc3339()))
            .bind(scope)
            .execute(&pool)
            .await
            .unwrap();
        }
    };
    // Three OVERSEER rows for the same account from "different initialization paths":
    insert(OVERSEER, 20, None, boss, None, "web bootstrap").await;
    insert(OVERSEER, 10, None, boss, None, "console grant").await;
    insert(OVERSEER, 5, Some(3), boss, None, "temporary grant").await;
    // Duplicate with differing lifetimes, plus a scoped one that is legitimately separate.
    insert("BIO-PATRON", 9, Some(2), other, None, "short").await;
    insert("BIO-PATRON", 8, Some(40), other, None, "long").await;
    insert("BIO-PATRON", 8, None, other, Some("sector-02"), "scoped").await;
    // Already expired but never closed.
    insert("RECON-ASSET", 60, Some(-10), other, None, "old temp").await;
    pool.close().await;
    (boss, other)
}

#[tokio::test]
async fn migration_repairs_a_legacy_database_without_losing_authority() {
    let db = TempDb::new();
    let (boss, other) = build_legacy_db(&db).await;

    // Opening the store runs migration 0002 against the legacy data.
    let store = open(&db, 4).await;

    let boss_ranks = store.list_player_ranks(boss).await.unwrap();
    let active_overseers: Vec<_> = boss_ranks
        .iter()
        .filter(|r| r.rank_id == OVERSEER && r.revoked_at.is_none())
        .collect();
    assert_eq!(active_overseers.len(), 1, "duplicates collapse to one");
    assert!(
        active_overseers[0].expires_at.is_none(),
        "the permanent grant must survive over the temporary one"
    );
    assert_eq!(
        active_overseers[0].reason, "web bootstrap",
        "earliest permanent grant wins"
    );
    assert_eq!(
        boss_ranks.iter().filter(|r| r.rank_id == OVERSEER).count(),
        3,
        "closed duplicates stay in history"
    );

    let other_ranks = store.list_player_ranks(other).await.unwrap();
    let patron_active: Vec<_> = other_ranks
        .iter()
        .filter(|r| r.rank_id == "BIO-PATRON" && r.revoked_at.is_none())
        .collect();
    assert_eq!(
        patron_active.len(),
        2,
        "longest-lived global grant + the separate scoped grant"
    );
    assert!(patron_active.iter().any(|r| r.reason == "long"));
    assert!(patron_active.iter().any(|r| r.reason == "scoped"));
    assert!(!patron_active.iter().any(|r| r.reason == "short"));

    let recon = other_ranks
        .iter()
        .find(|r| r.rank_id == "RECON-ASSET")
        .unwrap();
    assert_eq!(
        recon.revoked_at, recon.expires_at,
        "expired row closed at its expiry"
    );

    // Every repair is in the audit trail with the migration named.
    let boss_audit = store.list_rank_audit(boss, 50).await.unwrap();
    assert_eq!(
        boss_audit.iter().filter(|e| e.action == "dedupe").count(),
        2
    );
    assert!(boss_audit
        .iter()
        .all(|e| e.action != "dedupe" || e.reason.contains("migration 0002")));

    // The bootstrap is recorded as claimed so it cannot be re-run over the network.
    let state = store.bootstrap_state(OVERSEER).await.unwrap();
    assert!(state.claim_recorded && !state.is_open());
    assert_eq!(state.claimed_by, Some(boss));

    let report = store.check_rank_integrity().await.unwrap();
    assert!(
        report.is_consistent(),
        "issues after repair: {:?}",
        report.issues
    );

    // And the guarantee is now structural: a duplicate cannot be inserted any more.
    let dup = store
        .grant_rank(boss, OVERSEER, None, "again", None, None)
        .await;
    assert!(is_conflict(&dup), "{dup:?}");

    // Re-opening is a no-op: nothing is repaired twice.
    drop(store);
    let store = open(&db, 4).await;
    assert_eq!(
        store.list_rank_audit(boss, 50).await.unwrap().len(),
        boss_audit.len()
    );
}

#[tokio::test]
async fn integrity_scan_reports_corruption_that_bypasses_the_application() {
    let db = TempDb::new();
    let store = open(&db, 2).await;
    let acct = account(&store, "tampered").await;
    drop(store);

    // Simulate out-of-band damage: remove the safety index, then insert duplicates by hand.
    // One connection only: `PRAGMA foreign_keys` is per-connection, and the orphan insert below
    // needs it off. (Every connection the store itself opens has it on.)
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&db.url())
        .await
        .unwrap();
    sqlx::query("DROP INDEX ux_player_ranks_active")
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        sqlx::query(
            "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
             VALUES (?, ?, 'OVERSEER', NULL, 'manual sql', ?, NULL, NULL, NULL)",
        )
        .bind(Uuid::now_v7().to_string())
        .bind(acct.to_string())
        .bind(Utc::now().to_rfc3339())
        .execute(&pool)
        .await
        .unwrap();
    }
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id)
         VALUES (?, ?, 'BIO-PATRON', NULL, 'ghost', ?, NULL, NULL, NULL)",
    )
    .bind(Uuid::now_v7().to_string())
    .bind(Uuid::now_v7().to_string())
    .bind(Utc::now().to_rfc3339())
    .execute(&pool)
    .await
    .unwrap();
    pool.close().await;

    let store = SqliteStore::connect(&db.url(), 2).await.unwrap();
    let report = store.check_rank_integrity().await.unwrap();
    let kinds: Vec<_> = report.issues.iter().map(|i| i.kind).collect();
    assert!(
        kinds.contains(&RankIntegrityIssueKind::DuplicateActiveAssignment),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&RankIntegrityIssueKind::OrphanedAssignment),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&RankIntegrityIssueKind::BootstrapMarkerMissing),
        "{kinds:?}"
    );
    assert!(!report.is_consistent());
}

#[tokio::test]
async fn usernames_are_validated_at_creation() {
    let db = TempDb::new();
    let store = open(&db, 2).await;
    for bad in [
        "ab",
        "has space",
        "semi;colon",
        "new\nline",
        "x".repeat(25).as_str(),
        "émile",
    ] {
        let r = store.create_account(bad, "hash", "RECON-ASSET").await;
        assert!(
            matches!(r, Err(CoreError::Validation(_))),
            "`{bad}` accepted: {r:?}"
        );
    }
    let dup_a = store
        .create_account("CaseTest", "hash", "RECON-ASSET")
        .await;
    assert!(dup_a.is_ok());
    let dup_b = store
        .create_account("casetest", "hash", "RECON-ASSET")
        .await;
    assert!(
        is_conflict(&dup_b),
        "usernames are case-insensitively unique: {dup_b:?}"
    );
}
