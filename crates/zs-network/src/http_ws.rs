use crate::host::GameServerHost;
use crate::protocol::{ClientMessage, ServerMessage};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Utc;
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::mpsc;
use zs_commands::{CommandCaller, CommandSource, ServerControlBridge};
use zs_core::{AccountId, CoreError};
use zs_ranks::is_staff_restricted_permission;

#[derive(Deserialize)]
pub struct AuthPayload {
    pub username: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub card: zs_progression::PlayerCard,
}

#[derive(Deserialize)]
pub struct CommandPayload {
    pub command: String,
}

#[derive(Deserialize)]
pub struct EvaluateRankPayload {
    pub username: String,
    pub permission_node: String,
    pub server_id: Option<String>,
}

#[derive(Deserialize)]
pub struct PermissionPayload {
    pub permission: String,
}

#[derive(Serialize)]
pub struct ErrorBody {
    pub error: String,
}

fn core_err_to_response(err: CoreError) -> Response {
    let status = match err {
        CoreError::Validation(_) => StatusCode::BAD_REQUEST,
        CoreError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        CoreError::Forbidden(_) | CoreError::SecurityViolation(_) => StatusCode::FORBIDDEN,
        CoreError::NotFound(_) => StatusCode::NOT_FOUND,
        CoreError::Conflict(_) => StatusCode::CONFLICT,
        CoreError::RateLimited(_) => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(ErrorBody { error: err.to_string() })).into_response()
}

fn extract_bearer_token(headers: &HeaderMap) -> Option<&str> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    raw.strip_prefix("Bearer ")
        .or_else(|| raw.strip_prefix("bearer "))
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

async fn authenticate_bearer(
    host: &GameServerHost,
    headers: &HeaderMap,
) -> Result<(AccountId, String), Response> {
    let token = extract_bearer_token(headers).ok_or_else(|| {
        core_err_to_response(CoreError::Unauthorized(
            "missing Authorization Bearer token".into(),
        ))
    })?;
    host.verify_bearer_session(token)
        .await
        .map_err(core_err_to_response)
}

async fn require_permission(
    host: &GameServerHost,
    account_id: AccountId,
    permission: &str,
) -> Result<(), Response> {
    let assignments = host
        .store
        .list_player_ranks(account_id)
        .await
        .map_err(core_err_to_response)?;
    let ranks = host.ranks.read().await;
    if ranks.has_permission(&assignments, permission, Utc::now(), &host.server_id) {
        Ok(())
    } else {
        Err(core_err_to_response(CoreError::Forbidden(permission.to_string())))
    }
}

pub fn build_router(host: Arc<GameServerHost>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/metrics", get(metrics_handler))
        .route("/api/v1/servers", get(list_servers_handler))
        .route("/api/v1/catalog", get(catalog_handler))
        .route("/api/v1/world", get(world_handler))
        .route("/api/v1/auth/bootstrap-status", get(bootstrap_status_handler))
        .route("/api/v1/auth/bootstrap-overseer", post(bootstrap_overseer_handler))
        .route("/api/v1/auth/register", post(register_handler))
        .route("/api/v1/auth/login", post(login_handler))
        .route("/api/v1/auth/me", get(me_handler))
        .route("/api/v1/players/{username}/card", get(player_card_handler))
        .route("/api/v1/ranks/evaluate", post(evaluate_rank_handler))
        .route("/api/v1/admin/overview", get(admin_overview_handler))
        .route("/api/v1/admin/command", post(admin_command_handler))
        .route("/api/v1/admin/verify-staff", post(verify_staff_handler))
        .route("/api/v1/admin/verify-permission", post(verify_permission_handler))
        .route("/ws", get(ws_upgrade_handler))
        .with_state(host)
}

async fn health_handler(State(host): State<Arc<GameServerHost>>) -> impl IntoResponse {
    let snap = host.world.read().await.snapshot();
    let cfg = host.config.read().await;
    Json(serde_json::json!({
        "status": "ok",
        "server_id": cfg.server_id,
        "display_name": cfg.display_name,
        "mode": cfg.mode,
        "tick": snap.tick,
        "wave": snap.wave_number,
        "players": snap.players.len(),
        "zombies": snap.alive_zombies,
    }))
}

async fn metrics_handler(State(host): State<Arc<GameServerHost>>) -> impl IntoResponse {
    (
        StatusCode::OK,
        [("content-type", "text/plain; version=0.0.4")],
        host.metrics.render_prometheus(),
    )
}

async fn list_servers_handler(State(host): State<Arc<GameServerHost>>) -> Response {
    match host.store.list_server_instances().await {
        Ok(list) => Json(list).into_response(),
        Err(e) => core_err_to_response(e),
    }
}

async fn catalog_handler(State(host): State<Arc<GameServerHost>>) -> impl IntoResponse {
    let content = host.content.read().await;
    let mut zombies: Vec<_> = content.zombies.values().cloned().collect();
    zombies.sort_by_key(|z| z.min_wave);
    let mut weapons: Vec<_> = content.weapons.values().cloned().collect();
    weapons.sort_by_key(|w| w.unlock_level);

    Json(serde_json::json!({
        "ranks": content.ranks,
        "synergies": content.synergies,
        "zombies": zombies,
        "mutations": content.mutations,
        "weapons": weapons,
        "waves": content.waves,
    }))
}

async fn world_handler(State(host): State<Arc<GameServerHost>>) -> impl IntoResponse {
    let cfg = host.config.read().await;
    let world = host.world.read().await;
    let snapshot = world.snapshot();
    let dominant = world.hive.telemetry.dominant_damage_type();
    Json(serde_json::json!({
        "server_id": cfg.server_id,
        "display_name": cfg.display_name,
        "region": cfg.region,
        "mode": cfg.mode,
        "map_name": cfg.map_name,
        "tick_rate_hz": cfg.tick_rate_hz,
        "max_players": cfg.max_players,
        "global_xp_multiplier": cfg.gameplay.global_xp_multiplier,
        "snapshot": snapshot,
        "hive_telemetry": {
            "camping_index": world.hive.telemetry.camping_index,
            "dominant_damage": dominant,
            "damage_by_type": world.hive.telemetry.damage_by_type,
            "total_damage": world.hive.telemetry.total_damage,
            "precision_kills": world.hive.telemetry.precision_kills,
            "total_kills": world.hive.telemetry.total_kills,
            "squad_centroid": world.hive.telemetry.squad_centroid,
            "rally_points": world.hive.rally_points,
            "last_alert_message": world.hive.last_alert_message,
        }
    }))
}

async fn bootstrap_status_handler(State(host): State<Arc<GameServerHost>>) -> Response {
    match host.store.has_active_global_staff_role("OVERSEER").await {
        Ok(has_overseer) => Json(serde_json::json!({
            "has_overseer": has_overseer,
            "server_id": host.server_id,
            "display_name": host.display_name,
        }))
        .into_response(),
        Err(e) => core_err_to_response(e),
    }
}

async fn bootstrap_overseer_handler(
    State(host): State<Arc<GameServerHost>>,
    Json(body): Json<AuthPayload>,
) -> Response {
    if let Err(e) = host.check_rate_limit("auth_bootstrap", 1.0) {
        return core_err_to_response(e);
    }
    if body.password.len() < 8 {
        return core_err_to_response(CoreError::Validation(
            "password must be at least 8 characters".into(),
        ));
    }
    match host
        .register_overseer_bootstrap(&body.username, &body.password)
        .await
    {
        Ok((token, card)) => {
            (StatusCode::CREATED, Json(AuthResponse { token, card })).into_response()
        }
        Err(e) => core_err_to_response(e),
    }
}

async fn register_handler(
    State(host): State<Arc<GameServerHost>>,
    Json(body): Json<AuthPayload>,
) -> Response {
    if let Err(e) = host.check_rate_limit("auth_register", 1.0) {
        return core_err_to_response(e);
    }
    match host.register_account(&body.username, &body.password).await {
        Ok((token, card)) => {
            (StatusCode::CREATED, Json(AuthResponse { token, card })).into_response()
        }
        Err(e) => core_err_to_response(e),
    }
}

async fn login_handler(
    State(host): State<Arc<GameServerHost>>,
    Json(body): Json<AuthPayload>,
) -> Response {
    if let Err(e) = host.check_rate_limit("auth_login", 1.0) {
        return core_err_to_response(e);
    }
    match host.login_account(&body.username, &body.password).await {
        Ok((token, card)) => Json(AuthResponse { token, card }).into_response(),
        Err(e) => core_err_to_response(e),
    }
}

async fn me_handler(State(host): State<Arc<GameServerHost>>, headers: HeaderMap) -> Response {
    let (account_id, _) = match authenticate_bearer(&host, &headers).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    match host.build_player_card(account_id).await {
        Ok(card) => {
            let assignments = match host.store.list_player_ranks(account_id).await {
                Ok(assignments) => assignments,
                Err(e) => return core_err_to_response(e),
            };
            let reg = host.ranks.read().await;
            let staff_priority =
                reg.highest_staff_priority(&assignments, Utc::now(), &host.server_id);
            Json(serde_json::json!({
                "card": card,
                "is_staff": staff_priority.is_some(),
                "staff_priority": staff_priority,
            }))
            .into_response()
        }
        Err(e) => core_err_to_response(e),
    }
}

async fn player_card_handler(
    State(host): State<Arc<GameServerHost>>,
    Path(username): Path<String>,
) -> Response {
    match host.store.get_account_by_username(&username).await {
        Ok(Some(acct)) => match host.build_player_card(acct.id).await {
            Ok(card) => Json(card).into_response(),
            Err(e) => core_err_to_response(e),
        },
        Ok(None) => core_err_to_response(CoreError::NotFound("player not found".into())),
        Err(e) => core_err_to_response(e),
    }
}

async fn evaluate_rank_handler(
    State(host): State<Arc<GameServerHost>>,
    headers: HeaderMap,
    Json(body): Json<EvaluateRankPayload>,
) -> Response {
    let (actor_id, _) = match authenticate_bearer(&host, &headers).await {
        Ok(identity) => identity,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_permission(&host, actor_id, "mod.inspect").await {
        return resp;
    }
    let acct = match host.store.get_account_by_username(&body.username).await {
        Ok(Some(a)) => a,
        Ok(None) => {
            return core_err_to_response(CoreError::NotFound(format!(
                "operator `{}` not found",
                body.username
            )))
        }
        Err(e) => return core_err_to_response(e),
    };
    let assignments = match host.store.list_player_ranks(acct.id).await {
        Ok(a) => a,
        Err(e) => return core_err_to_response(e),
    };
    let target_server = body.server_id.as_deref().unwrap_or(&host.server_id);
    let now = Utc::now();
    let reg = host.ranks.read().await;
    let allowed = reg.has_permission(&assignments, &body.permission_node, now, target_server);
    let active_ranks: Vec<String> = reg
        .expand_active_ranks(&assignments, now, target_server)
        .into_iter()
        .map(|r| r.id.clone())
        .collect();
    let staff_restricted = is_staff_restricted_permission(&body.permission_node);

    Json(serde_json::json!({
        "username": acct.username,
        "server_id": target_server,
        "permission_node": body.permission_node,
        "allowed": allowed,
        "staff_restricted": staff_restricted,
        "active_ranks": active_ranks,
    }))
    .into_response()
}

async fn admin_overview_handler(
    State(host): State<Arc<GameServerHost>>,
    headers: HeaderMap,
) -> Response {
    let (actor_id, _) = match authenticate_bearer(&host, &headers).await {
        Ok(identity) => identity,
        Err(resp) => return resp,
    };
    if let Err(resp) = require_permission(&host, actor_id, "mod.inspect").await {
        return resp;
    }
    let accounts = match host.store.list_accounts(100).await {
        Ok(a) => a,
        Err(e) => return core_err_to_response(e),
    };
    let mut players = Vec::with_capacity(accounts.len());
    for acct in accounts {
        let card = match host.build_player_card(acct.id).await {
            Ok(card) => card,
            Err(e) => return core_err_to_response(e),
        };
        let punishments = match host.store.list_punishments(acct.id, 10).await {
            Ok(rows) => rows,
            Err(e) => return core_err_to_response(e),
        };
        let assignments = match host.store.list_player_ranks(acct.id).await {
            Ok(rows) => rows,
            Err(e) => return core_err_to_response(e),
        };
        players.push(serde_json::json!({
            "card": card,
            "assignments": assignments,
            "punishments": punishments,
            "last_seen_at": acct.last_seen_at,
            "created_at": acct.created_at,
        }));
    }
    let command_audits = match host.store.list_recent_command_audits(40).await {
        Ok(rows) => rows,
        Err(e) => return core_err_to_response(e),
    };
    let servers = match host.store.list_server_instances().await {
        Ok(rows) => rows,
        Err(e) => return core_err_to_response(e),
    };

    Json(serde_json::json!({
        "players": players,
        "command_audits": command_audits,
        "servers": servers,
    }))
    .into_response()
}

async fn admin_command_handler(
    State(host): State<Arc<GameServerHost>>,
    headers: HeaderMap,
    Json(body): Json<CommandPayload>,
) -> Response {
    let (account_id, username) = match authenticate_bearer(&host, &headers).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let caller = CommandCaller {
        account_id: Some(account_id),
        label: username,
        source: CommandSource::AdminApi,
    };
    let bridge: Arc<dyn ServerControlBridge> = host.clone();
    match host
        .commands
        .dispatch(
            &caller,
            &body.command,
            host.store.clone(),
            host.ranks.clone(),
            host.progression.clone(),
            bridge,
        )
        .await
    {
        Ok(output) => Json(output).into_response(),
        Err(e) => core_err_to_response(e),
    }
}

async fn verify_staff_handler(
    State(host): State<Arc<GameServerHost>>,
    headers: HeaderMap,
) -> Response {
    let (account_id, username) = match authenticate_bearer(&host, &headers).await {
        Ok(v) => v,
        Err(resp) => return resp,
    };
    let assignments = match host.store.list_player_ranks(account_id).await {
        Ok(assignments) => assignments,
        Err(e) => return core_err_to_response(e),
    };
    let reg = host.ranks.read().await;
    let prio = reg.highest_staff_priority(&assignments, Utc::now(), &host.server_id);
    if let Some(p) = prio {
        Json(serde_json::json!({
            "authorized": true,
            "username": username,
            "staff_priority": p,
        }))
        .into_response()
    } else {
        core_err_to_response(CoreError::Forbidden(
            "staff authority role required".into(),
        ))
    }
}

async fn verify_permission_handler(
    State(host): State<Arc<GameServerHost>>,
    headers: HeaderMap,
    Json(body): Json<PermissionPayload>,
) -> Response {
    let (account_id, username) = match authenticate_bearer(&host, &headers).await {
        Ok(identity) => identity,
        Err(resp) => return resp,
    };
    if body.permission.trim().is_empty() || body.permission.len() > 160 {
        return core_err_to_response(CoreError::Validation("permission node must be 1..=160 characters".into()));
    }
    match require_permission(&host, account_id, &body.permission).await {
        Ok(()) => Json(serde_json::json!({
            "authorized": true,
            "username": username,
            "permission": body.permission,
        })).into_response(),
        Err(resp) => resp,
    }
}

async fn ws_upgrade_handler(
    ws: WebSocketUpgrade,
    State(host): State<Arc<GameServerHost>>,
) -> Response {
    ws.on_upgrade(move |socket| handle_ws_connection(socket, host))
}

async fn handle_ws_connection(socket: WebSocket, host: Arc<GameServerHost>) {
    let (mut ws_sender, mut ws_receiver) = socket.split();
    let (tx, mut rx) = mpsc::channel::<ServerMessage>(64);
    let mut bcast_rx = host.broadcast_tx.subscribe();

    // Wait for initial Authenticate message
    let account_id = match ws_receiver.next().await {
        Some(Ok(Message::Text(txt))) => match serde_json::from_str::<ClientMessage>(&txt) {
            Ok(ClientMessage::Authenticate {
                token,
                client_version,
            }) => match host
                .authenticate_connection(&token, client_version, tx.clone())
                .await
            {
                Ok((id, reply)) => {
                    let json = serde_json::to_string(&reply).unwrap_or_default();
                    if ws_sender.send(Message::Text(json.into())).await.is_err() {
                        host.disconnect_player(id).await;
                        return;
                    }
                    id
                }
                Err(e) => {
                    let err = serde_json::to_string(&ServerMessage::Error {
                        message: e.to_string(),
                    })
                    .unwrap_or_default();
                    let _ = ws_sender.send(Message::Text(err.into())).await;
                    return;
                }
            },
            _ => {
                let err = serde_json::to_string(&ServerMessage::Error {
                    message: "first frame must be `authenticate`".into(),
                })
                .unwrap_or_default();
                let _ = ws_sender.send(Message::Text(err.into())).await;
                return;
            }
        },
        _ => return,
    };

    let writer_task = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(msg) = rx.recv() => {
                    let kick = matches!(msg, ServerMessage::Kicked { .. });
                    let json = serde_json::to_string(&msg).unwrap_or_default();
                    if ws_sender.send(Message::Text(json.into())).await.is_err() || kick {
                        break;
                    }
                }
                Ok(bmsg) = bcast_rx.recv() => {
                    let json = serde_json::to_string(&bmsg).unwrap_or_default();
                    if ws_sender.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    });

    while let Some(Ok(frame)) = ws_receiver.next().await {
        match frame {
            Message::Text(txt) => {
                if let Ok(cmsg) = serde_json::from_str::<ClientMessage>(&txt) {
                    if let Some(reply) = host.handle_client_message(account_id, cmsg).await {
                        if tx.send(reply).await.is_err() {
                            break;
                        }
                    }
                }
            }
            Message::Close(_) => break,
            _ => {}
        }
    }

    host.disconnect_player(account_id).await;
    writer_task.abort();
}
