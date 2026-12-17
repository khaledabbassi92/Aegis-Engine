# ZServer Administration and Authority

## Account identity is not authority

A registered console account is only an authenticated account. Registration creates the account with the configured default player identity rank; it does not grant an in-game staff role.

In-game administrative authority comes from active staff-rank assignments evaluated by the ZServer rank registry. The web interface uses the same assignments and permission nodes as the game server. A website login or a session token is never treated as a staff grant by itself.

The one-time initial bootstrap is different: when no active global `OVERSEER` assignment exists, it atomically creates the account, its default identity assignment, and its global `OVERSEER` assignment. The account and both audit records commit together. Concurrent bootstrap requests are serialized by the database.

## Assignment model

Assignments are direct persisted records. An assignment has an account, rank, scope, grant actor, reason, grant time, optional expiry, and optional revocation time.

- **Global** assignments have no server scope and apply to every server.
- **Server-scoped** assignments apply only to their named server.
- **Inherited** ranks are resolved from the configured hierarchy at evaluation time. They are not copied into the assignment table.
- **Effective permissions** are evaluated from active direct assignments, their inherited ranks, server scope, expiry, and configured allow/deny rules.

The rank hierarchy in `config/content/ranks.toml` remains authoritative. Its identities, priorities, inheritance, and permission rules are not replaced by a generic administrator role. Rank-management permission and hierarchy checks are evaluated against the target server for server-scoped changes. Global grants, global revocations, and all-scope revocations require authority that is active globally; a role that exists only on one shard cannot change global or other-shard assignments.

## Rank command permissions

| Command | Required permission |
| --- | --- |
| `/rank list`, `/rank inspect` | `mod.inspect` |
| `/rank grant` | `admin.rank.grant` |
| `/rank revoke` | `admin.rank.revoke` |
| `/rank audit` | `admin.rank.audit` |
| `/profile <username>` | `mod.inspect` |

Rank grant and revoke operations retain hierarchy checks. An actor cannot manage a staff rank at or above their own highest active staff priority.

### Rank grant and inspection

`/rank grant <username> <RANK_ID> [duration] [global|<server-id>] [reason] --confirm` creates one direct assignment. Omitting the scope creates a global assignment. The actor's `admin.rank.grant` permission and staff-priority check are evaluated in the requested scope.


`/rank inspect <username>` reports the persisted assignment history separately from effective authority on the current server. The direct records show assignment IDs, scope, status, actor, grant time, expiry, and reason. The effective section labels each rank as direct or inherited.

### Rank revocation scope

The legacy form `/rank revoke <username> <RANK_ID> [reason] --confirm` continues to revoke all active scopes for that rank and therefore requires globally-held authority.

Use `--scope` to target a single scope:

- `/rank revoke <username> <RANK_ID> --scope global <reason> --confirm`
- `/rank revoke <username> <RANK_ID> --scope <server-id> <reason> --confirm`
- `/rank revoke <username> <RANK_ID> --scope all <reason> --confirm`

Every affected scope receives its own audit event. Expired or already revoked assignments are not modified.

## Other action-specific permissions

| Operation | Required permission |
| --- | --- |
| Inspect server state or server list | `server.info` |
| Reload server content | `server.reload` |
| Gracefully shut down/restart the supervised process | `server.restart` |
| Grant XP or adjust the XP multiplier | `admin.xp.manage` |
| Set a player's level | `admin.level.set` |
| Inspect another player's statistics | `mod.inspect` |

The command dispatcher logs success and failure outcomes. If writing the command audit record fails after a command has run, the caller receives an explicit error warning that the action may already have been applied and should be checked before retrying.

## Database integrity

Migration `0002_admin_integrity.sql` is applied by both SQLite and PostgreSQL stores. It:

1. Creates the database-backed lock used for one-time bootstrap serialization.
2. Finds overlapping active assignments for the same account, rank, and scope.
3. Preserves the newest assignment and marks older duplicates revoked.
4. Writes a `deduplicate` event to the rank audit history for every repaired assignment.
5. Adds a unique partial index for non-expiring active assignments in the same scope.

The migrations are executed in a transaction. Runtime grant operations also lock the target account while checking and inserting assignments, protecting expiring assignments that cannot be covered by the permanent-assignment index alone.

## HTTP and web authorization

- `GET /api/v1/admin/overview` and `POST /api/v1/ranks/evaluate` require `mod.inspect`.
- `POST /api/v1/admin/verify-permission` evaluates one permission node for the authenticated account on the current server. It does not accept a target account ID.
- `POST /api/platform/demo` requires `server.info`.
- `POST /api/platform/restart-rust` requires `server.restart`.
- Public platform status continues to expose health state, but process IDs, binary paths, and recent logs are returned only to callers with `server.info`.

The web application distinguishes an authenticated console account from an account with in-game staff authority. Staff-only panels are hidden for ordinary accounts.

## Operational note

The migration is forward-only and preserves assignment rows and audit history. Review the generated `deduplicate` audit entries after deploying against an existing database. Rust compilation and integration tests must be run in a Rust-enabled environment before merging the branch.
