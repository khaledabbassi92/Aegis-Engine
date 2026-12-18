use crate::protocol::{ClientMessage, ServerMessage, PROTOCOL_VERSION};
use async_trait::async_trait;
use chrono::Utc;
use prometheus::{Encoder, IntCounter, IntGauge, Registry, TextEncoder};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{broadcast, mpsc, watch, RwLock};
use uuid::Uuid;
use zs_commands::runtime::OnlinePlayerSummary;
use zs_commands::{
    register_builtin_commands, CommandCaller, CommandEngine, CommandSource, ServerControlBridge,
};
use zs_core::security::{validate_new_username, validate_password_len, MAX_PASSWORD_LEN};
use zs_core::{
    AccountId, ContentPack, CoreError, CoreResult, DifficultyPreset, NonceReplayGuard,
    ServerConfig, TokenBucket, Vec3,
};
use zs_persistence::{
    hash_password, sha256_hex, verify_password, BootstrapState, PlatformStore, PunishmentType,
    ServerInstanceRecord, TokenAuthority,
};
use zs_progression::{PlayerCard, PlayerStats, ProgressionEngine, XpSource};
use zs_ranks::RankRegistry;
use zs_zombie::{FireIntent, ZombieWorld};

impl Default for ServerMetrics {
    fn default() -> Self {
        Self::new()
    }
}

pub struct ServerMetrics {
    pub registry: Registry,
    pub active_players: IntGauge,
    pub active_zombies: IntGauge,
    pub current_wave: IntGauge,
    pub ticks_total: IntCounter,
    pub combat_kills_total: IntCounter,
}

impl ServerMetrics {
    pub fn new() -> Self {
        let registry = Registry::new();
        let active_players =
            IntGauge::new("aegis_active_players", "Currently connected operators").unwrap();
        let active_zombies =
            IntGauge::new("aegis_active_zombies", "Currently active zombie entities").unwrap();
        let current_wave = IntGauge::new("aegis_current_wave", "Current wave number").unwrap();
        let ticks_total = IntCounter::new("aegis_ticks_total", "Total simulation ticks").unwrap();
        let combat_kills_total =
            IntCounter::new("aegis_combat_kills_total", "Total zombie kills validated").unwrap();

        let _ = registry.register(Box::new(active_players.clone()));
        let _ = registry.register(Box::new(active_zombies.clone()));
        let _ = registry.register(Box::new(current_wave.clone()));
        let _ = registry.register(Box::new(ticks_total.clone()));
        let _ = registry.register(Box::new(combat_kills_total.clone()));

        Self {
            registry,
            active_players,
            active_zombies,
            current_wave,
            ticks_total,
            combat_kills_total,
        }
    }

    pub fn render_prometheus(&self) -> String {
        let encoder = TextEncoder::new();
        let families = self.registry.gather();
        let mut buf = Vec::new();
        let _ = encoder.encode(&families, &mut buf);
        String::from_utf8_lossy(&buf).to_string()
    }
}

#[derive(Clone)]
pub struct ConnectedSession {
    pub account_id: AccountId,
    pub username: String,
    pub primary_tag: Option<String>,
    pub staff_tag: Option<String>,
    pub connected_at: Instant,
    pub tx: mpsc::Sender<ServerMessage>,
}

#[derive(Clone)]
struct GraceRecoveryEntry {
    disconnected_at: Instant,
    position: Vec3,
    hp: f32,
}

/// Rank granted by the one-time web bootstrap claim.
pub const BOOTSTRAP_RANK_ID: &str = "OVERSEER";
/// Rank every new account starts with.
const DEFAULT_RANK_ID: &str = "RECON-ASSET";
/// Concurrent Argon2 operations allowed. Hashing is deliberately expensive; bounding it keeps a
/// flood of auth requests from starving the simulation and network tasks.
const MAX_CONCURRENT_PASSWORD_OPS: usize = 4;

pub struct GameServerHost {
    pub server_id: String,
    pub display_name: String,
    pub config: RwLock<ServerConfig>,
    pub content: RwLock<ContentPack>,
    pub store: Arc<dyn PlatformStore>,
    pub tokens: TokenAuthority,
    pub ranks: Arc<RwLock<RankRegistry>>,
    pub progression: Arc<ProgressionEngine>,
    pub commands: CommandEngine,
    pub world: RwLock<ZombieWorld>,
    pub sessions: RwLock<HashMap<AccountId, ConnectedSession>>,
    grace_cache: Mutex<HashMap<AccountId, GraceRecoveryEntry>>,
    rate_limiter: Mutex<TokenBucket>,
    /// Strict per-key limiter for credential attempts (burst 8, then one per 2 seconds).
    auth_limiter: Mutex<TokenBucket>,
    password_slots: tokio::sync::Semaphore,
    /// Valid hash of a throwaway password, verified against when the username does not exist so
    /// that unknown-user and wrong-password logins take the same time.
    dummy_password_hash: String,
    nonce_guard: Mutex<NonceReplayGuard>,
    pub broadcast_tx: broadcast::Sender<ServerMessage>,
    pub shutdown_tx: watch::Sender<bool>,
    pub metrics: ServerMetrics,
}

impl GameServerHost {
    pub fn new(
        config: ServerConfig,
        content: ContentPack,
        store: Arc<dyn PlatformStore>,
    ) -> CoreResult<Arc<Self>> {
        let ranks = Arc::new(RwLock::new(RankRegistry::from_definitions(
            content.ranks.clone(),
            content.synergies.clone(),
        )?));
        let progression = Arc::new(ProgressionEngine::from_config(&config.gameplay));
        let tokens = TokenAuthority::from_env_or_random(&config.network.token_secret_env);

        let mut commands = CommandEngine::new();
        register_builtin_commands(&mut commands);

        let world = ZombieWorld::new(
            config.gameplay.difficulty,
            config.gameplay.intermission_secs,
            config.gameplay.enable_hive_mind_adaptation,
        );

        let rate_limiter = TokenBucket::new(
            config.network.rate_limit_per_sec,
            config.network.rate_limit_burst,
        );
        let nonce_guard = NonceReplayGuard::new(4096, Duration::from_secs(120));
        let (broadcast_tx, _) = broadcast::channel(512);
        let (shutdown_tx, _) = watch::channel(false);

        let server_id = config.server_id.clone();
        let display_name = config.display_name.clone();
        Ok(Arc::new(Self {
            server_id,
            display_name,
            config: RwLock::new(config),
            content: RwLock::new(content),
            store,
            tokens,
            ranks,
            progression,
            commands,
            world: RwLock::new(world),
            sessions: RwLock::new(HashMap::new()),
            grace_cache: Mutex::new(HashMap::new()),
            rate_limiter: Mutex::new(rate_limiter),
            auth_limiter: Mutex::new(TokenBucket::new(0.5, 8.0)),
            password_slots: tokio::sync::Semaphore::new(MAX_CONCURRENT_PASSWORD_OPS),
            dummy_password_hash: hash_password("timing-equalizer-not-a-real-password")?,
            nonce_guard: Mutex::new(nonce_guard),
            broadcast_tx,
            shutdown_tx,
            metrics: ServerMetrics::new(),
        }))
    }

    pub fn check_rate_limit(&self, key: &str, cost: f64) -> CoreResult<()> {
        self.rate_limiter
            .lock()
            .expect("rate_limiter")
            .check(key, cost)
            .map_err(CoreError::RateLimited)
    }

    /// Applies the strict credential-attempt limiter to `key` (e.g. `login:alice`).
    fn check_auth_attempt(&self, key: &str) -> CoreResult<()> {
        let key: String = key.chars().take(80).collect();
        self.auth_limiter
            .lock()
            .expect("auth_limiter")
            .check(&key, 1.0)
            .map_err(CoreError::RateLimited)
    }

    async fn password_slot(&self) -> CoreResult<tokio::sync::SemaphorePermit<'_>> {
        match tokio::time::timeout(Duration::from_secs(5), self.password_slots.acquire()).await {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) => Err(CoreError::Internal("password worker pool closed".into())),
            Err(_) => Err(CoreError::RateLimited(1000)),
        }
    }

    /// Argon2 hashing on the blocking pool, bounded by `password_slots`.
    async fn hash_password_blocking(&self, password: &str) -> CoreResult<String> {
        let _slot = self.password_slot().await?;
        let pw = password.to_string();
        tokio::task::spawn_blocking(move || hash_password(&pw))
            .await
            .map_err(|e| CoreError::Internal(format!("password hashing task failed: {e}")))?
    }

    async fn verify_password_blocking(&self, password: &str, hash: &str) -> CoreResult<bool> {
        let _slot = self.password_slot().await?;
        let (pw, hash) = (password.to_string(), hash.to_string());
        tokio::task::spawn_blocking(move || verify_password(&pw, &hash))
            .await
            .map_err(|e| CoreError::Internal(format!("password verify task failed: {e}")))
    }

    pub async fn register_account(
        &self,
        username: &str,
        password: &str,
    ) -> CoreResult<(String, PlayerCard)> {
        let username = validate_new_username(username)?;
        validate_password_len(password)?;
        let pw_hash = self.hash_password_blocking(password).await?;
        let acct = self
            .store
            .create_account(&username, &pw_hash, DEFAULT_RANK_ID)
            .await?;
        self.issue_login_session(acct.id, &acct.username).await
    }

    /// State of the one-time web bootstrap, as seen by the store.
    pub async fn bootstrap_state(&self) -> CoreResult<BootstrapState> {
        self.store.bootstrap_state(BOOTSTRAP_RANK_ID).await
    }

    /// Claims the initial OVERSEER account.
    ///
    /// This is a *bootstrap* of in-game authority, not a web privilege: the resulting account is
    /// authorized exclusively through its OVERSEER rank assignment like any other staff account.
    /// The claim is atomic (see `PlatformStore::claim_initial_overseer`) and one-time: after it,
    /// further OVERSEER grants require an existing authorized actor or the server console.
    pub async fn register_overseer_bootstrap(
        &self,
        username: &str,
        password: &str,
    ) -> CoreResult<(String, PlayerCard)> {
        const CLOSED: &str = "initial OVERSEER account has already been claimed";
        let username = validate_new_username(username)?;
        validate_password_len(password)?;
        if self.ranks.read().await.get(BOOTSTRAP_RANK_ID).is_none() {
            return Err(CoreError::Config(format!(
                "rank `{BOOTSTRAP_RANK_ID}` is not defined in the loaded content"
            )));
        }
        // Cheap early exit before spending an Argon2 hash on a closed endpoint.
        if !self.bootstrap_state().await?.is_open() {
            return Err(CoreError::Forbidden(CLOSED.into()));
        }
        let pw_hash = self.hash_password_blocking(password).await?;
        let acct = match self
            .store
            .claim_initial_overseer(&username, &pw_hash, DEFAULT_RANK_ID, BOOTSTRAP_RANK_ID)
            .await
        {
            Ok(a) => a,
            // Lost a race with another claimant: report it the same way as the early exit.
            Err(CoreError::Conflict(m)) if !self.bootstrap_state().await?.is_open() => {
                return Err(CoreError::Forbidden(m));
            }
            Err(e) => return Err(e),
        };
        tracing::warn!(
            target: "audit",
            account = %acct.id,
            username = %acct.username,
            "initial {BOOTSTRAP_RANK_ID} account claimed via web bootstrap; the endpoint is now closed"
        );
        self.issue_login_session(acct.id, &acct.username).await
    }

    /// Fails with `Forbidden(node)` unless the account holds `node` on this server right now.
    pub async fn require_permission(&self, account_id: AccountId, node: &str) -> CoreResult<()> {
        let assignments = self.store.list_player_ranks(account_id).await?;
        let allowed =
            self.ranks
                .read()
                .await
                .has_permission(&assignments, node, Utc::now(), &self.server_id);
        if allowed {
            Ok(())
        } else {
            Err(CoreError::Forbidden(node.to_string()))
        }
    }

    pub async fn verify_bearer_session(&self, token: &str) -> CoreResult<(AccountId, String)> {
        let claims = self.tokens.verify_session_token(token)?;
        let token_hash = sha256_hex(token);
        let valid_acct = self.store.is_session_valid(&token_hash, Utc::now()).await?;
        if valid_acct != Some(claims.account_id) {
            return Err(CoreError::Unauthorized("session revoked or expired".into()));
        }
        let acct = self
            .store
            .get_account_by_id(claims.account_id)
            .await?
            .ok_or_else(|| CoreError::Unauthorized("account not found".into()))?;
        if acct.is_disabled {
            return Err(CoreError::Forbidden("account disabled".into()));
        }
        Ok((acct.id, acct.username))
    }

    pub async fn login_account(
        &self,
        username: &str,
        password: &str,
    ) -> CoreResult<(String, PlayerCard)> {
        let invalid = || CoreError::Unauthorized("invalid credentials".into());
        self.check_auth_attempt(&format!("login:{}", username.trim().to_ascii_lowercase()))?;
        if password.len() > MAX_PASSWORD_LEN {
            return Err(invalid());
        }

        let found = self.store.get_account_by_username(username).await?;
        // Always perform one verification, against a dummy hash for unknown users, so response
        // time does not reveal which usernames exist.
        let hash = found
            .as_ref()
            .map(|a| a.password_hash.as_str())
            .unwrap_or(self.dummy_password_hash.as_str());
        let password_ok = self.verify_password_blocking(password, hash).await?;
        let acct = match found {
            Some(a) if password_ok && !a.is_disabled => a,
            _ => return Err(invalid()),
        };

        let server_id = self.config.read().await.server_id.clone();
        self.ensure_not_banned(acct.id, &server_id).await?;
        self.store.touch_last_seen(acct.id, Utc::now()).await?;

        self.issue_login_session(acct.id, &acct.username).await
    }

    async fn issue_login_session(
        &self,
        account_id: AccountId,
        username: &str,
    ) -> CoreResult<(String, PlayerCard)> {
        let (server_id, ttl_secs) = {
            let cfg = self.config.read().await;
            (cfg.server_id.clone(), cfg.network.session_ttl_secs)
        };
        let session_id = Uuid::now_v7();
        let (token, expires_at) = self
            .tokens
            .issue_session_token(session_id, account_id, username, ttl_secs)?;
        let token_hash = sha256_hex(&token);
        self.store
            .create_session(
                session_id,
                account_id,
                &token_hash,
                Some(&server_id),
                expires_at,
            )
            .await?;

        let card = self.build_player_card(account_id).await?;
        Ok((token, card))
    }

    pub async fn ensure_not_banned(
        &self,
        account_id: AccountId,
        server_id: &str,
    ) -> CoreResult<()> {
        let punishments = self.store.list_punishments(account_id, 50).await?;
        let now = Utc::now();
        for p in punishments {
            if matches!(
                p.punishment_type,
                PunishmentType::PermBan | PunishmentType::TempBan
            ) && p.is_active_at(now, server_id)
            {
                return Err(CoreError::Forbidden(format!(
                    "banned: {} (expires={:?})",
                    p.reason, p.expires_at
                )));
            }
        }
        Ok(())
    }

    pub async fn is_muted(
        &self,
        account_id: AccountId,
        server_id: &str,
    ) -> CoreResult<Option<String>> {
        let punishments = self.store.list_punishments(account_id, 30).await?;
        let now = Utc::now();
        for p in punishments {
            if p.punishment_type == PunishmentType::Mute && p.is_active_at(now, server_id) {
                return Ok(Some(p.reason));
            }
        }
        Ok(None)
    }

    pub async fn build_player_card(&self, account_id: AccountId) -> CoreResult<PlayerCard> {
        let acct = self
            .store
            .get_account_by_id(account_id)
            .await?
            .ok_or_else(|| CoreError::NotFound("account not found".into()))?;
        let profile = self
            .store
            .get_profile(account_id)
            .await?
            .ok_or_else(|| CoreError::NotFound("profile not found".into()))?;
        let assignments = self.store.list_player_ranks(account_id).await?;
        let stats = self.store.get_progression(account_id).await?;
        let inventory = self.store.get_inventory(account_id).await?;
        let server_id = self.config.read().await.server_id.clone();

        let reg = self.ranks.read().await;
        let identity = reg.effective_identity(account_id, &assignments, Utc::now(), &server_id);
        let progression = self.progression.snapshot(&stats);

        Ok(PlayerCard {
            account_id,
            username: acct.username,
            display_name: profile.display_name,
            bio: profile.bio,
            identity,
            progression,
            inventory,
        })
    }

    pub async fn authenticate_connection(
        &self,
        token: &str,
        client_version: u16,
        tx: mpsc::Sender<ServerMessage>,
    ) -> CoreResult<(AccountId, ServerMessage)> {
        if client_version != PROTOCOL_VERSION {
            return Err(CoreError::Validation(format!(
                "protocol mismatch: server={PROTOCOL_VERSION}, client={client_version}"
            )));
        }
        let claims = self.tokens.verify_session_token(token)?;
        let token_hash = sha256_hex(token);
        let valid_acct = self.store.is_session_valid(&token_hash, Utc::now()).await?;
        if valid_acct != Some(claims.account_id) {
            return Err(CoreError::Unauthorized("session revoked or unknown".into()));
        }

        let (server_id, tick_rate_hz, max_players, grace_secs) = {
            let cfg = self.config.read().await;
            (
                cfg.server_id.clone(),
                cfg.tick_rate_hz,
                cfg.max_players,
                cfg.reconnect_grace_secs,
            )
        };

        self.ensure_not_banned(claims.account_id, &server_id)
            .await?;

        {
            let sessions = self.sessions.read().await;
            if sessions.len() >= max_players && !sessions.contains_key(&claims.account_id) {
                return Err(CoreError::RateLimited(5000));
            }
        }

        let card = self.build_player_card(claims.account_id).await?;
        let primary_tag = card
            .identity
            .primary_identity
            .as_ref()
            .map(|b| b.short_tag.clone());
        let staff_tag = card
            .identity
            .staff_roles
            .first()
            .map(|b| b.short_tag.clone());

        let recovered = {
            let mut grace = self.grace_cache.lock().expect("grace cache");
            grace
                .remove(&claims.account_id)
                .filter(|entry| entry.disconnected_at.elapsed() <= Duration::from_secs(grace_secs))
        };
        let resumed = recovered.is_some();

        {
            let mut world = self.world.write().await;
            world.upsert_player(
                claims.account_id,
                card.username.clone(),
                card.progression.stats.level,
            );
            if let Some(entry) = recovered {
                if let Some(p) = world.players.get_mut(&claims.account_id) {
                    p.position = entry.position;
                    p.hp = p.max_hp.min(entry.hp.max(25.0));
                }
            }
        }

        {
            let mut sessions = self.sessions.write().await;
            sessions.insert(
                claims.account_id,
                ConnectedSession {
                    account_id: claims.account_id,
                    username: card.username.clone(),
                    primary_tag,
                    staff_tag,
                    connected_at: Instant::now(),
                    tx,
                },
            );
            self.metrics.active_players.set(sessions.len() as i64);
        }

        Ok((
            claims.account_id,
            ServerMessage::Authenticated {
                card,
                server_id,
                tick_rate_hz,
                resumed_session: resumed,
            },
        ))
    }

    pub async fn disconnect_player(&self, account_id: AccountId) {
        let session = self.sessions.write().await.remove(&account_id);
        let playtime = session
            .map(|s| s.connected_at.elapsed().as_secs())
            .unwrap_or(0);

        let pos_hp = {
            let mut world = self.world.write().await;
            let info = world.players.get(&account_id).map(|p| (p.position, p.hp));
            world.remove_player(account_id);
            info
        };

        if let Some((position, hp)) = pos_hp {
            self.grace_cache.lock().expect("grace cache").insert(
                account_id,
                GraceRecoveryEntry {
                    disconnected_at: Instant::now(),
                    position,
                    hp,
                },
            );
        }

        if playtime > 0 {
            let server_id = self.config.read().await.server_id.clone();
            let delta = PlayerStats {
                playtime_secs: playtime,
                ..Default::default()
            };
            if let Ok(stats) = self.store.get_progression(account_id).await {
                let _ = self
                    .store
                    .record_xp_and_stats(
                        Uuid::now_v7(),
                        account_id,
                        &server_id,
                        XpSource::Objective,
                        0,
                        stats.level,
                        1.0,
                        1.0,
                        &delta,
                    )
                    .await;
            }
        }

        let len = self.sessions.read().await.len();
        self.metrics.active_players.set(len as i64);
    }

    pub async fn handle_client_message(
        self: &Arc<Self>,
        account_id: AccountId,
        msg: ClientMessage,
    ) -> Option<ServerMessage> {
        if let Err(e) = self.check_rate_limit(&account_id.to_string(), 1.0) {
            return Some(ServerMessage::Error {
                message: e.to_string(),
            });
        }

        match msg {
            ClientMessage::Ping { ts_ms } => Some(ServerMessage::Pong { ts_ms }),
            ClientMessage::MoveIntent { pos, aim_dir, .. } => {
                self.world
                    .write()
                    .await
                    .update_player_movement(account_id, pos, aim_dir);
                None
            }
            ClientMessage::FireIntent {
                weapon_id,
                aim_dir,
                target_entity_id,
                claim_headshot,
                seq,
                nonce,
            } => {
                let fresh = self
                    .nonce_guard
                    .lock()
                    .expect("nonce_guard")
                    .check_and_record(&format!("{account_id}:{nonce}"));
                if !fresh {
                    return Some(ServerMessage::Error {
                        message: "replayed fire nonce rejected".into(),
                    });
                }

                let intent = FireIntent {
                    shooter_id: account_id,
                    weapon_id,
                    aim_dir,
                    target_entity_id,
                    claim_headshot,
                    client_seq: seq,
                };
                let content = self.content.read().await;
                let hit = {
                    let mut world = self.world.write().await;
                    world.process_fire_intent(&intent, &content)
                };

                match hit {
                    Ok(hit_outcome) => {
                        let mut xp_outcome = None;
                        if hit_outcome.killed {
                            self.metrics.combat_kills_total.inc();
                            let cfg = self.config.read().await;
                            let (granted, mult, anti_farm) =
                                self.progression.calculate_kill_reward(
                                    account_id,
                                    hit_outcome.archetype_xp,
                                    hit_outcome.headshot,
                                    hit_outcome.mutation_xp_mult,
                                    cfg.gameplay.difficulty.xp_multiplier(),
                                    cfg.gameplay.global_xp_multiplier,
                                );
                            if let Ok(mut stats) = self.store.get_progression(account_id).await {
                                let outcome = self.progression.apply_xp(
                                    &mut stats,
                                    hit_outcome.archetype_xp,
                                    granted,
                                    mult,
                                    anti_farm,
                                    XpSource::ZombieKill,
                                );
                                let stats_delta = PlayerStats {
                                    kills: 1,
                                    headshots: if hit_outcome.headshot { 1 } else { 0 },
                                    damage_dealt: hit_outcome.damage_dealt.round() as u64,
                                    ..Default::default()
                                };
                                let _ = self
                                    .store
                                    .record_xp_and_stats(
                                        hit_outcome.event_id,
                                        account_id,
                                        &cfg.server_id,
                                        XpSource::ZombieKill,
                                        granted as i64,
                                        outcome.new_level,
                                        mult,
                                        anti_farm,
                                        &stats_delta,
                                    )
                                    .await;
                                xp_outcome = Some(outcome);
                            }
                        }
                        Some(ServerMessage::CombatResult {
                            hit: hit_outcome,
                            xp: xp_outcome,
                        })
                    }
                    Err(e) => Some(ServerMessage::Error {
                        message: e.to_string(),
                    }),
                }
            }
            ClientMessage::Chat { message } => {
                let server_id = self.config.read().await.server_id.clone();
                if let Ok(Some(reason)) = self.is_muted(account_id, &server_id).await {
                    return Some(ServerMessage::Error {
                        message: format!("comms muted: {reason}"),
                    });
                }
                let trimmed = message.trim();
                if trimmed.is_empty() || trimmed.len() > 280 {
                    return Some(ServerMessage::Error {
                        message: "chat message must be 1..=280 characters".into(),
                    });
                }
                if trimmed.starts_with('/') {
                    return self.execute_player_command(account_id, trimmed).await;
                }
                if let Some(sess) = self.sessions.read().await.get(&account_id).cloned() {
                    let _ = self.broadcast_tx.send(ServerMessage::ChatBroadcast {
                        sender_name: sess.username,
                        primary_tag: sess.primary_tag,
                        staff_tag: sess.staff_tag,
                        message: trimmed.to_string(),
                    });
                }
                None
            }
            ClientMessage::Command { raw } => self.execute_player_command(account_id, &raw).await,
            ClientMessage::Autocomplete { prefix } => {
                Some(ServerMessage::AutocompleteSuggestions {
                    suggestions: self.commands.suggest(&prefix),
                })
            }
            ClientMessage::RequestTransfer { target_server_id } => {
                let servers = self.store.list_server_instances().await.ok()?;
                let Some(target) = servers
                    .into_iter()
                    .find(|s| s.server_id == target_server_id)
                else {
                    return Some(ServerMessage::Error {
                        message: format!("unknown target server `{target_server_id}`"),
                    });
                };
                let from_id = self.config.read().await.server_id.clone();
                match self.tokens.issue_transfer_ticket(
                    Uuid::now_v7(),
                    account_id,
                    &from_id,
                    &target.server_id,
                    60,
                ) {
                    Ok((ticket, _)) => Some(ServerMessage::TransferTicket {
                        to_server_id: target.server_id,
                        endpoint: target.endpoint,
                        ticket,
                    }),
                    Err(e) => Some(ServerMessage::Error {
                        message: e.to_string(),
                    }),
                }
            }
            ClientMessage::Authenticate { .. } => None,
        }
    }

    async fn execute_player_command(
        self: &Arc<Self>,
        account_id: AccountId,
        raw: &str,
    ) -> Option<ServerMessage> {
        let username = self
            .sessions
            .read()
            .await
            .get(&account_id)
            .map(|s| s.username.clone())
            .unwrap_or_else(|| account_id.to_string());
        let caller = CommandCaller {
            account_id: Some(account_id),
            label: username,
            source: CommandSource::InGame,
        };
        let bridge: Arc<dyn ServerControlBridge> = self.clone();
        match self
            .commands
            .dispatch(
                &caller,
                raw,
                self.store.clone(),
                self.ranks.clone(),
                self.progression.clone(),
                bridge,
            )
            .await
        {
            Ok(out) => Some(ServerMessage::CommandResult(out)),
            Err(e) => Some(ServerMessage::Error {
                message: e.to_string(),
            }),
        }
    }

    pub async fn run_console_command(
        self: &Arc<Self>,
        raw: &str,
    ) -> CoreResult<zs_commands::CommandOutput> {
        let bridge: Arc<dyn ServerControlBridge> = self.clone();
        self.commands
            .dispatch(
                &CommandCaller::console(),
                raw,
                self.store.clone(),
                self.ranks.clone(),
                self.progression.clone(),
                bridge,
            )
            .await
    }

    /// Background simulation tick & server heartbeat task.
    /// Logs the state of rank data at startup so inconsistencies are visible immediately.
    pub async fn startup_integrity_check(&self) -> CoreResult<()> {
        let closed = self.store.expire_stale_ranks().await?;
        if closed > 0 {
            tracing::info!(closed, "closed expired rank assignments at startup");
        }
        let report = self.store.check_rank_integrity().await?;
        if report.is_consistent() {
            tracing::info!(
                active = report.active_assignments,
                total = report.total_assignments,
                "rank integrity check passed"
            );
        } else {
            for issue in &report.issues {
                tracing::warn!(kind = ?issue.kind, rank = ?issue.rank_id, account = ?issue.account_id, "rank integrity issue: {}", issue.detail);
            }
            tracing::warn!(
                issues = report.issues.len(),
                "rank integrity check found issues; run `/rank diagnose` from the console"
            );
        }
        let bs = self.bootstrap_state().await?;
        if bs.is_open() {
            tracing::warn!(
                "web bootstrap is OPEN: the first caller of /api/v1/auth/bootstrap-overseer becomes {BOOTSTRAP_RANK_ID}"
            );
        }
        Ok(())
    }

    /// Periodic housekeeping: closes expired rank assignments so history shows when each
    /// ended. Authority never depends on this loop (expiry is evaluated at read time); it only
    /// keeps the stored state tidy and the audit trail complete.
    pub async fn run_maintenance_loop(self: Arc<Self>) {
        let mut shutdown = self.shutdown_tx.subscribe();
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                _ = interval.tick() => {
                    match self.store.expire_stale_ranks().await {
                        Ok(0) => {}
                        Ok(n) => tracing::info!(closed = n, "closed expired rank assignments"),
                        Err(e) => tracing::error!("rank maintenance failed: {e}"),
                    }
                }
                _ = shutdown.changed() => break,
            }
        }
    }

    pub async fn run_simulation_loop(self: Arc<Self>) {
        let tick_hz = self.config.read().await.tick_rate_hz.max(1);
        let dt_secs = 1.0 / (tick_hz as f32);
        let mut interval = tokio::time::interval(Duration::from_secs_f32(dt_secs));
        let mut shutdown_rx = self.shutdown_tx.subscribe();
        let mut heartbeat_counter: u64 = 0;

        loop {
            tokio::select! {
                _ = shutdown_rx.changed() => {
                    if *shutdown_rx.borrow() {
                        tracing::info!("simulation loop stopping on shutdown signal");
                        break;
                    }
                }
                _ = interval.tick() => {
                    self.metrics.ticks_total.inc();
                    let events = {
                        let content = self.content.read().await;
                        let mut world = self.world.write().await;
                        world.step(dt_secs, &content)
                    };

                    if let Some((wave, event, warnings)) = events.wave_started {
                        let _ = self.broadcast_tx.send(ServerMessage::HiveAlert { wave, event, warnings });
                    }

                    if let Some((wave, event_xp, survivors)) = events.wave_completed {
                        let cfg = self.config.read().await;
                        let (granted, mult) = self.progression.calculate_wave_reward(
                            wave,
                            event_xp,
                            cfg.gameplay.difficulty.xp_multiplier(),
                            cfg.gameplay.global_xp_multiplier,
                        );
                        for pid in survivors {
                            if let Ok(mut stats) = self.store.get_progression(pid).await {
                                let out = self.progression.apply_xp(&mut stats, granted, granted, mult, 1.0, XpSource::WaveCompletion);
                                let delta = PlayerStats { waves_survived: 1, ..Default::default() };
                                let _ = self.store.record_xp_and_stats(
                                    Uuid::now_v7(),
                                    pid,
                                    &cfg.server_id,
                                    XpSource::WaveCompletion,
                                    granted as i64,
                                    out.new_level,
                                    mult,
                                    1.0,
                                    &delta,
                                ).await;
                            }
                        }
                    }

                    for dead_id in events.player_deaths {
                        let server_id = self.config.read().await.server_id.clone();
                        if let Ok(stats) = self.store.get_progression(dead_id).await {
                            let delta = PlayerStats { deaths: 1, ..Default::default() };
                            let _ = self.store.record_xp_and_stats(
                                Uuid::now_v7(),
                                dead_id,
                                &server_id,
                                XpSource::Objective,
                                0,
                                stats.level,
                                1.0,
                                1.0,
                                &delta,
                            ).await;
                        }
                    }

                    let snap = self.world.read().await.snapshot();
                    self.metrics.active_zombies.set(snap.alive_zombies as i64);
                    self.metrics.current_wave.set(snap.wave_number as i64);
                    if !self.sessions.read().await.is_empty() {
                        let _ = self.broadcast_tx.send(ServerMessage::WorldSnapshot(snap));
                    }

                    heartbeat_counter += 1;
                    if heartbeat_counter % (tick_hz as u64 * 5) == 0 {
                        let _ = self.publish_heartbeat().await;
                    }
                }
            }
        }
    }

    pub async fn publish_heartbeat(&self) -> CoreResult<()> {
        let cfg = self.config.read().await;
        let players = self.sessions.read().await.len() as i32;
        self.store
            .upsert_server_instance(&ServerInstanceRecord {
                server_id: cfg.server_id.clone(),
                display_name: cfg.display_name.clone(),
                region: cfg.region.clone(),
                mode: format!("{:?}", cfg.mode),
                map_name: cfg.map_name.clone(),
                endpoint: cfg.network.quic_bind.clone(),
                current_players: players,
                max_players: cfg.max_players as i32,
                status: "online".into(),
                last_heartbeat_at: Utc::now(),
            })
            .await
    }
}

#[async_trait]
impl ServerControlBridge for GameServerHost {
    fn server_id(&self) -> &str {
        &self.server_id
    }

    fn server_display_name(&self) -> &str {
        &self.display_name
    }

    async fn list_online_players(&self) -> Vec<OnlinePlayerSummary> {
        let sessions = self.sessions.read().await;
        let world = self.world.read().await;
        sessions
            .values()
            .map(|s| {
                let p = world.players.get(&s.account_id);
                OnlinePlayerSummary {
                    account_id: s.account_id,
                    username: s.username.clone(),
                    primary_tag: s.primary_tag.clone(),
                    staff_tag: s.staff_tag.clone(),
                    level: p.map(|e| e.level).unwrap_or(1),
                    hp: p.map(|e| e.hp).unwrap_or(100.0),
                    alive: p.map(|e| e.alive).unwrap_or(true),
                }
            })
            .collect()
    }

    async fn kick_online_player(&self, account_id: AccountId, reason: &str) -> bool {
        if let Some(sess) = self.sessions.read().await.get(&account_id).cloned() {
            let _ = sess
                .tx
                .send(ServerMessage::Kicked {
                    reason: reason.to_string(),
                })
                .await;
            true
        } else {
            false
        }
    }

    async fn broadcast_announcement(&self, actor: &str, message: &str) {
        let _ = self.broadcast_tx.send(ServerMessage::Announcement {
            actor: actor.to_string(),
            message: message.to_string(),
        });
    }

    async fn set_difficulty(&self, preset: DifficultyPreset) -> CoreResult<()> {
        self.config.write().await.gameplay.difficulty = preset;
        self.world.write().await.difficulty = preset;
        Ok(())
    }

    async fn set_global_xp_multiplier(&self, mult: f32) -> CoreResult<()> {
        let mut cfg = self.config.write().await;
        if mult <= 0.0 || mult > cfg.gameplay.max_xp_multiplier_cap {
            return Err(CoreError::Validation(format!(
                "multiplier must be in (0.0, {}]",
                cfg.gameplay.max_xp_multiplier_cap
            )));
        }
        cfg.gameplay.global_xp_multiplier = mult;
        Ok(())
    }

    async fn force_start_next_wave(&self) -> CoreResult<(u32, Option<String>)> {
        let content = self.content.read().await;
        let mut world = self.world.write().await;
        let (wave, ev, alerts) = world.start_next_wave(&content);
        let _ = self.broadcast_tx.send(ServerMessage::HiveAlert {
            wave,
            event: ev.clone(),
            warnings: alerts,
        });
        Ok((wave, ev))
    }

    async fn spawn_zombie(&self, archetype_id: &str, count: usize) -> CoreResult<usize> {
        let content = self.content.read().await;
        let mut world = self.world.write().await;
        for i in 0..count {
            world.spawn_zombie_by_id(
                archetype_id,
                Vec3::new((i as f32) * 1.5, 0.0, 14.0),
                &content,
            )?;
        }
        Ok(count)
    }

    async fn world_snapshot(&self) -> zs_zombie::WorldSnapshot {
        self.world.read().await.snapshot()
    }

    async fn reload_content(&self) -> CoreResult<String> {
        let content_dir = self.config.read().await.content_dir.clone();
        let new_pack = ContentPack::load_from_dir(content_dir)?;
        let new_ranks =
            RankRegistry::from_definitions(new_pack.ranks.clone(), new_pack.synergies.clone())?;
        *self.ranks.write().await = new_ranks;
        *self.content.write().await = new_pack;
        Ok("Reloaded content packs and rank registry successfully.".to_string())
    }

    async fn request_shutdown(&self, reason: &str) {
        tracing::warn!("server shutdown requested: {reason}");
        let _ = self.shutdown_tx.send(true);
    }
}
