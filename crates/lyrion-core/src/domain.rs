//! Persistence-facing domain models and repository boundaries.
//!
//! These types contain no `rusqlite` or Tauri types. Provider adapters only see
//! this crate's traits/models, so SQLite details stay inside `lyrion-db`.

use serde::{Deserialize, Serialize};

use crate::error::ApiResult;
use crate::types::{
    Id, ProviderCapabilities, ProviderInfo, ProviderKind, ProviderStatus, TrackAvailability,
    TrackDetail, TrackSummary,
};

/// Row stored in `providers` (never contains a password).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderRecord {
    pub id: Id,
    pub kind: ProviderKind,
    pub display_name: String,
    pub base_url: Option<String>,
    pub username: Option<String>,
    pub secret_ref: Option<String>,
    pub enabled: bool,
    pub config_json: String,
    pub removed_at: Option<i64>,
    pub created_at: i64,
    pub updated_at: i64,
}

impl ProviderRecord {
    pub fn is_local(&self) -> bool {
        self.kind == ProviderKind::Local
    }

    /// Build the public IPC representation. Passwords/secret_ref are never
    /// returned; `hasStoredCredential` only exposes presence.
    pub fn to_provider_info(
        &self,
        capabilities: ProviderCapabilities,
        status: ProviderStatus,
    ) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            kind: self.kind,
            name: self.display_name.clone(),
            enabled: self.enabled,
            removed: self.removed_at.is_some(),
            removed_at: self.removed_at,
            base_url: self.base_url.clone(),
            username: self.username.clone(),
            has_stored_credential: self.secret_ref.is_some(),
            status,
            status_message: None,
            capabilities,
            last_error_code: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PurgeCacheResult {
    pub removed_tracks: u64,
    pub kept_referenced_tracks: u64,
    pub removed_albums: u64,
    pub removed_artists: u64,
}

/// Existing track information needed for incremental scan and move detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanTrackRef {
    pub id: Id,
    /// Local path key (`tracks.external_id`).
    pub external_id: String,
    pub file_path: Option<String>,
    pub availability: TrackAvailability,
    pub file_size_bytes: Option<i64>,
    pub file_mtime_ms: Option<i64>,
    pub file_fingerprint: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanTrackAction {
    Added,
    Updated,
    Moved,
}

/// Result of scanning one file, ready to be persisted by the Host.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannedTrack {
    /// Existing id for Updated/Moved; newly generated UUID for Added.
    pub id: Id,
    /// Normalized path key (`tracks.external_id` for local provider).
    pub external_id: String,
    pub action: ScanTrackAction,
    pub title: String,
    pub sort_title: String,
    pub artist_display: String,
    pub artists: Vec<String>,
    pub album_title: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub duration_ms: Option<i64>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub format: Option<String>,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub bitrate_kbps: Option<i64>,
    pub file_size_bytes: i64,
    pub file_mtime_ms: Option<i64>,
    pub file_path: String,
    pub file_fingerprint: Option<String>,
    pub availability: TrackAvailability,
    pub availability_reason: Option<String>,
}

/// Outcome for one library root. `missing_track_ids` is non-empty only when
/// `status == Completed` (root-level completeness rule).
#[derive(Debug, Clone, PartialEq)]
pub struct RootScanOutcome {
    pub root_id: Id,
    pub status: crate::types::ScanRootStatus,
    pub discovered: u64,
    pub processed: u64,
    pub added: u64,
    pub updated: u64,
    pub moved: u64,
    pub missing_marked: u64,
    pub skipped: u64,
    pub errors: u64,
    pub error_message: Option<String>,
    pub tracks: Vec<ScannedTrack>,
    pub missing_track_ids: Vec<Id>,
}

/// Persistence boundary injected into providers by the Host (O-27).
///
/// No SQLite types appear here. `lyrion-db` implements this trait; a mock
/// implementation is used by provider tests. Navidrome is not implemented in
/// M1, but the boundary is ready for it.
pub trait ProviderRepository: Send + Sync {
    fn get_provider(&self, provider_id: &str) -> ApiResult<Option<ProviderRecord>>;
    fn list_providers(&self) -> ApiResult<Vec<ProviderRecord>>;
    fn upsert_provider(&self, record: &ProviderRecord) -> ApiResult<()>;
    /// Disconnect (tombstone) a provider: clear connection fields, mark its
    /// tracks `unavailable`, keep playlists/history and the provider row.
    fn disconnect_provider(&self, provider_id: &str, now_ms: i64) -> ApiResult<ProviderRecord>;
    /// Remove only unreferenced cached tracks/albums/artists of a disabled or
    /// disconnected provider; tracks referenced by playlists are preserved as
    /// `unavailable` snapshots. Never deletes the provider row.
    fn purge_provider_cache(&self, provider_id: &str) -> ApiResult<PurgeCacheResult>;
    fn list_tracks_for_provider(&self, provider_id: &str) -> ApiResult<Vec<TrackSummary>>;
    fn get_track_detail(&self, track_id: &str) -> ApiResult<Option<TrackDetail>>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A provider-side test double proves the boundary is object-safe and does
    /// not require SQLite or `rusqlite` types.
    #[derive(Default)]
    struct MockRepository {
        providers: Mutex<Vec<ProviderRecord>>,
    }

    impl ProviderRepository for MockRepository {
        fn get_provider(&self, provider_id: &str) -> ApiResult<Option<ProviderRecord>> {
            Ok(self
                .providers
                .lock()
                .unwrap()
                .iter()
                .find(|p| p.id == provider_id)
                .cloned())
        }

        fn list_providers(&self) -> ApiResult<Vec<ProviderRecord>> {
            Ok(self.providers.lock().unwrap().clone())
        }

        fn upsert_provider(&self, record: &ProviderRecord) -> ApiResult<()> {
            let mut providers = self.providers.lock().unwrap();
            if let Some(existing) = providers.iter_mut().find(|p| p.id == record.id) {
                *existing = record.clone();
            } else {
                providers.push(record.clone());
            }
            Ok(())
        }

        fn disconnect_provider(&self, provider_id: &str, now_ms: i64) -> ApiResult<ProviderRecord> {
            let mut providers = self.providers.lock().unwrap();
            let record = providers
                .iter_mut()
                .find(|p| p.id == provider_id)
                .ok_or_else(|| crate::ApiError::not_found("Provider not found"))?;
            record.enabled = false;
            record.base_url = None;
            record.username = None;
            record.secret_ref = None;
            record.removed_at = Some(now_ms);
            record.updated_at = now_ms;
            Ok(record.clone())
        }

        fn purge_provider_cache(&self, _provider_id: &str) -> ApiResult<PurgeCacheResult> {
            Ok(PurgeCacheResult {
                removed_tracks: 0,
                kept_referenced_tracks: 0,
                removed_albums: 0,
                removed_artists: 0,
            })
        }

        fn list_tracks_for_provider(&self, _provider_id: &str) -> ApiResult<Vec<TrackSummary>> {
            Ok(Vec::new())
        }

        fn get_track_detail(&self, _track_id: &str) -> ApiResult<Option<TrackDetail>> {
            Ok(None)
        }
    }

    #[test]
    fn provider_repository_is_usable_without_sqlite_types() {
        let repo: Box<dyn ProviderRepository> = Box::new(MockRepository::default());
        let record = ProviderRecord {
            id: "navidrome:1".into(),
            kind: ProviderKind::Navidrome,
            display_name: "Test".into(),
            base_url: Some("https://example.test".into()),
            username: Some("user".into()),
            secret_ref: Some("navidrome:1".into()),
            enabled: true,
            config_json: "{}".into(),
            removed_at: None,
            created_at: 1,
            updated_at: 1,
        };
        repo.upsert_provider(&record).unwrap();
        assert!(repo.get_provider("navidrome:1").unwrap().is_some());
        let disconnected = repo.disconnect_provider("navidrome:1", 2).unwrap();
        assert!(disconnected.removed_at.is_some());
        assert!(disconnected.base_url.is_none());
        assert!(!disconnected.enabled);
    }
}
