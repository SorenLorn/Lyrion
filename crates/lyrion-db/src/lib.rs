//! Lyrion SQLite persistence layer (`rusqlite` bundled SQLite).
//!
//! All connections are created by [`Db`]; repositories and migrations live here.
//! No `rusqlite` types are exposed outside this crate.

pub mod db;
pub mod error;
pub mod migration;
mod repo_library;
mod repo_provider;
mod repo_scan;
#[cfg(test)]
mod tests;

pub use db::Db;
pub use error::{DbError, DbResult};
pub use migration::{LATEST_SCHEMA_VERSION, MIGRATIONS};
