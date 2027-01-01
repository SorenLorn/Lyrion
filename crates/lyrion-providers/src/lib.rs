//! Lyrion music provider infrastructure.
//!
//! Local scanning lives in [`local`]; online providers live in [`bodian`]
//! (Bodian/波点 QR login, account playlists, audio URLs).
//!
//! Provider adapters do not access SQLite directly; persistence goes through
//! `lyrion_core::ProviderRepository` injected by the Host.

pub mod bodian;
pub mod cache;
pub mod cover;
pub mod kugou;
pub mod local;
pub mod netease;
pub mod qq;
pub mod qr;

pub use local::{
    compute_fingerprint, scan_root, scan_root_with_progress, ExtensionClass, ScanProgress,
};

pub use bodian::{
    derive_device_id, BodianAlbumRef, BodianAudioSource, BodianClient, BodianCollection,
    BodianLoginState, BodianLyric, BodianNamedRef, BodianPage, BodianSession, BodianSong,
    BodianUser,
};

pub use kugou::{
    join_media_id, split_media_id, KugouAlbumRef, KugouAudioSource, KugouClient, KugouCollection,
    KugouLoginState, KugouLyric, KugouNamedRef, KugouPage, KugouSession, KugouSong, KugouUser,
};

pub use netease::{
    NeteaseAlbumRef, NeteaseAudioSource, NeteaseClient, NeteaseCollection, NeteaseLoginState,
    NeteaseLyric, NeteaseNamedRef, NeteasePage, NeteaseSession, NeteaseSong, NeteaseUser,
};

pub use qq::{
    QqAlbumRef, QqAudioSource, QqClient, QqCollection, QqLoginState, QqLyric, QqNamedRef, QqPage,
    QqSession, QqSong, QqUser,
};
