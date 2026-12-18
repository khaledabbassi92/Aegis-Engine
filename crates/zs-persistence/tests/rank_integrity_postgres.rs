//! The same guarantees as `rank_integrity_sqlite.rs`, against a real PostgreSQL server.
//!
//! These tests are skipped unless `ZS_TEST_POSTGRES_URL` points at a server where the role may
//! create databases, e.g. `postgres://postgres:postgres@localhost:5432/postgres`. Every test
//! creates (and afterwards drops) its own database, so they do not interfere with each other.

use chrono::{Duration, Utc};
use sqlx::{postgres::PgPoolOptions, PgPool, Row};
use uuid::Uuid;
use zs_core::CoreError;
use zs_persistence::{PlatformStore, PostgresStore, RankIntegrityIssueKind, RankScopeFilter};

const OVERSEER: &str = "OVERSEER";
const LEGACY_SCHEMA: &str = include_str!("../migrations_postgres/0001_init.sql");

struct TestDb {
    admin_url: String,
    name: String,
    url: String,
}

impl TestDb {
    async fn create() -> Option<Self> {
        let admin_url = std::env::var("ZS_TEST_POSTGRES_URL").ok()?;
        let name = format!("zs_test_{}", Uuid::new_v4().simple());
        let admin = PgPool::connect(&admin_url).await.expect("admin connect");
        sqlx::query(&format!("CREATE DATABASE {name}"))
            .execute(&admin)
            .await
            .unwrap();
        admin.close().await;
        let (prefix, _) = admin_url.rsplit_once('/').expect("url with database");
        Some(Self {
            url: format!("{prefix}/{name}"),
            admin_url,
            name,
        })
    }
    async fn drop_db(self) {
        let admin = PgPool::connect(&self.admin_url).await.unwrap();
        let _ = sqlx::query(&format!(
            "DROP DATABASE IF EXISTS {} WITH (FORCE)",
            self.name
        ))
        .execute(&admin)
        .await;
    }
}

macro_rules! pg_test {
    ($name:ident, |$db:ident| $body:block) => {
        #[tokio::test]
        async fn $name() {
            let Some(created) = TestDb::create().await else {
                eprintln!("skipped: ZS_TEST_POSTGRES_URL not set");
                return;
            };
            let created = std::sync::Arc::new(created);
            let for_body = created.clone();
            let outcome = tokio::spawn(async move {
                let $db = &*for_body;
                $body
            })
            .await;
            if let Ok(db) = std::sync::Arc::try_unwrap(created) {
                db.drop_db().await;
            }
            outcome.expect("test body panicked");
        }
    };
}

async fn open(db: &TestDb) -> PostgresStore {
    PostgresStore::connect(&db.url, 8)
        .await
        .expect("open store")
}

async fn account(store: &PostgresStore, name: &str) -> Uuid {
    store
        .create_account(name, "hash", "RECON-ASSET")
        .await
        .unwrap()
        .id
}

fn is_conflict<T: std::fmt::Debug>(r: &Result<T, CoreError>) -> bool {
    matches!(r, Err(CoreError::Conflict(_)))
}

pg_test!(
    pg_duplicate_grants_are_rejected_and_concurrent_grants_create_one,
    |db| {
        let store = open(db).await;
        let acct = account(&store, "dup_target").await;
        store
            .grant_rank(acct, "BIO-PATRON", None, "first", None, None)
            .await
            .unwrap();
        assert!(is_conflict(
            &store
                .grant_rank(acct, "BIO-PATRON", None, "second", None, None)
                .await
        ));
        store
            .grant_rank(acct, "BIO-PATRON", None, "scoped", None, Some("sector-02"))
            .await
            .unwrap();

        let racer = account(&store, "race_target").await;
        let mut tasks = Vec::new();
        for i in 0..16 {
            let s = store.clone();
            tasks.push(tokio::spawn(async move {
                s.grant_rank(racer, "HAZMAT-VETERAN", None, &format!("r{i}"), None, None)
                    .await
            }));
        }
        let (mut ok, mut conflict) = (0, 0);
        for t in tasks {
            match t.await.unwrap() {
                Ok(_) => ok += 1,
                Err(CoreError::Conflict(_)) => conflict += 1,
                Err(e) => panic!("unexpected: {e}"),
            }
        }
        assert_eq!((ok, conflict), (1, 15));
        let grants = store
            .list_rank_audit(racer, 100)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.rank_id == "HAZMAT-VETERAN" && e.action == "grant")
            .count();
        assert_eq!(grants, 1);
    }
);

pg_test!(pg_grant_validation_and_missing_account, |db| {
    let store = open(db).await;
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
});

pg_test!(
    pg_expired_assignment_is_closed_and_does_not_block_regrant,
    |db| {
        let store = open(db).await;
        let acct = account(&store, "temp_holder").await;
        store
            .grant_rank(
                acct,
                "BIO-PATRON",
                None,
                "temp",
                Some(Utc::now() + Duration::milliseconds(900)),
                None,
            )
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(1100)).await;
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
        assert_eq!(patron.len(), 2);
        let closed = patron.iter().find(|r| r.revoked_at.is_some()).unwrap();
        assert_eq!(closed.revoked_at, closed.expires_at);
        assert!(store
            .list_rank_audit(acct, 50)
            .await
            .unwrap()
            .iter()
            .any(|e| e.action == "expire"));
        assert!(store.check_rank_integrity().await.unwrap().is_consistent());
        assert_eq!(store.expire_stale_ranks().await.unwrap(), 0);
    }
);

pg_test!(pg_scoped_revoke_is_exact_and_audited_with_scope, |db| {
    let store = open(db).await;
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
    let audit = store.list_rank_audit(acct, 50).await.unwrap();
    assert_eq!(
        audit
            .iter()
            .find(|e| e.action == "revoke")
            .unwrap()
            .scope_server_id
            .as_deref(),
        Some("sector-02")
    );
    assert_eq!(
        store
            .revoke_rank_scoped(acct, "FIELD-OPERATIVE", &RankScopeFilter::Global, None, "r")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .revoke_rank(acct, "FIELD-OPERATIVE", None, "rest")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        store
            .revoke_rank(acct, "FIELD-OPERATIVE", None, "none")
            .await
            .unwrap(),
        0
    );
});

pg_test!(pg_bootstrap_claim_is_atomic_and_stays_closed, |db| {
    let store = open(db).await;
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
            Ok(a) => winners.push(a),
            Err(CoreError::Conflict(_)) => {}
            Err(e) => panic!("unexpected: {e}"),
        }
    }
    assert_eq!(winners.len(), 1);
    assert_eq!(
        store.list_accounts(100).await.unwrap().len(),
        1,
        "no orphan accounts"
    );
    let state = store.bootstrap_state(OVERSEER).await.unwrap();
    assert!(
        !state.is_open() && state.claimed_by == Some(winners[0].id) && state.active_holders == 1
    );

    store
        .revoke_rank(winners[0].id, OVERSEER, None, "demoted")
        .await
        .unwrap();
    assert!(!store.bootstrap_state(OVERSEER).await.unwrap().is_open());
    assert!(is_conflict(
        &store
            .claim_initial_overseer("usurper", "hash", "RECON-ASSET", OVERSEER)
            .await
    ));
    assert!(store.check_rank_integrity().await.unwrap().is_consistent());
});

pg_test!(pg_failed_bootstrap_claim_leaves_nothing_behind, |db| {
    let store = open(db).await;
    account(&store, "already_here").await;
    assert!(is_conflict(
        &store
            .claim_initial_overseer("already_here", "hash", "RECON-ASSET", OVERSEER)
            .await
    ));
    assert!(matches!(
        store
            .claim_initial_overseer("bad name!", "hash", "RECON-ASSET", OVERSEER)
            .await,
        Err(CoreError::Validation(_))
    ));
    assert!(store.bootstrap_state(OVERSEER).await.unwrap().is_open());
    assert_eq!(store.list_accounts(10).await.unwrap().len(), 1);
    store
        .claim_initial_overseer("real_overseer", "hash", "RECON-ASSET", OVERSEER)
        .await
        .unwrap();
});

async fn build_legacy_db(url: &str) -> (Uuid, Uuid) {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(url)
        .await
        .unwrap();
    for stmt in LEGACY_SCHEMA
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sqlx::query(stmt).execute(&pool).await.unwrap();
    }
    let (boss, other) = (Uuid::now_v7(), Uuid::now_v7());
    let t0 = Utc::now() - Duration::days(30);
    for (id, name) in [(boss, "legacy_boss"), (other, "legacy_other")] {
        sqlx::query("INSERT INTO accounts (id, username, normalized_username, password_hash, is_disabled, created_at, last_seen_at) VALUES ($1,$2,$2,'h',FALSE,$3,$3)")
            .bind(id).bind(name).bind(t0).execute(&pool).await.unwrap();
    }
    async fn ins(
        pool: &PgPool,
        rank: &str,
        granted_days_ago: i64,
        expires_days: Option<i64>,
        account: Uuid,
        scope: Option<&str>,
        reason: &str,
    ) {
        sqlx::query("INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id) VALUES ($1,$2,$3,NULL,$4,$5,$6,NULL,$7)")
            .bind(Uuid::now_v7()).bind(account).bind(rank).bind(reason)
            .bind(Utc::now() - Duration::days(granted_days_ago))
            .bind(expires_days.map(|d| Utc::now() + Duration::days(d)))
            .bind(scope).execute(pool).await.unwrap();
    }
    ins(&pool, OVERSEER, 20, None, boss, None, "web bootstrap").await;
    ins(&pool, OVERSEER, 10, None, boss, None, "console grant").await;
    ins(&pool, OVERSEER, 5, Some(3), boss, None, "temporary grant").await;
    ins(&pool, "BIO-PATRON", 9, Some(2), other, None, "short").await;
    ins(&pool, "BIO-PATRON", 8, Some(40), other, None, "long").await;
    ins(
        &pool,
        "BIO-PATRON",
        8,
        None,
        other,
        Some("sector-02"),
        "scoped",
    )
    .await;
    ins(&pool, "RECON-ASSET", 60, Some(-10), other, None, "old temp").await;
    pool.close().await;
    (boss, other)
}

pg_test!(
    pg_migration_repairs_a_legacy_database_without_losing_authority,
    |db| {
        let (boss, other) = build_legacy_db(&db.url).await;
        let store = open(db).await;

        let boss_ranks = store.list_player_ranks(boss).await.unwrap();
        let active: Vec<_> = boss_ranks
            .iter()
            .filter(|r| r.rank_id == OVERSEER && r.revoked_at.is_none())
            .collect();
        assert_eq!(active.len(), 1);
        assert!(active[0].expires_at.is_none());
        assert_eq!(active[0].reason, "web bootstrap");
        assert_eq!(
            boss_ranks.iter().filter(|r| r.rank_id == OVERSEER).count(),
            3
        );

        let other_ranks = store.list_player_ranks(other).await.unwrap();
        let patron: Vec<_> = other_ranks
            .iter()
            .filter(|r| r.rank_id == "BIO-PATRON" && r.revoked_at.is_none())
            .collect();
        assert_eq!(patron.len(), 2);
        assert!(
            patron.iter().any(|r| r.reason == "long")
                && patron.iter().any(|r| r.reason == "scoped")
        );
        let recon = other_ranks
            .iter()
            .find(|r| r.rank_id == "RECON-ASSET")
            .unwrap();
        assert_eq!(recon.revoked_at, recon.expires_at);

        let audit = store.list_rank_audit(boss, 50).await.unwrap();
        assert_eq!(audit.iter().filter(|e| e.action == "dedupe").count(), 2);
        let state = store.bootstrap_state(OVERSEER).await.unwrap();
        assert!(state.claim_recorded && !state.is_open() && state.claimed_by == Some(boss));
        let report = store.check_rank_integrity().await.unwrap();
        assert!(report.is_consistent(), "{:?}", report.issues);
        assert!(is_conflict(
            &store
                .grant_rank(boss, OVERSEER, None, "again", None, None)
                .await
        ));

        // Restart: migrations are recorded and nothing is repaired twice.
        drop(store);
        let store = open(db).await;
        assert_eq!(
            store.list_rank_audit(boss, 50).await.unwrap().len(),
            audit.len()
        );
        let pool = PgPool::connect(&db.url).await.unwrap();
        let versions: Vec<i64> =
            sqlx::query("SELECT version FROM schema_migrations ORDER BY version")
                .fetch_all(&pool)
                .await
                .unwrap()
                .iter()
                .map(|r| r.get("version"))
                .collect();
        assert_eq!(versions, vec![1, 2]);
    }
);

pg_test!(pg_integrity_scan_reports_out_of_band_corruption, |db| {
    let store = open(db).await;
    let acct = account(&store, "tampered").await;
    let pool = PgPool::connect(&db.url).await.unwrap();
    sqlx::query("DROP INDEX ux_player_ranks_active")
        .execute(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        sqlx::query("INSERT INTO player_ranks (assignment_id, account_id, rank_id, granted_by, reason, granted_at, expires_at, revoked_at, scope_server_id) VALUES ($1,$2,'OVERSEER',NULL,'manual sql',$3,NULL,NULL,NULL)")
            .bind(Uuid::now_v7()).bind(acct).bind(Utc::now()).execute(&pool).await.unwrap();
    }
    let report = store.check_rank_integrity().await.unwrap();
    let kinds: Vec<_> = report.issues.iter().map(|i| i.kind).collect();
    assert!(
        kinds.contains(&RankIntegrityIssueKind::DuplicateActiveAssignment),
        "{kinds:?}"
    );
    assert!(
        kinds.contains(&RankIntegrityIssueKind::BootstrapMarkerMissing),
        "{kinds:?}"
    );
});
