-- Admin integrity migration: serialize bootstrap and repair duplicate live assignments.
CREATE TABLE IF NOT EXISTS system_locks (
    lock_id TEXT PRIMARY KEY NOT NULL,
    lock_version INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO system_locks (lock_id, lock_version)
VALUES ('authority-bootstrap', 0);

-- Preserve every historical assignment, but close older overlapping live assignments.
INSERT INTO rank_audit_log (
    id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at
)
SELECT
    lower(hex(randomblob(4))) || '-' ||
    lower(hex(randomblob(2))) || '-4' ||
    substr(lower(hex(randomblob(2))), 2, 3) || '-' ||
    substr('89ab', abs(random()) % 4 + 1, 1) ||
    substr(lower(hex(randomblob(2))), 2, 3) || '-' ||
    lower(hex(randomblob(6))),
    p.account_id,
    NULL,
    'deduplicate',
    p.rank_id,
    p.scope_server_id,
    'Automatic integrity migration: superseded duplicate active assignment',
    strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
FROM player_ranks p
WHERE p.assignment_id IN (
    SELECT assignment_id
    FROM (
        SELECT assignment_id,
               ROW_NUMBER() OVER (
                   PARTITION BY account_id, rank_id, COALESCE(scope_server_id, '')
                   ORDER BY granted_at DESC, assignment_id DESC
               ) AS assignment_order
        FROM player_ranks
        WHERE revoked_at IS NULL
          AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))
    ) ranked
    WHERE assignment_order > 1
);

UPDATE player_ranks
SET revoked_at = strftime('%Y-%m-%dT%H:%M:%fZ', 'now')
WHERE assignment_id IN (
    SELECT assignment_id
    FROM (
        SELECT assignment_id,
               ROW_NUMBER() OVER (
                   PARTITION BY account_id, rank_id, COALESCE(scope_server_id, '')
                   ORDER BY granted_at DESC, assignment_id DESC
               ) AS assignment_order
        FROM player_ranks
        WHERE revoked_at IS NULL
          AND (expires_at IS NULL OR julianday(expires_at) > julianday('now'))
    ) ranked
    WHERE assignment_order > 1
);

-- Permanent active assignments are additionally protected by a database constraint.
CREATE UNIQUE INDEX IF NOT EXISTS uq_player_ranks_active_permanent_scope
ON player_ranks (account_id, rank_id, COALESCE(scope_server_id, ''))
WHERE revoked_at IS NULL AND expires_at IS NULL;
