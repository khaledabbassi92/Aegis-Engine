# Aegis Quarantine — Rust Multiplayer Zombie Server Platform

An authoritative, modular, and extensible multiplayer zombie survival server platform built in **Rust**.

---

## Architecture & Workspace Layout

```text
Cargo.toml
config/
├── server.toml                 # Shard configuration (ports, DB backend, gameplay tuning)
└── content/
    ├── ranks.toml              # Configurable Player Identity Ranks, Synergies & Staff Authority Roles
    ├── zombies.toml            # Zombie archetypes & Adaptive Hive-Mind mutations
    ├── waves.toml              # Wave spawn budgets & dynamic outbreak events
    └── weapons.toml            # Server-authoritative weapon profiles & unlock levels
crates/
├── zs-core/                    # Shared IDs, TOML config/content loader, rate limiter, anti-replay guard
├── zs-ranks/                   # Multi-rank DAG inheritance, Privilege Firewall, synergy evaluation
├── zs-progression/             # XP curve, anti-farm diminishing returns, stats & client PlayerCard
├── zs-persistence/             # SQLite (standalone) & PostgreSQL (hub) storage, Argon2id, HMAC tokens
├── zs-zombie/                  # Fixed-tick simulation, wave director, Adaptive Hive-Mind AI, combat
├── zs-commands/                # Extensible typed command engine, cooldowns, dry-run/confirm, moderation
├── zs-network/                 # QUIC (quinn) + Axum HTTP/WebSocket gateway, Prometheus metrics, session grace
└── zs-server/                  # Runnable server binary + interactive console CLI + integration tests
```

---

## Key Platform Capabilities

### 1. Cold, Militaristic Multi-Rank & Privilege Firewall (`zs-ranks`)
Players can hold **multiple simultaneous ranks** (permanent or temporary, global or server-scoped) across two strictly isolated tiers:
- **Player Identity Ranks** (`player_identity_ranks` in `config/content/ranks.toml`):
  - Supporter Clearances: `BIO-PATRON [BP-1]`, `BLACKSITE-UNDERWRITER [BU-2]`, `OMEGA-SPONSOR [Ω-3]`
  - Tactical Designations: `RECON-ASSET [RC-1]`, `FIELD-OPERATIVE [OP-2]`, `HAZMAT-VETERAN [HZ-3]`, `BLACKWATCH-APEX [BW-4]`, `SECTOR-ZERO-SURVIVOR [S0]`
  - **Rank Synergies**: Holding combinations such as `HAZMAT-VETERAN` + `BIO-PATRON` unlocks `CONTAGION-SPECIALIST [CS-X]`.
- **Staff Authority Roles** (`staff_authority_roles`):
  - `WATCH-OFFICER [WO]` → `SECTOR-WARDEN [SW]` → `SITE-DIRECTOR [SD]` → `OVERSEER [OV]`
- **Privilege Firewall**: Enforced at config-load, inheritance validation, and runtime permission checks—a `PlayerIdentity` rank can **never** hold or inherit `mod.*`, `admin.*`, `server.*`, `staff.*`, `infra.*`, or `*`.

### 2. Adaptive Hive-Mind Zombie Intelligence (`zs-zombie`)
- **Tactical Roles**: `Swarm` (`DRONE`), `Flanker` (`STALKER` — lateral flanking vectors), `Vanguard` (`BULWARK` — armored frontliner), `Artillery` (`BILE_CASTER` — stand-off ranged pressure), `Coordinator` (`SYNAPSE_NODE` — emits rally aura boosting nearby infected speed), and `ApexBoss` (`APEX_STRAIN`).
- **Adaptive Mutations**: Squad damage telemetry and stationary clustering (`camping_index`) trigger counter-mutations between waves (`ABLATIVE_CHITIN`, `HARDENED_CRANIUM`, `BALLISTIC_WEAVE`, `ADRENAL_BREACH`) accompanied by telegraphed warnings.

### 3. Authoritative Progression, Security & Persistence (`zs-progression`, `zs-persistence`)
- Server computes all hit detection, fire-rate limits, headshot alignment cones, damage, XP multipliers, and level-ups.
- Idempotent `xp_ledger` blocks duplicate reward claims; `AntiFarmTracker` applies diminishing returns above the kill soft cap; `NonceReplayGuard` blocks replayed combat intents.
- Transactional SQLite (default standalone) and PostgreSQL (`DATABASE_URL=postgres://...`) migrations and audit logs (`rank_audit_log`, `command_audit_log`, `punishments`).

---

## Building, Testing, and Running

### Prerequisites
- Rust toolchain (`rustc` + `cargo` 1.80+)

### Build & Run All Tests
```bash
cargo test --workspace
```

### Run the Server
```bash
cargo run -p zs-server
```

### Run the Headless Gameplay & Permission Demonstration
Executes **`OPERATION: LAST CONTAMINATION`** against an isolated temporary SQLite database (auto-cleaned on exit, or pass `--db <path>` to inspect the file afterwards):
```bash
cargo run -p zs-server -- demo
```

Default listeners:
- **HTTP / WebSocket Gateway**: `http://0.0.0.0:8090`
  - `GET /health` — Server status & live tick/wave summary
  - `GET /metrics` — Prometheus metrics (`aegis_active_players`, `aegis_active_zombies`, `aegis_current_wave`, `aegis_ticks_total`)
  - `GET /api/v1/servers` — Registered shard discovery
  - `POST /api/v1/auth/register` & `POST /api/v1/auth/login` — Account auth returning signed token & `PlayerCard`
  - `GET /api/v1/players/{username}/card` — Client-ready player profile, badges, level & stats
  - `GET /ws` — Stateful multiplayer WebSocket session
- **QUIC Multiplayer Endpoint**: `0.0.0.0:9000` (ALPN `aegis-zs/1`, bidirectional streams + datagram snapshots)

### Environment Variables
- `AEGIS_CONFIG`: Path to `server.toml` (default: `config/server.toml`)
- `AEGIS_HTTP_BIND` / `AEGIS_QUIC_BIND`: Override HTTP/WS and QUIC bind addresses
- `DATABASE_URL`: Override database connection string (supports `sqlite://...` and `postgres://...`)
- `AEGIS_TOKEN_SECRET`: Secret key (>=16 chars) for signing session and cross-server transfer tokens (ephemeral CSPRNG key generated if unset)

---

## Command & Permission Reference

| Command | Permission | Description |
| :--- | :--- | :--- |
| `/help [cmd]` | public | List commands or show usage & flags |
| `/who` | public | List connected operators, tags, level & HP |
| `/stats [user]` | public | View authoritative XP, kills, headshots, K/D & waves survived |
| `/profile <user>` | `mod.inspect` | Inspect full profile, active ranks, staff roles & synergies |
| `/rank list\|inspect\|grant\|revoke\|audit` | `admin.rank.grant` | Manage simultaneous/temp/scoped ranks (`--dry-run`, `--confirm`) |
| `/xp grant\|setlevel\|multiplier` | `admin.xp.manage` | Adjust player XP/level or global multiplier (`--dry-run`, `--confirm`) |
| `/kick <user> [reason]` | `mod.kick` | Disconnect online operator with audited reason |
| `/tempban <user> <dur> [reason]` | `mod.ban.temp` | Temporary ban (`30m`, `12h`, `7d`) |
| `/ban <user> <reason> --confirm` | `mod.ban.perm` | Permanent ban (online or offline), supports `--dry-run` |
| `/unban <user> [reason]` | `mod.unban` | Lift active temporary/permanent bans |
| `/mute <user> <dur> [reason]` | `mod.mute` | Mute player chat for duration |
| `/unmute <user> [reason]` | `mod.unmute` | Restore chat privileges |
| `/warn <user> <reason>` | `mod.warn` | Record official warning |
| `/history <user>` | `mod.history.read` | Inspect punishment history |
| `/difficulty <preset>` | `admin.difficulty.set` | Switch between `containment`, `hazard`, `protocol_zero`, `extinction` |
| `/wave status\|start` | `admin.wave.control` | Inspect wave state or deploy next wave immediately |
| `/zombie spawn <ID> [count]` | `admin.zombie.spawn` | Spawn archetype (`DRONE`, `STALKER`, `BULWARK`, `BILE_CASTER`, `SYNAPSE_NODE`, `APEX_STRAIN`) |
| `/announce <message>` | `admin.announce` | Broadcast priority announcement |
| `/server info\|list\|reload\|shutdown` | `server.info` | Inspect shard, list registered shards, reload TOML content packs, or graceful shutdown (`--confirm`) |


## Rank authority & operations

See [`docs/RANK_AUTHORITY.md`](docs/RANK_AUTHORITY.md) for the rank model, the `/rank` command
family (`inspect`, `explain`, `tree`, `diagnose`, ...), the one-time Overseer bootstrap and
database upgrade notes, and [`docs/ENGINEERING_REPORT.md`](docs/ENGINEERING_REPORT.md) for the
audit findings, changes and test results.

Run the full verification (Postgres tests are skipped unless `ZS_TEST_POSTGRES_URL` is set):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets
ZS_TEST_POSTGRES_URL=postgres://postgres:postgres@localhost:5432/postgres cargo test --workspace
cargo run -p zs-server -- demo
```
