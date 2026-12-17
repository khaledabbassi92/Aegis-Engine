CREATE TABLE IF NOT EXISTS accounts (
    id UUID PRIMARY KEY NOT NULL,
    username TEXT NOT NULL,
    normalized_username TEXT NOT NULL UNIQUE,
    password_hash TEXT NOT NULL,
    is_disabled BOOLEAN NOT NULL DEFAULT FALSE,
    created_at TIMESTAMPTZ NOT NULL,
    last_seen_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS player_profiles (
    account_id UUID PRIMARY KEY NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    display_name TEXT NOT NULL,
    bio TEXT NOT NULL DEFAULT '',
    preferred_title_rank_id TEXT,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS sessions (
    id UUID PRIMARY KEY NOT NULL,
    account_id UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    token_hash TEXT NOT NULL UNIQUE,
    current_server_id TEXT,
    created_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    revoked_at TIMESTAMPTZ
);

CREATE TABLE IF NOT EXISTS player_ranks (
    assignment_id UUID PRIMARY KEY NOT NULL,
    account_id UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    rank_id TEXT NOT NULL,
    granted_by UUID,
    reason TEXT NOT NULL,
    granted_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ,
    revoked_at TIMESTAMPTZ,
    scope_server_id TEXT
);
CREATE INDEX IF NOT EXISTS idx_player_ranks_account ON player_ranks(account_id);

CREATE TABLE IF NOT EXISTS rank_audit_log (
    id UUID PRIMARY KEY NOT NULL,
    target_account_id UUID NOT NULL,
    actor_account_id UUID,
    action TEXT NOT NULL,
    rank_id TEXT NOT NULL,
    scope_server_id TEXT,
    reason TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_rank_audit_target ON rank_audit_log(target_account_id, created_at);

CREATE TABLE IF NOT EXISTS player_progression (
    account_id UUID PRIMARY KEY NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    total_xp BIGINT NOT NULL DEFAULT 0,
    level INTEGER NOT NULL DEFAULT 1,
    kills BIGINT NOT NULL DEFAULT 0,
    headshots BIGINT NOT NULL DEFAULT 0,
    deaths BIGINT NOT NULL DEFAULT 0,
    waves_survived BIGINT NOT NULL DEFAULT 0,
    objectives_completed BIGINT NOT NULL DEFAULT 0,
    damage_dealt BIGINT NOT NULL DEFAULT 0,
    playtime_secs BIGINT NOT NULL DEFAULT 0,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS player_inventory (
    account_id UUID PRIMARY KEY NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    unlocked_weapons_json JSONB NOT NULL,
    equipped_primary TEXT NOT NULL,
    equipped_secondary TEXT NOT NULL,
    loadout_slots SMALLINT NOT NULL DEFAULT 1,
    updated_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS xp_ledger (
    event_id UUID PRIMARY KEY NOT NULL,
    account_id UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    server_id TEXT NOT NULL,
    source TEXT NOT NULL,
    delta_xp BIGINT NOT NULL,
    multiplier_applied REAL NOT NULL,
    anti_farm_factor REAL NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_xp_ledger_account ON xp_ledger(account_id, created_at);

CREATE TABLE IF NOT EXISTS punishments (
    id UUID PRIMARY KEY NOT NULL,
    target_account_id UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    issuer_account_id UUID,
    punishment_type TEXT NOT NULL,
    scope_server_id TEXT,
    reason TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ,
    lifted_at TIMESTAMPTZ,
    lifted_by UUID,
    lift_reason TEXT
);
CREATE INDEX IF NOT EXISTS idx_punishments_target ON punishments(target_account_id, created_at);

CREATE TABLE IF NOT EXISTS command_audit_log (
    id UUID PRIMARY KEY NOT NULL,
    actor_account_id UUID,
    actor_label TEXT NOT NULL,
    source TEXT NOT NULL,
    server_id TEXT NOT NULL,
    raw_command TEXT NOT NULL,
    succeeded BOOLEAN NOT NULL,
    outcome_summary TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL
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
    last_heartbeat_at TIMESTAMPTZ NOT NULL
);

CREATE TABLE IF NOT EXISTS transfer_tickets (
    ticket_id UUID PRIMARY KEY NOT NULL,
    account_id UUID NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    from_server_id TEXT NOT NULL,
    to_server_id TEXT NOT NULL,
    created_at TIMESTAMPTZ NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    redeemed_at TIMESTAMPTZ
);
