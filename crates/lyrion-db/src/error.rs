//! Internal database errors. They are mapped to sanitized `ApiError`s at the
//! repository boundary; raw SQL/detail messages never reach the frontend.

use lyrion_core::{ApiError, ApiErrorCode};

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("database lock poisoned")]
    LockPoisoned,
    #[error("database schema version {found} is newer than supported version {supported}")]
    DowngradeNotSupported { found: i64, supported: i64 },
    #[error("database has tables but user_version is 0; refusing to overwrite")]
    UnversionedExistingDatabase,
    #[error("migration {version} ({name}) failed: {reason}")]
    MigrationFailed {
        version: i64,
        name: &'static str,
        reason: String,
    },
    #[error("foreign key check failed after migration {version}: {violations} violation(s)")]
    ForeignKeyCheckFailed { version: i64, violations: usize },
    #[error("backup failed: {0}")]
    Backup(String),
    #[error("backup integrity check failed: {0}")]
    BackupIntegrity(String),
    #[error("database schema is not migrated (version {found}, expected {expected})")]
    SchemaNotReady { found: i64, expected: i64 },
    #[error("validation: {0}")]
    Validation(String),
    #[error("conflict: {0}")]
    Conflict(String),
    #[error("scan in progress: {0}")]
    ScanInProgress(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("invalid operation: {0}")]
    InvalidOperation(String),
}

impl DbError {
    /// Sanitized API error. Internal SQLite details stay in logs, not in the
    /// message returned to the frontend.
    pub fn to_api_error(&self) -> ApiError {
        match self {
            Self::MigrationFailed { .. }
            | Self::ForeignKeyCheckFailed { .. }
            | Self::BackupIntegrity(_) => {
                ApiError::new(ApiErrorCode::DbError, "Database migration failed")
            }
            Self::DowngradeNotSupported { .. } => ApiError::new(
                ApiErrorCode::DbError,
                "Database was created by a newer Lyrion version",
            ),
            Self::UnversionedExistingDatabase => ApiError::new(
                ApiErrorCode::DbError,
                "Database is unversioned and cannot be opened safely",
            ),
            Self::Validation(msg) => ApiError::validation(msg.clone()),
            Self::Conflict(msg) => ApiError::conflict(msg.clone()),
            Self::ScanInProgress(msg) => ApiError::new(ApiErrorCode::ScanInProgress, msg.clone()),
            Self::NotFound(msg) => ApiError::not_found(msg.clone()),
            Self::InvalidOperation(msg) => ApiError::validation(msg.clone()),
            _ => ApiError::new(ApiErrorCode::DbError, "Database operation failed"),
        }
    }
}

pub type DbResult<T> = Result<T, DbError>;
