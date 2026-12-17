pub mod hive_mind;
pub mod simulation;

pub use hive_mind::{HiveBlackboard, SquadTelemetry};
pub use simulation::{
    CombatHitOutcome, FireIntent, PlayerEntityState, WavePhase, WorldSnapshot, ZombieEntityState,
    ZombieWorld,
};
