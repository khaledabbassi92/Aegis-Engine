use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use zs_core::content::{MutationDefinition, ZombieTacticalRole};
use zs_core::{DamageType, Vec3};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SquadTelemetry {
    pub damage_by_type: HashMap<DamageType, f64>,
    pub total_damage: f64,
    pub precision_kills: u64,
    pub total_kills: u64,
    /// Rolling estimate [0.0, 1.0] of how stationary/clustered the squad has remained.
    pub camping_index: f32,
    pub squad_centroid: Vec3,
    pub last_centroid: Vec3,
}

impl SquadTelemetry {
    pub fn record_damage(&mut self, dtype: DamageType, amount: f64) {
        *self.damage_by_type.entry(dtype).or_insert(0.0) += amount;
        self.total_damage += amount;
    }

    pub fn dominant_damage_type(&self) -> Option<(DamageType, f64)> {
        if self.total_damage <= 1.0 {
            return None;
        }
        self.damage_by_type
            .iter()
            .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
            .map(|(k, v)| (*k, *v / self.total_damage))
    }

    pub fn update_squad_movement(&mut self, positions: &[Vec3], dt_secs: f32) {
        if positions.is_empty() {
            self.camping_index = (self.camping_index - 0.1 * dt_secs).max(0.0);
            return;
        }
        let mut sum = Vec3::default();
        for p in positions {
            sum.x += p.x;
            sum.y += p.y;
            sum.z += p.z;
        }
        let n = positions.len() as f32;
        let centroid = Vec3::new(sum.x / n, sum.y / n, sum.z / n);
        let moved = centroid.distance_to(&self.squad_centroid);
        self.last_centroid = self.squad_centroid;
        self.squad_centroid = centroid;

        // If squad centroid barely moves (<1.2m/s), ramp camping_index upward
        if moved < 1.2 * dt_secs {
            self.camping_index = (self.camping_index + 0.04 * dt_secs).min(1.0);
        } else {
            self.camping_index = (self.camping_index - 0.12 * dt_secs).max(0.0);
        }
    }

    pub fn reset_wave(&mut self) {
        self.damage_by_type.clear();
        self.total_damage = 0.0;
        self.precision_kills = 0;
        self.total_kills = 0;
    }
}

/// Shared Hive-Mind coordination state updated every server tick.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HiveBlackboard {
    pub telemetry: SquadTelemetry,
    pub active_mutations: Vec<MutationDefinition>,
    pub rally_points: Vec<Vec3>,
    pub last_alert_message: Option<String>,
}

impl HiveBlackboard {
    /// Evaluates squad patterns and selects up to 2 adaptive mutations for the next wave.
    pub fn evaluate_wave_adaptation(&mut self, catalog: &[MutationDefinition]) -> Vec<String> {
        self.active_mutations.clear();
        let mut warnings = Vec::new();

        let dominant = self.telemetry.dominant_damage_type();
        let camping = self.telemetry.camping_index;

        for mut_def in catalog {
            if self.active_mutations.len() >= 2 {
                break;
            }
            let mut triggered = false;
            if let Some(req_type) = mut_def.trigger_dominant_damage {
                if let Some((dom_type, ratio)) = dominant {
                    if dom_type == req_type && ratio >= 0.42 {
                        triggered = true;
                    }
                }
            }
            if let Some(camp_thresh) = mut_def.trigger_camping_threshold {
                if camping >= camp_thresh {
                    triggered = true;
                }
            }
            if triggered {
                warnings.push(mut_def.broadcast_warning.clone());
                self.active_mutations.push(mut_def.clone());
            }
        }

        self.last_alert_message = warnings.first().cloned();
        self.telemetry.reset_wave();
        warnings
    }

    /// Computes tactical movement goal for a zombie based on its role & hive rally state.
    pub fn compute_tactical_target(
        &self,
        zombie_pos: Vec3,
        role: ZombieTacticalRole,
        target_player_pos: Vec3,
        entity_seed: u64,
    ) -> Vec3 {
        match role {
            ZombieTacticalRole::Flanker => {
                // Approach along a 45-65 degree lateral offset until close (<5m), then close in
                let to_player = target_player_pos.sub(&zombie_pos);
                let dist = to_player.length();
                if dist < 5.0 {
                    target_player_pos
                } else {
                    let side = if entity_seed % 2 == 0 { 1.0 } else { -1.0 };
                    let perp = Vec3::new(-to_player.z * side, 0.0, to_player.x * side).normalized();
                    Vec3::new(
                        target_player_pos.x + perp.x * 4.5,
                        target_player_pos.y,
                        target_player_pos.z + perp.z * 4.5,
                    )
                }
            }
            ZombieTacticalRole::Artillery => {
                // Maintain stand-off distance (~11m) to lob bio-acid
                let away = zombie_pos.sub(&target_player_pos);
                let dist = away.length();
                if dist < 8.5 {
                    let dir = away.normalized();
                    Vec3::new(
                        target_player_pos.x + dir.x * 11.0,
                        target_player_pos.y,
                        target_player_pos.z + dir.z * 11.0,
                    )
                } else {
                    target_player_pos
                }
            }
            ZombieTacticalRole::Coordinator => {
                // Stay slightly behind frontline vanguard (~7m from target)
                let away = zombie_pos.sub(&target_player_pos).normalized();
                Vec3::new(
                    target_player_pos.x + away.x * 7.0,
                    target_player_pos.y,
                    target_player_pos.z + away.z * 7.0,
                )
            }
            ZombieTacticalRole::Swarm
            | ZombieTacticalRole::Vanguard
            | ZombieTacticalRole::ApexBoss => target_player_pos,
        }
    }

    pub fn active_xp_multiplier(&self) -> f32 {
        self.active_mutations
            .iter()
            .fold(1.0f32, |acc, m| acc * m.xp_bonus_multiplier)
            .min(2.2)
    }

    pub fn damage_resistance_multiplier(&self, dtype: DamageType) -> f32 {
        let mut factor = 1.0f32;
        for m in &self.active_mutations {
            if m.damage_resistance_type == Some(dtype) {
                factor *= 1.0 - m.damage_resistance_factor.clamp(0.0, 0.75);
            }
        }
        factor.max(0.25)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hive_mind_adapts_to_explosive_spam() {
        let catalog = vec![MutationDefinition {
            id: "ABLATIVE_CHITIN".into(),
            codename: "Ablative Chitin".into(),
            trigger_dominant_damage: Some(DamageType::Explosive),
            trigger_camping_threshold: None,
            hp_multiplier: 1.15,
            speed_multiplier: 0.96,
            damage_resistance_type: Some(DamageType::Explosive),
            damage_resistance_factor: 0.45,
            xp_bonus_multiplier: 1.3,
            broadcast_warning: "Blast saturation detected".into(),
        }];

        let mut hive = HiveBlackboard::default();
        hive.telemetry.record_damage(DamageType::Explosive, 900.0);
        hive.telemetry.record_damage(DamageType::Ballistic, 100.0);
        let alerts = hive.evaluate_wave_adaptation(&catalog);
        assert_eq!(alerts.len(), 1);
        assert_eq!(hive.active_mutations[0].id, "ABLATIVE_CHITIN");
        assert!(hive.damage_resistance_multiplier(DamageType::Explosive) < 0.6);
    }
}
