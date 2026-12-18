use chrono::{Duration, Utc};
use proptest::prelude::*;
use std::path::PathBuf;
use uuid::Uuid;
use zs_core::content::{RankDefinition, RankPermissionRule};
use zs_core::{AuthorityTier, ContentPack, PermissionEffect};
use zs_ranks::{InactiveReason, PermissionDecision, PlayerRankAssignment, RankRegistry};

const SERVER: &str = "sector-01-alpha";

fn real_registry() -> RankRegistry {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../config/content");
    let pack = ContentPack::load_from_dir(dir).expect("content pack");
    RankRegistry::from_definitions(pack.ranks, pack.synergies).expect("registry")
}

fn assign(rank: &str) -> PlayerRankAssignment {
    PlayerRankAssignment {
        assignment_id: Uuid::now_v7(),
        account_id: Uuid::nil(),
        rank_id: rank.into(),
        granted_by: None,
        reason: "test".into(),
        granted_at: Utc::now() - Duration::days(1),
        expires_at: None,
        revoked_at: None,
        scope_server_id: None,
    }
}

#[test]
fn overseer_directly_held_staff_chain_is_inherited() {
    let reg = real_registry();
    let report = reg.resolve_authority(Uuid::nil(), &[assign("OVERSEER")], Utc::now(), SERVER);

    let direct: Vec<_> = report.direct().map(|r| r.rank_id.as_str()).collect();
    assert_eq!(direct, vec!["OVERSEER"]);

    let inherited: Vec<_> = report
        .inherited_only()
        .map(|r| (r.rank_id.as_str(), r.shortest_chain()))
        .collect();
    assert_eq!(
        inherited,
        vec![
            (
                "SITE-DIRECTOR",
                vec!["OVERSEER".to_string(), "SITE-DIRECTOR".into()]
            ),
            (
                "SECTOR-WARDEN",
                vec![
                    "OVERSEER".to_string(),
                    "SITE-DIRECTOR".into(),
                    "SECTOR-WARDEN".into()
                ]
            ),
            (
                "WATCH-OFFICER",
                vec![
                    "OVERSEER".to_string(),
                    "SITE-DIRECTOR".into(),
                    "SECTOR-WARDEN".into(),
                    "WATCH-OFFICER".into()
                ]
            ),
        ]
    );
    assert_eq!(report.highest_staff_rank.as_deref(), Some("OVERSEER"));
    assert_eq!(report.highest_staff_priority, Some(1000));
}

#[test]
fn directly_held_lower_rank_is_not_reported_as_inherited_only() {
    let reg = real_registry();
    let report = reg.resolve_authority(
        Uuid::nil(),
        &[assign("OVERSEER"), assign("SECTOR-WARDEN")],
        Utc::now(),
        SERVER,
    );
    let warden = report
        .resolved
        .iter()
        .find(|r| r.rank_id == "SECTOR-WARDEN")
        .unwrap();
    assert!(
        warden.is_direct(),
        "an explicit assignment must show as direct even if also inherited"
    );
    assert!(
        !warden.inherited_via.is_empty(),
        "but its inheritance path is still reported"
    );
}

#[test]
fn duplicate_active_rows_collapse_to_one_rank_with_two_grants() {
    // Legacy databases could contain this; resolution must stay correct while they are repaired.
    let reg = real_registry();
    let report = reg.resolve_authority(
        Uuid::nil(),
        &[assign("OVERSEER"), assign("OVERSEER")],
        Utc::now(),
        SERVER,
    );
    let ov: Vec<_> = report
        .resolved
        .iter()
        .filter(|r| r.rank_id == "OVERSEER")
        .collect();
    assert_eq!(ov.len(), 1);
    assert_eq!(ov[0].direct.len(), 2);
}

#[test]
fn inactive_assignments_are_classified() {
    let reg = real_registry();
    let now = Utc::now();
    let mut revoked = assign("SITE-DIRECTOR");
    revoked.revoked_at = Some(now - Duration::hours(1));
    let mut expired = assign("SECTOR-WARDEN");
    expired.expires_at = Some(now - Duration::minutes(5));
    let mut elsewhere = assign("WATCH-OFFICER");
    elsewhere.scope_server_id = Some("sector-99".into());
    let ghost = assign("NOT-A-REAL-RANK");

    let report = reg.resolve_authority(
        Uuid::nil(),
        &[revoked, expired, elsewhere, ghost, assign("RECON-ASSET")],
        now,
        SERVER,
    );
    let reasons: Vec<_> = report
        .inactive
        .iter()
        .map(|i| (i.assignment.rank_id.as_str(), i.reason))
        .collect();
    assert!(reasons.contains(&("SITE-DIRECTOR", InactiveReason::Revoked)));
    assert!(reasons.contains(&("SECTOR-WARDEN", InactiveReason::Expired)));
    assert!(reasons.contains(&("WATCH-OFFICER", InactiveReason::ScopedToOtherServer)));
    assert_eq!(report.unknown_rank_ids, vec!["NOT-A-REAL-RANK".to_string()]);
    assert_eq!(
        report.highest_staff_priority, None,
        "nothing staff-level is in force"
    );
}

#[test]
fn explain_names_the_deciding_rule_and_inheritance_path() {
    let reg = real_registry();
    let now = Utc::now();

    // Allowed through inheritance: OVERSEER's `*` decides admin.rank.grant (SITE-DIRECTOR also
    // has it exactly; the exact rule on the lower rank loses to the higher rank's priority).
    let e = reg.explain_permission(&[assign("OVERSEER")], "admin.rank.grant", now, SERVER);
    assert!(e.allowed);
    assert_eq!(e.decision, PermissionDecision::Allowed);
    assert_eq!(e.considered[0].rank_id, "OVERSEER");
    assert_eq!(e.considered[0].rule_node, "*");
    assert!(e
        .considered
        .iter()
        .any(|c| c.rank_id == "SITE-DIRECTOR" && c.rule_node == "admin.rank.grant"));
    assert!(e.staff_restricted);

    // Allowed purely by inheritance: a SITE-DIRECTOR gets mod.warn from WATCH-OFFICER.
    let e = reg.explain_permission(&[assign("SITE-DIRECTOR")], "mod.warn", now, SERVER);
    assert!(e.allowed);
    assert_eq!(e.considered[0].rank_id, "WATCH-OFFICER");
    assert_eq!(
        e.considered[0].via,
        vec!["SITE-DIRECTOR", "SECTOR-WARDEN", "WATCH-OFFICER"]
    );
    assert!(e.summary.contains("inherited"), "{}", e.summary);

    // Not allowed: no matching rule.
    let e = reg.explain_permission(&[assign("WATCH-OFFICER")], "admin.rank.grant", now, SERVER);
    assert!(!e.allowed);
    assert_eq!(e.decision, PermissionDecision::NoMatchingRule);
    assert!(e.considered.is_empty());

    // A player-identity rank never produces a staff-node decision.
    let e = reg.explain_permission(&[assign("BIO-PATRON")], "admin.rank.grant", now, SERVER);
    assert!(!e.allowed);
}

fn synthetic_registry() -> RankRegistry {
    let rule = |node: &str, effect, scope: Option<&str>| RankPermissionRule {
        node: node.into(),
        effect,
        scope_server_id: scope.map(str::to_string),
    };
    let rank = |id: &str, prio, inherits: &[&str], rules| RankDefinition {
        id: id.into(),
        display_name: id.into(),
        short_tag: format!("[{id}]"),
        color_hex: "#fff".into(),
        badge: "b".into(),
        authority_tier: AuthorityTier::Staff,
        priority: prio,
        inherits_from: inherits.iter().map(|s| s.to_string()).collect(),
        permissions: rules,
        min_level_requirement: None,
        description: String::new(),
    };
    RankRegistry::from_definitions(
        vec![
            rank(
                "LOW",
                100,
                &[],
                vec![
                    rule("mod.*", PermissionEffect::Allow, None),
                    rule("mod.ban.perm", PermissionEffect::Deny, None),
                    rule("mod.local", PermissionEffect::Allow, Some("sector-99")),
                ],
            ),
            rank(
                "HIGH",
                200,
                &["LOW"],
                vec![rule("mod.ban.perm", PermissionEffect::Allow, None)],
            ),
        ],
        vec![],
    )
    .unwrap()
}

#[test]
fn explain_handles_deny_priority_and_scope_like_enforcement() {
    let reg = synthetic_registry();
    let now = Utc::now();

    // LOW alone: exact deny beats wildcard allow within the same rank (specificity bonus).
    let e = reg.explain_permission(&[assign("LOW")], "mod.ban.perm", now, SERVER);
    assert_eq!(e.decision, PermissionDecision::Denied);
    assert!(!reg.has_permission(&[assign("LOW")], "mod.ban.perm", now, SERVER));

    // HIGH's exact allow outranks the inherited deny.
    let e = reg.explain_permission(&[assign("HIGH")], "mod.ban.perm", now, SERVER);
    assert_eq!(e.decision, PermissionDecision::Allowed);
    assert_eq!(e.considered[0].rank_id, "HIGH");
    assert_eq!(e.considered[1].effect, PermissionEffect::Deny);

    // A rule scoped to another server is reported as ignored, not silently dropped.
    let e = reg.explain_permission(&[assign("LOW")], "mod.local", now, SERVER);
    assert!(e
        .ignored
        .iter()
        .any(|i| i.rule_node == "mod.local" && i.reason.contains("sector-99")));
    let e2 = reg.explain_permission(&[assign("LOW")], "mod.local", now, "sector-99");
    assert!(e2.allowed);
}

#[test]
fn hierarchy_lines_show_the_staff_chain_in_order() {
    let reg = real_registry();
    let lines = reg.hierarchy_lines();
    let text = lines.join("\n");
    let pos = |needle: &str| {
        text.find(needle)
            .unwrap_or_else(|| panic!("`{needle}` missing:\n{text}"))
    };
    assert!(pos("STAFF AUTHORITY") < pos("PLAYER IDENTITY"));
    assert!(pos("OVERSEER") < pos("SITE-DIRECTOR"));
    assert!(pos("SITE-DIRECTOR") < pos("SECTOR-WARDEN"));
    assert!(pos("SECTOR-WARDEN") < pos("WATCH-OFFICER"));
}

#[test]
fn manageable_ranks_respect_the_staff_hierarchy() {
    let reg = real_registry();
    let now = Utc::now();
    let ids = |assignments: &[PlayerRankAssignment]| -> Vec<String> {
        reg.manageable_ranks(assignments, now, SERVER)
            .iter()
            .map(|r| r.id.clone())
            .collect()
    };
    let director = ids(&[assign("SITE-DIRECTOR")]);
    assert!(director.contains(&"SECTOR-WARDEN".to_string()));
    assert!(director.contains(&"BIO-PATRON".to_string()));
    assert!(
        !director.contains(&"SITE-DIRECTOR".to_string()),
        "cannot manage own level"
    );
    assert!(
        !director.contains(&"OVERSEER".to_string()),
        "cannot escalate"
    );
    assert!(ids(&[assign("OVERSEER")]).contains(&"SITE-DIRECTOR".to_string()));
}

const NODES: &[&str] = &[
    "mod.warn",
    "mod.kick",
    "mod.ban.perm",
    "mod.ban.temp",
    "admin.rank.grant",
    "admin.rank.audit",
    "admin.wave.control",
    "server.restart",
    "game.command.help",
    "nonexistent.node",
    "*",
];

proptest! {
    /// The explanation must never disagree with enforcement, for any combination of
    /// assignments (including revoked/expired/foreign-scope/unknown ones) and any node.
    #[test]
    fn explanation_always_matches_enforcement(
        picks in proptest::collection::vec((0usize..64, 0u8..5), 0..8),
        node_idx in 0usize..NODES.len(),
    ) {
        let reg = real_registry();
        let all: Vec<String> = reg.all_ranks().iter().map(|r| r.id.clone()).collect();
        let now = Utc::now();
        let assignments: Vec<PlayerRankAssignment> = picks
            .iter()
            .map(|(i, state)| {
                let mut a = assign(&all[i % all.len()]);
                match state {
                    1 => a.revoked_at = Some(now - Duration::minutes(1)),
                    2 => a.expires_at = Some(now - Duration::minutes(1)),
                    3 => a.scope_server_id = Some("elsewhere".into()),
                    _ => {}
                }
                a
            })
            .collect();
        let node = NODES[node_idx];
        let explained = reg.explain_permission(&assignments, node, now, SERVER);
        prop_assert_eq!(explained.allowed, reg.has_permission(&assignments, node, now, SERVER));
    }
}
