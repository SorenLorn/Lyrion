//! Lyrion music provider infrastructure.
//!
//! Local scanning lives in [`local`]; online providers live in [`bodian`]
//! (Bodian/波点 QR login, account playlists, audio URLs).
//!
//! Provider adapters do not access SQLite directly; persistence goes through
//! `lyrion_core::ProviderRepository` injected by the Host.

pub mod bodian;
pub mod local;

pub use local::{
    compute_fingerprint, scan_root, scan_root_with_progress, ExtensionClass, ScanProgress,
};

pub use bodian::{
    derive_device_id, BodianAlbumRef, BodianAudioSource, BodianClient, BodianCollection,
    BodianLoginState, BodianNamedRef, BodianPage, BodianSession, BodianSong, BodianUser,
};
