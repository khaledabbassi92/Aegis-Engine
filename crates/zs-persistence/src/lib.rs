pub mod auth;
pub mod migrations;
pub mod models;
pub mod postgres_store;
pub mod sqlite_store;
pub mod store;

pub use auth::{
    hash_password, sha256_hex, verify_password, SignedSessionClaims, TokenAuthority,
    TransferTicketClaims,
};
pub use models::{
    AccountRecord, BootstrapState, CommandAuditRecord, PlayerProfileRecord, PunishmentRecord,
    PunishmentType, RankIntegrityIssue, RankIntegrityIssueKind, RankIntegrityReport,
    RankScopeFilter, ServerInstanceRecord, INITIAL_OVERSEER_MARKER_KEY,
};
pub use postgres_store::PostgresStore;
pub use sqlite_store::SqliteStore;
pub use store::PlatformStore;

use std::sync::Arc;
use zs_core::{CoreResult, DatabaseBackend, DatabaseConfig};

pub async fn open_store(cfg: &DatabaseConfig) -> CoreResult<Arc<dyn PlatformStore>> {
    match cfg.backend {
        DatabaseBackend::Sqlite => {
            let s = SqliteStore::connect(&cfg.url, cfg.max_connections).await?;
            Ok(Arc::new(s))
        }
        DatabaseBackend::Postgres => {
            let s = PostgresStore::connect(&cfg.url, cfg.max_connections).await?;
            Ok(Arc::new(s))
        }
    }
}
