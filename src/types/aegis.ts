export interface Vec3 {
  x: number;
  y: number;
  z: number;
}

export interface RankPermissionRule {
  node: string;
  effect: 'allow' | 'deny';
  scope_server_id: string | null;
}

export interface RankDefinition {
  id: string;
  display_name: string;
  short_tag: string;
  color_hex: string;
  badge: string;
  authority_tier: 'player_identity' | 'staff';
  priority: number;
  inherits_from: string[];
  permissions: RankPermissionRule[];
  min_level_requirement: number | null;
  description: string;
}

export interface RankSynergyDefinition {
  id: string;
  display_name: string;
  short_tag: string;
  color_hex: string;
  required_ranks: string[];
  cosmetic_loadout_tag: string;
  description: string;
}

export interface ZombieArchetypeDef {
  id: string;
  codename: string;
  role: 'swarm' | 'flanker' | 'vanguard' | 'artillery' | 'coordinator' | 'apex_boss';
  base_hp: number;
  move_speed: number;
  attack_damage: number;
  attack_range: number;
  attack_cooldown_ms: number;
  spawn_cost: number;
  min_wave: number;
  xp_reward: number;
  armor_rating: number;
  alert_radius: number;
}

export interface MutationDefinition {
  id: string;
  codename: string;
  trigger_dominant_damage: string | null;
  trigger_camping_threshold: number | null;
  hp_multiplier: number;
  speed_multiplier: number;
  damage_resistance_type: string | null;
  damage_resistance_factor: number;
  xp_bonus_multiplier: number;
  broadcast_warning: string;
}

export interface WeaponDefinition {
  id: string;
  display_name: string;
  damage_type: 'ballistic' | 'precision' | 'explosive' | 'melee' | 'bio_acid';
  base_damage: number;
  headshot_multiplier: number;
  fire_interval_ms: number;
  max_range: number;
  unlock_level: number;
}

export interface CatalogResponse {
  ranks: RankDefinition[];
  synergies: RankSynergyDefinition[];
  zombies: ZombieArchetypeDef[];
  mutations: MutationDefinition[];
  weapons: WeaponDefinition[];
}

export interface PlayerEntityState {
  account_id: string;
  username: string;
  position: Vec3;
  aim_dir: Vec3;
  hp: number;
  max_hp: number;
  alive: boolean;
  equipped_weapon: string;
  last_fire_ms: number;
  level: number;
}

export interface ZombieEntityState {
  entity_id: number;
  archetype_id: string;
  codename: string;
  role: 'swarm' | 'flanker' | 'vanguard' | 'artillery' | 'coordinator' | 'apex_boss';
  position: Vec3;
  hp: number;
  max_hp: number;
  move_speed: number;
  attack_damage: number;
  attack_range: number;
  armor_rating: number;
  rallied: boolean;
}

export interface WaveEventDefinition {
  id: string;
  codename: string;
  min_wave: number;
  weight: number;
  spawn_rate_multiplier: number;
  xp_multiplier: number;
  description: string;
}

export interface WorldSnapshot {
  tick: number;
  wave_number: number;
  phase: 'lobby' | 'intermission' | 'active_wave';
  phase_remaining_secs: number;
  difficulty: 'containment' | 'hazard' | 'protocol_zero' | 'extinction';
  active_event: WaveEventDefinition | null;
  active_mutations: string[];
  alive_players: number;
  alive_zombies: number;
  pending_spawns: number;
  players: PlayerEntityState[];
  zombies: ZombieEntityState[];
}

export interface WorldStateResponse {
  server_id: string;
  display_name: string;
  region: string;
  mode: string;
  map_name: string;
  tick_rate_hz: number;
  max_players: number;
  global_xp_multiplier: number;
  snapshot: WorldSnapshot;
  hive_telemetry: {
    camping_index: number;
    dominant_damage: [string, number] | null;
    damage_by_type: Record<string, number>;
    total_damage: number;
    precision_kills: number;
    total_kills: number;
    squad_centroid: Vec3;
    rally_points: Vec3[];
    last_alert_message: string | null;
  };
}

export interface RankDisplayBadge {
  rank_id: string;
  display_name: string;
  short_tag: string;
  color_hex: string;
  badge: string;
  authority_tier: 'player_identity' | 'staff';
  priority: number;
}

export interface EffectiveIdentity {
  account_id: string;
  primary_identity: RankDisplayBadge | null;
  player_ranks: RankDisplayBadge[];
  staff_roles: RankDisplayBadge[];
  unlocked_synergies: string[];
  cosmetic_tags: string[];
}

export interface PlayerStats {
  total_xp: number;
  level: number;
  kills: number;
  headshots: number;
  deaths: number;
  waves_survived: number;
  objectives_completed: number;
  damage_dealt: number;
  playtime_secs: number;
}

export interface ProgressionSnapshot {
  stats: PlayerStats;
  xp_into_level: number;
  xp_for_next_level: number;
  progress_ratio: number;
}

export interface PlayerCard {
  account_id: string;
  username: string;
  display_name: string;
  bio: string;
  identity: EffectiveIdentity;
  progression: ProgressionSnapshot;
}

export interface PunishmentRecord {
  id: string;
  punishment_type: 'warn' | 'mute' | 'kick' | 'temp_ban' | 'perm_ban';
  scope_server_id: string | null;
  reason: string;
  created_at: string;
  expires_at: string | null;
  lifted_at: string | null;
}

export interface PlayerRankAssignment {
  assignment_id: string;
  rank_id: string;
  reason: string;
  granted_at: string;
  expires_at: string | null;
  revoked_at: string | null;
  scope_server_id: string | null;
}

export interface AdminPlayerRow {
  card: PlayerCard;
  assignments: PlayerRankAssignment[];
  punishments: PunishmentRecord[];
  last_seen_at: string;
  created_at: string;
}

export interface CommandAuditRecord {
  id: string;
  actor_label: string;
  source: string;
  server_id: string;
  raw_command: string;
  succeeded: boolean;
  outcome_summary: string;
  created_at: string;
}

export interface ServerInstanceRecord {
  server_id: string;
  display_name: string;
  region: string;
  mode: string;
  map_name: string;
  endpoint: string;
  current_players: number;
  max_players: number;
  status: string;
  last_heartbeat_at: string;
}

export interface AdminOverviewResponse {
  players: AdminPlayerRow[];
  command_audits: CommandAuditRecord[];
  servers: ServerInstanceRecord[];
}

export interface CommandOutput {
  ok: boolean;
  lines: string[];
  dry_run: boolean;
}

export interface BootstrapStatusResponse {
  /** Someone currently holds the OVERSEER rank. */
  has_overseer: boolean;
  /**
   * The one-time claim can still be made. Differs from `!has_overseer` once the claim has been
   * used (e.g. the Overseer was later revoked): then the claim stays closed. Absent on servers
   * that predate this field.
   */
  bootstrap_open?: boolean;
  server_id: string;
  display_name: string;
}

export interface AuthResponse {
  token: string;
  card: PlayerCard;
}

export interface MeResponse {
  card: PlayerCard;
  is_staff: boolean;
  staff_priority: number | null;
}

export interface RankEvaluationResponse {
  username: string;
  server_id: string;
  permission_node: string;
  allowed: boolean;
  staff_restricted: boolean;
  active_ranks: string[];
}

export interface PlatformStatusResponse {
  rust_running: boolean;
  rust_healthy: boolean;
  rust_pid: number | null;
  rust_binary: string;
  uptime_secs: number;
  logs: string[];
}

export interface DemoRunResponse {
  ok: boolean;
  exit_code: number;
  output: string;
}
