use axum::body::Body;
use axum::http::{Request, StatusCode};
use std::path::PathBuf;
use tokio::sync::mpsc;
use tower::ServiceExt;
use zs_commands::ServerControlBridge;
use zs_core::{ContentPack, DatabaseBackend, DatabaseConfig, ServerConfig, Vec3};
use zs_network::{build_router, ClientMessage, GameServerHost, ServerMessage, PROTOCOL_VERSION};
use zs_persistence::SqliteStore;

async fn setup_test_host() -> std::sync::Arc<GameServerHost> {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root_dir = manifest_dir.parent().unwrap().parent().unwrap();
    let content = ContentPack::load_from_dir(root_dir.join("config/content")).unwrap();

    let cfg = ServerConfig {
        database: DatabaseConfig {
            backend: DatabaseBackend::Sqlite,
            url: "sqlite::memory:".to_string(),
            max_connections: 1,
        },
        ..ServerConfig::default()
    };

    let store = std::sync::Arc::new(SqliteStore::connect("sqlite::memory:", 1).await.unwrap());
    let host = GameServerHost::new(cfg, content, store).unwrap();
    host.publish_heartbeat().await.unwrap();
    host
}

#[tokio::test]
async fn end_to_end_account_ranks_combat_and_moderation() {
    let host = setup_test_host().await;

    // 1. Register player & verify initial RECON-ASSET rank
    let (token, card) = host
        .register_account("VanguardEcho", "ContainMent#2026")
        .await
        .unwrap();
    assert_eq!(card.progression.stats.level, 1);
    assert_eq!(
        card.identity.primary_identity.as_ref().unwrap().rank_id,
        "RECON-ASSET"
    );

    // 2. Grant multiple simultaneous ranks via console command
    let res = host
        .run_console_command(
            "/rank grant VanguardEcho BIO-PATRON 24h global \"Logistics supporter\"",
        )
        .await
        .unwrap();
    assert!(res.ok);

    let res_vet_blocked = host
        .run_console_command("/rank grant VanguardEcho HAZMAT-VETERAN perm global \"Veteran\"")
        .await;
    assert!(res_vet_blocked.is_err());

    host.run_console_command("/xp setlevel VanguardEcho 26 --confirm")
        .await
        .unwrap();

    let res_vet = host
        .run_console_command("/rank grant VanguardEcho HAZMAT-VETERAN perm global \"Veteran\"")
        .await
        .unwrap();
    assert!(res_vet.ok);

    let updated_card = host.build_player_card(card.account_id).await.unwrap();
    assert_eq!(updated_card.identity.player_ranks.len(), 3);
    assert_eq!(
        updated_card.identity.unlocked_synergies,
        vec!["CONTAGION-SPECIALIST"]
    );

    // 3. Connect player to simulation and kill a zombie authoritatively
    let (tx, _rx) = mpsc::channel::<ServerMessage>(16);
    let (pid, auth_reply) = host
        .authenticate_connection(&token, PROTOCOL_VERSION, tx)
        .await
        .unwrap();
    assert!(matches!(auth_reply, ServerMessage::Authenticated { .. }));

    host.spawn_zombie("DRONE", 1).await.unwrap();
    let snap = host.world.read().await.snapshot();
    assert_eq!(snap.alive_zombies, 1);
    let zid = snap.zombies[0].entity_id;

    {
        let mut w = host.world.write().await;
        w.sim_time_ms = 5000;
    }

    let zpos = snap.zombies[0].position;
    let aim = zpos.normalized();

    // Level 1 player cannot fire Level 5 M24_MARKSMAN
    let (rookie_tok, _) = host
        .register_account("RookieLocked", "ContainMent#2026")
        .await
        .unwrap();
    let (rtx, _rrx) = mpsc::channel::<ServerMessage>(16);
    let (rookie_id, _) = host
        .authenticate_connection(&rookie_tok, PROTOCOL_VERSION, rtx)
        .await
        .unwrap();
    let locked_shot = host
        .handle_client_message(
            rookie_id,
            ClientMessage::FireIntent {
                weapon_id: "M24_MARKSMAN".into(),
                aim_dir: aim,
                target_entity_id: zid,
                claim_headshot: true,
                seq: 1,
                nonce: "locked-shot-001".into(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(locked_shot, ServerMessage::Error { .. }));

    // Fire unlocked MK18_CARBINE twice (advancing sim_time_ms past 110ms cooldown) to kill 85 HP Drone
    let hit1 = host
        .handle_client_message(
            pid,
            ClientMessage::FireIntent {
                weapon_id: "MK18_CARBINE".into(),
                aim_dir: aim,
                target_entity_id: zid,
                claim_headshot: true,
                seq: 2,
                nonce: "unique-shot-001".into(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(hit1, ServerMessage::CombatResult { .. }));

    {
        let mut w = host.world.write().await;
        w.sim_time_ms += 200;
    }

    let combat = host
        .handle_client_message(
            pid,
            ClientMessage::FireIntent {
                weapon_id: "MK18_CARBINE".into(),
                aim_dir: aim,
                target_entity_id: zid,
                claim_headshot: true,
                seq: 3,
                nonce: "unique-shot-002".into(),
            },
        )
        .await
        .unwrap();

    match combat {
        ServerMessage::CombatResult { hit, xp } => {
            assert!(hit.killed);
            assert!(hit.headshot);
            assert!(xp.unwrap().granted_xp > 0);
        }
        other => panic!("unexpected reply: {other:?}"),
    }

    // Replayed nonce must be rejected
    let replay = host
        .handle_client_message(
            pid,
            ClientMessage::FireIntent {
                weapon_id: "MK18_CARBINE".into(),
                aim_dir: aim,
                target_entity_id: zid,
                claim_headshot: true,
                seq: 4,
                nonce: "unique-shot-002".into(),
            },
        )
        .await
        .unwrap();
    assert!(matches!(replay, ServerMessage::Error { .. }));

    // 4. Disconnect & verify grace reconnect recovery
    host.disconnect_player(pid).await;
    let (tx2, _rx2) = mpsc::channel::<ServerMessage>(16);
    let (_, reconnect_reply) = host
        .authenticate_connection(&token, PROTOCOL_VERSION, tx2)
        .await
        .unwrap();
    match reconnect_reply {
        ServerMessage::Authenticated {
            resumed_session, ..
        } => assert!(resumed_session),
        _ => panic!("expected Authenticated"),
    }

    // 5. Tempban blocks subsequent login until unbanned
    host.run_console_command("/tempban VanguardEcho 1h \"test suspension\"")
        .await
        .unwrap();
    assert!(host
        .login_account("VanguardEcho", "ContainMent#2026")
        .await
        .is_err());
    host.run_console_command("/unban VanguardEcho \"appeal approved\"")
        .await
        .unwrap();
    assert!(host
        .login_account("VanguardEcho", "ContainMent#2026")
        .await
        .is_ok());

    // 6. Verify HTTP router health, metrics, and server discovery endpoints
    let router = build_router(host.clone());
    let health_resp = router
        .clone()
        .oneshot(
            Request::builder()
                .uri("/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(health_resp.status(), StatusCode::OK);

    let servers_resp = router
        .oneshot(
            Request::builder()
                .uri("/api/v1/servers")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(servers_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn movement_validation_rejects_teleport() {
    let host = setup_test_host().await;
    let (token, _) = host
        .register_account("RunnerBeta", "ContainMent#2026")
        .await
        .unwrap();
    let (tx, _rx) = mpsc::channel::<ServerMessage>(16);
    let (pid, _) = host
        .authenticate_connection(&token, PROTOCOL_VERSION, tx)
        .await
        .unwrap();

    host.handle_client_message(
        pid,
        ClientMessage::MoveIntent {
            pos: Vec3::new(500.0, 0.0, 500.0),
            aim_dir: Vec3::new(0.0, 0.0, 1.0),
            seq: 1,
        },
    )
    .await;

    let snap = host.world.read().await.snapshot();
    assert_eq!(snap.players[0].position.x, 0.0);
}
