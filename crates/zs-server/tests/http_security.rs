//! HTTP-level security and consistency tests: they drive the real router, host, rank engine and
//! a file-backed SQLite store with several pooled connections.

use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::Router;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;
use uuid::Uuid;
use zs_core::{ContentPack, ServerConfig};
use zs_network::{build_router, GameServerHost};
use zs_persistence::SqliteStore;

struct Rig {
    host: Arc<GameServerHost>,
    app: Router,
    db_path: PathBuf,
}

impl Drop for Rig {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.db_path.display()));
        }
    }
}

async fn rig() -> Rig {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let content = ContentPack::load_from_dir(root.join("config/content")).unwrap();
    let db_path = std::env::temp_dir().join(format!("zs-http-{}.db", Uuid::new_v4()));
    let url = format!("sqlite://{}?mode=rwc", db_path.display());
    let store = Arc::new(SqliteStore::connect(&url, 8).await.unwrap());
    let host = GameServerHost::new(ServerConfig::default(), content, store).unwrap();
    let app = build_router(host.clone());
    Rig { host, app, db_path }
}

async fn call(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        req = req.header("authorization", format!("Bearer {t}"));
    }
    let body = match body {
        Some(b) => {
            req = req.header("content-type", "application/json");
            Body::from(b.to_string())
        }
        None => Body::empty(),
    };
    let resp = app.clone().oneshot(req.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20)
        .await
        .unwrap();
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

async fn register(r: &Rig, name: &str) -> String {
    let (st, body) = call(
        &r.app,
        "POST",
        "/api/v1/auth/register",
        None,
        Some(json!({"username": name, "password": "CorrectHorse#42"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    body["token"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn concurrent_bootstrap_requests_yield_exactly_one_overseer() {
    let r = rig().await;
    let mut tasks = Vec::new();
    for i in 0..8 {
        let app = r.app.clone();
        tasks.push(tokio::spawn(async move {
            call(
                &app,
                "POST",
                "/api/v1/auth/bootstrap-overseer",
                None,
                Some(json!({"username": format!("claimant{i}"), "password": "CorrectHorse#42"})),
            )
            .await
            .0
        }));
    }
    let mut created = 0;
    for t in tasks {
        match t.await.unwrap() {
            StatusCode::CREATED => created += 1,
            StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {}
            other => panic!("unexpected status {other}"),
        }
    }
    assert_eq!(created, 1, "exactly one bootstrap claim may succeed");

    // Exactly one account exists and it holds exactly one active OVERSEER.
    let accounts = r.host.store.list_accounts(100).await.unwrap();
    assert_eq!(
        accounts.len(),
        1,
        "losing claimants must not leave accounts behind"
    );
    let held = r
        .host
        .store
        .list_player_ranks(accounts[0].id)
        .await
        .unwrap();
    assert_eq!(
        held.iter()
            .filter(|a| a.rank_id == "OVERSEER" && a.revoked_at.is_none())
            .count(),
        1
    );

    let (st, status) = call(&r.app, "GET", "/api/v1/auth/bootstrap-status", None, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status["has_overseer"], true);
    assert_eq!(status["bootstrap_open"], false);
}

#[tokio::test]
async fn bootstrap_does_not_reopen_when_the_overseer_is_revoked() {
    let r = rig().await;
    let (st, _) = call(
        &r.app,
        "POST",
        "/api/v1/auth/bootstrap-overseer",
        None,
        Some(json!({"username": "firstboss", "password": "CorrectHorse#42"})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    r.host
        .run_console_command("/rank revoke firstboss OVERSEER --confirm demoted")
        .await
        .unwrap();

    let (_, status) = call(&r.app, "GET", "/api/v1/auth/bootstrap-status", None, None).await;
    assert_eq!(status["has_overseer"], false);
    assert_eq!(
        status["bootstrap_open"], false,
        "a revoked Overseer must not reopen a network claim"
    );

    let (st, _) = call(
        &r.app,
        "POST",
        "/api/v1/auth/bootstrap-overseer",
        None,
        Some(json!({"username": "usurper", "password": "CorrectHorse#42"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(r.host.store.list_accounts(10).await.unwrap().len(), 1);

    // The documented recovery path still works: the server console re-grants the rank.
    r.host
        .run_console_command("/rank grant firstboss OVERSEER")
        .await
        .unwrap();
}

#[tokio::test]
async fn admin_overview_is_staff_only() {
    let r = rig().await;
    let player = register(&r, "plainplayer").await;
    let officer = register(&r, "officerone").await;
    r.host
        .run_console_command("/rank grant officerone WATCH-OFFICER")
        .await
        .unwrap();

    let (st, _) = call(&r.app, "GET", "/api/v1/admin/overview", None, None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    // Previously any signed-in account could read every account, punishment and command audit.
    let (st, body) = call(&r.app, "GET", "/api/v1/admin/overview", Some(&player), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{body}");
    assert!(body.get("players").is_none() && body.get("command_audits").is_none());

    let (st, body) = call(
        &r.app,
        "GET",
        "/api/v1/admin/overview",
        Some(&officer),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(body["players"].as_array().unwrap().len() >= 2);
}

#[tokio::test]
async fn rank_evaluation_of_other_accounts_needs_inspect_permission() {
    let r = rig().await;
    let player = register(&r, "evalplayer").await;
    let _other = register(&r, "evalother").await;
    let officer = register(&r, "evalofficer").await;
    r.host
        .run_console_command("/rank grant evalofficer WATCH-OFFICER")
        .await
        .unwrap();

    let ask = |token: String, who: &'static str| {
        let app = r.app.clone();
        async move {
            call(
                &app,
                "POST",
                "/api/v1/ranks/evaluate",
                Some(&token),
                Some(json!({"username": who, "permission_node": "mod.kick"})),
            )
            .await
        }
    };
    let (st, body) = ask(player.clone(), "evalplayer").await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert_eq!(body["allowed"], false);
    let (st, _) = ask(player, "evalother").await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    let (st, body) = ask(officer, "evalother").await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["allowed"], false);
}

#[tokio::test]
async fn admin_command_endpoint_enforces_per_subcommand_rank_permissions() {
    let r = rig().await;
    let officer = register(&r, "cmdofficer").await;
    r.host
        .run_console_command("/rank grant cmdofficer WATCH-OFFICER")
        .await
        .unwrap();
    register(&r, "cmdtarget").await;

    let (st, body) = call(
        &r.app,
        "POST",
        "/api/v1/admin/command",
        Some(&officer),
        Some(json!({"command": "/rank inspect cmdtarget"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{body}");
    assert!(body["lines"].to_string().contains("DIRECT ASSIGNMENTS"));

    let (st, _) = call(
        &r.app,
        "POST",
        "/api/v1/admin/command",
        Some(&officer),
        Some(json!({"command": "/rank grant cmdtarget BIO-PATRON"})),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn login_is_rate_limited_per_username_without_locking_out_others() {
    let r = rig().await;
    register(&r, "victimuser").await;
    register(&r, "bystander").await;

    let mut statuses = Vec::new();
    for _ in 0..14 {
        let (st, _) = call(
            &r.app,
            "POST",
            "/api/v1/auth/login",
            None,
            Some(json!({"username": "victimuser", "password": "definitely-wrong"})),
        )
        .await;
        statuses.push(st);
    }
    assert!(statuses.contains(&StatusCode::UNAUTHORIZED));
    assert!(
        statuses.contains(&StatusCode::TOO_MANY_REQUESTS),
        "brute force must be throttled: {statuses:?}"
    );

    // A different account is unaffected (the old shared global bucket would have throttled it).
    let (st, _) = call(
        &r.app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"username": "bystander", "password": "CorrectHorse#42"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn unknown_user_and_wrong_password_are_indistinguishable() {
    let r = rig().await;
    register(&r, "realuser").await;
    let (s1, b1) = call(
        &r.app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"username": "realuser", "password": "wrong-password-1"})),
    )
    .await;
    let (s2, b2) = call(
        &r.app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({"username": "ghostuser", "password": "wrong-password-1"})),
    )
    .await;
    assert_eq!((s1, &b1), (s2, &b2));
    assert_eq!(s1, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn registration_rejects_hostile_input() {
    let r = rig().await;
    for (name, pw) in [
        ("has space", "CorrectHorse#42"),
        ("semi;colon", "CorrectHorse#42"),
        ("ab", "CorrectHorse#42"),
        ("validname", "short"),
    ] {
        let (st, _) = call(
            &r.app,
            "POST",
            "/api/v1/auth/register",
            None,
            Some(json!({"username": name, "password": pw})),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{name}/{pw}");
    }
    let huge = "p".repeat(100_000);
    let (st, _) = call(
        &r.app,
        "POST",
        "/api/v1/auth/register",
        None,
        Some(json!({"username": "validname", "password": huge})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "oversized passwords must not reach Argon2"
    );
    assert!(r.host.store.list_accounts(10).await.unwrap().is_empty());
}
