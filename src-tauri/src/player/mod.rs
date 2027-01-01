//! M2-C PlayerService: queue orchestration and playback control.
//!
//! `PlayerService` is the Rust-side playback control layer between the Tauri
//! Host commands and the M2-B `AudioEngine`. It owns the in-memory queue,
//! translates commands into engine commands, and converts engine events into
//! `player:*` Tauri events.

pub mod online;
pub mod queue;
pub mod service;

pub use online::{
    BodianOnlineResolver, CompositeOnlineResolver, KugouOnlineResolver, NeteaseOnlineResolver,
    OnlineResolver, QqOnlineResolver,
};
pub use service::{PlayerService, PlayerServiceHandle};
