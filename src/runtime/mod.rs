pub(crate) mod aliases;
pub(crate) mod context;
pub(crate) mod handler;
pub(crate) mod logger;
pub(crate) mod notifications;
pub(crate) mod server;
pub(crate) mod signal;
pub(crate) mod telegram_export;

use bigbrother_domain::error::AppResult;
use bigbrother_infra::DatabaseConnection;

pub(crate) use aliases::*;

pub(crate) async fn connect_db(db_dir: &str) -> AppResult<DatabaseConnection> {
    if !std::fs::exists(db_dir)? {
        std::fs::create_dir_all(db_dir)?;
    }
    let db_path = std::path::Path::new(db_dir).join("data.db");
    bigbrother_infra::db::connect_sqlite_file(&db_path).await
}
