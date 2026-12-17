use crate::host::GameServerHost;
use crate::protocol::{ClientMessage, ServerMessage};
use quinn::{Endpoint, ServerConfig as QuinnServerConfig};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use std::net::SocketAddr;
use std::sync::Arc;
use tokio::sync::mpsc;

/// Builds a self-signed QUIC server config using `rcgen` + `rustls` (ring crypto provider).
#[allow(deprecated)]
fn build_quic_server_config() -> anyhow::Result<QuinnServerConfig> {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".into(), "127.0.0.1".into()])?;
    let cert_der = CertificateDer::from(cert.cert);
    let key_der = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(cert.key_pair.serialize_der()));

    let mut tls_cfg = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_no_client_auth()
    .with_single_cert(vec![cert_der], key_der)?;
    tls_cfg.alpn_protocols = vec![b"aegis-zs/1".to_vec()];

    let quic_crypto = quinn::crypto::rustls::QuicServerConfig::try_from(tls_cfg)?;
    Ok(QuinnServerConfig::with_crypto(Arc::new(quic_crypto)))
}

/// Starts the authoritative QUIC multiplayer listener on `bind_addr`.
pub async fn spawn_quic_listener(
    bind_addr: SocketAddr,
    host: Arc<GameServerHost>,
) -> anyhow::Result<()> {
    let server_cfg = build_quic_server_config()?;
    let endpoint = Endpoint::server(server_cfg, bind_addr)?;
    tracing::info!(
        "QUIC multiplayer endpoint listening on {}",
        endpoint.local_addr()?
    );

    let mut shutdown_rx = host.shutdown_tx.subscribe();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        endpoint.close(0u32.into(), b"server shutdown");
                        break;
                    }
                }
                incoming = endpoint.accept() => {
                    let Some(connecting) = incoming else { break; };
                    let host_clone = host.clone();
                    tokio::spawn(async move {
                        if let Ok(conn) = connecting.await {
                            handle_quic_connection(conn, host_clone).await;
                        }
                    });
                }
            }
        }
    });

    Ok(())
}

async fn handle_quic_connection(conn: quinn::Connection, host: Arc<GameServerHost>) {
    let Ok((mut send, mut recv)) = conn.accept_bi().await else {
        return;
    };

    let Some(first_msg) = read_framed_msg(&mut recv).await else {
        return;
    };

    let (tx, mut rx) = mpsc::channel::<ServerMessage>(64);
    let account_id = match first_msg {
        ClientMessage::Authenticate {
            token,
            client_version,
        } => match host
            .authenticate_connection(&token, client_version, tx.clone())
            .await
        {
            Ok((id, reply)) => {
                if write_framed_msg(&mut send, &reply).await.is_err() {
                    host.disconnect_player(id).await;
                    return;
                }
                id
            }
            Err(e) => {
                let _ = write_framed_msg(
                    &mut send,
                    &ServerMessage::Error {
                        message: e.to_string(),
                    },
                )
                .await;
                return;
            }
        },
        _ => {
            let _ = write_framed_msg(
                &mut send,
                &ServerMessage::Error {
                    message: "first QUIC frame must be `authenticate`".into(),
                },
            )
            .await;
            return;
        }
    };

    let mut bcast_rx = host.broadcast_tx.subscribe();
    let conn_dgram = conn.clone();

    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                Some(msg) = rx.recv() => {
                    let kick = matches!(msg, ServerMessage::Kicked { .. });
                    if write_framed_msg(&mut send, &msg).await.is_err() || kick {
                        break;
                    }
                }
                Ok(bmsg) = bcast_rx.recv() => {
                    // Send high-frequency world snapshots as QUIC unreliable datagrams when possible
                    if let ServerMessage::WorldSnapshot(_) = &bmsg {
                        if let Ok(bytes) = serde_json::to_vec(&bmsg) {
                            let _ = conn_dgram.send_datagram(bytes.into());
                            continue;
                        }
                    }
                    if write_framed_msg(&mut send, &bmsg).await.is_err() {
                        break;
                    }
                }
                else => break,
            }
        }
    });

    while let Some(cmsg) = read_framed_msg(&mut recv).await {
        if let Some(reply) = host.handle_client_message(account_id, cmsg).await {
            if tx.send(reply).await.is_err() {
                break;
            }
        }
    }

    host.disconnect_player(account_id).await;
    writer.abort();
}

async fn read_framed_msg(recv: &mut quinn::RecvStream) -> Option<ClientMessage> {
    let mut len_buf = [0u8; 4];
    recv.read_exact(&mut len_buf).await.ok()?;
    let len = u32::from_be_bytes(len_buf) as usize;
    if len == 0 || len > 65_536 {
        return None;
    }
    let mut payload = vec![0u8; len];
    recv.read_exact(&mut payload).await.ok()?;
    serde_json::from_slice(&payload).ok()
}

async fn write_framed_msg(send: &mut quinn::SendStream, msg: &ServerMessage) -> anyhow::Result<()> {
    let payload = serde_json::to_vec(msg)?;
    let len = (payload.len() as u32).to_be_bytes();
    send.write_all(&len).await?;
    send.write_all(&payload).await?;
    Ok(())
}
