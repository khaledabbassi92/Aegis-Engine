use chrono::{Duration as ChronoDuration, Utc};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;
use zs_commands::{CommandCaller, CommandSource, ServerControlBridge};
use zs_core::content::{RankPermissionRule, ZombieTacticalRole};
use zs_core::{
    AuthorityTier, ContentPack, CoreError, DatabaseBackend, DatabaseConfig, PermissionEffect,
    RankDefinition, ServerConfig, Vec3,
};
use zs_network::{ClientMessage, GameServerHost, ServerMessage, PROTOCOL_VERSION};
use zs_persistence::{PlatformStore, SqliteStore};
use zs_progression::{PlayerStats, XpSource};
use zs_ranks::{PlayerRankAssignment, RankRegistry};

struct CheckRecord {
    category: &'static str,
    name: &'static str,
    passed: bool,
    detail: String,
}

struct DemoReport {
    checks: Vec<CheckRecord>,
}

impl DemoReport {
    fn new() -> Self {
        Self { checks: Vec::new() }
    }

    fn record(&mut self, category: &'static str, name: &'static str, passed: bool, detail: String) {
        let marker = if passed { "PASS" } else { "FAIL" };
        println!("  [{marker}] [{category}] {name} — {detail}");
        self.checks.push(CheckRecord {
            category,
            name,
            passed,
            detail,
        });
    }

    fn passed_count(&self) -> usize {
        self.checks.iter().filter(|c| c.passed).count()
    }

    fn failed_count(&self) -> usize {
        self.checks.iter().filter(|c| !c.passed).count()
    }
}

pub async fn run_demo(custom_db_path: Option<PathBuf>) -> ExitCode {
    println!("========================================================================");
    println!("  AEGIS QUARANTINE // HEADLESS SIMULATION: OPERATION: LAST CONTAMINATION");
    println!("========================================================================");
    println!("  Architecture Note:");
    println!("    [PROD-SERVER] Real zs-core, zs-ranks, zs-persistence, zs-progression,");
    println!("                  zs-commands, zs-zombie, and zs-network systems");
    println!("    [SIM-CLIENT]  Scripted player inputs (auth, FireIntent, MoveIntent,");
    println!("                  and slash commands)");
    println!("------------------------------------------------------------------------");

    let mut report = DemoReport::new();

    // Isolated temporary SQLite DB path so real server data is never touched
    let auto_cleanup = custom_db_path.is_none();
    let db_path = custom_db_path
        .unwrap_or_else(|| std::env::temp_dir().join(format!("aegis_demo_{}.db", Uuid::now_v7())));
    let db_url = format!("sqlite://{}?mode=rwc", db_path.display());
    println!(
        "[PROD-SERVER] Isolated demo database: {}",
        db_path.display()
    );

    let mut cfg = match ServerConfig::load_from_file("config/server.toml") {
        Ok(c) => c,
        Err(_) => ServerConfig::default(),
    };
    cfg.database = DatabaseConfig {
        backend: DatabaseBackend::Sqlite,
        url: db_url.clone(),
        max_connections: 4,
    };

    let content = match ContentPack::load_from_dir(&cfg.content_dir) {
        Ok(c) => c,
        Err(e) => {
            eprintln!(
                "CRITICAL: failed loading content pack from `{}`: {e}",
                cfg.content_dir
            );
            return ExitCode::FAILURE;
        }
    };

    println!(
        "[PROD-SERVER] Loaded config/content: {} ranks, {} synergies, {} zombie archetypes, {} mutations, {} weapons",
        content.ranks.len(),
        content.synergies.len(),
        content.zombies.len(),
        content.mutations.len(),
        content.weapons.len()
    );

    let store = match SqliteStore::connect(&cfg.database.url, 4).await {
        Ok(s) => Arc::new(s),
        Err(e) => {
            eprintln!("CRITICAL: failed connecting isolated SQLite store: {e}");
            return ExitCode::FAILURE;
        }
    };

    let host = match GameServerHost::new(cfg.clone(), content.clone(), store.clone()) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("CRITICAL: failed initializing GameServerHost: {e}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(e) = host.publish_heartbeat().await {
        eprintln!("CRITICAL: failed initial server heartbeat: {e}");
        return ExitCode::FAILURE;
    }

    // -------------------------------------------------------------------------
    // PHASE 1: MULTI-PLAYER REGISTRATION, AUTHENTICATION & PROFILES
    // -------------------------------------------------------------------------
    println!("\n--- PHASE 1: Player Registration, Auth & Profile Loading ---");
    let roster = [
        ("RookieKestrel", "Kestrel#Pass2026"),
        ("FieldVance", "Vance#Pass2026"),
        ("HazmatNyx", "Nyx#Pass2026"),
        ("ApexSoren", "Soren#Pass2026"),
        ("WatchMercer", "Mercer#Pass2026"),
        ("WardenKael", "Kael#Pass2026"),
        ("DirectorHale", "Hale#Pass2026"),
        ("OverseerVoss", "Voss#Pass2026"),
    ];

    let mut tokens = std::collections::HashMap::new();
    let mut accounts = std::collections::HashMap::new();

    for (name, pw) in roster {
        match host.register_account(name, pw).await {
            Ok((tok, card)) => {
                tokens.insert(name, tok);
                accounts.insert(name, card.account_id);
            }
            Err(e) => {
                report.record(
                    "IDENTITY",
                    "Register operator",
                    false,
                    format!("{name}: {e}"),
                );
                return ExitCode::FAILURE;
            }
        }
    }
    report.record(
        "IDENTITY",
        "Register 8 operators with Argon2id + signed tokens",
        accounts.len() == 8,
        "all 8 accounts persisted with default RECON-ASSET rank".into(),
    );

    // Elevate levels for veteran roles so level requirements are satisfied genuinely
    host.run_console_command("/xp setlevel FieldVance 12 --confirm")
        .await
        .unwrap();
    host.run_console_command("/xp setlevel HazmatNyx 28 --confirm")
        .await
        .unwrap();
    host.run_console_command("/xp setlevel ApexSoren 55 --confirm")
        .await
        .unwrap();

    // -------------------------------------------------------------------------
    // PHASE 2: RANK SYSTEM, INHERITANCE, SYNERGIES, EXPIRATION & FIREWALL
    // -------------------------------------------------------------------------
    println!("\n--- PHASE 2: Multi-Rank System, Inheritance, Synergies & Privilege Firewall ---");

    // 2a. Level requirement enforcement: RookieKestrel (Lvl 1) CANNOT receive HAZMAT-VETERAN (Lvl 25)
    let lvl_gate = host
        .run_console_command("/rank grant RookieKestrel HAZMAT-VETERAN perm global \"Too low\"")
        .await;
    report.record(
        "RANKS",
        "Enforce min_level_requirement on HAZMAT-VETERAN",
        matches!(lvl_gate, Err(CoreError::Validation(_))),
        format!("Lvl 1 blocked: {:?}", lvl_gate.err()),
    );

    // 2b. Assign simultaneous identity + supporter + server-scoped + staff roles
    host.run_console_command(
        "/rank grant FieldVance FIELD-OPERATIVE perm global \"Cleared lvl 12\"",
    )
    .await
    .unwrap();
    host.run_console_command("/rank grant HazmatNyx HAZMAT-VETERAN perm global \"Cleared lvl 28\"")
        .await
        .unwrap();
    host.run_console_command("/rank grant HazmatNyx BIO-PATRON 24h global \"Containment patron\"")
        .await
        .unwrap();
    host.run_console_command(
        "/rank grant ApexSoren BLACKWATCH-APEX perm global \"Cleared lvl 55\"",
    )
    .await
    .unwrap();
    host.run_console_command(
        "/rank grant ApexSoren SECTOR-ZERO-SURVIVOR perm sector-01-alpha \"Extinction survivor\"",
    )
    .await
    .unwrap();
    host.run_console_command("/rank grant WatchMercer WATCH-OFFICER perm global \"Watch duty\"")
        .await
        .unwrap();
    host.run_console_command("/rank grant WardenKael SECTOR-WARDEN perm global \"Warden duty\"")
        .await
        .unwrap();
    host.run_console_command(
        "/rank grant DirectorHale SITE-DIRECTOR perm global \"Site director\"",
    )
    .await
    .unwrap();
    host.run_console_command("/rank grant OverseerVoss OVERSEER perm global \"Command overseer\"")
        .await
        .unwrap();

    let nyx_id = accounts["HazmatNyx"];
    let nyx_card = host.build_player_card(nyx_id).await.unwrap();
    report.record(
        "RANKS",
        "Simultaneous multi-rank ownership & synergy (HazmatNyx)",
        nyx_card.identity.player_ranks.len() >= 3
            && nyx_card
                .identity
                .unlocked_synergies
                .contains(&"CONTAGION-SPECIALIST".to_string()),
        format!(
            "ranks={}, synergies={:?}",
            nyx_card.identity.player_ranks.len(),
            nyx_card.identity.unlocked_synergies
        ),
    );

    let soren_id = accounts["ApexSoren"];
    let soren_assigns = store.list_player_ranks(soren_id).await.unwrap();
    let soren_card_alpha = host.build_player_card(soren_id).await.unwrap();
    let reg_read = host.ranks.read().await;
    let inherits_ping = reg_read.has_permission(
        &soren_assigns,
        "game.callout.ping_elite",
        Utc::now(),
        "sector-01-alpha",
    );
    let scoped_alpha = reg_read.has_permission(
        &soren_assigns,
        "cosmetic.tag.sector_zero",
        Utc::now(),
        "sector-01-alpha",
    );
    let scoped_beta = reg_read.has_permission(
        &soren_assigns,
        "cosmetic.tag.sector_zero",
        Utc::now(),
        "sector-02-beta",
    );
    report.record(
        "RANKS",
        "Inheritance & server-scoped permission isolation (ApexSoren)",
        inherits_ping
            && scoped_alpha
            && !scoped_beta
            && soren_card_alpha
                .identity
                .unlocked_synergies
                .contains(&"VANGUARD-CLASSIFIED".to_string()),
        format!(
            "inherited_ping={inherits_ping}, sector_alpha={scoped_alpha}, sector_beta={scoped_beta}, synergies={:?}",
            soren_card_alpha.identity.unlocked_synergies
        ),
    );

    // 2c. Temporary rank expiration & allow/deny priority + specificity conflict resolution
    let nyx_assigns = store.list_player_ranks(nyx_id).await.unwrap();
    let after_25h = Utc::now() + ChronoDuration::hours(25);
    let patron_active_now = reg_read.has_permission(
        &nyx_assigns,
        "cosmetic.tag.bio_patron",
        Utc::now(),
        "sector-01-alpha",
    );
    let patron_after_exp = reg_read.has_permission(
        &nyx_assigns,
        "cosmetic.tag.bio_patron",
        after_25h,
        "sector-01-alpha",
    );

    let conflict_ranks = vec![
        RankDefinition {
            id: "WILDCARD-ALLOW".into(),
            display_name: "Wildcard Allow".into(),
            short_tag: "[WA]".into(),
            color_hex: "#FFFFFF".into(),
            badge: "wa".into(),
            authority_tier: AuthorityTier::PlayerIdentity,
            priority: 50,
            inherits_from: vec![],
            permissions: vec![RankPermissionRule {
                node: "cosmetic.tag.*".into(),
                effect: PermissionEffect::Allow,
                scope_server_id: None,
            }],
            min_level_requirement: None,
            description: "wildcard allow test".into(),
        },
        RankDefinition {
            id: "EXACT-DENY".into(),
            display_name: "Exact Deny".into(),
            short_tag: "[ED]".into(),
            color_hex: "#FFFFFF".into(),
            badge: "ed".into(),
            authority_tier: AuthorityTier::PlayerIdentity,
            priority: 50,
            inherits_from: vec![],
            permissions: vec![RankPermissionRule {
                node: "cosmetic.tag.classified".into(),
                effect: PermissionEffect::Deny,
                scope_server_id: None,
            }],
            min_level_requirement: None,
            description: "exact deny test".into(),
        },
    ];
    let conflict_reg = RankRegistry::from_definitions(conflict_ranks, vec![]).unwrap();
    let now_ts = Utc::now();
    let conflict_assigns = vec![
        PlayerRankAssignment {
            assignment_id: Uuid::now_v7(),
            account_id: nyx_id,
            rank_id: "WILDCARD-ALLOW".into(),
            granted_by: None,
            reason: "allow".into(),
            granted_at: now_ts,
            expires_at: None,
            revoked_at: None,
            scope_server_id: None,
        },
        PlayerRankAssignment {
            assignment_id: Uuid::now_v7(),
            account_id: nyx_id,
            rank_id: "EXACT-DENY".into(),
            granted_by: None,
            reason: "deny".into(),
            granted_at: now_ts,
            expires_at: None,
            revoked_at: None,
            scope_server_id: None,
        },
    ];
    let allow_other = conflict_reg.has_permission(
        &conflict_assigns,
        "cosmetic.tag.standard",
        now_ts,
        "sector-01-alpha",
    );
    let deny_exact = !conflict_reg.has_permission(
        &conflict_assigns,
        "cosmetic.tag.classified",
        now_ts,
        "sector-01-alpha",
    );

    report.record(
        "RANKS",
        "Temp rank expiration & allow/deny specificity resolution",
        patron_active_now && !patron_after_exp && allow_other && deny_exact,
        format!(
            "bio_patron_now={patron_active_now}, bio_patron_+25h={patron_after_exp}, wildcard_allow={allow_other}, exact_deny_wins={deny_exact}"
        ),
    );

    // 2d. Privilege Firewall against malformed PlayerIdentity config & inheritance
    let malformed_rank = RankDefinition {
        id: "ROGUE-VIP".into(),
        display_name: "Rogue VIP".into(),
        short_tag: "[RV]".into(),
        color_hex: "#FFFFFF".into(),
        badge: "rogue".into(),
        authority_tier: AuthorityTier::PlayerIdentity,
        priority: 9999,
        inherits_from: vec![],
        permissions: vec![RankPermissionRule {
            node: "*".into(),
            effect: PermissionEffect::Allow,
            scope_server_id: None,
        }],
        min_level_requirement: None,
        description: "malicious wildcard test".into(),
    };
    let firewall_blocked = RankRegistry::from_definitions(vec![malformed_rank], vec![]).is_err();
    let soren_blocked_mod =
        !reg_read.has_permission(&soren_assigns, "mod.kick", Utc::now(), "sector-01-alpha");
    report.record(
        "SECURITY",
        "Privilege Firewall isolates PlayerIdentity from Staff/Wildcard",
        firewall_blocked && soren_blocked_mod,
        format!(
            "malformed_wildcard_rejected={firewall_blocked}, apex_mod_denied={soren_blocked_mod}"
        ),
    );
    drop(reg_read);

    // -------------------------------------------------------------------------
    // PHASE 3: REAL COMMAND ENGINE & PERMISSION ENFORCEMENT
    // -------------------------------------------------------------------------
    println!("\n--- PHASE 3: Command Engine & Authority Enforcement ---");
    let bridge: Arc<dyn ServerControlBridge> = host.clone();

    async fn exec_cmd(
        host: &Arc<GameServerHost>,
        bridge: &Arc<dyn ServerControlBridge>,
        username: &str,
        account_id: Uuid,
        cmd: &str,
    ) -> zs_core::CoreResult<zs_commands::CommandOutput> {
        let caller = CommandCaller {
            account_id: Some(account_id),
            label: username.to_string(),
            source: CommandSource::InGame,
        };
        host.commands
            .dispatch(
                &caller,
                cmd,
                host.store.clone(),
                host.ranks.clone(),
                host.progression.clone(),
                bridge.clone(),
            )
            .await
    }

    // 3a. Regular player attempts /kick -> REJECTED
    let r1 = exec_cmd(
        &host,
        &bridge,
        "RookieKestrel",
        accounts["RookieKestrel"],
        "/kick FieldVance",
    )
    .await;
    report.record(
        "PERMS",
        "RECON-ASSET cannot run /kick",
        matches!(r1, Err(CoreError::Forbidden(_))),
        format!("{:?}", r1.err()),
    );

    // 3b. Regular player attempts to self-grant OVERSEER -> REJECTED
    let r2 = exec_cmd(
        &host,
        &bridge,
        "RookieKestrel",
        accounts["RookieKestrel"],
        "/rank grant RookieKestrel OVERSEER",
    )
    .await;
    report.record(
        "PERMS",
        "Ordinary player cannot self-grant OVERSEER",
        matches!(r2, Err(CoreError::Forbidden(_))),
        format!("{:?}", r2.err()),
    );

    // 3c. WATCH-OFFICER runs /kick -> AUTHORIZED, but /ban -> REJECTED
    let r3 = exec_cmd(
        &host,
        &bridge,
        "WatchMercer",
        accounts["WatchMercer"],
        "/kick FieldVance \"perimeter drill\"",
    )
    .await;
    report.record(
        "PERMS",
        "WATCH-OFFICER authorized for /kick",
        r3.is_ok(),
        r3.map(|o| o.lines.join(" "))
            .unwrap_or_else(|e| e.to_string()),
    );

    let r4 = exec_cmd(
        &host,
        &bridge,
        "WatchMercer",
        accounts["WatchMercer"],
        "/ban RookieKestrel \"excessive force\" --confirm",
    )
    .await;
    report.record(
        "PERMS",
        "WATCH-OFFICER blocked from /ban",
        matches!(r4, Err(CoreError::Forbidden(_))),
        format!("{:?}", r4.err()),
    );

    // 3d. SECTOR-WARDEN runs /tempban + /difficulty extinction -> AUTHORIZED
    let r5 = exec_cmd(
        &host,
        &bridge,
        "WardenKael",
        accounts["WardenKael"],
        "/tempban RookieKestrel 1h \"unauthorized sector entry\"",
    )
    .await;
    let banned_login_blocked = host
        .login_account("RookieKestrel", "Kestrel#Pass2026")
        .await
        .is_err();
    report.record(
        "MODERATION",
        "SECTOR-WARDEN /tempban enforces login lock",
        r5.is_ok() && banned_login_blocked,
        format!(
            "tempban_ok={}, login_blocked={banned_login_blocked}",
            r5.is_ok()
        ),
    );

    let r6 = exec_cmd(
        &host,
        &bridge,
        "WardenKael",
        accounts["WardenKael"],
        "/difficulty extinction",
    )
    .await;
    let is_extinction = host.world.read().await.difficulty == zs_core::DifficultyPreset::Extinction;
    report.record(
        "PERMS",
        "SECTOR-WARDEN authorized for /difficulty extinction",
        r6.is_ok() && is_extinction,
        format!("difficulty_updated={is_extinction}"),
    );

    // 3e. SITE-DIRECTOR unbans RookieKestrel, grants & revokes rank, and is blocked from granting OVERSEER
    let r7 = exec_cmd(
        &host,
        &bridge,
        "DirectorHale",
        accounts["DirectorHale"],
        "/unban RookieKestrel \"cleared for wave deployment\"",
    )
    .await;
    let unbanned_login_ok = host
        .login_account("RookieKestrel", "Kestrel#Pass2026")
        .await
        .is_ok();
    let r8 = exec_cmd(
        &host,
        &bridge,
        "DirectorHale",
        accounts["DirectorHale"],
        "/rank grant FieldVance BIO-PATRON 12h global \"Squad commendation\"",
    )
    .await;
    tokio::time::sleep(std::time::Duration::from_millis(1050)).await;
    let r8_revoke = exec_cmd(
        &host,
        &bridge,
        "DirectorHale",
        accounts["DirectorHale"],
        "/rank revoke FieldVance BIO-PATRON \"Drill completed\" --confirm",
    )
    .await;
    let vance_card_after_revoke = host
        .build_player_card(accounts["FieldVance"])
        .await
        .unwrap();
    let revoke_cleared = !vance_card_after_revoke
        .identity
        .player_ranks
        .iter()
        .any(|r| r.rank_id == "BIO-PATRON");
    tokio::time::sleep(std::time::Duration::from_millis(1050)).await;
    let r9_escalation = exec_cmd(
        &host,
        &bridge,
        "DirectorHale",
        accounts["DirectorHale"],
        "/rank grant FieldVance OVERSEER",
    )
    .await;
    report.record(
        "PERMS",
        "SITE-DIRECTOR unban/grant/revoke authorized; OVERSEER escalation blocked",
        r7.is_ok()
            && unbanned_login_ok
            && r8.is_ok()
            && r8_revoke.is_ok()
            && revoke_cleared
            && matches!(r9_escalation, Err(CoreError::Forbidden(_))),
        format!(
            "unban_ok={unbanned_login_ok}, grant_ok={}, revoke_ok={}, revoke_cleared={revoke_cleared}, escalation_blocked={}",
            r8.is_ok(),
            r8_revoke.is_ok(),
            matches!(r9_escalation, Err(CoreError::Forbidden(_)))
        ),
    );

    // 3f. OVERSEER executes wildcard privileged command
    let r10 = exec_cmd(
        &host,
        &bridge,
        "OverseerVoss",
        accounts["OverseerVoss"],
        "/xp multiplier 1.25",
    )
    .await;
    report.record(
        "PERMS",
        "OVERSEER authorized for wildcard privileged command",
        r10.is_ok(),
        r10.map(|o| o.lines.join(" "))
            .unwrap_or_else(|e| e.to_string()),
    );

    // Reset difficulty to Hazard & multiplier 1.0 for balanced combat telemetry test
    host.run_console_command("/difficulty hazard")
        .await
        .unwrap();
    host.run_console_command("/xp multiplier 1.0")
        .await
        .unwrap();

    // -------------------------------------------------------------------------
    // PHASE 4: HEADLESS ZOMBIE OUTBREAK, COMBAT, HIVE-MIND & PROGRESSION
    // -------------------------------------------------------------------------
    println!("\n--- PHASE 4: Outbreak Combat, Hive-Mind Adaptation & Progression ---");

    let mut conn_channels = Vec::new();
    for name in ["RookieKestrel", "FieldVance", "HazmatNyx", "ApexSoren"] {
        let (tx, rx) = mpsc::channel::<ServerMessage>(32);
        let (_, auth_msg) = host
            .authenticate_connection(&tokens[name], PROTOCOL_VERSION, tx)
            .await
            .unwrap();
        assert!(matches!(auth_msg, ServerMessage::Authenticated { .. }));
        conn_channels.push((name, accounts[name], rx));
    }

    // Start Wave 1 via server command
    let (wave_num, _) = host.force_start_next_wave().await.unwrap();
    {
        let mut w = host.world.write().await;
        w.sim_time_ms = 5000;
        w.spawn_zombie_by_id("SYNAPSE_NODE", Vec3::new(0.0, 0.0, 12.0), &content)
            .unwrap();
        w.spawn_zombie_by_id("STALKER", Vec3::new(2.5, 0.0, 12.0), &content)
            .unwrap();
        w.spawn_zombie_by_id("BULWARK", Vec3::new(-3.0, 0.0, 10.0), &content)
            .unwrap();
        w.spawn_zombie_by_id("BILE_CASTER", Vec3::new(4.0, 0.0, 14.0), &content)
            .unwrap();
        for i in 0..4 {
            w.spawn_zombie_by_id(
                "DRONE",
                Vec3::new((i as f32) * 1.5 - 2.0, 0.0, 8.0),
                &content,
            )
            .unwrap();
        }
    }

    // Step simulation 12 ticks (0.5s each = 6s) while players stand still -> observe rallying, flanking, zombie attacks
    let mut stalker_rallied = false;
    let mut player_took_damage = false;
    for _ in 0..12 {
        let content_guard = host.content.read().await;
        let mut w = host.world.write().await;
        w.step(0.5, &content_guard);
        if w.zombies
            .values()
            .any(|z| z.role == ZombieTacticalRole::Flanker && z.rallied)
        {
            stalker_rallied = true;
        }
        if w.players.values().any(|p| p.hp < p.max_hp) {
            player_took_damage = true;
        }
    }
    report.record(
        "ZOMBIE-AI",
        "Wave 1 tactical roles, SYNAPSE_NODE rally aura, and zombie attacks",
        wave_num == 1 && stalker_rallied && player_took_damage,
        format!("wave={wave_num}, stalker_rallied={stalker_rallied}, player_damaged={player_took_damage}"),
    );

    // [SIM-CLIENT] Test unauthorized Level-5 weapon attempt by Level-1 RookieKestrel
    let target_zid = {
        let w = host.world.read().await;
        w.zombies.values().next().unwrap().entity_id
    };
    let locked_fire = host
        .handle_client_message(
            accounts["RookieKestrel"],
            ClientMessage::FireIntent {
                weapon_id: "M24_MARKSMAN".into(),
                aim_dir: Vec3::new(0.0, 0.0, 1.0),
                target_entity_id: target_zid,
                claim_headshot: true,
                seq: 1,
                nonce: "demo-locked-1".into(),
            },
        )
        .await;
    report.record(
        "COMBAT",
        "Server rejects Level-5 weapon fired by Level-1 operator",
        matches!(locked_fire, Some(ServerMessage::Error { .. })),
        format!("{locked_fire:?}"),
    );

    // [SIM-CLIENT] Squad fights back with valid ballistic FireIntents
    let mut kills_validated = 0u64;
    let mut headshots_validated = 0u64;
    let mut shot_seq = 10u64;

    loop {
        let next_target = {
            let w = host.world.read().await;
            w.zombies.values().next().map(|z| (z.entity_id, z.position))
        };
        let Some((zid, zpos)) = next_target else {
            break;
        };
        {
            let mut w = host.world.write().await;
            w.sim_time_ms += 300;
            w.pending_spawn_queue.clear();
        }
        let shooter_name = if shot_seq % 2 == 0 {
            "RookieKestrel"
        } else {
            "ApexSoren"
        };
        let weapon = if shooter_name == "ApexSoren" {
            "M24_MARKSMAN"
        } else {
            "MK18_CARBINE"
        };
        let shooter_id = accounts[shooter_name];
        let shooter_pos = {
            let w = host.world.read().await;
            w.players[&shooter_id].position
        };
        let aim = zpos.sub(&shooter_pos).normalized();
        shot_seq += 1;

        if let Some(ServerMessage::CombatResult { hit, .. }) = host
            .handle_client_message(
                shooter_id,
                ClientMessage::FireIntent {
                    weapon_id: weapon.into(),
                    aim_dir: aim,
                    target_entity_id: zid,
                    claim_headshot: true,
                    seq: shot_seq,
                    nonce: format!("demo-shot-{shot_seq}"),
                },
            )
            .await
        {
            if hit.headshot {
                headshots_validated += 1;
            }
            if hit.killed {
                kills_validated += 1;
            }
        }
    }

    // Verify duplicate XP event_id cannot be credited twice in xp_ledger
    let dup_evt = Uuid::now_v7();
    let kestrel_id = accounts["RookieKestrel"];
    let kestrel_before = store.get_progression(kestrel_id).await.unwrap();
    let first_tx = store
        .record_xp_and_stats(
            dup_evt,
            kestrel_id,
            &host.server_id,
            XpSource::Objective,
            150,
            kestrel_before.level,
            1.0,
            1.0,
            &PlayerStats {
                objectives_completed: 1,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let replay_tx = store
        .record_xp_and_stats(
            dup_evt,
            kestrel_id,
            &host.server_id,
            XpSource::Objective,
            150,
            kestrel_before.level,
            1.0,
            1.0,
            &PlayerStats {
                objectives_completed: 1,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let kestrel_after = store.get_progression(kestrel_id).await.unwrap();

    // Anti-farming verification
    let mut last_factor = 1.0f32;
    for _ in 0..(cfg.gameplay.anti_farm_soft_cap_kills + 5) {
        let (_, _, f) = host.progression.calculate_kill_reward(
            accounts["FieldVance"],
            25,
            false,
            1.0,
            1.0,
            1.0,
        );
        last_factor = f;
    }

    report.record(
        "PROGRESSION",
        "Authoritative kills, headshots, XP, anti-farm & replay guard",
        kills_validated >= 6
            && headshots_validated >= 1
            && first_tx
            && !replay_tx
            && kestrel_after.total_xp == kestrel_before.total_xp + 150
            && last_factor < 1.0,
        format!(
            "kills={kills_validated}, headshots={headshots_validated}, kestrel_xp={}->{}, replay_blocked={}, anti_farm_factor={last_factor:.2}",
            kestrel_before.total_xp, kestrel_after.total_xp, !replay_tx
        ),
    );

    // Hive-Mind Adaptation Check: Wave 2 reacts to Wave 1 telemetry
    let (wave2, event2) = host.force_start_next_wave().await.unwrap();
    let snap2 = host.world.read().await.snapshot();
    let has_mutation = !snap2.active_mutations.is_empty();
    report.record(
        "HIVE-MIND",
        "Wave 2 adapts from live Wave 1 combat & camping telemetry",
        wave2 == 2 && has_mutation,
        format!(
            "wave={wave2}, event={:?}, active_mutations={:?}",
            event2, snap2.active_mutations
        ),
    );

    // Trigger stationary camping check explicitly across ticks until intermission completes and Wave 3 auto-starts with ADRENAL_BREACH
    for _ in 0..40 {
        let content_guard = host.content.read().await;
        let mut w = host.world.write().await;
        w.zombies.clear();
        w.pending_spawn_queue.clear();
        w.step(0.5, &content_guard);
        if w.wave_number >= 3 {
            break;
        }
    }
    let snap3 = host.world.read().await.snapshot();
    let wave3 = snap3.wave_number;
    let camping_adapted = snap3.active_mutations.iter().any(|m| m.contains("Adrenal"));
    report.record(
        "HIVE-MIND",
        "Stationary squad triggers ADRENAL_BREACH camping counter-mutation",
        wave3 == 3 && camping_adapted,
        format!("wave={wave3}, mutations={:?}", snap3.active_mutations),
    );

    // -------------------------------------------------------------------------
    // PHASE 5: FULL SERVER STOP, RESTART & PERSISTENCE VERIFICATION
    // -------------------------------------------------------------------------
    println!("\n--- PHASE 5: Server Restart & Persistent State Recovery ---");
    let pre_restart_nyx = host.build_player_card(nyx_id).await.unwrap();
    let nyx_token = tokens["HazmatNyx"].clone();
    let kestrel_pre_stats = store.get_progression(kestrel_id).await.unwrap();

    for (_, pid, _) in conn_channels {
        host.disconnect_player(pid).await;
    }
    let _ = host.shutdown_tx.send(true);
    drop(bridge);
    drop(host);
    drop(store);

    let store2 = Arc::new(SqliteStore::connect(&db_url, 4).await.unwrap());
    let host2 = GameServerHost::new(cfg.clone(), content.clone(), store2.clone()).unwrap();

    let (tx_stale, _rx_stale) = mpsc::channel::<ServerMessage>(4);
    let ephemeral_token_rejected = host2
        .authenticate_connection(&nyx_token, PROTOCOL_VERSION, tx_stale)
        .await
        .is_err();

    let (fresh_token, _) = host2
        .login_account("HazmatNyx", "Nyx#Pass2026")
        .await
        .unwrap();
    let (tx_re, _rx_re) = mpsc::channel::<ServerMessage>(16);
    let reconnect_res = host2
        .authenticate_connection(&fresh_token, PROTOCOL_VERSION, tx_re)
        .await;
    let post_restart_nyx = host2.build_player_card(nyx_id).await.unwrap();
    let kestrel_post_stats = store2.get_progression(kestrel_id).await.unwrap();
    let kestrel_punishments = store2.list_punishments(kestrel_id, 10).await.unwrap();
    let rank_audit = store2.list_rank_audit(nyx_id, 10).await.unwrap();

    report.record(
        "PERSISTENCE",
        "Account auth, ranks, synergies, XP, stats & audits survive full server restart",
        ephemeral_token_rejected
            && reconnect_res.is_ok()
            && post_restart_nyx.identity.player_ranks.len() == pre_restart_nyx.identity.player_ranks.len()
            && post_restart_nyx.identity.unlocked_synergies == pre_restart_nyx.identity.unlocked_synergies
            && kestrel_post_stats.total_xp == kestrel_pre_stats.total_xp
            && !kestrel_punishments.is_empty()
            && rank_audit.len() >= 2,
        format!(
            "ephemeral_key_rotated={ephemeral_token_rejected}, relogin_connect_ok={}, nyx_ranks={}, kestrel_xp={}, punishments={}, rank_audits={}",
            reconnect_res.is_ok(),
            post_restart_nyx.identity.player_ranks.len(),
            kestrel_post_stats.total_xp,
            kestrel_punishments.len(),
            rank_audit.len()
        ),
    );

    drop(host2);
    drop(store2);
    if auto_cleanup {
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_file(format!("{}-wal", db_path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", db_path.display()));
    }

    // -------------------------------------------------------------------------
    // FINAL REPORT
    // -------------------------------------------------------------------------
    let passed = report.passed_count();
    let failed = report.failed_count();
    println!("\n========================================================================");
    println!("  OPERATION: LAST CONTAMINATION — FINAL REPORT");
    println!("========================================================================");
    println!(
        "  Total Checks: {} | Passed: {} | Failed: {}",
        report.checks.len(),
        passed,
        failed
    );
    if failed == 0 {
        println!("  STATUS: ALL AUTHORITATIVE SERVER SYSTEMS VERIFIED");
        ExitCode::SUCCESS
    } else {
        for check in report.checks.iter().filter(|c| !c.passed) {
            println!(
                "  [FAILED] [{}] {}: {}",
                check.category, check.name, check.detail
            );
        }
        println!("  STATUS: FAILED ({failed} check(s) failed)");
        ExitCode::FAILURE
    }
}
