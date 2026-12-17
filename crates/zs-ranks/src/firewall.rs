use zs_core::{AuthorityTier, CoreError, CoreResult, PermissionEffect, RankDefinition};

const STAFF_PREFIXES: &[&str] = &["mod.", "admin.", "server.", "staff.", "infra."];

/// Returns true if a permission node is a governance/administrative authority node.
pub fn is_staff_restricted_permission(node: &str) -> bool {
    let normalized = node.trim().to_ascii_lowercase();
    if normalized == "*" {
        return true;
    }
    STAFF_PREFIXES
        .iter()
        .any(|prefix| normalized.starts_with(prefix))
}

/// Enforces the Privilege Firewall:
/// PlayerIdentity ranks (supporters, veterans, seasonal badges) can NEVER hold
/// or grant administrative, moderation, or server-infrastructure permissions.
pub fn validate_rank_firewall(rank: &RankDefinition) -> CoreResult<()> {
    if rank.authority_tier == AuthorityTier::PlayerIdentity {
        for rule in &rank.permissions {
            if rule.effect == PermissionEffect::Allow && is_staff_restricted_permission(&rule.node)
            {
                return Err(CoreError::SecurityViolation(format!(
                    "Privilege Firewall blocked `{}` on PlayerIdentity rank `{}`",
                    rule.node, rank.id
                )));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use zs_core::content::RankPermissionRule;

    #[test]
    fn firewall_blocks_admin_node_on_player_rank() {
        let rank = RankDefinition {
            id: "OMEGA-SPONSOR".into(),
            display_name: "Omega Sponsor".into(),
            short_tag: "[Ω]".into(),
            color_hex: "#F59E0B".into(),
            badge: "omega".into(),
            authority_tier: AuthorityTier::PlayerIdentity,
            priority: 150,
            inherits_from: vec![],
            permissions: vec![RankPermissionRule {
                node: "mod.ban.perm".into(),
                effect: PermissionEffect::Allow,
                scope_server_id: None,
            }],
            min_level_requirement: None,
            description: String::new(),
        };
        assert!(validate_rank_firewall(&rank).is_err());
    }
}
