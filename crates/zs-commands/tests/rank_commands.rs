//! End-to-end tests of the `/rank` command family through the real command engine,
//! real rank content (`config/content/ranks.toml`) and a real SQLite store.

use async_trait::async_trait;
use std::path::PathBuf;
use std::sync::Arc;
use zs_commands::runtime::OnlinePlayerSummary;
use zs_commands::{
    register_builtin_commands, CommandCaller, CommandEngine, CommandOutput, CommandSource,
    ServerControlBridge,
};
use zs_core::{AccountId, ContentPack, CoreError, CoreResult, DifficultyPreset, GameplayConfig};
use zs_persistence::{PlatformStore, SqliteStore};
use zs_progression::ProgressionEngine;
use zs_ranks::RankRegistry;
use zs_zombie::{WavePhase, WorldSnapshot};

struct Bridge;
#[async_trait]
impl ServerControlBridge for Bridge {
    fn server_id(&self) -> &str {
        "sector-01-alpha"
    }
    fn server_display_name(&self) -> &str {
        "SECTOR-01"
    }
    async fn list_online_players(&self) -> Vec<OnlinePlayerSummary> {
        vec![]
    }
    async fn kick_online_player(&self, _: AccountId, _: &str) -> bool {
        true
    }
    async fn broadcast_announcement(&self, _: &str, _: &str) {}
    async fn set_difficulty(&self, _: DifficultyPreset) -> CoreResult<()> {
        Ok(())
    }
    async fn set_global_xp_multiplier(&self, _: f32) -> CoreResult<()> {
        Ok(())
    }
    async fn force_start_next_wave(&self) -> CoreResult<(u32, Option<String>)> {
        Ok((1, None))
    }
    async fn spawn_zombie(&self, _: &str, count: usize) -> CoreResult<usize> {
        Ok(count)
    }
    async fn world_snapshot(&self) -> WorldSnapshot {
        WorldSnapshot {
            tick: 1,
            wave_number: 1,
            phase: WavePhase::Lobby,
            phase_remaining_secs: 0.0,
            difficulty: DifficultyPreset::Hazard,
            active_event: None,
            active_mutations: vec![],
            alive_players: 0,
            alive_zombies: 0,
            pending_spawns: 0,
            players: vec![],
            zombies: vec![],
        }
    }
    async fn reload_content(&self) -> CoreResult<String> {
        Ok("ok".into())
    }
    async fn request_shutdown(&self, _: &str) {}
}

struct Rig {
    store: Arc<SqliteStore>,
    ranks: Arc<tokio::sync::RwLock<RankRegistry>>,
    prog: Arc<ProgressionEngine>,
    bridge: Arc<dyn ServerControlBridge>,
    engine: CommandEngine,
}

impl Rig {
    async fn new() -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/content");
        let pack = ContentPack::load_from_dir(dir).unwrap();
        let mut engine = CommandEngine::new();
        register_builtin_commands(&mut engine);
        Self {
            store: Arc::new(SqliteStore::connect("sqlite::memory:", 1).await.unwrap()),
            ranks: Arc::new(tokio::sync::RwLock::new(
                RankRegistry::from_definitions(pack.ranks, pack.synergies).unwrap(),
            )),
            prog: Arc::new(ProgressionEngine::from_config(&GameplayConfig::default())),
            bridge: Arc::new(Bridge),
            engine,
        }
    }

    async fn user(&self, name: &str, ranks: &[&str]) -> CommandCaller {
        let acct = self
            .store
            .create_account(name, "hash", "RECON-ASSET")
            .await
            .unwrap();
        for r in ranks {
            self.store
                .grant_rank(acct.id, r, None, "test setup", None, None)
                .await
                .unwrap();
        }
        CommandCaller {
            account_id: Some(acct.id),
            label: name.into(),
            source: CommandSource::AdminApi,
        }
    }

    async fn run(&self, caller: &CommandCaller, line: &str) -> CoreResult<CommandOutput> {
        self.engine
            .dispatch(
                caller,
                line,
                self.store.clone(),
                self.ranks.clone(),
                self.prog.clone(),
                self.bridge.clone(),
            )
            .await
    }
}

fn text(out: &CommandOutput) -> String {
    out.lines.join("\n")
}

#[tokio::test]
async fn inspect_separates_direct_from_inherited_authority() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    rig.user("dir_user", &["SITE-DIRECTOR"]).await;

    let out = rig.run(&console, "/rank inspect dir_user").await.unwrap();
    let t = text(&out);
    let direct_at = t.find("DIRECT ASSIGNMENTS").unwrap();
    let inherited_at = t.find("INHERITED").unwrap();
    assert!(direct_at < inherited_at);
    let direct = &t[direct_at..inherited_at];
    let inherited = &t[inherited_at..];
    assert!(
        direct.contains("SITE-DIRECTOR") && direct.contains("RECON-ASSET"),
        "{t}"
    );
    assert!(
        !direct.contains("SECTOR-WARDEN"),
        "inherited rank leaked into direct list:\n{t}"
    );
    assert!(
        inherited.contains("SECTOR-WARDEN") && inherited.contains("SITE-DIRECTOR -> SECTOR-WARDEN"),
        "{t}"
    );
    assert!(
        t.contains("Staff authority: SITE-DIRECTOR (priority 800)"),
        "{t}"
    );
}

#[tokio::test]
async fn inspect_lists_revoked_history_separately() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    rig.user("hist_user", &["BIO-PATRON"]).await;
    rig.run(
        &console,
        "/rank revoke hist_user BIO-PATRON --confirm cleanup",
    )
    .await
    .unwrap();
    let t = text(&rig.run(&console, "/rank inspect hist_user").await.unwrap());
    let now_in_force = &t[..t.find("NOT IN FORCE").expect("history section")];
    assert!(!now_in_force.contains("BIO-PATRON"), "{t}");
    assert!(t.contains("[REVOKED] BIO-PATRON"), "{t}");
}

#[tokio::test]
async fn duplicate_grant_is_refused_clearly_including_dry_run() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    rig.user("dup_user", &[]).await;

    rig.run(
        &console,
        "/rank grant dup_user BIO-PATRON perm global first",
    )
    .await
    .unwrap();
    for line in [
        "/rank grant dup_user BIO-PATRON perm global second",
        "/rank grant dup_user BIO-PATRON perm global second --dry-run",
    ] {
        match rig.run(&console, line).await {
            Err(CoreError::Conflict(m)) => {
                assert!(
                    m.contains("already holds `BIO-PATRON`") && m.contains("Revoke it first"),
                    "{m}"
                )
            }
            other => panic!("`{line}` should conflict, got {other:?}"),
        }
    }
    // Different scope is fine and the note explains the scope.
    let out = rig
        .run(
            &console,
            "/rank grant dup_user BIO-PATRON perm sector-02 elsewhere",
        )
        .await
        .unwrap();
    assert!(text(&out).contains("not this shard"), "{}", text(&out));
}

#[tokio::test]
async fn subcommands_need_their_own_permission() {
    let rig = Rig::new().await;
    rig.user("target_one", &[]).await;
    let player = rig.user("plain_player", &[]).await;
    let officer = rig.user("officer", &["WATCH-OFFICER"]).await;
    let director = rig.user("director", &["SITE-DIRECTOR"]).await;

    // A plain player cannot use /rank at all.
    assert!(
        matches!(rig.run(&player, "/rank list").await, Err(CoreError::Forbidden(n)) if n == "mod.inspect")
    );

    // A Watch Officer can inspect/explain but not audit, grant, revoke, diagnose or sweep.
    rig.run(&officer, "/rank list").await.unwrap();
    rig.run(&officer, "/rank tree").await.unwrap();
    rig.run(&officer, "/rank inspect target_one").await.unwrap();
    rig.run(&officer, "/rank explain target_one mod.warn")
        .await
        .unwrap();
    for (line, node) in [
        ("/rank audit target_one", "admin.rank.audit"),
        ("/rank diagnose", "admin.rank.audit"),
        ("/rank grant target_one BIO-PATRON", "admin.rank.grant"),
        (
            "/rank revoke target_one BIO-PATRON --confirm",
            "admin.rank.revoke",
        ),
        ("/rank sweep --confirm", "admin.rank.revoke"),
        ("/rank frobnicate", "admin.rank.grant"),
    ] {
        match rig.run(&officer, line).await {
            Err(CoreError::Forbidden(n)) => assert_eq!(n, node, "{line}"),
            other => panic!("`{line}` should be forbidden for a Watch Officer: {other:?}"),
        }
    }

    // A Site Director has all of them.
    rig.run(&director, "/rank audit target_one").await.unwrap();
    rig.run(&director, "/rank diagnose").await.unwrap();
    rig.run(&director, "/rank grant target_one BIO-PATRON")
        .await
        .unwrap();
}

#[tokio::test]
async fn hierarchy_blocks_escalation_and_scoped_revoke_is_exact() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    let director = rig.user("director", &["SITE-DIRECTOR"]).await;
    rig.user("subject", &[]).await;

    assert!(matches!(
        rig.run(&director, "/rank grant subject OVERSEER").await,
        Err(CoreError::Forbidden(_))
    ));
    assert!(matches!(
        rig.run(&director, "/rank grant subject SITE-DIRECTOR")
            .await,
        Err(CoreError::Forbidden(_))
    ));
    rig.run(&director, "/rank grant subject SECTOR-WARDEN")
        .await
        .unwrap();

    rig.run(&console, "/rank grant subject BIO-PATRON perm global g")
        .await
        .unwrap();
    rig.run(&console, "/rank grant subject BIO-PATRON perm sector-02 s")
        .await
        .unwrap();

    // Revoke requires --confirm; dry-run reports the exact count.
    assert!(matches!(
        rig.run(&director, "/rank revoke subject BIO-PATRON scope=sector-02")
            .await,
        Err(CoreError::Validation(_))
    ));
    let preview = rig
        .run(
            &director,
            "/rank revoke subject BIO-PATRON scope=sector-02 --dry-run",
        )
        .await
        .unwrap();
    assert!(
        text(&preview).contains("revoke 1 active"),
        "{}",
        text(&preview)
    );

    let out = rig
        .run(
            &director,
            "/rank revoke subject BIO-PATRON scope=sector-02 --confirm moved",
        )
        .await
        .unwrap();
    assert!(text(&out).contains("Revoked 1") && text(&out).contains("sector-02"));

    // The global assignment survived; a second identical revoke finds nothing and says so.
    let t = text(&rig.run(&console, "/rank inspect subject").await.unwrap());
    assert!(t.contains("BIO-PATRON") && t.contains("global"), "{t}");
    assert!(matches!(
        rig.run(
            &director,
            "/rank revoke subject BIO-PATRON scope=sector-02 --confirm"
        )
        .await,
        Err(CoreError::NotFound(_))
    ));
    // Cannot revoke a rank at or above your own level.
    assert!(matches!(
        rig.run(&director, "/rank revoke subject OVERSEER --confirm")
            .await,
        Err(CoreError::Forbidden(_)) | Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn explain_reports_allow_and_deny_with_reasons() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    rig.user("the_boss", &["OVERSEER"]).await;
    rig.user("the_intern", &["WATCH-OFFICER"]).await;

    let t = text(
        &rig.run(&console, "/rank explain the_boss admin.rank.grant")
            .await
            .unwrap(),
    );
    assert!(
        t.contains("RESULT: ALLOWED") && t.contains("rule `*` of OVERSEER"),
        "{t}"
    );
    assert!(t.contains("staff-restricted"), "{t}");

    let t = text(
        &rig.run(&console, "/rank explain the_intern admin.rank.grant")
            .await
            .unwrap(),
    );
    assert!(
        t.contains("RESULT: DENIED") && t.contains("no rank in force carries a matching rule"),
        "{t}"
    );

    let t = text(
        &rig.run(&console, "/rank explain the_boss mod.warn")
            .await
            .unwrap(),
    );
    assert!(
        t.contains("Other rules that matched") && t.contains("inherited"),
        "{t}"
    );

    let t = text(
        &rig.run(&console, "/rank effective the_intern mod.")
            .await
            .unwrap(),
    );
    assert!(t.contains("mod.kick") && !t.contains("admin."), "{t}");
}

#[tokio::test]
async fn tree_and_manageable_render_the_hierarchy() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    let t = text(&rig.run(&console, "/rank tree").await.unwrap());
    assert!(
        t.contains("STAFF AUTHORITY") && t.contains("OVERSEER") && t.contains("inherits:"),
        "{t}"
    );

    let director = rig.user("director", &["SITE-DIRECTOR"]).await;
    let t = text(&rig.run(&director, "/rank manageable").await.unwrap());
    assert!(
        t.contains("SECTOR-WARDEN") && !t.contains("OVERSEER") && !t.contains("SITE-DIRECTOR"),
        "{t}"
    );
}

#[tokio::test]
async fn diagnose_and_sweep_work_end_to_end() {
    let rig = Rig::new().await;
    let console = CommandCaller::console();
    rig.user("some_player", &["BIO-PATRON"]).await;

    let t = text(&rig.run(&console, "/rank diagnose").await.unwrap());
    assert!(t.contains("RESULT: consistent (0 issues)"), "{t}");
    assert!(t.contains("web bootstrap OPEN"), "{t}");

    assert!(matches!(
        rig.run(&console, "/rank sweep").await,
        Err(CoreError::Validation(_))
    ));
    let t = text(&rig.run(&console, "/rank sweep --confirm").await.unwrap());
    assert!(t.contains("Closed 0"), "{t}");

    // An assignment of a rank the content does not define is surfaced, not hidden.
    let acct = rig
        .store
        .get_account_by_username("some_player")
        .await
        .unwrap()
        .unwrap();
    rig.store
        .grant_rank(acct.id, "LEGACY-RANK-GONE", None, "old", None, None)
        .await
        .unwrap();
    let t = text(&rig.run(&console, "/rank diagnose").await.unwrap());
    assert!(
        t.contains("UnknownRank") && t.contains("LEGACY-RANK-GONE"),
        "{t}"
    );
    let t = text(
        &rig.run(&console, "/rank inspect some_player")
            .await
            .unwrap(),
    );
    assert!(
        t.contains("LEGACY-RANK-GONE") && t.contains("grants nothing"),
        "{t}"
    );
}
