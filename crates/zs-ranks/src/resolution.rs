//! Authority resolution and diagnostics.
//!
//! [`RankRegistry::has_permission`] answers *whether*; this module answers *why*. It separates
//! what an account holds **directly** (assignments) from what it holds **by inheritance**,
//! reports assignments that are present but not in force (revoked, expired, other shard), and
//! explains individual permission decisions rule by rule.
//!
//! The explanation algorithm mirrors `has_permission` exactly (a property test enforces that),
//! so diagnostics can never disagree with enforcement.

use crate::engine::{permission_matches, RankRegistry};
use crate::firewall::is_staff_restricted_permission;
use crate::models::PlayerRankAssignment;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;
use zs_core::{AccountId, AuthorityTier, PermissionEffect};

/// Cap on distinct inheritance chains reported per rank, guarding against pathological DAGs.
const MAX_CHAINS_PER_RANK: usize = 8;

#[derive(Debug, Clone, Serialize)]
pub struct DirectGrant {
    pub assignment_id: Uuid,
    pub scope_server_id: Option<String>,
    pub granted_at: DateTime<Utc>,
    pub expires_at: Option<DateTime<Utc>>,
    pub granted_by: Option<AccountId>,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ResolvedRank {
    pub rank_id: String,
    pub display_name: String,
    pub short_tag: String,
    pub authority_tier: AuthorityTier,
    pub priority: i32,
    /// Assignments that grant this rank directly (empty if held only by inheritance).
    pub direct: Vec<DirectGrant>,
    /// Chains from a directly held rank down to this one, e.g. `["OVERSEER", "SITE-DIRECTOR"]`.
    pub inherited_via: Vec<Vec<String>>,
}

impl ResolvedRank {
    pub fn is_direct(&self) -> bool {
        !self.direct.is_empty()
    }
    pub fn is_inherited_only(&self) -> bool {
        self.direct.is_empty()
    }
    /// Shortest inheritance chain, or empty when the rank is held directly.
    pub fn shortest_chain(&self) -> Vec<String> {
        if self.is_direct() {
            return Vec::new();
        }
        self.inherited_via
            .iter()
            .min_by_key(|c| c.len())
            .cloned()
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InactiveReason {
    Revoked,
    Expired,
    ScopedToOtherServer,
}

impl InactiveReason {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Revoked => "REVOKED",
            Self::Expired => "EXPIRED",
            Self::ScopedToOtherServer => "OTHER-SHARD",
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct InactiveAssignment {
    pub assignment: PlayerRankAssignment,
    pub reason: InactiveReason,
}

/// One permission rule in force, after rank priority and scope are applied.
#[derive(Debug, Clone, Serialize)]
pub struct EffectiveRule {
    pub node: String,
    pub effect: PermissionEffect,
    pub from_rank: String,
    pub rank_priority: i32,
    pub rule_scope_server_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct AuthorityReport {
    pub account_id: AccountId,
    pub server_id: String,
    pub evaluated_at: DateTime<Utc>,
    /// Every rank in force (direct and inherited), highest priority first.
    pub resolved: Vec<ResolvedRank>,
    /// Assignments that exist but are not in force right now, newest first.
    pub inactive: Vec<InactiveAssignment>,
    /// Active assignments naming a rank the loaded content does not define (they grant nothing).
    pub unknown_rank_ids: Vec<String>,
    pub highest_staff_rank: Option<String>,
    pub highest_staff_priority: Option<i32>,
    /// Best rule per permission node pattern. For a concrete node use `explain_permission`.
    pub effective_rules: Vec<EffectiveRule>,
}

impl AuthorityReport {
    pub fn direct(&self) -> impl Iterator<Item = &ResolvedRank> {
        self.resolved.iter().filter(|r| r.is_direct())
    }
    pub fn inherited_only(&self) -> impl Iterator<Item = &ResolvedRank> {
        self.resolved.iter().filter(|r| r.is_inherited_only())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Allowed,
    Denied,
    /// No rule matched: denied by default.
    NoMatchingRule,
}

#[derive(Debug, Clone, Serialize)]
pub struct CandidateRule {
    pub rank_id: String,
    /// Chain to the rank from a directly held one; empty when held directly.
    pub via: Vec<String>,
    pub rule_node: String,
    pub effect: PermissionEffect,
    pub rule_scope_server_id: Option<String>,
    pub effective_priority: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct IgnoredRule {
    pub rank_id: String,
    pub rule_node: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PermissionExplanation {
    pub node: String,
    pub server_id: String,
    pub allowed: bool,
    pub decision: PermissionDecision,
    pub staff_restricted: bool,
    /// Rules that took part, best first. The first entry decided the outcome.
    pub considered: Vec<CandidateRule>,
    /// Matching rules that did not take part, with the reason.
    pub ignored: Vec<IgnoredRule>,
    pub summary: String,
}

impl RankRegistry {
    /// Full authority picture for one account on one server at one instant.
    pub fn resolve_authority(
        &self,
        account_id: AccountId,
        assignments: &[PlayerRankAssignment],
        now: DateTime<Utc>,
        server_id: &str,
    ) -> AuthorityReport {
        let mut direct_by_rank: BTreeMap<&str, Vec<DirectGrant>> = BTreeMap::new();
        let mut inactive = Vec::new();
        let mut unknown: Vec<String> = Vec::new();

        for a in assignments {
            if a.is_active_at(now, server_id) {
                if self.ranks.contains_key(&a.rank_id) {
                    direct_by_rank
                        .entry(a.rank_id.as_str())
                        .or_default()
                        .push(DirectGrant {
                            assignment_id: a.assignment_id,
                            scope_server_id: a.scope_server_id.clone(),
                            granted_at: a.granted_at,
                            expires_at: a.expires_at,
                            granted_by: a.granted_by,
                            reason: a.reason.clone(),
                        });
                } else if !unknown.contains(&a.rank_id) {
                    unknown.push(a.rank_id.clone());
                }
            } else {
                let reason = if a.revoked_at.is_some() {
                    InactiveReason::Revoked
                } else if a.expires_at.is_some_and(|e| e <= now) {
                    InactiveReason::Expired
                } else {
                    InactiveReason::ScopedToOtherServer
                };
                inactive.push(InactiveAssignment {
                    assignment: a.clone(),
                    reason,
                });
            }
        }
        inactive.sort_by(|a, b| b.assignment.granted_at.cmp(&a.assignment.granted_at));

        // Inheritance chains from every directly held rank.
        let mut chains: HashMap<String, Vec<Vec<String>>> = HashMap::new();
        for root in direct_by_rank.keys() {
            let mut path = vec![root.to_string()];
            self.collect_chains(root, &mut path, &mut chains);
        }

        let mut ids: HashSet<String> = direct_by_rank.keys().map(|k| k.to_string()).collect();
        ids.extend(chains.keys().cloned());

        let mut resolved: Vec<ResolvedRank> = ids
            .into_iter()
            .filter_map(|id| {
                let def = self.ranks.get(&id)?;
                Some(ResolvedRank {
                    rank_id: id.clone(),
                    display_name: def.display_name.clone(),
                    short_tag: def.short_tag.clone(),
                    authority_tier: def.authority_tier,
                    priority: def.priority,
                    direct: direct_by_rank.remove(id.as_str()).unwrap_or_default(),
                    inherited_via: chains.remove(&id).unwrap_or_default(),
                })
            })
            .collect();
        resolved.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.rank_id.cmp(&b.rank_id))
        });

        let top_staff = resolved
            .iter()
            .filter(|r| r.authority_tier == AuthorityTier::Staff)
            .max_by_key(|r| r.priority);

        // Best rule per node pattern.
        let mut best: BTreeMap<String, EffectiveRule> = BTreeMap::new();
        for r in &resolved {
            let def = &self.ranks[&r.rank_id];
            for rule in &def.permissions {
                if rule
                    .scope_server_id
                    .as_deref()
                    .is_some_and(|s| s != server_id)
                {
                    continue;
                }
                if def.authority_tier != AuthorityTier::Staff
                    && is_staff_restricted_permission(&rule.node)
                {
                    continue;
                }
                let candidate = EffectiveRule {
                    node: rule.node.clone(),
                    effect: rule.effect,
                    from_rank: def.id.clone(),
                    rank_priority: def.priority,
                    rule_scope_server_id: rule.scope_server_id.clone(),
                };
                match best.get(&rule.node) {
                    Some(cur)
                        if cur.rank_priority > candidate.rank_priority
                            || (cur.rank_priority == candidate.rank_priority
                                && cur.effect == PermissionEffect::Deny) => {}
                    _ => {
                        best.insert(rule.node.clone(), candidate);
                    }
                }
            }
        }

        AuthorityReport {
            account_id,
            server_id: server_id.to_string(),
            evaluated_at: now,
            highest_staff_rank: top_staff.map(|r| r.rank_id.clone()),
            highest_staff_priority: top_staff.map(|r| r.priority),
            resolved,
            inactive,
            unknown_rank_ids: unknown,
            effective_rules: best.into_values().collect(),
        }
    }

    fn collect_chains(
        &self,
        id: &str,
        path: &mut Vec<String>,
        out: &mut HashMap<String, Vec<Vec<String>>>,
    ) {
        let entry = out.entry(id.to_string()).or_default();
        // A directly held rank gets an empty `inherited_via`; only descendants record a chain.
        if path.len() > 1 && entry.len() < MAX_CHAINS_PER_RANK && !entry.contains(path) {
            entry.push(path.clone());
        }
        let Some(def) = self.ranks.get(id) else {
            return;
        };
        for parent in &def.inherits_from {
            if path.contains(parent) {
                continue; // cycles are rejected at load; this is belt and braces
            }
            path.push(parent.clone());
            self.collect_chains(parent, path, out);
            path.pop();
        }
    }

    /// Explains the decision `has_permission` would make for `node`.
    pub fn explain_permission(
        &self,
        assignments: &[PlayerRankAssignment],
        node: &str,
        now: DateTime<Utc>,
        server_id: &str,
    ) -> PermissionExplanation {
        let report = self.resolve_authority(AccountId::nil(), assignments, now, server_id);
        let staff_restricted = is_staff_restricted_permission(node);

        let mut considered: Vec<CandidateRule> = Vec::new();
        let mut ignored: Vec<IgnoredRule> = Vec::new();

        for r in &report.resolved {
            let def = &self.ranks[&r.rank_id];
            for rule in &def.permissions {
                if !permission_matches(&rule.node, node) {
                    continue;
                }
                if staff_restricted && def.authority_tier != AuthorityTier::Staff {
                    ignored.push(IgnoredRule {
                        rank_id: def.id.clone(),
                        rule_node: rule.node.clone(),
                        reason: "Privilege Firewall: player-identity ranks can never authorize staff-restricted nodes".into(),
                    });
                    continue;
                }
                if let Some(scoped) = &rule.scope_server_id {
                    if scoped != server_id {
                        ignored.push(IgnoredRule {
                            rank_id: def.id.clone(),
                            rule_node: rule.node.clone(),
                            reason: format!(
                                "rule is scoped to server `{scoped}`, evaluating `{server_id}`"
                            ),
                        });
                        continue;
                    }
                }
                let specificity = i32::from(rule.node == node);
                considered.push(CandidateRule {
                    rank_id: def.id.clone(),
                    via: r.shortest_chain(),
                    rule_node: rule.node.clone(),
                    effect: rule.effect,
                    rule_scope_server_id: rule.scope_server_id.clone(),
                    effective_priority: def.priority * 10 + specificity,
                });
            }
        }

        // Highest effective priority first; at equal priority Deny sorts before Allow.
        considered.sort_by(|a, b| {
            b.effective_priority
                .cmp(&a.effective_priority)
                .then_with(|| {
                    let rank = |e: PermissionEffect| i32::from(e == PermissionEffect::Allow);
                    rank(a.effect).cmp(&rank(b.effect))
                })
                .then_with(|| a.rank_id.cmp(&b.rank_id))
        });

        let (decision, summary) = match considered.first() {
            None => (
                PermissionDecision::NoMatchingRule,
                format!("`{node}` is denied: no rank in force carries a matching rule"),
            ),
            Some(w) => {
                let how = if w.via.is_empty() {
                    format!("held directly as {}", w.rank_id)
                } else {
                    format!("inherited ({})", w.via.join(" -> "))
                };
                match w.effect {
                    PermissionEffect::Allow => (
                        PermissionDecision::Allowed,
                        format!(
                            "`{node}` is allowed by rule `{}` of {} ({how})",
                            w.rule_node, w.rank_id
                        ),
                    ),
                    PermissionEffect::Deny => (
                        PermissionDecision::Denied,
                        format!(
                            "`{node}` is explicitly denied by rule `{}` of {} ({how})",
                            w.rule_node, w.rank_id
                        ),
                    ),
                }
            }
        };

        PermissionExplanation {
            node: node.to_string(),
            server_id: server_id.to_string(),
            allowed: decision == PermissionDecision::Allowed,
            decision,
            staff_restricted,
            considered,
            ignored,
            summary,
        }
    }

    /// Ranks the actor may grant or revoke under the staff hierarchy rule.
    pub fn manageable_ranks(
        &self,
        actor_assignments: &[PlayerRankAssignment],
        now: DateTime<Utc>,
        server_id: &str,
    ) -> Vec<&zs_core::RankDefinition> {
        self.all_ranks()
            .into_iter()
            .filter(|r| {
                self.can_actor_manage_rank(actor_assignments, &r.id, now, server_id)
                    .is_ok()
            })
            .collect()
    }

    /// Renders the rank hierarchy as an indented tree, one section per authority tier.
    ///
    /// Roots are the ranks nobody inherits from (the most senior in each chain); children are the
    /// ranks they inherit permissions from.
    pub fn hierarchy_lines(&self) -> Vec<String> {
        let mut inherited_by_someone: HashSet<&str> = HashSet::new();
        for r in self.ranks.values() {
            for p in &r.inherits_from {
                inherited_by_someone.insert(p.as_str());
            }
        }
        let mut lines = Vec::new();
        for (tier, title) in [
            (AuthorityTier::Staff, "STAFF AUTHORITY (governance layer)"),
            (
                AuthorityTier::PlayerIdentity,
                "PLAYER IDENTITY (cosmetic layer)",
            ),
        ] {
            lines.push(title.to_string());
            let mut roots: Vec<_> = self
                .all_ranks()
                .into_iter()
                .filter(|r| {
                    r.authority_tier == tier && !inherited_by_someone.contains(r.id.as_str())
                })
                .collect();
            roots.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
            if roots.is_empty() {
                lines.push("  (none)".into());
            }
            let mut seen = HashSet::new();
            for root in roots {
                self.render_node(&root.id, 1, &mut seen, &mut lines);
            }
        }
        lines
    }

    fn render_node(
        &self,
        id: &str,
        depth: usize,
        seen: &mut HashSet<String>,
        lines: &mut Vec<String>,
    ) {
        let Some(def) = self.ranks.get(id) else {
            return;
        };
        let indent = "  ".repeat(depth);
        let again = !seen.insert(id.to_string());
        lines.push(format!(
            "{indent}{} {} (prio {}){}",
            def.short_tag,
            def.id,
            def.priority,
            if again { "  [shown above]" } else { "" }
        ));
        if again {
            return;
        }
        for parent in &def.inherits_from {
            lines.push(format!("{indent}  inherits:"));
            self.render_node(parent, depth + 2, seen, lines);
        }
    }
}
