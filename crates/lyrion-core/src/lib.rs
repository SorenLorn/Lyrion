//! Lyrion core domain models, error types, IPC DTOs and repository boundaries.
//!
//! `lyrion-core` has no I/O, SQLite, audio, network or Tauri dependencies.

pub mod domain;
pub mod error;
pub mod paths;
pub mod types;

pub use domain::*;
pub use error::{ApiError, ApiErrorCode, ApiResult};
pub use paths::*;
pub use types::*;

/// Contract major version for `BootstrapData.apiVersion`.
pub const API_VERSION: u32 = 1;
