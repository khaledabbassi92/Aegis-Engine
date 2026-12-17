-- 0002: rank assignment integrity (PostgreSQL 13+, uses gen_random_uuid())
--
-- See the SQLite twin of this file for the rationale. Behaviour is intentionally identical.

CREATE TABLE IF NOT EXISTS platform_state (
    key TEXT PRIMARY KEY NOT NULL,
    value TEXT NOT NULL,
    updated_at TIMESTAMPTZ NOT NULL
);

INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
SELECT {{UUID}}, account_id, NULL, 'expire', rank_id, scope_server_id,
       'closed by migration 0002: assignment ' || assignment_id::text || ' had already expired', {{NOW}}
FROM player_ranks
WHERE revoked_at IS NULL AND expires_at IS NOT NULL AND expires_at <= {{NOW}};

UPDATE player_ranks SET revoked_at = expires_at
WHERE revoked_at IS NULL AND expires_at IS NOT NULL AND expires_at <= {{NOW}};

INSERT INTO rank_audit_log (id, target_account_id, actor_account_id, action, rank_id, scope_server_id, reason, created_at)
SELECT {{UUID}}, p.account_id, NULL, 'dedupe', p.rank_id, p.scope_server_id,
       'closed duplicate active assignment ' || p.assignment_id::text || ' (migration 0002 kept the longest-lived grant)', {{NOW}}
FROM player_ranks p
WHERE p.revoked_at IS NULL AND EXISTS (
    SELECT 1 FROM player_ranks q
    WHERE q.revoked_at IS NULL
      AND q.assignment_id <> p.assignment_id
      AND q.account_id = p.account_id
      AND q.rank_id = p.rank_id
      AND COALESCE(q.scope_server_id, '') = COALESCE(p.scope_server_id, '')
      AND (
            (q.expires_at IS NULL AND p.expires_at IS NOT NULL)
         OR (q.expires_at IS NOT NULL AND p.expires_at IS NOT NULL AND q.expires_at > p.expires_at)
         OR (q.expires_at IS NOT DISTINCT FROM p.expires_at
             AND (q.granted_at < p.granted_at
                  OR (q.granted_at = p.granted_at AND q.assignment_id < p.assignment_id)))
      )
);

UPDATE player_ranks SET revoked_at = {{NOW}}
WHERE revoked_at IS NULL AND EXISTS (
    SELECT 1 FROM player_ranks q
    WHERE q.revoked_at IS NULL
      AND q.assignment_id <> player_ranks.assignment_id
      AND q.account_id = player_ranks.account_id
      AND q.rank_id = player_ranks.rank_id
      AND COALESCE(q.scope_server_id, '') = COALESCE(player_ranks.scope_server_id, '')
      AND (
            (q.expires_at IS NULL AND player_ranks.expires_at IS NOT NULL)
         OR (q.expires_at IS NOT NULL AND player_ranks.expires_at IS NOT NULL AND q.expires_at > player_ranks.expires_at)
         OR (q.expires_at IS NOT DISTINCT FROM player_ranks.expires_at
             AND (q.granted_at < player_ranks.granted_at
                  OR (q.granted_at = player_ranks.granted_at AND q.assignment_id < player_ranks.assignment_id)))
      )
);

CREATE UNIQUE INDEX IF NOT EXISTS ux_player_ranks_active
    ON player_ranks (account_id, rank_id, COALESCE(scope_server_id, ''))
    WHERE revoked_at IS NULL;

CREATE INDEX IF NOT EXISTS idx_player_ranks_rank_active
    ON player_ranks (rank_id)
    WHERE revoked_at IS NULL;

INSERT INTO platform_state (key, value, updated_at)
SELECT 'initial_overseer_claimed', account_id::text, {{NOW}}
FROM player_ranks
WHERE rank_id = 'OVERSEER'
ORDER BY granted_at ASC
LIMIT 1
ON CONFLICT (key) DO NOTHING;
