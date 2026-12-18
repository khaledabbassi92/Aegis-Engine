# Rank authority: how it works and how to operate it

## Principles

* **Authority comes only from rank assignments.** Logging in to the web console proves who you
  are; it grants nothing. Every privileged API (`/api/v1/admin/*`, `/api/v1/ranks/evaluate` for
  other accounts) checks a concrete permission node (`mod.inspect`, `admin.rank.*`, ...) against
  the caller's ranks, exactly as the in-game command engine does.
* **One active assignment per (account, rank, scope).** Enforced by the application *and* by a
  partial unique index (`ux_player_ranks_active`), so it holds even if a code path forgets.
* **Direct vs. inherited.** An account *holds* the ranks assigned to it (direct). It *has* those
  plus everything they inherit from (inherited). `/rank inspect` shows both, with the chain.
* **History is never rewritten.** Revocation and expiry close a row (`revoked_at`); every grant,
  revoke, expiry and repair writes a `rank_audit_log` row that records the real scope.

## Commands (`/rank ...`)

| Subcommand | Needs | What it does |
|---|---|---|
| `list`, `tree` | `mod.inspect` | Rank catalogue; inheritance hierarchy as a tree |
| `inspect <user>` | `mod.inspect` | Direct assignments, inherited ranks (with chain), history not in force, warnings |
| `effective <user> [prefix]` | `mod.inspect` | Best permission rule per node pattern |
| `explain <user> <node> [server]` | `mod.inspect` | Why a permission is allowed/denied: deciding rule, other matches, ignored rules |
| `manageable` | `mod.inspect` | Ranks you may grant/revoke under the staff hierarchy |
| `audit <user>` | `admin.rank.audit` | Grant/revoke/expire/dedupe history, with scope and actor |
| `diagnose` | `admin.rank.audit` | Consistency scan + bootstrap state |
| `grant <user> <RANK> [duration\|perm] [scope\|global] [reason]` | `admin.rank.grant` | Refuses if already held in that scope |
| `revoke <user> <RANK> [scope=<server\|global>] [reason] --confirm` | `admin.rank.revoke` | Without `scope=`, revokes every scope; `--dry-run` previews the exact count |
| `sweep --confirm` | `admin.rank.revoke` | Closes expired assignments now (also runs every minute) |

Unknown subcommands require the strictest node, so a typo can never widen access.

## The initial Overseer (web bootstrap)

`POST /api/v1/auth/bootstrap-overseer` creates the first administrative account. It is a
**one-time** operation recorded in `platform_state`:

* It is atomic: account, default rank, OVERSEER grant and the claim marker commit together or not
  at all. Concurrent claims cannot both succeed.
* After it has been used it stays closed **even if the Overseer is later revoked** — a
  network-reachable endpoint must not be able to re-create the highest authority. Recovery from a
  lockout is done from the server console: `/rank grant <user> OVERSEER`.
* `GET /api/v1/auth/bootstrap-status` returns `has_overseer` (someone holds it now) and
  `bootstrap_open` (the claim can still be made). Clients should use `bootstrap_open`.

## Upgrading an existing database

Migrations are now versioned (`schema_migrations`). On first start after upgrading, migration 2:

1. closes assignments that had already expired (history kept, `revoked_at = expires_at`);
2. collapses duplicate active assignments, keeping the longest-lived grant (permanent beats
   temporary, later expiry beats earlier, then earliest grant) so nobody loses authority; every
   closure gets a `dedupe` audit row naming the migration;
3. adds the unique index, and records the bootstrap claim if an OVERSEER already exists.

It is idempotent and runs in one transaction per database. Back up before upgrading anyway.
PostgreSQL 13+ is required (`gen_random_uuid()`).

## Diagnostics

`/rank diagnose` reports duplicate active assignments, expired-but-open rows, orphaned
assignments, inverted lifetimes, assignments of ranks that are not in the loaded content,
and a missing bootstrap marker. The same scan runs at server start and is logged.
