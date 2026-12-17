use crate::parser::{parse_command_line, ParsedCommand};
use crate::runtime::ServerControlBridge;
use async_trait::async_trait;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use uuid::Uuid;
use zs_core::{AccountId, CoreError, CoreResult};
use zs_persistence::{CommandAuditRecord, PlatformStore};
use zs_progression::ProgressionEngine;
use zs_ranks::RankRegistry;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandCategory {
    General,
    Progression,
    Ranks,
    Moderation,
    Gameplay,
    Server,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandSource {
    InGame,
    Console,
    AdminApi,
}

impl CommandSource {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::InGame => "in_game",
            Self::Console => "console",
            Self::AdminApi => "admin_api",
        }
    }
}

#[derive(Debug, Clone)]
pub struct CommandCaller {
    pub account_id: Option<AccountId>,
    pub label: String,
    pub source: CommandSource,
}

impl CommandCaller {
    pub fn console() -> Self {
        Self {
            account_id: None,
            label: "SERVER_CONSOLE".to_string(),
            source: CommandSource::Console,
        }
    }

    pub fn player(account_id: AccountId, username: String) -> Self {
        Self {
            account_id: Some(account_id),
            label: username,
            source: CommandSource::InGame,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommandOutput {
    pub ok: bool,
    pub lines: Vec<String>,
    pub dry_run: bool,
}

impl CommandOutput {
    pub fn ok(lines: Vec<String>) -> Self {
        Self {
            ok: true,
            lines,
            dry_run: false,
        }
    }

    pub fn dry_run(lines: Vec<String>) -> Self {
        Self {
            ok: true,
            lines,
            dry_run: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CommandSpec {
    pub name: String,
    pub aliases: Vec<String>,
    pub category: CommandCategory,
    pub permission: Option<String>,
    pub usage: String,
    pub description: String,
    pub cooldown_secs: u64,
    pub requires_confirm: bool,
}

pub struct CommandContext {
    pub store: Arc<dyn PlatformStore>,
    pub ranks: Arc<tokio::sync::RwLock<RankRegistry>>,
    pub progression: Arc<ProgressionEngine>,
    pub server: Arc<dyn ServerControlBridge>,
    pub specs_snapshot: Vec<CommandSpec>,
}

#[async_trait]
pub trait CommandHandler: Send + Sync {
    fn spec(&self) -> &CommandSpec;
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput>;
}

pub struct CommandEngine {
    handlers: HashMap<String, Arc<dyn CommandHandler>>,
    aliases: HashMap<String, String>,
    cooldowns: Mutex<HashMap<(String, String), Instant>>,
}

impl CommandEngine {
    pub fn new() -> Self {
        Self {
            handlers: HashMap::new(),
            aliases: HashMap::new(),
            cooldowns: Mutex::new(HashMap::new()),
        }
    }

    pub fn register(&mut self, handler: Arc<dyn CommandHandler>) {
        let spec = handler.spec().clone();
        let primary = spec.name.to_ascii_lowercase();
        for alias in &spec.aliases {
            self.aliases
                .insert(alias.to_ascii_lowercase(), primary.clone());
        }
        self.handlers.insert(primary, handler);
    }

    pub fn specs(&self) -> Vec<CommandSpec> {
        let mut list: Vec<CommandSpec> = self.handlers.values().map(|h| h.spec().clone()).collect();
        list.sort_by(|a, b| a.name.cmp(&b.name));
        list
    }

    pub fn suggest(&self, prefix: &str) -> Vec<String> {
        let clean = prefix.trim().trim_start_matches('/').to_ascii_lowercase();
        let mut out: Vec<String> = self
            .handlers
            .keys()
            .chain(self.aliases.keys())
            .filter(|k| k.starts_with(&clean))
            .map(|k| format!("/{k}"))
            .collect();
        out.sort();
        out.dedup();
        out
    }

    pub async fn dispatch(
        &self,
        caller: &CommandCaller,
        raw_input: &str,
        store: Arc<dyn PlatformStore>,
        ranks: Arc<tokio::sync::RwLock<RankRegistry>>,
        progression: Arc<ProgressionEngine>,
        server: Arc<dyn ServerControlBridge>,
    ) -> CoreResult<CommandOutput> {
        let parsed = parse_command_line(raw_input)?;
        let canonical = self
            .aliases
            .get(&parsed.name)
            .cloned()
            .unwrap_or_else(|| parsed.name.clone());

        let handler = match self.handlers.get(&canonical) {
            Some(h) => h.clone(),
            None => {
                let suggestions = self.suggest(&canonical);
                let hint = if suggestions.is_empty() {
                    "Run /help to view available commands.".to_string()
                } else {
                    format!("Did you mean: {}?", suggestions.join(", "))
                };
                return Err(CoreError::NotFound(format!(
                    "unknown command `/{}`. {hint}",
                    parsed.name
                )));
            }
        };

        let spec = handler.spec().clone();

        // Permission check for non-console callers
        if caller.source != CommandSource::Console {
            if let Some(perm) = &spec.permission {
                let actor_id = caller.account_id.ok_or_else(|| {
                    CoreError::Unauthorized("authenticated account required".into())
                })?;
                let assignments = store.list_player_ranks(actor_id).await?;
                let reg = ranks.read().await;
                if !reg.has_permission(&assignments, perm, Utc::now(), server.server_id()) {
                    store
                        .log_command(&CommandAuditRecord {
                            id: Uuid::now_v7(),
                            actor_account_id: caller.account_id,
                            actor_label: caller.label.clone(),
                            source: caller.source.as_str().to_string(),
                            server_id: server.server_id().to_string(),
                            raw_command: parsed.raw.clone(),
                            succeeded: false,
                            outcome_summary: format!("FORBIDDEN: missing `{perm}`"),
                            created_at: Utc::now(),
                        })
                        .await
                        .map_err(|error| CoreError::Persistence(format!(
                            "failed to persist denied-command audit: {error}"
                        )))?;
                    return Err(CoreError::Forbidden(perm.clone()));
                }
            }
        }

        // Cooldown check (skip for console & dry-run previews)
        if caller.source != CommandSource::Console && spec.cooldown_secs > 0 && !parsed.dry_run {
            let key = (caller.label.clone(), canonical.clone());
            let mut map = self.cooldowns.lock().expect("cooldown mutex");
            if let Some(last) = map.get(&key) {
                let elapsed = last.elapsed().as_secs();
                if elapsed < spec.cooldown_secs {
                    return Err(CoreError::RateLimited(
                        (spec.cooldown_secs - elapsed) * 1000,
                    ));
                }
            }
            map.insert(key, Instant::now());
        }

        // Safety gate for destructive commands
        if spec.requires_confirm && !parsed.dry_run && !parsed.confirm {
            return Err(CoreError::Validation(format!(
                "`/{}` is destructive. Preview with `--dry-run` or execute with `--confirm`.",
                spec.name
            )));
        }

        let ctx = CommandContext {
            store: store.clone(),
            ranks,
            progression,
            server: server.clone(),
            specs_snapshot: self.specs(),
        };

        let result = handler.execute(caller, &parsed, &ctx).await;

        let (succeeded, summary) = match &result {
            Ok(out) => (
                true,
                out.lines.first().cloned().unwrap_or_else(|| "ok".into()),
            ),
            Err(e) => (false, e.to_string()),
        };

        if let Err(error) = store
            .log_command(&CommandAuditRecord {
                id: Uuid::now_v7(),
                actor_account_id: caller.account_id,
                actor_label: caller.label.clone(),
                source: caller.source.as_str().to_string(),
                server_id: server.server_id().to_string(),
                raw_command: parsed.raw.clone(),
                succeeded,
                outcome_summary: summary,
                created_at: Utc::now(),
            })
            .await
        {
            return Err(CoreError::Persistence(format!(
                "command outcome could not be audited; inspect server state before retrying: {error}"
            )));
        }

        result
    }
}

impl Default for CommandEngine {
    fn default() -> Self {
        Self::new()
    }
}
