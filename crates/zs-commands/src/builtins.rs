use crate::engine::{
    CommandCaller, CommandCategory, CommandContext, CommandEngine, CommandHandler, CommandOutput,
    CommandSpec,
};
use crate::parser::{parse_duration_arg, ParsedCommand};
use async_trait::async_trait;
use chrono::Utc;
use std::sync::Arc;
use zs_core::{CoreError, CoreResult, DifficultyPreset};
use zs_persistence::{PunishmentType, RankScopeFilter};
use zs_progression::XpSource;

pub fn register_builtin_commands(engine: &mut CommandEngine) {
    engine.register(Arc::new(HelpCmd::new()));
    engine.register(Arc::new(WhoCmd::new()));
    engine.register(Arc::new(StatsCmd::new()));
    engine.register(Arc::new(ProfileCmd::new()));
    engine.register(Arc::new(RankCmd::new()));
    engine.register(Arc::new(XpCmd::new()));
    engine.register(Arc::new(KickCmd::new()));
    engine.register(Arc::new(BanCmd::new()));
    engine.register(Arc::new(TempBanCmd::new()));
    engine.register(Arc::new(UnbanCmd::new()));
    engine.register(Arc::new(MuteCmd::new()));
    engine.register(Arc::new(UnmuteCmd::new()));
    engine.register(Arc::new(WarnCmd::new()));
    engine.register(Arc::new(HistoryCmd::new()));
    engine.register(Arc::new(DifficultyCmd::new()));
    engine.register(Arc::new(WaveCmd::new()));
    engine.register(Arc::new(ZombieCmd::new()));
    engine.register(Arc::new(AnnounceCmd::new()));
    engine.register(Arc::new(ServerCmd::new()));
}

async fn resolve_target_account(
    ctx: &CommandContext,
    username: &str,
) -> CoreResult<zs_persistence::AccountRecord> {
    ctx.store
        .get_account_by_username(username)
        .await?
        .ok_or_else(|| CoreError::NotFound(format!("account `{username}` not found")))
}

// --- /help ---
struct HelpCmd {
    spec: CommandSpec,
}
impl HelpCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "help".into(),
                aliases: vec!["h".into(), "?".into()],
                category: CommandCategory::General,
                permission: None,
                usage: "/help [command]".into(),
                description: "List commands or show detailed usage for a command.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for HelpCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        if let Some(target) = parsed.args.first() {
            let clean = target.trim_start_matches('/').to_ascii_lowercase();
            let spec = ctx
                .specs_snapshot
                .iter()
                .find(|s| s.name == clean || s.aliases.contains(&clean))
                .ok_or_else(|| CoreError::NotFound(format!("no help entry for `/{clean}`")))?;
            return Ok(CommandOutput::ok(vec![
                format!("Command: /{} ({:?})", spec.name, spec.category),
                format!("Usage:   {}", spec.usage),
                format!(
                    "Aliases: {}",
                    if spec.aliases.is_empty() {
                        "-".into()
                    } else {
                        spec.aliases.join(", ")
                    }
                ),
                format!(
                    "Perm:    {}",
                    spec.permission.as_deref().unwrap_or("public")
                ),
                format!("Confirm: {}", spec.requires_confirm),
                format!("Summary: {}", spec.description),
            ]));
        }
        let mut lines = vec!["Available Commands:".to_string()];
        for s in &ctx.specs_snapshot {
            lines.push(format!("  /{:<12} - {}", s.name, s.description));
        }
        Ok(CommandOutput::ok(lines))
    }
}

// --- /who ---
struct WhoCmd {
    spec: CommandSpec,
}
impl WhoCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "who".into(),
                aliases: vec!["players".into(), "status".into()],
                category: CommandCategory::General,
                permission: None,
                usage: "/who".into(),
                description: "List active operators currently connected to this shard.".into(),
                cooldown_secs: 2,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for WhoCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        _parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let online = ctx.server.list_online_players().await;
        let mut lines = vec![format!(
            "[{}] Online Operators: {}",
            ctx.server.server_display_name(),
            online.len()
        )];
        for p in online {
            let mut tags = String::new();
            if let Some(st) = &p.staff_tag {
                tags.push_str(st);
                tags.push(' ');
            }
            if let Some(pt) = &p.primary_tag {
                tags.push_str(pt);
                tags.push(' ');
            }
            lines.push(format!(
                "  {}{} (LVL {} | HP {:.0} | {})",
                tags,
                p.username,
                p.level,
                p.hp,
                if p.alive { "ACTIVE" } else { "DOWNED" }
            ));
        }
        Ok(CommandOutput::ok(lines))
    }
}

// --- /stats ---
struct StatsCmd {
    spec: CommandSpec,
}
impl StatsCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "stats".into(),
                aliases: vec!["st".into()],
                category: CommandCategory::Progression,
                permission: None,
                usage: "/stats [username]".into(),
                description: "Display authoritative combat & survival statistics.".into(),
                cooldown_secs: 2,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for StatsCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let account = if let Some(name) = parsed.args.first() {
            resolve_target_account(ctx, name).await?
        } else if let Some(id) = caller.account_id {
            ctx.store
                .get_account_by_id(id)
                .await?
                .ok_or_else(|| CoreError::NotFound("caller account missing".into()))?
        } else {
            return Err(CoreError::Validation(
                "console must specify a username".into(),
            ));
        };

        let stats = ctx.store.get_progression(account.id).await?;
        let snap = ctx.progression.snapshot(&stats);
        Ok(CommandOutput::ok(vec![
            format!("Combat Record: {}", account.username),
            format!(
                "  Level: {} | Total XP: {} ({}/{})",
                snap.stats.level, snap.stats.total_xp, snap.xp_into_level, snap.xp_for_next_level
            ),
            format!(
                "  Kills: {} | Headshots: {} ({:.1}%)",
                snap.stats.kills,
                snap.stats.headshots,
                snap.stats.headshot_rate()
            ),
            format!(
                "  Deaths: {} | K/D: {:.2} | Waves Survived: {}",
                snap.stats.deaths,
                snap.stats.kd_ratio(),
                snap.stats.waves_survived
            ),
            format!(
                "  Objectives: {} | Damage Dealt: {} | Playtime: {}s",
                snap.stats.objectives_completed, snap.stats.damage_dealt, snap.stats.playtime_secs
            ),
        ]))
    }
}

// --- /profile ---
struct ProfileCmd {
    spec: CommandSpec,
}
impl ProfileCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "profile".into(),
                aliases: vec!["inspect".into()],
                category: CommandCategory::Progression,
                permission: Some("mod.inspect".into()),
                usage: "/profile <username>".into(),
                description: "Inspect full persistent profile, active ranks, and synergies.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for ProfileCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /profile <username>".into()))?;
        let acct = resolve_target_account(ctx, name).await?;
        let profile = ctx.store.get_profile(acct.id).await?;
        let assignments = ctx.store.list_player_ranks(acct.id).await?;
        let stats = ctx.store.get_progression(acct.id).await?;
        let reg = ctx.ranks.read().await;
        let ident =
            reg.effective_identity(acct.id, &assignments, Utc::now(), ctx.server.server_id());

        let player_tags: Vec<String> = ident
            .player_ranks
            .iter()
            .map(|r| format!("{} {}", r.short_tag, r.display_name))
            .collect();
        let staff_tags: Vec<String> = ident
            .staff_roles
            .iter()
            .map(|r| format!("{} {}", r.short_tag, r.display_name))
            .collect();

        Ok(CommandOutput::ok(vec![
            format!("Dossier: {} ({})", acct.username, acct.id),
            format!(
                "  Display Name: {}",
                profile
                    .map(|p| p.display_name)
                    .unwrap_or_else(|| acct.username.clone())
            ),
            format!(
                "  Level / XP:   LVL {} ({} XP)",
                stats.level, stats.total_xp
            ),
            format!(
                "  Identity Ranks: {}",
                if player_tags.is_empty() {
                    "None".into()
                } else {
                    player_tags.join(", ")
                }
            ),
            format!(
                "  Staff Roles:    {}",
                if staff_tags.is_empty() {
                    "None".into()
                } else {
                    staff_tags.join(", ")
                }
            ),
            format!(
                "  Synergies:      {}",
                if ident.unlocked_synergies.is_empty() {
                    "None".into()
                } else {
                    ident.unlocked_synergies.join(", ")
                }
            ),
        ]))
    }
}

// --- /rank ---
struct RankCmd {
    spec: CommandSpec,
}
impl RankCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "rank".into(),
                aliases: vec!["ranks".into()],
                category: CommandCategory::Ranks,
                // Baseline gate for every subcommand; each subcommand then requires its own,
                // narrower node (see `RankCmd::required_permission`).
                permission: Some("mod.inspect".into()),
                usage: "/rank <list|tree|inspect|effective|explain|manageable|grant|revoke|audit|diagnose|sweep> ...".into(),
                description: "Inspect, explain and manage rank authority.".into(),
                // No blanket cooldown: diagnostics are usually run back-to-back (inspect, then
                // explain). Mutations are duplicate-safe, `--confirm`-gated and audited, and the
                // admin API applies a per-account token bucket.
                cooldown_secs: 0,
                requires_confirm: false,
            },
        }
    }

    /// Permission a subcommand needs on top of the baseline. Unknown subcommands map to the
    /// strictest node so that a typo can never widen access.
    fn required_permission(sub: &str) -> Option<&'static str> {
        match sub {
            "list" | "tree" | "inspect" | "effective" | "explain" | "manageable" => None,
            "audit" | "diagnose" => Some("admin.rank.audit"),
            "grant" => Some("admin.rank.grant"),
            "revoke" | "sweep" => Some("admin.rank.revoke"),
            _ => Some("admin.rank.grant"),
        }
    }
}

/// Fails with `Forbidden(node)` unless the caller holds `node` (the server console always does).
async fn require_permission(
    caller: &CommandCaller,
    ctx: &CommandContext,
    node: &str,
) -> CoreResult<()> {
    if caller.source == crate::engine::CommandSource::Console {
        return Ok(());
    }
    let actor_id = caller
        .account_id
        .ok_or_else(|| CoreError::Unauthorized("authenticated account required".into()))?;
    let assignments = ctx.store.list_player_ranks(actor_id).await?;
    let reg = ctx.ranks.read().await;
    if reg.has_permission(&assignments, node, Utc::now(), ctx.server.server_id()) {
        Ok(())
    } else {
        Err(CoreError::Forbidden(node.to_string()))
    }
}

fn describe_lifetime(
    expires_at: Option<chrono::DateTime<Utc>>,
    now: chrono::DateTime<Utc>,
) -> String {
    match expires_at {
        None => "permanent".to_string(),
        Some(e) => {
            let left = e - now;
            let human = if left.num_seconds() <= 0 {
                "expired".to_string()
            } else if left.num_days() >= 1 {
                format!("{}d {}h left", left.num_days(), left.num_hours() % 24)
            } else if left.num_hours() >= 1 {
                format!("{}h {}m left", left.num_hours(), left.num_minutes() % 60)
            } else {
                format!("{}m left", left.num_minutes().max(0))
            };
            format!("until {} ({human})", e.format("%Y-%m-%d %H:%M UTC"))
        }
    }
}

async fn actor_label(ctx: &CommandContext, id: Option<zs_core::AccountId>) -> String {
    match id {
        None => "system/console".to_string(),
        Some(id) => match ctx.store.get_account_by_id(id).await {
            Ok(Some(a)) => a.username,
            _ => id.to_string()[..8].to_string(),
        },
    }
}

#[async_trait]
impl CommandHandler for RankCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let sub = parsed
            .args
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "list".into());
        if let Some(node) = Self::required_permission(&sub) {
            require_permission(caller, ctx, node).await?;
        }
        let server_id = ctx.server.server_id().to_string();

        match sub.as_str() {
            "list" => {
                let reg = ctx.ranks.read().await;
                let mut lines = vec!["Configured Ranks:".to_string()];
                for r in reg.all_ranks() {
                    lines.push(format!(
                        "  {} {:<22} [{:?} | prio {}] {}",
                        r.short_tag, r.id, r.authority_tier, r.priority, r.display_name
                    ));
                }
                lines.push("Use /rank tree for the inheritance hierarchy.".into());
                Ok(CommandOutput::ok(lines))
            }
            "tree" => {
                let reg = ctx.ranks.read().await;
                Ok(CommandOutput::ok(reg.hierarchy_lines()))
            }
            "inspect" => {
                let name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation("usage: /rank inspect <username>".into())
                })?;
                let acct = resolve_target_account(ctx, name).await?;
                let rows = ctx.store.list_player_ranks(acct.id).await?;
                let now = Utc::now();
                let report = {
                    let reg = ctx.ranks.read().await;
                    reg.resolve_authority(acct.id, &rows, now, &server_id)
                };

                let mut lines = vec![format!(
                    "Authority report for {} (account {}) on shard {}",
                    acct.username, acct.id, server_id
                )];
                match (&report.highest_staff_rank, report.highest_staff_priority) {
                    (Some(r), Some(p)) => {
                        lines.push(format!("Staff authority: {r} (priority {p})"))
                    }
                    _ => lines.push("Staff authority: none".into()),
                }

                lines.push("DIRECT ASSIGNMENTS (in force):".into());
                let mut any_direct = false;
                for r in report.direct() {
                    for g in &r.direct {
                        any_direct = true;
                        let by = actor_label(ctx, g.granted_by).await;
                        lines.push(format!(
                            "  {} {:<20} {:<12} {} | by {} | {}",
                            r.short_tag,
                            r.rank_id,
                            g.scope_server_id.as_deref().unwrap_or("global"),
                            describe_lifetime(g.expires_at, now),
                            by,
                            g.reason
                        ));
                    }
                    if r.direct.len() > 1 {
                        lines.push(format!(
                            "  ! {} direct grants of {} are in force; run /rank diagnose",
                            r.direct.len(),
                            r.rank_id
                        ));
                    }
                }
                if !any_direct {
                    lines.push("  (none)".into());
                }

                lines.push("INHERITED (derived, not assigned):".into());
                let mut any_inherited = false;
                for r in report.inherited_only() {
                    any_inherited = true;
                    lines.push(format!(
                        "  {} {:<20} via {}",
                        r.short_tag,
                        r.rank_id,
                        r.shortest_chain().join(" -> ")
                    ));
                }
                if !any_inherited {
                    lines.push("  (none)".into());
                }

                if !report.inactive.is_empty() {
                    lines.push("NOT IN FORCE (newest first, max 10):".into());
                    for i in report.inactive.iter().take(10) {
                        lines.push(format!(
                            "  [{}] {} | scope={} | {}",
                            i.reason.label(),
                            i.assignment.rank_id,
                            i.assignment.scope_server_id.as_deref().unwrap_or("global"),
                            i.assignment.reason
                        ));
                    }
                }
                for unknown in &report.unknown_rank_ids {
                    lines.push(format!(
                        "  ! rank `{unknown}` is assigned but not defined in the loaded content; it grants nothing"
                    ));
                }
                Ok(CommandOutput::ok(lines))
            }
            "effective" => {
                let name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation("usage: /rank effective <username> [node-prefix]".into())
                })?;
                let filter = parsed.args.get(2).map(String::as_str).unwrap_or("");
                let acct = resolve_target_account(ctx, name).await?;
                let rows = ctx.store.list_player_ranks(acct.id).await?;
                let report = {
                    let reg = ctx.ranks.read().await;
                    reg.resolve_authority(acct.id, &rows, Utc::now(), &server_id)
                };
                let mut lines = vec![format!(
                    "Effective permission rules for {} on {} (best rule per pattern):",
                    acct.username, server_id
                )];
                let mut n = 0;
                for r in report
                    .effective_rules
                    .iter()
                    .filter(|r| r.node.starts_with(filter))
                {
                    n += 1;
                    lines.push(format!(
                        "  {:<5} {:<28} from {} (prio {})",
                        format!("{:?}", r.effect).to_uppercase(),
                        r.node,
                        r.from_rank,
                        r.rank_priority
                    ));
                }
                if n == 0 {
                    lines.push("  (no matching rules)".into());
                }
                lines.push("For one concrete node use /rank explain <user> <node>.".into());
                Ok(CommandOutput::ok(lines))
            }
            "explain" => {
                let (Some(name), Some(node)) = (parsed.args.get(1), parsed.args.get(2)) else {
                    return Err(CoreError::Validation(
                        "usage: /rank explain <username> <permission.node> [server-id]".into(),
                    ));
                };
                let target_server = parsed.args.get(3).cloned().unwrap_or(server_id.clone());
                let acct = resolve_target_account(ctx, name).await?;
                let rows = ctx.store.list_player_ranks(acct.id).await?;
                let ex = {
                    let reg = ctx.ranks.read().await;
                    reg.explain_permission(&rows, node, Utc::now(), &target_server)
                };
                let mut lines = vec![
                    format!(
                        "Permission check: {} -> {} on {}",
                        acct.username, ex.node, ex.server_id
                    ),
                    format!(
                        "RESULT: {}{}",
                        if ex.allowed { "ALLOWED" } else { "DENIED" },
                        if ex.staff_restricted {
                            " (staff-restricted node)"
                        } else {
                            ""
                        }
                    ),
                    ex.summary.clone(),
                ];
                if ex.considered.len() > 1 {
                    lines.push("Other rules that matched (lower precedence):".into());
                    for c in ex.considered.iter().skip(1) {
                        lines.push(format!(
                            "  {} `{}` {:?} [{}]",
                            c.rank_id,
                            c.rule_node,
                            c.effect,
                            if c.via.is_empty() {
                                "direct".to_string()
                            } else {
                                format!("inherited: {}", c.via.join(" -> "))
                            }
                        ));
                    }
                }
                for i in &ex.ignored {
                    lines.push(format!(
                        "  ignored: {} `{}` - {}",
                        i.rank_id, i.rule_node, i.reason
                    ));
                }
                Ok(CommandOutput::ok(lines))
            }
            "manageable" => {
                let assignments = match caller.account_id {
                    Some(id) => ctx.store.list_player_ranks(id).await?,
                    None => Vec::new(),
                };
                let reg = ctx.ranks.read().await;
                let console = caller.source == crate::engine::CommandSource::Console;
                let mut lines = vec![if console {
                    "Ranks you may grant/revoke (server console: no hierarchy limit):".to_string()
                } else {
                    "Ranks you may grant/revoke (staff hierarchy applies):".to_string()
                }];
                for r in reg.all_ranks() {
                    let ok = console
                        || reg
                            .can_actor_manage_rank(&assignments, &r.id, Utc::now(), &server_id)
                            .is_ok();
                    if ok {
                        lines.push(format!("  {} {}", r.short_tag, r.id));
                    }
                }
                Ok(CommandOutput::ok(lines))
            }
            "grant" => {
                let target_name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation(
                        "usage: /rank grant <username> <RANK_ID> [duration|perm] [scope|global] [reason]".into(),
                    )
                })?;
                let rank_id = parsed
                    .args
                    .get(2)
                    .ok_or_else(|| CoreError::Validation("missing RANK_ID".into()))?;

                let acct = resolve_target_account(ctx, target_name).await?;
                let target_stats = ctx.store.get_progression(acct.id).await?;
                let actor_assigns = if let Some(actor_id) = caller.account_id {
                    Some(ctx.store.list_player_ranks(actor_id).await?)
                } else {
                    None
                };

                {
                    let reg = ctx.ranks.read().await;
                    reg.check_assignment_eligibility(rank_id, target_stats.level)?;
                    if let Some(ref assigns) = actor_assigns {
                        reg.can_actor_manage_rank(assigns, rank_id, Utc::now(), &server_id)?;
                    }
                }
                let expires_at = match parsed.args.get(3).map(String::as_str) {
                    None | Some("perm") | Some("permanent") => None,
                    Some(dur) => Some(Utc::now() + parse_duration_arg(dur)?),
                };
                let scope_server = match parsed.args.get(4).map(String::as_str) {
                    None | Some("global") => None,
                    Some(srv) => Some(srv),
                };
                let reason = if parsed.args.len() > 5 {
                    parsed.args[5..].join(" ")
                } else {
                    "administrative grant".to_string()
                };

                // Refuse early (also in dry-run) when the account already holds this rank, so the
                // preview matches what the real command would do.
                let now = Utc::now();
                let existing = ctx.store.list_player_ranks(acct.id).await?;
                if let Some(held) = existing.iter().find(|a| {
                    a.rank_id == *rank_id
                        && a.revoked_at.is_none()
                        && a.expires_at.is_none_or(|e| e > now)
                        && a.scope_server_id.as_deref() == scope_server
                }) {
                    return Err(CoreError::Conflict(format!(
                        "`{}` already holds `{rank_id}` ({}; {}). Revoke it first to change its lifetime or scope",
                        acct.username,
                        scope_server.unwrap_or("global"),
                        describe_lifetime(held.expires_at, now)
                    )));
                }

                let mut notes = Vec::new();
                if let Some(srv) = scope_server {
                    if srv != server_id {
                        notes.push(format!(
                            "Note: scope `{srv}` is not this shard (`{server_id}`); the rank takes effect only there."
                        ));
                    }
                }

                if parsed.dry_run {
                    let mut lines = vec![format!(
                        "DRY-RUN: Would grant `{rank_id}` to `{}` (scope={}, {}, reason=\"{reason}\")",
                        acct.username,
                        scope_server.unwrap_or("global"),
                        describe_lifetime(expires_at, now)
                    )];
                    lines.extend(notes);
                    return Ok(CommandOutput::dry_run(lines));
                }

                let assignment = ctx
                    .store
                    .grant_rank(
                        acct.id,
                        rank_id,
                        caller.account_id,
                        &reason,
                        expires_at,
                        scope_server,
                    )
                    .await?;

                let mut lines = vec![format!(
                    "Granted `{}` to `{}` (scope={}, {}, assignment_id={}).",
                    assignment.rank_id,
                    acct.username,
                    scope_server.unwrap_or("global"),
                    describe_lifetime(assignment.expires_at, now),
                    assignment.assignment_id
                )];
                lines.extend(notes);
                Ok(CommandOutput::ok(lines))
            }
            "revoke" => {
                let target_name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation(
                        "usage: /rank revoke <username> <RANK_ID> [scope=<server-id|global>] [reason]".into(),
                    )
                })?;
                let rank_id = parsed
                    .args
                    .get(2)
                    .ok_or_else(|| CoreError::Validation("missing RANK_ID".into()))?;
                let (scope_filter, reason_start) = match parsed
                    .args
                    .get(3)
                    .and_then(|a| a.strip_prefix("scope="))
                {
                    Some("global") => (RankScopeFilter::Global, 4),
                    Some("") => {
                        return Err(CoreError::Validation(
                            "scope= needs a server id or `global`".into(),
                        ))
                    }
                    Some(srv) => (RankScopeFilter::Server(srv.to_string()), 4),
                    None => (RankScopeFilter::Any, 3),
                };
                let reason = if parsed.args.len() > reason_start {
                    parsed.args[reason_start..].join(" ")
                } else {
                    "administrative revocation".to_string()
                };
                let acct = resolve_target_account(ctx, target_name).await?;
                if caller.source != crate::engine::CommandSource::Console {
                    let actor_id = caller.account_id.ok_or_else(|| {
                        CoreError::Unauthorized("authenticated account required".into())
                    })?;
                    let actor_assigns = ctx.store.list_player_ranks(actor_id).await?;
                    let reg = ctx.ranks.read().await;
                    reg.can_actor_manage_rank(&actor_assigns, rank_id, Utc::now(), &server_id)?;
                }

                // Matching assignments in force, so the preview and the result are exact.
                let now = Utc::now();
                let rows = ctx.store.list_player_ranks(acct.id).await?;
                let matching: Vec<_> = rows
                    .iter()
                    .filter(|a| {
                        a.rank_id == *rank_id
                            && a.revoked_at.is_none()
                            && a.expires_at.is_none_or(|e| e > now)
                            && scope_filter.matches(a.scope_server_id.as_deref())
                    })
                    .collect();
                if matching.is_empty() {
                    return Err(CoreError::NotFound(format!(
                        "`{}` has no active `{rank_id}` assignment matching {}",
                        acct.username,
                        scope_filter.describe()
                    )));
                }

                if parsed.dry_run {
                    return Ok(CommandOutput::dry_run(vec![format!(
                        "DRY-RUN: Would revoke {} active `{rank_id}` assignment(s) from `{}` ({}, reason=\"{reason}\")",
                        matching.len(),
                        acct.username,
                        scope_filter.describe()
                    )]));
                }
                if !parsed.confirm {
                    return Err(CoreError::Validation(
                        "revoking ranks requires `--confirm` (or preview with `--dry-run`)".into(),
                    ));
                }

                let count = ctx
                    .store
                    .revoke_rank_scoped(
                        acct.id,
                        rank_id,
                        &scope_filter,
                        caller.account_id,
                        &reason,
                    )
                    .await?;
                Ok(CommandOutput::ok(vec![format!(
                    "Revoked {count} active `{rank_id}` assignment(s) from `{}` ({}).",
                    acct.username,
                    scope_filter.describe()
                )]))
            }
            "audit" => {
                let name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation("usage: /rank audit <username>".into())
                })?;
                let acct = resolve_target_account(ctx, name).await?;
                let entries = ctx.store.list_rank_audit(acct.id, 25).await?;
                let mut lines = vec![format!("Rank Audit History for {} (newest first):", acct.username)];
                for e in entries {
                    lines.push(format!(
                        "  {} | {:<7} | {} | scope={} | by {} | {}",
                        e.created_at.format("%Y-%m-%d %H:%M:%S"),
                        e.action,
                        e.rank_id,
                        e.scope_server_id.as_deref().unwrap_or("global"),
                        actor_label(ctx, e.actor_account_id).await,
                        e.reason
                    ));
                }
                Ok(CommandOutput::ok(lines))
            }
            "diagnose" => {
                let mut report = ctx.store.check_rank_integrity().await?;
                let bootstrap = ctx.store.bootstrap_state("OVERSEER").await?;
                {
                    let reg = ctx.ranks.read().await;
                    for (rank_id, holders) in &report.active_rank_holders {
                        if reg.get(rank_id).is_none() {
                            report.issues.push(zs_persistence::RankIntegrityIssue {
                                kind: zs_persistence::RankIntegrityIssueKind::UnknownRank,
                                account_id: None,
                                rank_id: Some(rank_id.clone()),
                                scope_server_id: None,
                                detail: format!(
                                    "{holders} active assignment(s) reference a rank missing from the loaded content"
                                ),
                            });
                        }
                    }
                }
                let mut lines = vec![
                    format!(
                        "Rank database: {} assignment(s), {} in force",
                        report.total_assignments, report.active_assignments
                    ),
                    format!(
                        "Bootstrap: claim recorded={}, active OVERSEER holders={}, web bootstrap {}",
                        bootstrap.claim_recorded,
                        bootstrap.active_holders,
                        if bootstrap.is_open() { "OPEN" } else { "closed" }
                    ),
                ];
                if !report.active_rank_holders.is_empty() {
                    let holders: Vec<String> = report
                        .active_rank_holders
                        .iter()
                        .map(|(r, n)| format!("{r}={n}"))
                        .collect();
                    lines.push(format!("Holders per rank: {}", holders.join(", ")));
                }
                if report.issues.is_empty() {
                    lines.push("RESULT: consistent (0 issues)".into());
                } else {
                    lines.push(format!("RESULT: {} issue(s) found", report.issues.len()));
                    for i in &report.issues {
                        lines.push(format!(
                            "  - {:?}: rank={} account={} {}",
                            i.kind,
                            i.rank_id.as_deref().unwrap_or("-"),
                            i.account_id.map(|a| a.to_string()).unwrap_or_else(|| "-".into()),
                            i.detail
                        ));
                    }
                    lines.push("Expired-but-open rows are repaired by `/rank sweep --confirm`.".into());
                }
                Ok(CommandOutput::ok(lines))
            }
            "sweep" => {
                if parsed.dry_run {
                    return Ok(CommandOutput::dry_run(vec![
                        "DRY-RUN: Would close every assignment that is past its expiry.".into(),
                    ]));
                }
                if !parsed.confirm {
                    return Err(CoreError::Validation(
                        "`/rank sweep` requires `--confirm` (or preview with `--dry-run`)".into(),
                    ));
                }
                let n = ctx.store.expire_stale_ranks().await?;
                Ok(CommandOutput::ok(vec![format!(
                    "Closed {n} expired assignment(s)."
                )]))
            }
            other => Err(CoreError::Validation(format!(
                "unknown subcommand `{other}`. usage: /rank <list|tree|inspect|effective|explain|manageable|grant|revoke|audit|diagnose|sweep>"
            ))),
        }
    }
}

// --- /xp ---
struct XpCmd {
    spec: CommandSpec,
}
impl XpCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "xp".into(),
                aliases: vec!["givexp".into(), "setlevel".into()],
                category: CommandCategory::Progression,
                permission: Some("admin.xp.manage".into()),
                usage: "/xp <grant|setlevel|multiplier> ...".into(),
                description: "Adjust player XP, level, or global XP multiplier.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for XpCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let sub = parsed
            .args
            .first()
            .ok_or_else(|| {
                CoreError::Validation("usage: /xp <grant|setlevel|multiplier> ...".into())
            })?
            .to_ascii_lowercase();

        match sub.as_str() {
            "grant" => {
                let name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation("usage: /xp grant <username> <amount>".into())
                })?;
                let amount: u64 = parsed
                    .args
                    .get(2)
                    .and_then(|s| s.parse().ok())
                    .ok_or_else(|| CoreError::Validation("invalid XP amount".into()))?;
                let acct = resolve_target_account(ctx, name).await?;
                let mut stats = ctx.store.get_progression(acct.id).await?;
                let outcome = ctx.progression.apply_xp(
                    &mut stats,
                    amount,
                    amount,
                    1.0,
                    1.0,
                    XpSource::AdminAdjustment,
                );
                if parsed.dry_run {
                    return Ok(CommandOutput::dry_run(vec![format!(
                        "DRY-RUN: Would grant {amount} XP to `{}` -> LVL {} ({} XP)",
                        acct.username, outcome.new_level, outcome.new_total_xp
                    )]));
                }
                ctx.store
                    .record_xp_and_stats(
                        uuid::Uuid::now_v7(),
                        acct.id,
                        ctx.server.server_id(),
                        XpSource::AdminAdjustment,
                        amount as i64,
                        outcome.new_level,
                        1.0,
                        1.0,
                        &zs_progression::PlayerStats::default(),
                    )
                    .await?;
                Ok(CommandOutput::ok(vec![format!(
                    "Granted {amount} XP to `{}`. Now LVL {} ({} XP).",
                    acct.username, outcome.new_level, outcome.new_total_xp
                )]))
            }
            "setlevel" => {
                let name = parsed.args.get(1).ok_or_else(|| {
                    CoreError::Validation("usage: /xp setlevel <username> <level>".into())
                })?;
                let level: u32 = parsed
                    .args
                    .get(2)
                    .and_then(|s| s.parse().ok())
                    .filter(|&l| (1..=100).contains(&l))
                    .ok_or_else(|| CoreError::Validation("level must be 1..=100".into()))?;
                let acct = resolve_target_account(ctx, name).await?;
                let target_xp = ctx.progression.curve().total_xp_for_level(level);
                if parsed.dry_run {
                    return Ok(CommandOutput::dry_run(vec![format!(
                        "DRY-RUN: Would set `{}` to LVL {} ({} XP)",
                        acct.username, level, target_xp
                    )]));
                }
                if !parsed.confirm {
                    return Err(CoreError::Validation(
                        "setting player level requires `--confirm` or `--dry-run`".into(),
                    ));
                }
                ctx.store
                    .set_progression_level_xp(acct.id, target_xp, level)
                    .await?;
                Ok(CommandOutput::ok(vec![format!(
                    "Set `{}` to Level {} ({} XP).",
                    acct.username, level, target_xp
                )]))
            }
            "multiplier" => {
                let mult: f32 =
                    parsed
                        .args
                        .get(1)
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| {
                            CoreError::Validation("usage: /xp multiplier <factor>".into())
                        })?;
                ctx.server.set_global_xp_multiplier(mult).await?;
                Ok(CommandOutput::ok(vec![format!(
                    "Global server XP multiplier updated to {:.2}x.",
                    mult
                )]))
            }
            _ => Err(CoreError::Validation(
                "usage: /xp <grant|setlevel|multiplier>".into(),
            )),
        }
    }
}

// --- /kick ---
struct KickCmd {
    spec: CommandSpec,
}
impl KickCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "kick".into(),
                aliases: vec![],
                category: CommandCategory::Moderation,
                permission: Some("mod.kick".into()),
                usage: "/kick <username> [reason]".into(),
                description: "Disconnect an online operator with an audited reason.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for KickCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /kick <username> [reason]".into()))?;
        let reason = if parsed.args.len() > 1 {
            parsed.args[1..].join(" ")
        } else {
            "Disconnected by sector staff".to_string()
        };
        let acct = resolve_target_account(ctx, name).await?;
        let disconnected = ctx.server.kick_online_player(acct.id, &reason).await;
        ctx.store
            .issue_punishment(
                acct.id,
                caller.account_id,
                PunishmentType::Kick,
                Some(ctx.server.server_id()),
                &reason,
                None,
            )
            .await?;
        Ok(CommandOutput::ok(vec![format!(
            "Kicked `{}` (online={}): {}",
            acct.username, disconnected, reason
        )]))
    }
}

// --- /ban ---
struct BanCmd {
    spec: CommandSpec,
}
impl BanCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "ban".into(),
                aliases: vec!["permban".into()],
                category: CommandCategory::Moderation,
                permission: Some("mod.ban.perm".into()),
                usage: "/ban <username> <reason> --confirm".into(),
                description: "Permanently ban an account (online or offline).".into(),
                cooldown_secs: 1,
                requires_confirm: true,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for BanCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /ban <username> <reason>".into()))?;
        let reason = if parsed.args.len() > 1 {
            parsed.args[1..].join(" ")
        } else {
            "Permanent containment exclusion".to_string()
        };
        let acct = resolve_target_account(ctx, name).await?;
        if parsed.dry_run {
            return Ok(CommandOutput::dry_run(vec![format!(
                "DRY-RUN: Would permanently ban `{}` (id={}) for \"{}\"",
                acct.username, acct.id, reason
            )]));
        }
        ctx.store
            .issue_punishment(
                acct.id,
                caller.account_id,
                PunishmentType::PermBan,
                None,
                &reason,
                None,
            )
            .await?;
        ctx.server.kick_online_player(acct.id, &reason).await;
        Ok(CommandOutput::ok(vec![format!(
            "Permanently banned `{}`: {}",
            acct.username, reason
        )]))
    }
}

// --- /tempban ---
struct TempBanCmd {
    spec: CommandSpec,
}
impl TempBanCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "tempban".into(),
                aliases: vec!["tban".into()],
                category: CommandCategory::Moderation,
                permission: Some("mod.ban.temp".into()),
                usage: "/tempban <username> <duration> [reason]".into(),
                description: "Temporarily ban an account (e.g. 30m, 12h, 7d).".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for TempBanCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed.args.first().ok_or_else(|| {
            CoreError::Validation("usage: /tempban <username> <duration> [reason]".into())
        })?;
        let dur_str = parsed
            .args
            .get(1)
            .ok_or_else(|| CoreError::Validation("missing duration (e.g. 24h, 7d)".into()))?;
        let dur = parse_duration_arg(dur_str)?;
        let reason = if parsed.args.len() > 2 {
            parsed.args[2..].join(" ")
        } else {
            "Temporary sector suspension".to_string()
        };
        let acct = resolve_target_account(ctx, name).await?;
        let exp = Utc::now() + dur;
        if parsed.dry_run {
            return Ok(CommandOutput::dry_run(vec![format!(
                "DRY-RUN: Would tempban `{}` until {} (reason=\"{}\")",
                acct.username, exp, reason
            )]));
        }
        ctx.store
            .issue_punishment(
                acct.id,
                caller.account_id,
                PunishmentType::TempBan,
                None,
                &reason,
                Some(exp),
            )
            .await?;
        ctx.server.kick_online_player(acct.id, &reason).await;
        Ok(CommandOutput::ok(vec![format!(
            "Temp-banned `{}` until {}: {}",
            acct.username,
            exp.format("%Y-%m-%d %H:%M UTC"),
            reason
        )]))
    }
}

// --- /unban ---
struct UnbanCmd {
    spec: CommandSpec,
}
impl UnbanCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "unban".into(),
                aliases: vec![],
                category: CommandCategory::Moderation,
                permission: Some("mod.unban".into()),
                usage: "/unban <username> [reason]".into(),
                description: "Lift active temporary and permanent bans on an account.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for UnbanCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /unban <username> [reason]".into()))?;
        let reason = if parsed.args.len() > 1 {
            parsed.args[1..].join(" ")
        } else {
            "Ban lifted by administration".to_string()
        };
        let acct = resolve_target_account(ctx, name).await?;
        let lifted_perm = ctx
            .store
            .lift_punishments(acct.id, PunishmentType::PermBan, caller.account_id, &reason)
            .await?;
        let lifted_temp = ctx
            .store
            .lift_punishments(acct.id, PunishmentType::TempBan, caller.account_id, &reason)
            .await?;
        Ok(CommandOutput::ok(vec![format!(
            "Lifted {} ban(s) for `{}`.",
            lifted_perm + lifted_temp,
            acct.username
        )]))
    }
}

// --- /mute ---
struct MuteCmd {
    spec: CommandSpec,
}
impl MuteCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "mute".into(),
                aliases: vec![],
                category: CommandCategory::Moderation,
                permission: Some("mod.mute".into()),
                usage: "/mute <username> <duration> [reason]".into(),
                description: "Mute a player's chat channels for a specified duration.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for MuteCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed.args.first().ok_or_else(|| {
            CoreError::Validation("usage: /mute <username> <duration> [reason]".into())
        })?;
        let dur_str = parsed
            .args
            .get(1)
            .ok_or_else(|| CoreError::Validation("missing duration".into()))?;
        let dur = parse_duration_arg(dur_str)?;
        let reason = if parsed.args.len() > 2 {
            parsed.args[2..].join(" ")
        } else {
            "Comms channel restricted".to_string()
        };
        let acct = resolve_target_account(ctx, name).await?;
        let exp = Utc::now() + dur;
        ctx.store
            .issue_punishment(
                acct.id,
                caller.account_id,
                PunishmentType::Mute,
                None,
                &reason,
                Some(exp),
            )
            .await?;
        Ok(CommandOutput::ok(vec![format!(
            "Muted `{}` until {}: {}",
            acct.username,
            exp.format("%Y-%m-%d %H:%M UTC"),
            reason
        )]))
    }
}

// --- /unmute ---
struct UnmuteCmd {
    spec: CommandSpec,
}
impl UnmuteCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "unmute".into(),
                aliases: vec![],
                category: CommandCategory::Moderation,
                permission: Some("mod.unmute".into()),
                usage: "/unmute <username> [reason]".into(),
                description: "Restore chat privileges for a muted account.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for UnmuteCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /unmute <username> [reason]".into()))?;
        let reason = if parsed.args.len() > 1 {
            parsed.args[1..].join(" ")
        } else {
            "Comms restored".to_string()
        };
        let acct = resolve_target_account(ctx, name).await?;
        let lifted = ctx
            .store
            .lift_punishments(acct.id, PunishmentType::Mute, caller.account_id, &reason)
            .await?;
        Ok(CommandOutput::ok(vec![format!(
            "Lifted {lifted} mute(s) for `{}`.",
            acct.username
        )]))
    }
}

// --- /warn ---
struct WarnCmd {
    spec: CommandSpec,
}
impl WarnCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "warn".into(),
                aliases: vec![],
                category: CommandCategory::Moderation,
                permission: Some("mod.warn".into()),
                usage: "/warn <username> <reason>".into(),
                description: "Issue an official recorded conduct warning.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for WarnCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /warn <username> <reason>".into()))?;
        if parsed.args.len() < 2 {
            return Err(CoreError::Validation("warning reason is required".into()));
        }
        let reason = parsed.args[1..].join(" ");
        let acct = resolve_target_account(ctx, name).await?;
        ctx.store
            .issue_punishment(
                acct.id,
                caller.account_id,
                PunishmentType::Warn,
                Some(ctx.server.server_id()),
                &reason,
                None,
            )
            .await?;
        Ok(CommandOutput::ok(vec![format!(
            "Recorded warning on `{}`: {}",
            acct.username, reason
        )]))
    }
}

// --- /history ---
struct HistoryCmd {
    spec: CommandSpec,
}
impl HistoryCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "history".into(),
                aliases: vec!["modlog".into()],
                category: CommandCategory::Moderation,
                permission: Some("mod.history.read".into()),
                usage: "/history <username>".into(),
                description: "View persistent punishment history for an account.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for HistoryCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let name = parsed
            .args
            .first()
            .ok_or_else(|| CoreError::Validation("usage: /history <username>".into()))?;
        let acct = resolve_target_account(ctx, name).await?;
        let list = ctx.store.list_punishments(acct.id, 25).await?;
        let mut lines = vec![format!(
            "Moderation Record for {} ({} entries):",
            acct.username,
            list.len()
        )];
        for p in list {
            let state = if p.lifted_at.is_some() {
                "LIFTED"
            } else if p.is_active_at(Utc::now(), ctx.server.server_id()) {
                "ACTIVE"
            } else {
                "EXPIRED"
            };
            lines.push(format!(
                "  [{}] {:?} | {} | reason={}",
                state,
                p.punishment_type,
                p.created_at.format("%Y-%m-%d %H:%M"),
                p.reason
            ));
        }
        Ok(CommandOutput::ok(lines))
    }
}

// --- /difficulty ---
struct DifficultyCmd {
    spec: CommandSpec,
}
impl DifficultyCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "difficulty".into(),
                aliases: vec!["diff".into()],
                category: CommandCategory::Gameplay,
                permission: Some("admin.difficulty.set".into()),
                usage: "/difficulty <containment|hazard|protocol_zero|extinction>".into(),
                description: "Change live zombie threat difficulty preset.".into(),
                cooldown_secs: 2,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for DifficultyCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let arg = parsed.args.first().ok_or_else(|| {
            CoreError::Validation(
                "usage: /difficulty <containment|hazard|protocol_zero|extinction>".into(),
            )
        })?;
        let preset = match arg.to_ascii_lowercase().as_str() {
            "containment" | "easy" => DifficultyPreset::Containment,
            "hazard" | "normal" => DifficultyPreset::Hazard,
            "protocol_zero" | "hard" => DifficultyPreset::ProtocolZero,
            "extinction" | "nightmare" => DifficultyPreset::Extinction,
            _ => return Err(CoreError::Validation(format!("unknown difficulty `{arg}`"))),
        };
        ctx.server.set_difficulty(preset).await?;
        Ok(CommandOutput::ok(vec![format!(
            "Difficulty preset set to {:?} (HP {:.2}x, Budget {:.2}x, XP {:.2}x).",
            preset,
            preset.hp_multiplier(),
            preset.spawn_budget_multiplier(),
            preset.xp_multiplier()
        )]))
    }
}

// --- /wave ---
struct WaveCmd {
    spec: CommandSpec,
}
impl WaveCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "wave".into(),
                aliases: vec![],
                category: CommandCategory::Gameplay,
                permission: Some("admin.wave.control".into()),
                usage: "/wave <status|start>".into(),
                description: "Inspect current outbreak wave or force-deploy the next wave.".into(),
                cooldown_secs: 2,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for WaveCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let sub = parsed
            .args
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "status".into());
        match sub.as_str() {
            "status" => {
                let snap = ctx.server.world_snapshot().await;
                Ok(CommandOutput::ok(vec![
                    format!(
                        "Wave #{} | Phase: {:?} | Difficulty: {:?}",
                        snap.wave_number, snap.phase, snap.difficulty
                    ),
                    format!(
                        "  Alive Players: {} | Active Zombies: {} | Pending Spawns: {}",
                        snap.alive_players, snap.alive_zombies, snap.pending_spawns
                    ),
                    format!(
                        "  Mutations: {}",
                        if snap.active_mutations.is_empty() {
                            "None".into()
                        } else {
                            snap.active_mutations.join(", ")
                        }
                    ),
                ]))
            }
            "start" | "next" => {
                let (wave, ev) = ctx.server.force_start_next_wave().await?;
                Ok(CommandOutput::ok(vec![format!(
                    "Deployed Wave #{} (event: {}).",
                    wave,
                    ev.as_deref().unwrap_or("Standard Outbreak")
                )]))
            }
            _ => Err(CoreError::Validation("usage: /wave <status|start>".into())),
        }
    }
}

// --- /zombie ---
struct ZombieCmd {
    spec: CommandSpec,
}
impl ZombieCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "zombie".into(),
                aliases: vec!["spawn".into()],
                category: CommandCategory::Gameplay,
                permission: Some("admin.zombie.spawn".into()),
                usage: "/zombie spawn <ARCHETYPE_ID> [count]".into(),
                description: "Spawn configured zombie archetypes into the active arena.".into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for ZombieCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        _caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let sub = parsed
            .args
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if sub != "spawn" {
            return Err(CoreError::Validation(
                "usage: /zombie spawn <ARCHETYPE_ID> [count]".into(),
            ));
        }
        let arch = parsed
            .args
            .get(1)
            .ok_or_else(|| CoreError::Validation("missing archetype id".into()))?
            .to_ascii_uppercase();
        let count: usize = parsed
            .args
            .get(2)
            .and_then(|s| s.parse().ok())
            .unwrap_or(1)
            .clamp(1, 25);
        let spawned = ctx.server.spawn_zombie(&arch, count).await?;
        Ok(CommandOutput::ok(vec![format!(
            "Spawned {spawned}x `{arch}` into active sector."
        )]))
    }
}

// --- /announce ---
struct AnnounceCmd {
    spec: CommandSpec,
}
impl AnnounceCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "announce".into(),
                aliases: vec!["say".into(), "broadcast".into()],
                category: CommandCategory::Server,
                permission: Some("admin.announce".into()),
                usage: "/announce <message>".into(),
                description: "Broadcast a priority containment transmission to all operators."
                    .into(),
                cooldown_secs: 1,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for AnnounceCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        if parsed.args.is_empty() {
            return Err(CoreError::Validation("usage: /announce <message>".into()));
        }
        let msg = parsed.args.join(" ");
        ctx.server.broadcast_announcement(&caller.label, &msg).await;
        Ok(CommandOutput::ok(vec![format!("[BROADCAST] {msg}")]))
    }
}

// --- /server ---
struct ServerCmd {
    spec: CommandSpec,
}
impl ServerCmd {
    fn new() -> Self {
        Self {
            spec: CommandSpec {
                name: "server".into(),
                aliases: vec!["srv".into()],
                category: CommandCategory::Server,
                permission: Some("server.info".into()),
                usage: "/server <info|list|reload|shutdown>".into(),
                description:
                    "Inspect shard status, list network servers, reload config, or shut down."
                        .into(),
                cooldown_secs: 2,
                requires_confirm: false,
            },
        }
    }
}
#[async_trait]
impl CommandHandler for ServerCmd {
    fn spec(&self) -> &CommandSpec {
        &self.spec
    }
    async fn execute(
        &self,
        caller: &CommandCaller,
        parsed: &ParsedCommand,
        ctx: &CommandContext,
    ) -> CoreResult<CommandOutput> {
        let sub = parsed
            .args
            .first()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_else(|| "info".into());

        match sub.as_str() {
            "info" => {
                let snap = ctx.server.world_snapshot().await;
                Ok(CommandOutput::ok(vec![
                    format!(
                        "Shard: {} ({})",
                        ctx.server.server_display_name(),
                        ctx.server.server_id()
                    ),
                    format!(
                        "  Tick: {} | Wave: {} ({:?}) | Players: {} | Zombies: {}",
                        snap.tick,
                        snap.wave_number,
                        snap.phase,
                        snap.players.len(),
                        snap.alive_zombies
                    ),
                ]))
            }
            "list" => {
                let servers = ctx.store.list_server_instances().await?;
                let mut lines = vec![format!("Registered Network Shards ({}):", servers.len())];
                for s in servers {
                    lines.push(format!(
                        "  {} [{}] {} | {}/{} players | mode={} | {}",
                        s.server_id,
                        s.region,
                        s.status,
                        s.current_players,
                        s.max_players,
                        s.mode,
                        s.endpoint
                    ));
                }
                Ok(CommandOutput::ok(lines))
            }
            "reload" => {
                if caller.source != crate::engine::CommandSource::Console {
                    if let Some(id) = caller.account_id {
                        let ranks = ctx.store.list_player_ranks(id).await?;
                        let reg = ctx.ranks.read().await;
                        if !reg.has_permission(
                            &ranks,
                            "server.reload",
                            Utc::now(),
                            ctx.server.server_id(),
                        ) {
                            return Err(CoreError::Forbidden("server.reload".into()));
                        }
                    }
                }
                let msg = ctx.server.reload_content().await?;
                Ok(CommandOutput::ok(vec![msg]))
            }
            "shutdown" => {
                if parsed.dry_run {
                    return Ok(CommandOutput::dry_run(vec![
                        "DRY-RUN: Would initiate graceful server shutdown and flush player state."
                            .into(),
                    ]));
                }
                if !parsed.confirm {
                    return Err(CoreError::Validation(
                        "server shutdown requires `--confirm`".into(),
                    ));
                }
                ctx.server
                    .request_shutdown("operator shutdown command")
                    .await;
                Ok(CommandOutput::ok(vec![
                    "Graceful shutdown initiated.".into()
                ]))
            }
            _ => Err(CoreError::Validation(
                "usage: /server <info|list|reload|shutdown>".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::CommandSource;
    use crate::runtime::ServerControlBridge;
    use std::path::PathBuf;
    use zs_core::ContentPack;
    use zs_core::GameplayConfig;
    use zs_persistence::{PlatformStore, SqliteStore};
    use zs_progression::ProgressionEngine;
    use zs_ranks::RankRegistry;
    use zs_zombie::{WavePhase, WorldSnapshot};

    struct MockBridge;
    #[async_trait]
    impl ServerControlBridge for MockBridge {
        fn server_id(&self) -> &str {
            "sector-01-alpha"
        }
        fn server_display_name(&self) -> &str {
            "SECTOR-01"
        }
        async fn list_online_players(&self) -> Vec<crate::runtime::OnlinePlayerSummary> {
            vec![]
        }
        async fn kick_online_player(&self, _: zs_core::AccountId, _: &str) -> bool {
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
            Ok("reloaded".into())
        }
        async fn request_shutdown(&self, _: &str) {}
    }

    #[tokio::test]
    async fn privilege_firewall_and_dry_run_work_in_commands() {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let content_dir = manifest_dir
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("config/content");
        let pack = ContentPack::load_from_dir(content_dir).unwrap();
        let ranks = Arc::new(tokio::sync::RwLock::new(
            RankRegistry::from_definitions(pack.ranks, pack.synergies).unwrap(),
        ));
        let store = Arc::new(SqliteStore::connect("sqlite::memory:", 1).await.unwrap());
        let prog = Arc::new(ProgressionEngine::from_config(&GameplayConfig::default()));
        let bridge: Arc<dyn ServerControlBridge> = Arc::new(MockBridge);

        let mut engine = CommandEngine::new();
        register_builtin_commands(&mut engine);

        let pw = zs_persistence::hash_password("TestPass123!").unwrap();
        let player = store
            .create_account("SoldierOne", &pw, "RECON-ASSET")
            .await
            .unwrap();
        // Give player top supporter rank — still MUST NOT be able to ban!
        store
            .grant_rank(player.id, "OMEGA-SPONSOR", None, "supporter", None, None)
            .await
            .unwrap();

        let player_caller = CommandCaller {
            account_id: Some(player.id),
            label: player.username.clone(),
            source: CommandSource::InGame,
        };
        let denied = engine
            .dispatch(
                &player_caller,
                "/ban SoldierOne test --confirm",
                store.clone(),
                ranks.clone(),
                prog.clone(),
                bridge.clone(),
            )
            .await;
        assert!(matches!(denied, Err(CoreError::Forbidden(_))));

        // Console dry-run succeeds without banning
        let dry = engine
            .dispatch(
                &CommandCaller::console(),
                "/ban SoldierOne \"test reason\" --dry-run",
                store.clone(),
                ranks.clone(),
                prog.clone(),
                bridge.clone(),
            )
            .await
            .unwrap();
        assert!(dry.dry_run);
        assert!(store
            .list_punishments(player.id, 10)
            .await
            .unwrap()
            .is_empty());
    }
}
