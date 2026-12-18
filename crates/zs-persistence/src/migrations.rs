//! Versioned schema migrations shared by the SQLite and PostgreSQL stores.
//!
//! Each backend keeps a `schema_migrations` table. A migration is applied at most once: the
//! runner first *claims* the version by inserting its row inside the migration's own transaction,
//! so two server processes starting at the same time cannot both apply it, and a migration that
//! fails halfway leaves no trace (the claim rolls back together with its statements).
//!
//! Databases created before versioning existed have no `schema_migrations` table. Migration 1 is
//! written entirely with `IF NOT EXISTS`, so running it against such a database is a no-op that
//! simply adopts it into the versioned scheme.

use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: i64,
    pub name: &'static str,
    pub sql: &'static str,
}

/// SQL dialect specifics substituted into migration text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dialect {
    Sqlite,
    Postgres,
}

pub const SQLITE_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations_sqlite/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "rank_integrity",
        sql: include_str!("../migrations_sqlite/0002_rank_integrity.sql"),
    },
];

pub const POSTGRES_MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "init",
        sql: include_str!("../migrations_postgres/0001_init.sql"),
    },
    Migration {
        version: 2,
        name: "rank_integrity",
        sql: include_str!("../migrations_postgres/0002_rank_integrity.sql"),
    },
];

/// Expands the `{{NOW}}` and `{{UUID}}` placeholders. Both are generated here (never from user
/// input), which keeps migrations deterministic with respect to a single "now".
pub fn render(sql: &str, now: DateTime<Utc>, dialect: Dialect) -> String {
    let now_lit = match dialect {
        Dialect::Sqlite => format!("'{}'", now.to_rfc3339()),
        Dialect::Postgres => format!("'{}'::timestamptz", now.to_rfc3339()),
    };
    let uuid_expr = match dialect {
        // RFC 4122 v4-shaped, hyphenated, so it parses with `Uuid::parse_str`.
        Dialect::Sqlite => {
            "lower(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-4' || \
             substr(hex(randomblob(2)), 2) || '-a' || substr(hex(randomblob(2)), 2) || '-' || \
             hex(randomblob(6)))"
        }
        Dialect::Postgres => "gen_random_uuid()",
    };
    sql.replace("{{NOW}}", &now_lit)
        .replace("{{UUID}}", uuid_expr)
}

/// Splits migration text into individual statements. Full-line `--` comments are dropped first,
/// so migrations must not contain `;` inside string literals or comments.
pub fn statements(sql: &str) -> Vec<String> {
    let without_comments: String = sql
        .lines()
        .filter(|l| !l.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    without_comments
        .split(';')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_statements_and_drops_comments() {
        let sql = "-- header; with semicolon\nCREATE TABLE a (x INT);\n\n-- c\nINSERT INTO a VALUES (1);\n";
        let s = statements(sql);
        assert_eq!(
            s,
            vec!["CREATE TABLE a (x INT)", "INSERT INTO a VALUES (1)"]
        );
    }

    #[test]
    fn every_bundled_migration_has_no_stray_semicolons_in_literals() {
        // Guards the naive splitter: a `;` inside a quoted literal would corrupt a statement.
        for m in SQLITE_MIGRATIONS.iter().chain(POSTGRES_MIGRATIONS) {
            for stmt in statements(m.sql) {
                let quotes = stmt.matches('\'').count();
                assert_eq!(
                    quotes % 2,
                    0,
                    "unbalanced quotes in migration {}: {stmt}",
                    m.version
                );
            }
        }
    }

    #[test]
    fn migration_versions_are_strictly_increasing() {
        for set in [SQLITE_MIGRATIONS, POSTGRES_MIGRATIONS] {
            for w in set.windows(2) {
                assert!(w[0].version < w[1].version);
            }
        }
        assert_eq!(SQLITE_MIGRATIONS.len(), POSTGRES_MIGRATIONS.len());
    }
}
