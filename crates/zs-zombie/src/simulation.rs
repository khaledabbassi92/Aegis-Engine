use crate::hive_mind::HiveBlackboard;
use rand::Rng;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use uuid::Uuid;
use zs_core::content::{ContentPack, WaveEventDefinition, ZombieArchetypeDef, ZombieTacticalRole};
use zs_core::{AccountId, CoreError, CoreResult, DifficultyPreset, Vec3};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WavePhase {
    Lobby,
    Intermission,
    ActiveWave,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerEntityState {
    pub account_id: AccountId,
    pub username: String,
    pub position: Vec3,
    pub aim_dir: Vec3,
    pub hp: f32,
    pub max_hp: f32,
    pub alive: bool,
    pub equipped_weapon: String,
    pub last_fire_ms: u64,
    pub level: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ZombieEntityState {
    pub entity_id: u64,
    pub archetype_id: String,
    pub codename: String,
    pub role: ZombieTacticalRole,
    pub position: Vec3,
    pub hp: f32,
    pub max_hp: f32,
    pub move_speed: f32,
    pub attack_damage: f32,
    pub attack_range: f32,
    pub attack_cooldown_ms: u64,
    pub last_attack_ms: u64,
    pub armor_rating: f32,
    pub alert_radius: f32,
    pub xp_reward: u64,
    pub rallied: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FireIntent {
    pub shooter_id: AccountId,
    pub weapon_id: String,
    pub aim_dir: Vec3,
    pub target_entity_id: u64,
    pub claim_headshot: bool,
    pub client_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CombatHitOutcome {
    pub shooter_id: AccountId,
    pub target_entity_id: u64,
    pub damage_dealt: f32,
    pub headshot: bool,
    pub killed: bool,
    pub archetype_id: String,
    pub archetype_xp: u64,
    pub mutation_xp_mult: f32,
    pub event_id: Uuid,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldSnapshot {
    pub tick: u64,
    pub wave_number: u32,
    pub phase: WavePhase,
    pub phase_remaining_secs: f32,
    pub difficulty: DifficultyPreset,
    pub active_event: Option<WaveEventDefinition>,
    pub active_mutations: Vec<String>,
    pub alive_players: usize,
    pub alive_zombies: usize,
    pub pending_spawns: usize,
    pub players: Vec<PlayerEntityState>,
    pub zombies: Vec<ZombieEntityState>,
}

#[derive(Debug, Clone)]
pub struct TickEvents {
    pub wave_completed: Option<(u32, f32, Vec<AccountId>)>,
    pub wave_started: Option<(u32, Option<String>, Vec<String>)>,
    pub player_deaths: Vec<AccountId>,
    pub squad_wiped: bool,
}

pub struct ZombieWorld {
    pub tick: u64,
    pub sim_time_ms: u64,
    pub wave_number: u32,
    pub phase: WavePhase,
    pub phase_timer_secs: f32,
    pub difficulty: DifficultyPreset,
    pub enable_adaptation: bool,
    pub intermission_secs: f32,
    pub players: HashMap<AccountId, PlayerEntityState>,
    pub zombies: HashMap<u64, ZombieEntityState>,
    pub pending_spawn_queue: Vec<String>,
    pub spawn_accumulator_secs: f32,
    pub active_event: Option<WaveEventDefinition>,
    pub hive: HiveBlackboard,
    next_entity_id: u64,
}

impl ZombieWorld {
    pub fn new(
        difficulty: DifficultyPreset,
        intermission_secs: u32,
        enable_adaptation: bool,
    ) -> Self {
        Self {
            tick: 0,
            sim_time_ms: 0,
            wave_number: 0,
            phase: WavePhase::Lobby,
            phase_timer_secs: 0.0,
            difficulty,
            enable_adaptation,
            intermission_secs: intermission_secs as f32,
            players: HashMap::new(),
            zombies: HashMap::new(),
            pending_spawn_queue: Vec::new(),
            spawn_accumulator_secs: 0.0,
            active_event: None,
            hive: HiveBlackboard::default(),
            next_entity_id: 1,
        }
    }

    pub fn upsert_player(&mut self, account_id: AccountId, username: String, level: u32) {
        self.players
            .entry(account_id)
            .and_modify(|p| {
                p.username = username.clone();
                p.level = level;
                p.alive = true;
                if p.hp <= 0.0 {
                    p.hp = p.max_hp;
                }
            })
            .or_insert_with(|| PlayerEntityState {
                account_id,
                username,
                position: Vec3::new(0.0, 0.0, 0.0),
                aim_dir: Vec3::new(0.0, 0.0, 1.0),
                hp: 100.0,
                max_hp: 100.0,
                alive: true,
                equipped_weapon: "MK18_CARBINE".to_string(),
                last_fire_ms: 0,
                level,
            });
    }

    pub fn remove_player(&mut self, account_id: AccountId) {
        self.players.remove(&account_id);
        if self.players.is_empty() {
            self.phase = WavePhase::Lobby;
            self.zombies.clear();
            self.pending_spawn_queue.clear();
        }
    }

    pub fn update_player_movement(&mut self, account_id: AccountId, pos: Vec3, aim: Vec3) {
        if let Some(p) = self.players.get_mut(&account_id) {
            if p.alive {
                // Clamp teleportation delta per update for basic movement sanity
                if p.position.distance_to(&pos) <= 12.0 {
                    p.position = pos;
                }
                p.aim_dir = aim.normalized();
            }
        }
    }

    /// Starts or advances immediately to the next wave.
    pub fn start_next_wave(&mut self, content: &ContentPack) -> (u32, Option<String>, Vec<String>) {
        self.wave_number += 1;
        self.phase = WavePhase::ActiveWave;
        self.phase_timer_secs = 0.0;

        // Revive downed players between waves at 75% HP
        for p in self.players.values_mut() {
            if !p.alive {
                p.alive = true;
                p.hp = (p.max_hp * 0.75).round();
            }
        }

        let alerts = if self.enable_adaptation && self.wave_number > 1 {
            self.hive.evaluate_wave_adaptation(&content.mutations)
        } else {
            Vec::new()
        };

        // Pick dynamic wave event if eligible
        self.active_event = pick_wave_event(self.wave_number, &content.waves.events);

        // Compute wave spawn budget
        let player_count = self.players.len().max(1) as u32;
        let base_budget = content.waves.base_budget
            + (self.wave_number * content.waves.budget_per_wave)
            + (player_count * content.waves.budget_per_player);
        let scaled_budget =
            ((base_budget as f32) * self.difficulty.spawn_budget_multiplier()).round() as u32;

        self.pending_spawn_queue = build_wave_roster(
            self.wave_number,
            scaled_budget,
            content,
            self.active_event.as_ref(),
        );

        let event_name = self.active_event.as_ref().map(|e| e.codename.clone());
        (self.wave_number, event_name, alerts)
    }

    pub fn spawn_zombie_by_id(
        &mut self,
        archetype_id: &str,
        pos: Vec3,
        content: &ContentPack,
    ) -> CoreResult<u64> {
        let def = content
            .zombies
            .get(archetype_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown zombie `{archetype_id}`")))?;
        Ok(self.spawn_zombie_from_def(def, pos))
    }

    fn spawn_zombie_from_def(&mut self, def: &ZombieArchetypeDef, pos: Vec3) -> u64 {
        let id = self.next_entity_id;
        self.next_entity_id += 1;

        let mut hp_mult = self.difficulty.hp_multiplier();
        let mut speed_mult = self.difficulty.speed_multiplier();
        for m in &self.hive.active_mutations {
            hp_mult *= m.hp_multiplier;
            speed_mult *= m.speed_multiplier;
        }
        // Gentle per-wave scaling layered beneath adaptive mutations & tactical roles
        let wave_hp_factor = 1.0 + (self.wave_number.saturating_sub(1) as f32 * 0.08);
        let max_hp = (def.base_hp * hp_mult * wave_hp_factor).round();

        self.zombies.insert(
            id,
            ZombieEntityState {
                entity_id: id,
                archetype_id: def.id.clone(),
                codename: def.codename.clone(),
                role: def.role,
                position: pos,
                hp: max_hp,
                max_hp,
                move_speed: def.move_speed * speed_mult,
                attack_damage: def.attack_damage * (0.9 + 0.1 * self.difficulty.hp_multiplier()),
                attack_range: def.attack_range,
                attack_cooldown_ms: def.attack_cooldown_ms,
                last_attack_ms: 0,
                armor_rating: def.armor_rating,
                alert_radius: def.alert_radius,
                xp_reward: def.xp_reward,
                rallied: false,
            },
        );
        id
    }

    /// Server-authoritative weapon validation and damage application.
    pub fn process_fire_intent(
        &mut self,
        intent: &FireIntent,
        content: &ContentPack,
    ) -> CoreResult<CombatHitOutcome> {
        let weapon = content
            .weapons
            .get(&intent.weapon_id)
            .ok_or_else(|| CoreError::NotFound(format!("unknown weapon `{}`", intent.weapon_id)))?;

        let shooter = self
            .players
            .get_mut(&intent.shooter_id)
            .ok_or_else(|| CoreError::NotFound("shooter not active in world".into()))?;

        if !shooter.alive {
            return Err(CoreError::Validation("downed players cannot fire".into()));
        }
        if shooter.level < weapon.unlock_level {
            return Err(CoreError::Forbidden(format!(
                "weapon.unlock.level_{}",
                weapon.unlock_level
            )));
        }
        // Server-side fire rate enforcement (with tiny 25ms jitter margin)
        if self.sim_time_ms.saturating_sub(shooter.last_fire_ms) + 25 < weapon.fire_interval_ms {
            return Err(CoreError::RateLimited(weapon.fire_interval_ms));
        }
        shooter.last_fire_ms = self.sim_time_ms;
        let shooter_pos = shooter.position;

        let target = self
            .zombies
            .get_mut(&intent.target_entity_id)
            .ok_or_else(|| CoreError::NotFound("target zombie already eliminated".into()))?;

        let dist = shooter_pos.distance_to(&target.position);
        if dist > weapon.max_range {
            return Err(CoreError::Validation("target out of weapon range".into()));
        }

        // Validate aim alignment cone
        let to_target = target.position.sub(&shooter_pos).normalized();
        let aim = intent.aim_dir.normalized();
        let dot = to_target.x * aim.x + to_target.y * aim.y + to_target.z * aim.z;
        if dist > 2.5 && dot < 0.72 {
            return Err(CoreError::Validation(
                "shot vector outside target hit cone".into(),
            ));
        }

        // Headshot validated by tight aim alignment
        let verified_headshot = intent.claim_headshot && dot >= 0.94;
        let hs_mult = if verified_headshot {
            weapon.headshot_multiplier
        } else {
            1.0
        };
        let armor_factor = 1.0 - target.armor_rating.clamp(0.0, 0.75);
        let mutation_res = self.hive.damage_resistance_multiplier(weapon.damage_type);
        let final_damage = (weapon.base_damage * hs_mult * armor_factor * mutation_res).max(2.0);

        target.hp -= final_damage;
        let killed = target.hp <= 0.0;
        let archetype_id = target.archetype_id.clone();
        let archetype_xp = target.xp_reward;

        self.hive
            .telemetry
            .record_damage(weapon.damage_type, final_damage as f64);
        if killed {
            self.hive.telemetry.total_kills += 1;
            if verified_headshot {
                self.hive.telemetry.precision_kills += 1;
            }
            self.zombies.remove(&intent.target_entity_id);
        }

        Ok(CombatHitOutcome {
            shooter_id: intent.shooter_id,
            target_entity_id: intent.target_entity_id,
            damage_dealt: final_damage,
            headshot: verified_headshot,
            killed,
            archetype_id,
            archetype_xp,
            mutation_xp_mult: self.hive.active_xp_multiplier(),
            event_id: Uuid::now_v7(),
        })
    }

    /// Advances simulation by `dt_secs`.
    pub fn step(&mut self, dt_secs: f32, content: &ContentPack) -> TickEvents {
        self.tick += 1;
        self.sim_time_ms += (dt_secs * 1000.0).round() as u64;

        let mut events = TickEvents {
            wave_completed: None,
            wave_started: None,
            player_deaths: Vec::new(),
            squad_wiped: false,
        };

        let alive_positions: Vec<Vec3> = self
            .players
            .values()
            .filter(|p| p.alive)
            .map(|p| p.position)
            .collect();
        self.hive
            .telemetry
            .update_squad_movement(&alive_positions, dt_secs);

        if self.players.is_empty() {
            return events;
        }

        match self.phase {
            WavePhase::Lobby => {
                self.phase = WavePhase::Intermission;
                self.phase_timer_secs = 3.0;
            }
            WavePhase::Intermission => {
                self.phase_timer_secs -= dt_secs;
                if self.phase_timer_secs <= 0.0 {
                    let (w, ev, alerts) = self.start_next_wave(content);
                    events.wave_started = Some((w, ev, alerts));
                }
            }
            WavePhase::ActiveWave => {
                self.tick_spawning(dt_secs, content);
                self.tick_zombie_ai_and_attacks(dt_secs, &mut events.player_deaths);

                if self.players.values().all(|p| !p.alive) {
                    events.squad_wiped = true;
                    self.zombies.clear();
                    self.pending_spawn_queue.clear();
                    self.active_event = None;
                    self.phase = WavePhase::Intermission;
                    self.phase_timer_secs = self.intermission_secs;
                    for p in self.players.values_mut() {
                        p.hp = p.max_hp;
                        p.alive = true;
                    }
                } else if self.zombies.is_empty() && self.pending_spawn_queue.is_empty() {
                    let event_xp = self
                        .active_event
                        .as_ref()
                        .map(|e| e.xp_multiplier)
                        .unwrap_or(1.0);
                    let survivors: Vec<AccountId> = self
                        .players
                        .values()
                        .filter(|p| p.alive)
                        .map(|p| p.account_id)
                        .collect();
                    events.wave_completed = Some((self.wave_number, event_xp, survivors));
                    self.phase = WavePhase::Intermission;
                    self.phase_timer_secs = self.intermission_secs;
                    self.active_event = None;
                }
            }
        }

        events
    }

    fn tick_spawning(&mut self, dt_secs: f32, content: &ContentPack) {
        if self.pending_spawn_queue.is_empty() {
            return;
        }
        let spawn_rate_mult = self
            .active_event
            .as_ref()
            .map(|e| e.spawn_rate_multiplier)
            .unwrap_or(1.0);
        self.spawn_accumulator_secs =
            (self.spawn_accumulator_secs + dt_secs * spawn_rate_mult).min(2.5);

        let interval = 0.85f32;
        let mut rng = rand::thread_rng();
        while self.spawn_accumulator_secs >= interval
            && !self.pending_spawn_queue.is_empty()
            && self.zombies.len() < content.waves.max_concurrent_zombies
        {
            self.spawn_accumulator_secs -= interval;
            if let Some(arch_id) = self.pending_spawn_queue.pop() {
                if let Some(def) = content.zombies.get(&arch_id) {
                    let angle = rng.gen_range(0.0..std::f32::consts::TAU);
                    let radius = rng.gen_range(18.0..28.0);
                    let pos = Vec3::new(
                        self.hive.telemetry.squad_centroid.x + angle.cos() * radius,
                        0.0,
                        self.hive.telemetry.squad_centroid.z + angle.sin() * radius,
                    );
                    self.spawn_zombie_from_def(def, pos);
                }
            }
        }
    }

    fn tick_zombie_ai_and_attacks(&mut self, dt_secs: f32, player_deaths: &mut Vec<AccountId>) {
        // Update Hive-Mind rally points from live Coordinator nodes
        self.hive.rally_points = self
            .zombies
            .values()
            .filter(|z| z.role == ZombieTacticalRole::Coordinator)
            .map(|z| z.position)
            .collect();

        let alive_players: Vec<(AccountId, Vec3)> = self
            .players
            .values()
            .filter(|p| p.alive)
            .map(|p| (p.account_id, p.position))
            .collect();

        if alive_players.is_empty() {
            return;
        }

        let sim_ms = self.sim_time_ms;
        let rally_points = self.hive.rally_points.clone();

        for z in self.zombies.values_mut() {
            // Check coordinator rally aura
            z.rallied = rally_points
                .iter()
                .any(|rp| rp.distance_to(&z.position) <= 14.0);
            let speed_boost = if z.rallied { 1.2 } else { 1.0 };

            // Find nearest alive survivor
            let (target_id, target_pos) = alive_players
                .iter()
                .min_by(|a, b| {
                    a.1.distance_to(&z.position)
                        .partial_cmp(&b.1.distance_to(&z.position))
                        .unwrap_or(std::cmp::Ordering::Equal)
                })
                .copied()
                .unwrap();

            let tactical_goal =
                self.hive
                    .compute_tactical_target(z.position, z.role, target_pos, z.entity_id);
            let dir = tactical_goal.sub(&z.position);
            let dist_to_goal = dir.length();
            if dist_to_goal > 0.5 {
                let step_vec = dir.normalized();
                let travel = (z.move_speed * speed_boost * dt_secs).min(dist_to_goal);
                z.position.x += step_vec.x * travel;
                z.position.z += step_vec.z * travel;
            }

            let dist_to_player = z.position.distance_to(&target_pos);
            if dist_to_player <= z.attack_range
                && sim_ms.saturating_sub(z.last_attack_ms) >= z.attack_cooldown_ms
            {
                z.last_attack_ms = sim_ms;
                if let Some(player) = self.players.get_mut(&target_id) {
                    player.hp -= z.attack_damage;
                    if player.hp <= 0.0 && player.alive {
                        player.hp = 0.0;
                        player.alive = false;
                        player_deaths.push(target_id);
                    }
                }
            }
        }
    }

    pub fn snapshot(&self) -> WorldSnapshot {
        WorldSnapshot {
            tick: self.tick,
            wave_number: self.wave_number,
            phase: self.phase,
            phase_remaining_secs: self.phase_timer_secs.max(0.0),
            difficulty: self.difficulty,
            active_event: self.active_event.clone(),
            active_mutations: self
                .hive
                .active_mutations
                .iter()
                .map(|m| m.codename.clone())
                .collect(),
            alive_players: self.players.values().filter(|p| p.alive).count(),
            alive_zombies: self.zombies.len(),
            pending_spawns: self.pending_spawn_queue.len(),
            players: self.players.values().cloned().collect(),
            zombies: self.zombies.values().cloned().collect(),
        }
    }
}

fn pick_wave_event(wave: u32, events: &[WaveEventDefinition]) -> Option<WaveEventDefinition> {
    let eligible: Vec<&WaveEventDefinition> =
        events.iter().filter(|e| wave >= e.min_wave).collect();
    if eligible.is_empty() || wave % 2 == 1 {
        return None;
    }
    let mut rng = rand::thread_rng();
    let total_weight: u32 = eligible.iter().map(|e| e.weight).sum();
    if total_weight == 0 {
        return None;
    }
    let mut roll = rng.gen_range(0..total_weight);
    for ev in eligible {
        if roll < ev.weight {
            return Some(ev.clone());
        }
        roll -= ev.weight;
    }
    None
}

fn build_wave_roster(
    wave: u32,
    mut budget: u32,
    content: &ContentPack,
    event: Option<&WaveEventDefinition>,
) -> Vec<String> {
    let mut roster = Vec::new();
    let is_boss_wave = (content.waves.boss_wave_interval > 0
        && wave % content.waves.boss_wave_interval == 0)
        || event.map(|e| e.id == "ALPHA_HUNT").unwrap_or(false);

    if is_boss_wave {
        if let Some(boss) = content.zombies.get("APEX_STRAIN") {
            roster.push(boss.id.clone());
            budget = budget.saturating_sub(boss.spawn_cost / 2);
        }
    }

    let mut candidates: Vec<&ZombieArchetypeDef> = content
        .zombies
        .values()
        .filter(|z| z.min_wave <= wave && z.role != ZombieTacticalRole::ApexBoss)
        .collect();
    candidates.sort_by_key(|z| z.spawn_cost);

    if candidates.is_empty() {
        return roster;
    }

    let mut rng = rand::thread_rng();
    while budget >= candidates[0].spawn_cost && roster.len() < 160 {
        let affordable: Vec<&&ZombieArchetypeDef> = candidates
            .iter()
            .filter(|z| z.spawn_cost <= budget)
            .collect();
        if affordable.is_empty() {
            break;
        }
        let pick = affordable[rng.gen_range(0..affordable.len())];
        roster.push(pick.id.clone());
        budget -= pick.spawn_cost;
    }

    roster
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn load_test_content() -> ContentPack {
        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let content_dir = manifest_dir
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("config/content");
        ContentPack::load_from_dir(content_dir).unwrap()
    }

    #[test]
    fn authoritative_combat_validates_range_and_kills_zombie() {
        let content = load_test_content();
        let mut world = ZombieWorld::new(DifficultyPreset::Hazard, 15, true);
        let pid = Uuid::new_v4();
        world.upsert_player(pid, "Scout01".into(), 10);
        world.sim_time_ms = 2000;

        let zid = world
            .spawn_zombie_by_id("DRONE", Vec3::new(0.0, 0.0, 10.0), &content)
            .unwrap();

        let hit = world
            .process_fire_intent(
                &FireIntent {
                    shooter_id: pid,
                    weapon_id: "M24_MARKSMAN".into(),
                    aim_dir: Vec3::new(0.0, 0.0, 1.0),
                    target_entity_id: zid,
                    claim_headshot: true,
                    client_seq: 1,
                },
                &content,
            )
            .unwrap();

        assert!(hit.headshot);
        assert!(hit.killed);
        assert!(world.zombies.is_empty());

        // Immediate second shot must be rate-limited by fire_interval_ms
        let zid2 = world
            .spawn_zombie_by_id("DRONE", Vec3::new(0.0, 0.0, 10.0), &content)
            .unwrap();
        let spam = world.process_fire_intent(
            &FireIntent {
                shooter_id: pid,
                weapon_id: "M24_MARKSMAN".into(),
                aim_dir: Vec3::new(0.0, 0.0, 1.0),
                target_entity_id: zid2,
                claim_headshot: false,
                client_seq: 2,
            },
            &content,
        );
        assert!(matches!(spam, Err(CoreError::RateLimited(_))));
    }

    #[test]
    fn flanking_coordinator_rally_camping_and_player_death() {
        let content = load_test_content();
        let mut world = ZombieWorld::new(DifficultyPreset::Hazard, 15, true);
        let pid = Uuid::new_v4();
        world.upsert_player(pid, "Frontliner".into(), 10);
        world.phase = WavePhase::ActiveWave;
        world.sim_time_ms = 5000;

        let node_id = world
            .spawn_zombie_by_id("SYNAPSE_NODE", Vec3::new(0.0, 0.0, 12.0), &content)
            .unwrap();
        let stalker_id = world
            .spawn_zombie_by_id("STALKER", Vec3::new(1.0, 0.0, 12.0), &content)
            .unwrap();

        let mut died = false;
        let mut rallied = false;
        for _ in 0..40 {
            let ev = world.step(0.5, &content);
            if world
                .zombies
                .get(&stalker_id)
                .map(|z| z.rallied)
                .unwrap_or(false)
            {
                rallied = true;
            }
            if !ev.player_deaths.is_empty() {
                died = true;
                assert!(ev.squad_wiped);
                break;
            }
        }
        assert!(!world.zombies.contains_key(&node_id) || rallied);
        assert!(rallied, "STALKER should be rallied by nearby SYNAPSE_NODE");
        assert!(
            died,
            "stationary player should eventually take lethal melee damage"
        );
        assert!(world.hive.telemetry.camping_index > 0.2);
    }
}
