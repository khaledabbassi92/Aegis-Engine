use crate::firewall::{is_staff_restricted_permission, validate_rank_firewall};
use crate::models::{EffectiveIdentity, PlayerRankAssignment, RankDisplayBadge};
use chrono::{DateTime, Utc};
use std::collections::{HashMap, HashSet};
use zs_core::content::{RankDefinition, RankSynergyDefinition};
use zs_core::{AccountId, AuthorityTier, CoreError, CoreResult, PermissionEffect};

#[derive(Debug, Clone)]
pub struct RankRegistry {
    ranks: HashMap<String, RankDefinition>,
    synergies: Vec<RankSynergyDefinition>,
}

impl RankRegistry {
    pub fn from_definitions(
        ranks: Vec<RankDefinition>,
        synergies: Vec<RankSynergyDefinition>,
    ) -> CoreResult<Self> {
        let mut map = HashMap::new();
        for rank in ranks {
            validate_rank_firewall(&rank)?;
            if map.contains_key(&rank.id) {
                return Err(CoreError::Config(format!("duplicate rank id `{}`", rank.id)));
            }
            map.insert(rank.id.clone(), rank);
        }

        let registry = Self {
            ranks: map,
            synergies,
        };
        registry.validate_inheritance_dag()?;
        Ok(registry)
    }

    pub fn get(&self, rank_id: &str) -> Option<&RankDefinition> {
        self.ranks.get(rank_id)
    }

    pub fn all_ranks(&self) -> Vec<&RankDefinition> {
        let mut list: Vec<_> = self.ranks.values().collect();
        list.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        list
    }

    pub fn all_synergies(&self) -> &[RankSynergyDefinition] {
        &self.synergies
    }

    /// Validates that inheritance links exist, form no cycles, and NEVER allow a
    /// PlayerIdentity rank to inherit from a Staff authority role.
    fn validate_inheritance_dag(&self) -> CoreResult<()> {
        for rank in self.ranks.values() {
            for parent_id in &rank.inherits_from {
                let parent = self.ranks.get(parent_id).ok_or_else(|| {
                    CoreError::Config(format!(
                        "rank `{}` inherits from unknown rank `{parent_id}`",
                        rank.id
                    ))
                })?;
                if rank.authority_tier == AuthorityTier::PlayerIdentity
                    && parent.authority_tier == AuthorityTier::Staff
                {
                    return Err(CoreError::SecurityViolation(format!(
                        "Privilege Firewall blocked PlayerIdentity rank `{}` inheriting Staff role `{}`",
                        rank.id, parent.id
                    )));
                }
            }
            // Cycle check via DFS
            let mut visiting = HashSet::new();
            let mut visited = HashSet::new();
            self.dfs_cycle_check(&rank.id, &mut visiting, &mut visited)?;
        }
        Ok(())
    }

    fn dfs_cycle_check(
        &self,
        id: &str,
        visiting: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> CoreResult<()> {
        if visited.contains(id) {
            return Ok(());
        }
        if !visiting.insert(id.to_string()) {
            return Err(CoreError::Config(format!(
                "rank inheritance cycle detected involving `{id}`"
            )));
        }
        if let Some(rank) = self.ranks.get(id) {
            for parent in &rank.inherits_from {
                self.dfs_cycle_check(parent, visiting, visited)?;
            }
        }
        visiting.remove(id);
        visited.insert(id.to_string());
        Ok(())
    }

    /// Expands all active ranks (including inherited parent ranks) for a player on a server.
    pub fn expand_active_ranks<'a>(
        &'a self,
        assignments: &[PlayerRankAssignment],
        now: DateTime<Utc>,
        server_id: &str,
    ) -> Vec<&'a RankDefinition> {
        let mut collected: HashMap<String, &'a RankDefinition> = HashMap::new();
        let mut stack: Vec<String> = assignments
            .iter()
            .filter(|a| a.is_active_at(now, server_id))
            .map(|a| a.rank_id.clone())
            .collect();

        while let Some(rank_id) = stack.pop() {
            if collected.contains_key(&rank_id) {
                continue;
            }
            if let Some(def) = self.ranks.get(&rank_id) {
                collected.insert(rank_id.clone(), def);
                for parent in &def.inherits_from {
                    if !collected.contains_key(parent) {
                        stack.push(parent.clone());
                    }
                }
            }
        }

        let mut list: Vec<_> = collected.into_values().collect();
        list.sort_by(|a, b| b.priority.cmp(&a.priority).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// Evaluates whether a player holds `permission_node` on `server_id` at `now`.
    /// Resolution order:
    /// 1. Collect all active & inherited ranks matching `server_id`.
    /// 2. Privilege Firewall double-check: PlayerIdentity ranks can never authorize staff nodes.
    /// 3. Highest priority rule matching the node wins; at equal priority, `Deny` overrides `Allow`.
    pub fn has_permission(
        &self,
        assignments: &[PlayerRankAssignment],
        permission_node: &str,
        now: DateTime<Utc>,
        server_id: &str,
    ) -> bool {
        let active = self.expand_active_ranks(assignments, now, server_id);
        let staff_restricted = is_staff_restricted_permission(permission_node);

        let mut best_match: Option<(i32, PermissionEffect)> = None;

        for rank in active {
            if staff_restricted && rank.authority_tier != AuthorityTier::Staff {
                continue;
            }
            for rule in &rank.permissions {
                if let Some(scoped) = &rule.scope_server_id {
                    if scoped != server_id {
                        continue;
                    }
                }
                if !permission_matches(&rule.node, permission_node) {
                    continue;
                }
                // Specificity bonus for exact matches over wildcards at identical rank priority
                let specificity = if rule.node == permission_node { 1 } else { 0 };
                let effective_priority = rank.priority * 10 + specificity;

                match best_match {
                    None => best_match = Some((effective_priority, rule.effect)),
                    Some((best_p, best_eff)) => {
                        if effective_priority > best_p {
                            best_match = Some((effective_priority, rule.effect));
                        } else if effective_priority == best_p && rule.effect == PermissionEffect::Deny
                        {
                            best_match = Some((effective_priority, PermissionEffect::Deny));
                        } else if effective_priority == best_p
                            && best_eff == PermissionEffect::Allow
                            && rule.effect == PermissionEffect::Allow
                        {
                            best_match = Some((effective_priority, PermissionEffect::Allow));
                        }
                    }
                }
            }
        }

        matches!(best_match, Some((_, PermissionEffect::Allow)))
    }

    /// Computes player-facing display badges, separated from staff authority badges,
    /// plus any unlocked rank combination synergies.
    pub fn effective_identity(
        &self,
        account_id: AccountId,
        assignments: &[PlayerRankAssignment],
        now: DateTime<Utc>,
        server_id: &str,
    ) -> EffectiveIdentity {
        let direct_active_ids: HashSet<String> = assignments
            .iter()
            .filter(|a| a.is_active_at(now, server_id))
            .map(|a| a.rank_id.clone())
            .collect();

        let mut player_ranks = Vec::new();
        let mut staff_roles = Vec::new();

        for id in &direct_active_ids {
            if let Some(def) = self.ranks.get(id) {
                let badge = RankDisplayBadge {
                    rank_id: def.id.clone(),
                    display_name: def.display_name.clone(),
                    short_tag: def.short_tag.clone(),
                    color_hex: def.color_hex.clone(),
                    badge: def.badge.clone(),
                    authority_tier: def.authority_tier,
                    priority: def.priority,
                };
                match def.authority_tier {
                    AuthorityTier::PlayerIdentity => player_ranks.push(badge),
                    AuthorityTier::Staff => staff_roles.push(badge),
                }
            }
        }

        player_ranks.sort_by(|a, b| b.priority.cmp(&a.priority));
        staff_roles.sort_by(|a, b| b.priority.cmp(&a.priority));

        let primary_identity = player_ranks.first().cloned();

        // Evaluate synergies strictly across active PlayerIdentity ranks
        let active_player_ids: HashSet<&str> = player_ranks
            .iter()
            .map(|b| b.rank_id.as_str())
            .collect();

        let mut unlocked_synergies = Vec::new();
        let mut cosmetic_tags = Vec::new();
        for syn in &self.synergies {
            if !syn.required_ranks.is_empty()
                && syn
                    .required_ranks
                    .iter()
                    .all(|req| active_player_ids.contains(req.as_str()))
            {
                unlocked_synergies.push(syn.id.clone());
                cosmetic_tags.push(syn.cosmetic_loadout_tag.clone());
            }
        }

        EffectiveIdentity {
            account_id,
            primary_identity,
            player_ranks,
            staff_roles,
            unlocked_synergies,
            cosmetic_tags,
        }
    }
}

fn permission_matches(pattern: &str, target: &str) -> bool {
    if pattern == "*" || pattern == target {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix(".*") {
        return target == prefix || target.starts_with(&format!("{prefix}."));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use uuid::Uuid;
    use zs_core::content::RankPermissionRule;

    fn sample_registry() -> RankRegistry {
        let ranks = vec![
            RankDefinition {
                id: "BIO-PATRON".into(),
                display_name: "Bio-Containment Patron".into(),
                short_tag: "[BP-1]".into(),
                color_hex: "#38BDF8".into(),
                badge: "biohazard-shield".into(),
                authority_tier: AuthorityTier::PlayerIdentity,
                priority: 100,
                inherits_from: vec![],
                permissions: vec![RankPermissionRule {
                    node: "cosmetic.tag.bio_patron".into(),
                    effect: PermissionEffect::Allow,
                    scope_server_id: None,
                }],
                min_level_requirement: None,
                description: String::new(),
            },
            RankDefinition {
                id: "HAZMAT-VETERAN".into(),
                display_name: "Hazmat Veteran".into(),
                short_tag: "[HZ-3]".into(),
                color_hex: "#34D399".into(),
                badge: "respirator-seal".into(),
                authority_tier: AuthorityTier::PlayerIdentity,
                priority: 45,
                inherits_from: vec![],
                permissions: vec![RankPermissionRule {
                    node: "game.command.who".into(),
                    effect: PermissionEffect::Allow,
                    scope_server_id: None,
                }],
                min_level_requirement: Some(25),
                description: String::new(),
            },
            RankDefinition {
                id: "WATCH-OFFICER".into(),
                display_name: "Watch Officer".into(),
                short_tag: "[WO]".into(),
                color_hex: "#60A5FA".into(),
                badge: "watch-radar".into(),
                authority_tier: AuthorityTier::Staff,
                priority: 500,
                inherits_from: vec![],
                permissions: vec![
                    RankPermissionRule {
                        node: "mod.kick".into(),
                        effect: PermissionEffect::Allow,
                        scope_server_id: None,
                    },
                    RankPermissionRule {
                        node: "mod.ban.perm".into(),
                        effect: PermissionEffect::Deny,
                        scope_server_id: None,
                    },
                ],
                min_level_requirement: None,
                description: String::new(),
            },
        ];

        let synergies = vec![RankSynergyDefinition {
            id: "CONTAGION-SPECIALIST".into(),
            display_name: "Contagion Specialist".into(),
            short_tag: "[CS-X]".into(),
            color_hex: "#22D3EE".into(),
            required_ranks: vec!["HAZMAT-VETERAN".into(), "BIO-PATRON".into()],
            cosmetic_loadout_tag: "decon-protocol-cyan".into(),
            description: String::new(),
        }];

        RankRegistry::from_definitions(ranks, synergies).expect("valid registry")
    }

    #[test]
    fn simultaneous_ranks_synergy_and_expiration() {
        let reg = sample_registry();
        let now = Utc::now();
        let acct = Uuid::new_v4();

        let assignments = vec![
            PlayerRankAssignment {
                assignment_id: Uuid::new_v4(),
                account_id: acct,
                rank_id: "BIO-PATRON".into(),
                granted_by: None,
                reason: "Supporter".into(),
                granted_at: now,
                expires_at: Some(now + Duration::hours(12)),
                revoked_at: None,
                scope_server_id: None,
            },
            PlayerRankAssignment {
                assignment_id: Uuid::new_v4(),
                account_id: acct,
                rank_id: "HAZMAT-VETERAN".into(),
                granted_by: None,
                reason: "Reached lvl 25".into(),
                granted_at: now,
                expires_at: None,
                revoked_at: None,
                scope_server_id: Some("sector-01-alpha".into()),
            },
            PlayerRankAssignment {
                assignment_id: Uuid::new_v4(),
                account_id: acct,
                rank_id: "WATCH-OFFICER".into(),
                granted_by: None,
                reason: "Staff duty".into(),
                granted_at: now,
                expires_at: None,
                revoked_at: None,
                scope_server_id: None,
            },
        ];

        assert!(reg.has_permission(&assignments, "cosmetic.tag.bio_patron", now, "sector-01-alpha"));
        assert!(reg.has_permission(&assignments, "game.command.who", now, "sector-01-alpha"));
        assert!(!reg.has_permission(&assignments, "game.command.who", now, "sector-02-beta"));
        assert!(reg.has_permission(&assignments, "mod.kick", now, "sector-01-alpha"));
        assert!(!reg.has_permission(&assignments, "mod.ban.perm", now, "sector-01-alpha"));

        let id_view = reg.effective_identity(acct, &assignments, now, "sector-01-alpha");
        assert_eq!(id_view.player_ranks.len(), 2);
        assert_eq!(id_view.staff_roles.len(), 1);
        assert_eq!(id_view.unlocked_synergies, vec!["CONTAGION-SPECIALIST"]);

        // After 13 hours, temporary BIO-PATRON expires
        let later = now + Duration::hours(13);
        assert!(!reg.has_permission(&assignments, "cosmetic.tag.bio_patron", later, "sector-01-alpha"));
        let later_view = reg.effective_identity(acct, &assignments, later, "sector-01-alpha");
        assert!(later_view.unlocked_synergies.is_empty());
    }
}
