//! IPC DTOs and contract enums (`TAURI_API_CONTRACT.md` §2/§4).
//!
//! JSON field names are camelCase and enum values use the exact strings from
//! the frozen contract. Snapshot tests live in `tests` at the bottom of this
//! module.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::ApiError;

pub type Id = String;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page<T> {
    pub items: Vec<T>,
    pub offset: u32,
    pub limit: u32,
    pub has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageQuery {
    pub offset: Option<i64>,
    pub limit: Option<i64>,
}

pub const DEFAULT_PAGE_LIMIT: u32 = 50;
pub const MAX_PAGE_LIMIT: u32 = 200;

impl PageQuery {
    /// Resolve offset/limit with contract validation (negative offset or
    /// non-positive limit is `VALIDATION`; limit > 200 is clamped to 200).
    pub fn resolve(&self) -> Result<(u32, u32), ApiError> {
        let offset = self.offset.unwrap_or(0);
        if offset < 0 {
            return Err(ApiError::validation("offset must be >= 0"));
        }
        let offset =
            u32::try_from(offset).map_err(|_| ApiError::validation("offset is too large"))?;
        let limit = match self.limit {
            None => DEFAULT_PAGE_LIMIT,
            Some(v) if v <= 0 => {
                return Err(ApiError::validation("limit must be > 0"));
            }
            Some(v) => u32::try_from(v.min(MAX_PAGE_LIMIT as i64)).unwrap_or(MAX_PAGE_LIMIT),
        };
        Ok((offset, limit))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackAvailability {
    Playable,
    Unsupported,
    Missing,
    Unavailable,
}

impl TrackAvailability {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Playable => "playable",
            Self::Unsupported => "unsupported",
            Self::Missing => "missing",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "playable" => Some(Self::Playable),
            "unsupported" => Some(Self::Unsupported),
            "missing" => Some(Self::Missing),
            "unavailable" => Some(Self::Unavailable),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackSummary {
    pub id: Id,
    pub provider_id: Option<Id>,
    pub title: String,
    pub artist_display: String,
    pub artists: Vec<String>,
    pub album_id: Option<Id>,
    pub album_title: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub duration_ms: Option<i64>,
    pub year: Option<i64>,
    pub format: Option<String>,
    pub cover_key: Option<String>,
    pub availability: TrackAvailability,
    pub availability_reason: Option<String>,
    pub is_local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackDetail {
    #[serde(flatten)]
    pub summary: TrackSummary,
    pub file_path: Option<String>,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub bitrate_kbps: Option<i64>,
    pub file_size_bytes: Option<i64>,
    pub genre: Option<String>,
    pub has_lyrics: bool,
    pub metadata_overridden_fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumSummary {
    pub id: Id,
    pub provider_id: Option<Id>,
    pub title: String,
    pub artist_display: String,
    pub release_year: Option<i64>,
    pub track_count: i64,
    pub cover_key: Option<String>,
    pub is_local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumDetail {
    #[serde(flatten)]
    pub summary: AlbumSummary,
    pub genres: Vec<String>,
    pub duration_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistSummary {
    pub id: Id,
    pub provider_id: Option<Id>,
    pub name: String,
    pub album_count: i64,
    pub track_count: i64,
    pub is_local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDetail {
    #[serde(flatten)]
    pub summary: ArtistSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistSummary {
    pub id: Id,
    pub provider_id: Option<Id>,
    pub name: String,
    pub description: Option<String>,
    pub track_count: i64,
    pub duration_ms: Option<i64>,
    pub updated_at: i64,
    pub is_local: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistTrackItem {
    pub position: i64,
    pub track: TrackSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistDetail {
    #[serde(flatten)]
    pub summary: PlaylistSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entries_preview: Option<Vec<PlaylistTrackItem>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderKind {
    Local,
    Navidrome,
}

impl ProviderKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Navidrome => "navidrome",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "local" => Some(Self::Local),
            "navidrome" => Some(Self::Navidrome),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderSeekCapability {
    None,
    Range,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilities {
    pub browse_library: bool,
    pub search: bool,
    pub playlists: bool,
    pub stream_playback: bool,
    pub seek: ProviderSeekCapability,
    pub lyrics: bool,
    pub artwork: bool,
}

impl ProviderCapabilities {
    pub fn local() -> Self {
        Self {
            browse_library: true,
            search: true,
            playlists: true,
            stream_playback: true,
            seek: ProviderSeekCapability::Range,
            lyrics: true,
            artwork: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderStatus {
    Disabled,
    Configured,
    Initializing,
    Ready,
    AuthRequired,
    Error,
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: Id,
    pub kind: ProviderKind,
    pub name: String,
    pub enabled: bool,
    pub removed: bool,
    pub removed_at: Option<i64>,
    pub base_url: Option<String>,
    pub username: Option<String>,
    pub has_stored_credential: bool,
    pub status: ProviderStatus,
    pub status_message: Option<String>,
    pub capabilities: ProviderCapabilities,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRoot {
    pub id: Id,
    pub path: String,
    pub display_name: String,
    pub track_count: i64,
    pub status: LibraryRootStatus,
    pub last_scan_id: Option<Id>,
    pub last_scan_status: LibraryRootScanStatus,
    pub last_complete_scan_at: Option<i64>,
    pub last_scan_error: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryRootStatus {
    Ok,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibraryRootScanStatus {
    Never,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl LibraryRootScanStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Never => "never",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "never" => Some(Self::Never),
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryTrackSnapshot {
    pub title: String,
    pub artist_display: Option<String>,
    pub album_title: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HistoryContextKind {
    Queue,
    Album,
    Artist,
    Playlist,
    Search,
    Provider,
    Single,
}

impl HistoryContextKind {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "queue" => Some(Self::Queue),
            "album" => Some(Self::Album),
            "artist" => Some(Self::Artist),
            "playlist" => Some(Self::Playlist),
            "search" => Some(Self::Search),
            "provider" => Some(Self::Provider),
            "single" => Some(Self::Single),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryContext {
    pub kind: HistoryContextKind,
    pub id: Option<Id>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HistoryEntry {
    pub id: String,
    pub track_id: Option<Id>,
    pub track_snapshot: Option<HistoryTrackSnapshot>,
    pub provider_id: Option<Id>,
    pub started_at: i64,
    pub ended_at: Option<i64>,
    pub played_ms: i64,
    pub completed: bool,
    pub skipped: bool,
    pub context: Option<HistoryContext>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackAvailabilityFilter {
    Playable,
    Missing,
    Unsupported,
    Unavailable,
    All,
}

impl TrackAvailabilityFilter {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "playable" => Some(Self::Playable),
            "missing" => Some(Self::Missing),
            "unsupported" => Some(Self::Unsupported),
            "unavailable" => Some(Self::Unavailable),
            "all" => Some(Self::All),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrackSort {
    Title,
    Artist,
    Album,
    Added,
    Year,
    Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AlbumSort {
    Title,
    Artist,
    Year,
    Added,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArtistSort {
    Name,
    Added,
}

/// `library_list_tracks` query (`TAURI_API_CONTRACT.md` §4.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrackQuery {
    #[serde(flatten)]
    pub page: PageQuery,
    pub q: Option<String>,
    pub album_id: Option<Id>,
    pub artist_id: Option<Id>,
    pub playlist_id: Option<Id>,
    pub provider_id: Option<Id>,
    pub availability: Option<TrackAvailabilityFilter>,
    pub sort: Option<TrackSort>,
}

/// `library_list_albums` query (`TAURI_API_CONTRACT.md` §4.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumQuery {
    #[serde(flatten)]
    pub page: PageQuery,
    pub q: Option<String>,
    pub provider_id: Option<Id>,
    pub sort: Option<AlbumSort>,
}

/// `library_list_artists` query (`TAURI_API_CONTRACT.md` §4.2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtistQuery {
    #[serde(flatten)]
    pub page: PageQuery,
    pub q: Option<String>,
    pub provider_id: Option<Id>,
    pub sort: Option<ArtistSort>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanMode {
    Full,
    Incremental,
}

impl ScanMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Full => "full",
            Self::Incremental => "incremental",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "full" => Some(Self::Full),
            "incremental" => Some(Self::Incremental),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanStatus {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl ScanStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "queued" => Some(Self::Queued),
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanPhase {
    Traverse,
    Parse,
    Persist,
    Finalize,
}

impl ScanPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Traverse => "traverse",
            Self::Parse => "parse",
            Self::Persist => "persist",
            Self::Finalize => "finalize",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScanRootStatus {
    Pending,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl ScanRootStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pending" => Some(Self::Pending),
            "running" => Some(Self::Running),
            "completed" => Some(Self::Completed),
            "failed" => Some(Self::Failed),
            "cancelled" => Some(Self::Cancelled),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRootResult {
    pub root_id: Id,
    pub status: ScanRootStatus,
    pub discovered: u64,
    pub processed: u64,
    pub added: u64,
    pub updated: u64,
    pub moved: u64,
    pub missing_marked: u64,
    pub skipped: u64,
    pub errors: u64,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanInfo {
    pub id: Id,
    pub root_ids: Vec<Id>,
    pub mode: ScanMode,
    pub status: ScanStatus,
    pub phase: Option<ScanPhase>,
    pub started_at: Option<i64>,
    pub finished_at: Option<i64>,
    pub discovered: u64,
    pub processed: u64,
    pub added: u64,
    pub updated: u64,
    pub moved: u64,
    pub missing_marked: u64,
    pub skipped: u64,
    pub errors: u64,
    pub error_message: Option<String>,
    pub current_path_hint: Option<String>,
    pub root_results: Vec<ScanRootResult>,
}

/// Progress payload emitted on `scan:progress`. Advisory UI telemetry only;
/// `scan_id` lets consumers discard events from stale scans.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgressEvent {
    pub scan_id: Id,
    pub status: ScanStatus,
    pub phase: Option<ScanPhase>,
    pub root_id: Option<Id>,
    pub root_index: u32,
    pub root_count: u32,
    pub discovered: u64,
    pub processed: u64,
    pub current_path_hint: Option<String>,
    pub at_unix_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlaybackStatus {
    Idle,
    Loading,
    Ready,
    Playing,
    Paused,
    Seeking,
    Ended,
    Stopped,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputDevice {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackStateSnapshot {
    pub status: PlaybackStatus,
    pub buffering: bool,
    pub track_id: Option<Id>,
    pub position_ms: u64,
    pub at_unix_ms: i64,
    pub duration_ms: Option<u64>,
    pub epoch: u64,
    pub request_id: Option<u64>,
    pub revision: u64,
    pub error_revision: Option<u64>,
    pub volume: f64,
    pub muted: bool,
    pub output_device: Option<OutputDevice>,
    pub error: Option<ApiError>,
}

impl PlaybackStateSnapshot {
    pub fn idle(now_ms: i64) -> Self {
        Self {
            status: PlaybackStatus::Idle,
            buffering: false,
            track_id: None,
            position_ms: 0,
            at_unix_ms: now_ms,
            duration_ms: None,
            epoch: 0,
            request_id: None,
            revision: 0,
            error_revision: None,
            volume: 1.0,
            muted: false,
            output_device: None,
            error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RepeatMode {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QueueContextType {
    Library,
    Album,
    Artist,
    Playlist,
    Search,
    Provider,
    Single,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueContext {
    #[serde(rename = "type")]
    pub context_type: QueueContextType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<Id>,
}

/// Stable queue-entry identity (opaque string, unique within one queue
/// snapshot, never reused within a `QueueModel` instance).
///
/// A queue may contain the same `TrackSummary.id` more than once, so queue
/// edits target entries by this identity and never by `track_id` alone.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct QueueItemId(String);

impl QueueItemId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for QueueItemId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueSnapshot {
    pub revision: u64,
    pub current_index: Option<u32>,
    /// Entry identities aligned with `items`: `item_ids[i]` belongs to
    /// `items[i]`. Every snapshot constructor must keep the lengths and order
    /// aligned.
    pub item_ids: Vec<QueueItemId>,
    pub items: Vec<TrackSummary>,
    pub context: Option<QueueContext>,
    pub repeat: RepeatMode,
    pub shuffle: bool,
}

impl QueueSnapshot {
    pub fn empty() -> Self {
        Self {
            revision: 0,
            current_index: None,
            item_ids: Vec::new(),
            items: Vec::new(),
            context: None,
            repeat: RepeatMode::Off,
            shuffle: false,
        }
    }
}

/// Combined playback + queue view returned by `player_get_state`.
/// Pure composition DTO: no business logic, fields are existing types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerStateView {
    pub playback: PlaybackStateSnapshot,
    pub queue: QueueSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioSettings {
    pub volume: f64,
    pub muted: bool,
    pub output_device_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaybackSettings {
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub restore_queue_on_startup: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeSetting {
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppearanceSettings {
    pub theme: ThemeSetting,
    pub reduced_motion: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LyricsStyleSetting {
    Classic,
    Luminous,
    Minimal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricsSettings {
    pub style: LyricsStyleSetting,
    pub show_translation: bool,
    pub show_romanization: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySettings {
    pub auto_scan_on_startup: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingValues {
    pub audio: AudioSettings,
    pub playback: PlaybackSettings,
    pub appearance: AppearanceSettings,
    pub lyrics: LyricsSettings,
    pub library: LibrarySettings,
}

impl Default for SettingValues {
    fn default() -> Self {
        Self {
            audio: AudioSettings {
                volume: 1.0,
                muted: false,
                output_device_id: None,
            },
            playback: PlaybackSettings {
                repeat: RepeatMode::Off,
                shuffle: false,
                restore_queue_on_startup: true,
            },
            appearance: AppearanceSettings {
                theme: ThemeSetting::System,
                reduced_motion: false,
            },
            lyrics: LyricsSettings {
                style: LyricsStyleSetting::Classic,
                show_translation: true,
                show_romanization: false,
            },
            library: LibrarySettings {
                auto_scan_on_startup: false,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub tauri_version: String,
    pub os: String,
    pub arch: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySummary {
    pub track_count: i64,
    pub album_count: i64,
    pub artist_count: i64,
    pub playlist_count: i64,
    pub missing_count: i64,
    pub root_count: i64,
    pub last_scan: Option<ScanInfo>,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BootstrapData {
    pub api_version: u32,
    pub app: AppInfo,
    pub settings: SettingValues,
    pub library_summary: LibrarySummary,
    pub player: PlaybackStateSnapshot,
    pub queue: QueueSnapshot,
    pub providers: Vec<ProviderInfo>,
    pub active_scan: Option<ScanInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsDb {
    pub schema_version: i64,
    pub path_hint: String,
    pub size_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsAudio {
    pub status: String,
    pub device_id: Option<String>,
    pub device_name: Option<String>,
    pub underrun_count: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsScan {
    pub active: Option<ScanInfo>,
    pub last: Option<ScanInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsProvider {
    pub id: Id,
    pub kind: ProviderKind,
    pub name: String,
    pub enabled: bool,
    pub removed: bool,
    pub status: ProviderStatus,
    pub status_message: Option<String>,
    pub last_error_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsData {
    pub app: AppInfo,
    pub db: DiagnosticsDb,
    pub log_dir: String,
    pub audio: DiagnosticsAudio,
    pub scan: DiagnosticsScan,
    pub providers: Vec<DiagnosticsProvider>,
}

/// Free-form details helper used by command errors.
pub fn details(
    entries: impl IntoIterator<Item = (impl Into<String>, Value)>,
) -> serde_json::Map<String, Value> {
    entries.into_iter().map(|(k, v)| (k.into(), v)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ApiErrorCode;
    use serde_json::json;

    #[test]
    fn page_query_validation_matches_contract() {
        assert_eq!(PageQuery::default().resolve().unwrap(), (0, 50));
        assert_eq!(
            PageQuery {
                offset: Some(-1),
                limit: None
            }
            .resolve()
            .unwrap_err()
            .code,
            ApiErrorCode::Validation
        );
        assert_eq!(
            PageQuery {
                offset: None,
                limit: Some(0)
            }
            .resolve()
            .unwrap_err()
            .code,
            ApiErrorCode::Validation
        );
        assert_eq!(
            PageQuery {
                offset: None,
                limit: Some(200)
            }
            .resolve()
            .unwrap(),
            (0, 200)
        );
        assert_eq!(
            PageQuery {
                offset: None,
                limit: Some(201)
            }
            .resolve()
            .unwrap(),
            (0, 200)
        );
    }

    #[test]
    fn api_error_serializes_camel_case_and_known_codes() {
        let err = ApiError::validation("bad input");
        assert_eq!(
            serde_json::to_value(&err).unwrap(),
            json!({"code": "VALIDATION", "message": "bad input", "retryable": false})
        );
        let err = ApiError::new(ApiErrorCode::ProviderNetwork, "offline");
        assert_eq!(
            serde_json::to_value(&err).unwrap()["code"],
            json!("PROVIDER_NETWORK")
        );
        assert!(err.retryable);
    }

    #[test]
    fn track_summary_snapshot_uses_contract_field_names() {
        let summary = TrackSummary {
            id: "t1".into(),
            provider_id: Some("local".into()),
            title: "Song".into(),
            artist_display: "Artist".into(),
            artists: vec!["Artist".into()],
            album_id: None,
            album_title: Some("Album".into()),
            track_no: Some(1),
            disc_no: Some(1),
            duration_ms: Some(1234),
            year: Some(2026),
            format: Some("flac".into()),
            cover_key: None,
            availability: TrackAvailability::Playable,
            availability_reason: None,
            is_local: true,
        };
        assert_eq!(
            serde_json::to_value(&summary).unwrap(),
            json!({
                "id": "t1",
                "providerId": "local",
                "title": "Song",
                "artistDisplay": "Artist",
                "artists": ["Artist"],
                "albumId": null,
                "albumTitle": "Album",
                "trackNo": 1,
                "discNo": 1,
                "durationMs": 1234,
                "year": 2026,
                "format": "flac",
                "coverKey": null,
                "availability": "playable",
                "availabilityReason": null,
                "isLocal": true
            })
        );
    }

    #[test]
    fn enum_strings_match_contract() {
        assert_eq!(
            serde_json::to_value(PlaybackStatus::Playing).unwrap(),
            json!("playing")
        );
        assert_eq!(
            serde_json::to_value(ProviderStatus::AuthRequired).unwrap(),
            json!("auth-required")
        );
        assert_eq!(
            serde_json::to_value(ProviderSeekCapability::Range).unwrap(),
            json!("range")
        );
        assert_eq!(
            serde_json::to_value(ScanStatus::Cancelled).unwrap(),
            json!("cancelled")
        );
        assert_eq!(
            serde_json::to_value(ScanRootStatus::Pending).unwrap(),
            json!("pending")
        );
        assert_eq!(
            serde_json::to_value(LibraryRootScanStatus::Never).unwrap(),
            json!("never")
        );
        assert_eq!(
            serde_json::to_value(TrackAvailability::Unsupported).unwrap(),
            json!("unsupported")
        );
        assert_eq!(
            serde_json::to_value(ProviderKind::Navidrome).unwrap(),
            json!("navidrome")
        );
        assert_eq!(
            serde_json::to_value(ThemeSetting::System).unwrap(),
            json!("system")
        );
    }

    #[test]
    fn library_query_dtos_use_contract_field_names() {
        let query: TrackQuery = serde_json::from_value(json!({
            "offset": 10,
            "limit": 20,
            "q": "song",
            "albumId": "alb1",
            "artistId": "ar1",
            "playlistId": "p1",
            "providerId": "local",
            "availability": "all",
            "sort": "duration"
        }))
        .unwrap();
        assert_eq!(query.page.offset, Some(10));
        assert_eq!(query.page.limit, Some(20));
        assert_eq!(query.album_id.as_deref(), Some("alb1"));
        assert_eq!(query.availability, Some(TrackAvailabilityFilter::All));
        assert_eq!(query.sort, Some(TrackSort::Duration));
        let value = serde_json::to_value(&query).unwrap();
        assert_eq!(value["albumId"], json!("alb1"));
        assert_eq!(value["availability"], json!("all"));
        assert_eq!(value["sort"], json!("duration"));

        let album: AlbumQuery =
            serde_json::from_value(json!({"q": "x", "providerId": "local", "sort": "year"}))
                .unwrap();
        assert_eq!(album.provider_id.as_deref(), Some("local"));
        assert_eq!(album.sort, Some(AlbumSort::Year));

        let artist: ArtistQuery =
            serde_json::from_value(json!({"sort": "added", "offset": 0, "limit": 5})).unwrap();
        assert_eq!(artist.sort, Some(ArtistSort::Added));
        assert_eq!(artist.page.limit, Some(5));
        assert_eq!(
            serde_json::to_value(TrackAvailabilityFilter::Playable).unwrap(),
            json!("playable")
        );
    }

    #[test]
    fn queue_snapshot_contract_includes_aligned_item_ids() {
        assert!(QueueSnapshot::empty().item_ids.is_empty());

        let first = TrackSummary {
            id: "t1".into(),
            provider_id: Some("local".into()),
            title: "Song".into(),
            artist_display: "Artist".into(),
            artists: vec!["Artist".into()],
            album_id: None,
            album_title: None,
            track_no: Some(1),
            disc_no: Some(1),
            duration_ms: Some(1234),
            year: Some(2026),
            format: Some("flac".into()),
            cover_key: None,
            availability: TrackAvailability::Playable,
            availability_reason: None,
            is_local: true,
        };
        let mut second = first.clone();
        second.id = "t2".into();
        let queue = QueueSnapshot {
            revision: 9,
            current_index: Some(1),
            item_ids: vec![QueueItemId::new("qi-1"), QueueItemId::new("qi-2")],
            items: vec![first, second],
            context: Some(QueueContext {
                context_type: QueueContextType::Library,
                id: None,
            }),
            repeat: RepeatMode::All,
            shuffle: true,
        };

        let value = serde_json::to_value(&queue).unwrap();
        assert_eq!(value["itemIds"], json!(["qi-1", "qi-2"]));
        assert_eq!(value["items"][0]["id"], json!("t1"));
        assert_eq!(value["items"][1]["id"], json!("t2"));
        assert_eq!(value["itemIds"].as_array().unwrap().len(), 2);
        assert_eq!(value["items"].as_array().unwrap().len(), 2);
        let roundtrip: QueueSnapshot = serde_json::from_value(value).unwrap();
        assert_eq!(roundtrip, queue);
        assert_eq!(roundtrip.item_ids[1].as_str(), "qi-2");
        assert_eq!(QueueItemId::new("qi-7").to_string(), "qi-7");
    }

    #[test]
    fn bootstrap_contains_no_window_control_field() {
        let boot = BootstrapData {
            api_version: 1,
            app: AppInfo {
                name: "Lyrion".into(),
                version: "0.1.0".into(),
                tauri_version: "2.13.1".into(),
                os: "windows".into(),
                arch: "x86_64".into(),
            },
            settings: SettingValues::default(),
            library_summary: LibrarySummary::default(),
            player: PlaybackStateSnapshot::idle(0),
            queue: QueueSnapshot::empty(),
            providers: vec![],
            active_scan: None,
        };
        let value = serde_json::to_value(&boot).unwrap();
        assert_eq!(value["apiVersion"], json!(1));
        assert!(value["player"].get("trackId").is_some());
        assert_eq!(value["player"]["requestId"], json!(null));
        assert_eq!(value["player"]["errorRevision"], json!(null));
        assert!(value.get("window").is_none());
        assert!(value["player"].get("shouldShowNow").is_none());
    }
}
