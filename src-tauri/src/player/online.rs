//! Online-track resolution for the player loop.
//!
//! Local library tracks resolve through SQLite (`resolve_track`). Online
//! tracks (id prefix `online:<provider>:<mediaId>`) resolve through an
//! [`OnlineResolver`], which fetches metadata and downloads the audio to a
//! local cache file so the existing `AudioEngine` (local-file decoder) can
//! play it without changing its API.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use lyrion_core::{ApiError, ApiErrorCode, ApiResult, TrackAvailability, TrackSummary};
use lyrion_providers::{split_media_id, BodianClient, BodianSong, KugouClient, KugouSong};

/// Resolves an online track id to its summary and a local playable file.
pub trait OnlineResolver: Send + Sync {
    /// True when this resolver owns `track_id` (e.g. `online:bodian:123`).
    fn handles(&self, track_id: &str) -> bool;
    /// Metadata for the queue snapshot; must not download the audio.
    fn resolve_summary(&self, track_id: &str) -> ApiResult<TrackSummary>;
    /// Metadata + a local cache file path (downloads on demand).
    fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)>;
}

fn provider_summary(track_id: &str, song: &BodianSong, format: &str) -> TrackSummary {
    let artists: Vec<String> = song.artists.iter().map(|a| a.name.clone()).collect();
    TrackSummary {
        id: track_id.to_string(),
        provider_id: Some("bodian".to_string()),
        title: song.title.clone(),
        artist_display: artists.join(", "),
        artists,
        album_id: None,
        album_title: song.album.as_ref().map(|a| a.name.clone()),
        track_no: None,
        disc_no: None,
        duration_ms: song.duration_ms,
        year: None,
        format: Some(format.to_string()),
        cover_key: None,
        availability: TrackAvailability::Playable,
        availability_reason: None,
        is_local: false,
    }
}

/// Bodian (波点) online resolver backed by the shared `BodianClient` slot.
pub struct BodianOnlineResolver {
    slot: Arc<Mutex<Option<BodianClient>>>,
    device_id: String,
    /// Cache directory for downloaded audio (`<data_dir>/online_audio`).
    cache_dir: PathBuf,
    /// Small in-memory metadata cache so `set_queue` does not re-fetch the
    /// same song detail for every queue build.
    summaries: Mutex<std::collections::HashMap<String, BodianSong>>,
}

impl BodianOnlineResolver {
    pub fn new(
        slot: Arc<Mutex<Option<BodianClient>>>,
        device_id: String,
        cache_dir: PathBuf,
    ) -> Self {
        Self {
            slot,
            device_id,
            cache_dir,
            summaries: Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn with_client<T>(&self, f: impl FnOnce(&mut BodianClient) -> ApiResult<T>) -> ApiResult<T> {
        let mut guard = self
            .slot
            .lock()
            .map_err(|_| ApiError::internal("bodian state lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(BodianClient::new(self.device_id.clone())?);
        }
        let client = guard
            .as_mut()
            .ok_or_else(|| ApiError::internal("bodian client not initialized"))?;
        f(client)
    }

    fn music_id(track_id: &str) -> ApiResult<&str> {
        let id = track_id.strip_prefix("online:bodian:").ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderUnsupported,
                format!("unsupported online track id: {track_id}"),
            )
        })?;
        if id.is_empty() {
            return Err(ApiError::validation("online track id is missing music id"));
        }
        Ok(id)
    }

    fn summary_of(&self, track_id: &str, song: BodianSong, format: &str) -> TrackSummary {
        provider_summary(track_id, &song, format)
    }
}

impl OnlineResolver for BodianOnlineResolver {
    fn handles(&self, track_id: &str) -> bool {
        track_id.starts_with("online:bodian:")
    }

    fn resolve_summary(&self, track_id: &str) -> ApiResult<TrackSummary> {
        let music_id = Self::music_id(track_id)?;
        if let Ok(cache) = self.summaries.lock() {
            if let Some(song) = cache.get(music_id) {
                return Ok(self.summary_of(track_id, song.clone(), "mp3"));
            }
        }
        let song = self.with_client(|client| client.song_detail(music_id))?;
        if let Ok(mut cache) = self.summaries.lock() {
            cache.insert(music_id.to_string(), song.clone());
        }
        Ok(self.summary_of(track_id, song, "mp3"))
    }

    fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)> {
        let music_id = Self::music_id(track_id)?;
        let quality = "high";
        let (song, path) = self.with_client(|client| {
            client.resolve_online_track(music_id, quality, &self.cache_dir.join("bodian"))
        })?;
        let format = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp3")
            .to_string();
        Ok((self.summary_of(track_id, song, &format), path))
    }
}

fn provider_summary_kugou(track_id: &str, song: &KugouSong, format: &str) -> TrackSummary {
    let artists: Vec<String> = song.artists.iter().map(|a| a.name.clone()).collect();
    TrackSummary {
        id: track_id.to_string(),
        provider_id: Some("kugou".to_string()),
        title: song.title.clone(),
        artist_display: artists.join(", "),
        artists,
        album_id: None,
        album_title: song.album.as_ref().map(|a| a.name.clone()),
        track_no: None,
        disc_no: None,
        duration_ms: song.duration_ms,
        year: None,
        format: Some(format.to_string()),
        cover_key: None,
        availability: TrackAvailability::Playable,
        availability_reason: None,
        is_local: false,
    }
}

/// KuGou (酷狗) online resolver backed by the shared `KugouClient` slot.
pub struct KugouOnlineResolver {
    slot: Arc<Mutex<Option<KugouClient>>>,
    guid: String,
    /// Cache directory for downloaded audio (`<data_dir>/online_audio/kugou`).
    cache_dir: PathBuf,
    summaries: Mutex<std::collections::HashMap<String, KugouSong>>,
}

impl KugouOnlineResolver {
    pub fn new(slot: Arc<Mutex<Option<KugouClient>>>, guid: String, cache_dir: PathBuf) -> Self {
        Self {
            slot,
            guid,
            cache_dir,
            summaries: Mutex::new(std::collections::HashMap::new()),
        }
    }

    fn with_client<T>(&self, f: impl FnOnce(&mut KugouClient) -> ApiResult<T>) -> ApiResult<T> {
        let mut guard = self
            .slot
            .lock()
            .map_err(|_| ApiError::internal("kugou state lock poisoned"))?;
        if guard.is_none() {
            *guard = Some(KugouClient::new(self.guid.clone())?);
        }
        let client = guard
            .as_mut()
            .ok_or_else(|| ApiError::internal("kugou client not initialized"))?;
        f(client)
    }

    fn media_id(track_id: &str) -> ApiResult<&str> {
        let id = track_id.strip_prefix("online:kugou:").ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderUnsupported,
                format!("unsupported online track id: {track_id}"),
            )
        })?;
        if id.is_empty() {
            return Err(ApiError::validation("online track id is missing music id"));
        }
        Ok(id)
    }

    fn summary_of(&self, track_id: &str, song: KugouSong, format: &str) -> TrackSummary {
        provider_summary_kugou(track_id, &song, format)
    }
}

impl OnlineResolver for KugouOnlineResolver {
    fn handles(&self, track_id: &str) -> bool {
        track_id.starts_with("online:kugou:")
    }

    fn resolve_summary(&self, track_id: &str) -> ApiResult<TrackSummary> {
        let media_id = Self::media_id(track_id)?;
        // Track ids may carry `<albumAudioId>|<hash>`; song detail only accepts
        // the `album_audio_id` part.
        let (album_audio_id, _) = split_media_id(media_id)?;
        if let Ok(cache) = self.summaries.lock() {
            if let Some(song) = cache.get(&album_audio_id) {
                return Ok(self.summary_of(track_id, song.clone(), "mp3"));
            }
        }
        let song = self.with_client(|client| client.song_detail(&album_audio_id))?;
        if let Ok(mut cache) = self.summaries.lock() {
            cache.insert(album_audio_id, song.clone());
        }
        Ok(self.summary_of(track_id, song, "mp3"))
    }

    fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)> {
        let media_id = Self::media_id(track_id)?;
        let quality = "high";
        let (song, path) = self.with_client(|client| {
            client.resolve_online_track(media_id, quality, &self.cache_dir.join("kugou"))
        })?;
        let format = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("mp3")
            .to_string();
        Ok((self.summary_of(track_id, song, &format), path))
    }
}

/// Composite resolver that routes `online:*` track ids to the matching
/// provider-specific resolver.
pub struct CompositeOnlineResolver {
    resolvers: Vec<Arc<dyn OnlineResolver>>,
}

impl CompositeOnlineResolver {
    pub fn new(resolvers: Vec<Arc<dyn OnlineResolver>>) -> Self {
        Self { resolvers }
    }
}

impl OnlineResolver for CompositeOnlineResolver {
    fn handles(&self, track_id: &str) -> bool {
        self.resolvers.iter().any(|r| r.handles(track_id))
    }

    fn resolve_summary(&self, track_id: &str) -> ApiResult<TrackSummary> {
        for resolver in &self.resolvers {
            if resolver.handles(track_id) {
                return resolver.resolve_summary(track_id);
            }
        }
        Err(ApiError::new(
            ApiErrorCode::ProviderUnsupported,
            format!("unsupported online track id: {track_id}"),
        ))
    }

    fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)> {
        for resolver in &self.resolvers {
            if resolver.handles(track_id) {
                return resolver.resolve_track(track_id);
            }
        }
        Err(ApiError::new(
            ApiErrorCode::ProviderUnsupported,
            format!("unsupported online track id: {track_id}"),
        ))
    }
}
