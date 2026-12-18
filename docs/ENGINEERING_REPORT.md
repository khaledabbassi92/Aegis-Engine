# ZServer engineering pass — report

Scope: whole-repository audit with emphasis on rank authority, persistence integrity, and the
HTTP/auth surface. Everything stated as "tested" below was executed; things not executed are
listed under Limitations.

## 1. Architectural assessment of the original

The workspace split is sound: `zs-core` (config/content/security), `zs-ranks` (pure authority
engine), `zs-persistence` (store trait + SQLite/Postgres), `zs-commands`, `zs-zombie`,
`zs-progression`, `zs-network`, `zs-server`. The rank engine itself (inheritance, scoped rules,
deny-by-specificity, Privilege Firewall, synergies) is well designed and was **kept intact**.
The weaknesses were at the seams: persistence did not enforce what the rank engine assumed, and
the web layer made authorization decisions inconsistently with the command layer.

## 2. Major weaknesses found (each reproduced against the original commit)

| # | Weakness | Evidence |
|---|---|---|
| 1 | **Bootstrap race.** `has_active_staff_role` check, then create account, then grant, as separate steps. | 8 concurrent bootstrap requests → **8 accounts, 8 OVERSEERs** (3/3 runs). This is the "duplicate OVERSEER" symptom. |
| 2 | **No uniqueness on active assignments.** `grant_rank` was a blind INSERT. | Granting the same rank twice produced 2 active rows. |
| 3 | **`/api/v1/admin/overview` open to any signed-in account**: all accounts' ranks, punishments, command audit log. | A freshly registered player received HTTP 200 with 9 accounts and the audit log. |
| 4 | **Shared global rate-limit buckets** (`auth_login` etc.). | 80 junk logins for one name made a legitimate login for another account return 429. |
| 5 | Revoke ignored scope and audited it as `NULL`. | Code reading + new test. |
| 6 | Bootstrap would reopen if the Overseer was revoked (no claim record). | Code reading; new test proves it stays closed. |
| 7 | Argon2 ran on the async executor; no password length cap; unknown-user login returned faster than wrong-password. | Code reading. |
| 8 | Unversioned migrations (one hard-coded `;`-split string). | Code reading. |
| 9 | `/rank` subcommands all gated by `admin.rank.grant`, ignoring the configured `admin.rank.audit` / `mod.inspect` nodes; blanket 1 s cooldown (consumed by failures) broke inspect→explain workflows. | Code reading + test. |
| 10 | Simulation loop panic would leave the server accepting players into a frozen world. | Code reading. |
| 11 | Token-bucket map grew without bound on attacker-chosen keys. | Code reading + new test. |

## 3. What was implemented

* **Persistence:** versioned migration runner (claim-then-apply, Postgres advisory lock);
  migration 0002 (repair + partial unique index + `platform_state`); duplicate-safe
  `grant_rank` (Conflict), future-expiry validation, atomic expiry closure; scope-aware
  `revoke_rank_scoped`; `claim_initial_overseer`; `bootstrap_state`; `expire_stale_ranks`;
  `check_rank_integrity`. SQLite writes use `BEGIN IMMEDIATE`. Both backends implemented.
* **Rank engine:** `resolve_authority` (direct / inherited-with-chain / not-in-force / unknown),
  `explain_permission` (property-tested to equal `has_permission`), `hierarchy_lines`,
  `manageable_ranks`.
* **Commands:** `/rank inspect|effective|explain|tree|manageable|diagnose|sweep`, scope-aware
  revoke with exact dry-run, clear duplicate-grant errors, per-subcommand permissions.
* **Network/server:** atomic bootstrap + `bootstrap_open`; staff-only admin overview; `evaluate`
  restricted; per-account admin-command rate limit; per-username strict login limiter;
  bounded Argon2 worker pool; timing-equalised login; username/password validation; startup
  integrity check; 60 s expiry sweep; supervised simulation loop.
* **Tooling:** CI workflow (unverified), docs, `ws`/`@types/ws` declared in `package.json`,
  Argon2 optimised in the dev profile (tests), repository formatted with rustfmt and clippy-clean.

## 4. Database changes

`schema_migrations` (new), `platform_state` (new), migration 0002 data repair, partial unique
index `ux_player_ranks_active`, partial index `idx_player_ranks_rank_active`. No column was
dropped or altered; no table rewritten. See `docs/RANK_AUTHORITY.md` for the upgrade semantics.

## 5. Security improvements

Items 1, 3, 4, 6, 7, 11 above, plus: username charset restricted at creation (existing accounts
unaffected), passwords capped at 128 bytes, evaluate-other-account requires `mod.inspect`.

## 6. Tests executed (actual results)

Baseline before changes: **20 tests passing**, 7 clippy warnings, 86 rustfmt diffs.
After: **73 tests passing, 0 failing**; clippy 0 warnings (`--all-targets`); rustfmt clean;
`zs-server demo` 20/20; frontend `tsc --noEmit` clean and `vite build` succeeds.

New suites: persistence SQLite 13 · persistence **PostgreSQL 16.16 — 8 (real server)** ·
rank resolution 9 (incl. property test) · `/rank` commands 8 · HTTP security 8 · plus unit tests.
They cover: duplicate and concurrent grants, expiry closure, scoped revoke, concurrent bootstrap
(SQLite, Postgres, and over HTTP), failed-claim rollback, bootstrap staying closed, legacy-DB
repair with restart idempotency, out-of-band corruption detection, permission explanation vs
enforcement, per-subcommand authorization, admin-endpoint authorization, rate-limit isolation,
timing-equal login responses (status/body), hostile input.

## 7. Performance

Not benchmarked. The only quantified change is memory bounding of the rate limiter (tested:
10 000 distinct keys → ≤ 100 tracked with a limit of 100). Moving Argon2 off the async
executor is expected to help tick latency under login load but was not measured.

## 8. Limitations / not done

* **Game wire protocol, QUIC transport and anti-cheat were not audited in depth**; only the
  HTTP/auth/admin surface and the command/rank path were. The demo shows server-side rejection of
  an illegal weapon fire, nothing more.
* **No per-IP rate limiting** (deployment fronts Rust with a Node proxy, so peer IPs are the
  proxy's). Limits are per-username/per-account; put an IP-aware limiter in front for production.
* If `AEGIS_TOKEN_SECRET` is unset a random secret is generated and all sessions die on restart
  (already warned about at startup; unchanged).
* Targeted lock-out: the per-username login limiter lets an attacker briefly throttle a victim's
  logins (≈1 attempt / 2 s after 8). Accepted trade-off.
* Postgres tests ran on 16.16 only; the CI workflow has not been run on GitHub.
* UI behaviour was type-checked and built, not exercised in a browser.
* `has_active_staff_role` is retained in the store trait but no longer used for bootstrap.
* `package.json` has a pre-existing peer-dependency conflict (vite 8 vs esbuild 0.25);
  `npm install` needs `--legacy-peer-deps`. Not changed.

## 9. Recommended next milestones

1. Audit the QUIC/WebSocket protocol: authentication handshake, message size limits, per-session
   rate limits, and server-side validation of every client-originated gameplay message.
2. IP-aware rate limiting at the proxy; fix the vite/esbuild conflict and commit a lockfile.
3. Persist sessions with a mandatory, configured token secret; add session revocation on rank
   change for staff.
4. Group `record_xp_and_stats` arguments into a struct; add integration tests for the
   progression ledger's atomicity under concurrency.
5. Metrics: export rank-integrity and maintenance results through `/metrics`.
