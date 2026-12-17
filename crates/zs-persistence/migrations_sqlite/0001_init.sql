CREATE TABLE IF NOT EXISTS accounts (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL,
    normalized_username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    is_disabled INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL,
    last_seen_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS player_profiles (
    account_id TEXT PRIMARY KEY NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    display_name TEXT NOT NULL,
    bio TEXT NOT NULL DEFAULT '',
    preferred_title_rank_id TEXT,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    current_server_id TEXT,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    revoked_at TEXT
);

CREATE TABLE IF NOT EXISTS player_ranks (
    assignment_id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    rank_id TEXT NOT NULL,
    granted_by TEXT,
    reason TEXT NOT NULL,
    granted_at TEXT NOT NULL,
    expires_at TEXT,
    revoked_at TEXT,
    scope_server_id TEXT
);
CREATE INDEX IF NOT EXISTS idx_player_ranks_account ON player_ranks(account_id);

CREATE TABLE IF NOT EXISTS rank_audit_log (
    id TEXT PRIMARY KEY NOT NULL,
    target_account_id TEXT NOT NULL,
    actor_account_id TEXT,
    action TEXT NOT NULL,
    rank_id TEXT NOT NULL,
    scope_server_id TEXT,
    reason TEXT NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rank_audit_target ON rank_audit_log(target_account_id, created_at);

CREATE TABLE IF NOT EXISTS player_progression (
    account_id TEXT PRIMARY KEY NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    total_xp INTEGER NOT NULL DEFAULT 0,
    level INTEGER NOT NULL DEFAULT 1,
    kills INTEGER NOT NULL DEFAULT 0,
    headshots INTEGER NOT NULL DEFAULT 0,
    deaths INTEGER NOT NULL DEFAULT 0,
    waves_survived INTEGER NOT NULL DEFAULT 0,
    objectives_completed INTEGER NOT NULL DEFAULT 0,
    damage_dealt INTEGER NOT NULL DEFAULT 0,
    playtime_secs INTEGER NOT NULL DEFAULT 0,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS player_inventory (
    account_id TEXT PRIMARY KEY NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    unlocked_weapons_json TEXT NOT NULL,
    equipped_primary TEXT NOT NULL,
    equipped_secondary TEXT NOT NULL,
    loadout_slots INTEGER NOT NULL DEFAULT 1,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS xp_ledger (
    event_id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    server_id TEXT NOT NULL,
    source TEXT NOT NULL,
    delta_xp INTEGER NOT NULL,
    multiplier_applied REAL NOT NULL,
    anti_farm_factor REAL NOT NULL,
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_xp_ledger_account ON xp_ledger(account_id, created_at);

CREATE TABLE IF NOT EXISTS punishments (
    id TEXT PRIMARY KEY NOT NULL,
    target_account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    issuer_account_id TEXT,
    punishment_type TEXT NOT NULL,
    scope_server_id TEXT,
    reason TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT,
    lifted_at TEXT,
    lifted_by TEXT,
    lift_reason TEXT
);
CREATE INDEX IF NOT EXISTS idx_punishments_target ON punishments(target_account_id, created_at);

CREATE TABLE IF NOT EXISTS command_audit_log (
    id TEXT PRIMARY KEY NOT NULL,
    actor_account_id TEXT,
    actor_label TEXT NOT NULL,
    source TEXT NOT NULL,
    server_id TEXT NOT NULL,
    raw_command TEXT NOT NULL,
    succeeded INTEGER NOT NULL,
    outcome_summary TEXT NOT NULL,
    created_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS server_instances (
    server_id TEXT PRIMARY KEY NOT NULL,
    display_name TEXT NOT NULL,
    region TEXT NOT NULL,
    mode TEXT NOT NULL,
    map_name TEXT NOT NULL,
    endpoint TEXT NOT NULL,
    current_players INTEGER NOT NULL DEFAULT 0,
    max_players INTEGER NOT NULL,
    status TEXT NOT NULL,
    last_heartbeat_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS transfer_tickets (
    ticket_id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    from_server_id TEXT NOT NULL,
    to_server_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    redeemed_at TEXT
);
