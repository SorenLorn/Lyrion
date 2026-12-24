//! Local provider infrastructure: scanning, metadata/probe and fingerprinting.
//! No network, audio output, keyring or Navidrome code lives in M1.

pub mod fingerprint;
pub mod metadata;
pub mod scanner;

pub use fingerprint::compute_fingerprint;
pub use metadata::{classify_extension, ExtensionClass};
pub use scanner::{scan_root, scan_root_with_progress, ScanProgress};
