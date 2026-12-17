use crate::host::GameServerHost;
use crate::protocol::{ClientMessage, ServerMessage};
use axum::extract::ws::{Message, WebSocket};
use axum::extract::{Path, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::mpsc;
use zs_core::CoreError;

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

pub fn build_router(host: Arc<GameServerHost>) -> Router {
    Router::new()
        .route("/health", get(health_handler))
        .route("/metrics", get(metrics_handler))
        .route("/api/v1/servers", get(list_servers_handler))
        .route("/api/v1/auth/register", post(register_handler))
        .route("/api/v1/auth/login", post(login_handler))
        .route("/api/v1/players/{username}/card", get(player_card_handler))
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

async fn register_handler(
    State(host): State<Arc<GameServerHost>>,
    Json(body): Json<AuthPayload>,
) -> Response {
    if let Err(e) = host.check_rate_limit("auth_register", 1.0) {
        return core_err_to_response(e);
    }
    match host.register_account(&body.username, &body.password).await {
        Ok((token, card)) => (StatusCode::CREATED, Json(AuthResponse { token, card })).into_response(),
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
