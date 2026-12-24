//! Lyrion music provider infrastructure (M1: local scanning only).
//!
//! Provider adapters do not access SQLite directly; persistence goes through
//! `lyrion_core::ProviderRepository` injected by the Host. Navidrome is not
//! implemented in M1.

pub mod local;

pub use local::{
    compute_fingerprint, scan_root, scan_root_with_progress, ExtensionClass, ScanProgress,
};
