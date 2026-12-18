pub mod engine;
pub mod firewall;
pub mod models;
pub mod resolution;

pub use engine::RankRegistry;
pub use firewall::{is_staff_restricted_permission, validate_rank_firewall};
pub use models::{EffectiveIdentity, PlayerRankAssignment, RankAuditEntry, RankDisplayBadge};
pub use resolution::{
    AuthorityReport, CandidateRule, DirectGrant, EffectiveRule, IgnoredRule, InactiveAssignment,
    InactiveReason, PermissionDecision, PermissionExplanation, ResolvedRank,
};
