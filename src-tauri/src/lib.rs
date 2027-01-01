//! Lyrion Tauri host (M1): startup path, app data directory, minimum IPC.
//!
//! Startup is offline and lazy: logging, app data directory, DB schema
//! migration and settings load only. No audio device is opened, no network
//! request is made, and no automatic scan is started.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

mod player;
mod scan;

use lyrion_audio::{list_output_devices as list_audio_output_devices, EngineOptions};
use lyrion_core::{
    AlbumDetail, AlbumQuery, AlbumSummary, ApiError, ApiErrorCode, ApiResult, AppInfo,
    ArtistDetail, ArtistQuery, ArtistSummary, BootstrapData, DiagnosticsAudio, DiagnosticsData,
    DiagnosticsDb, DiagnosticsProvider, DiagnosticsScan, HistoryEntry, LibraryRoot, LibrarySummary,
    OutputDevice, Page, PageQuery, PlaybackStateSnapshot, PlayerStateView, PlaylistDetail,
    PlaylistSummary, PlaylistTrackItem, ProviderInfo, QueueContext, QueueSnapshot, RepeatMode,
    ScanInfo, ScanMode, SettingValues, TrackDetail, TrackQuery, TrackSummary, API_VERSION,
};
use lyrion_db::Db;
use tauri::{Manager, State};

use crate::player::{PlayerService, PlayerServiceHandle};
use crate::scan::ScanManager;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::fmt;
use tracing_subscriber::fmt::format::FmtSpan;

pub struct AppState {
    db: Arc<Db>,
    scan: Arc<ScanManager>,
    log_dir: PathBuf,
    db_path: PathBuf,
    _log_guard: WorkerGuard,
    player: Option<PlayerService>,
    bodian: Arc<Mutex<Option<lyrion_providers::BodianClient>>>,
    kugou: Arc<Mutex<Option<lyrion_providers::KugouClient>>>,
    netease: Arc<Mutex<Option<lyrion_providers::NeteaseClient>>>,
    qq: Arc<Mutex<Option<lyrion_providers::QqClient>>>,
}

fn resolve_data_dir(app: &tauri::AppHandle) -> Result<PathBuf, Box<dyn std::error::Error>> {
    // Test/automation override only; the normal path always comes from Tauri's
    // app_data_dir() (configured via appDirectoriesOverride to %APPDATA%\Lyrion).
    if let Ok(override_dir) = std::env::var("LYRION_DATA_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    Ok(app.path().app_data_dir()?)
}

fn init_logging(log_dir: &Path) -> Result<WorkerGuard, Box<dyn std::error::Error>> {
    fs::create_dir_all(log_dir)?;
    let appender = tracing_appender::rolling::daily(log_dir, "lyrion.log");
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let _ = fmt()
        .with_max_level(tracing::Level::INFO)
        .with_ansi(false)
        .with_span_events(FmtSpan::NONE)
        .with_target(false)
        .with_writer(writer)
        .try_init();
    Ok(guard)
}

fn setup_state(app: &tauri::App) -> Result<AppState, Box<dyn std::error::Error>> {
    let handle = app.handle();
    let data_dir = resolve_data_dir(handle)?;
    fs::create_dir_all(&data_dir)?;
    let log_dir = data_dir.join("logs");
    let _guard = init_logging(&log_dir)?;
    let db_path = data_dir.join("lyrion.db");
    let backup_dir = data_dir.join("backups");
    let db = Arc::new(Db::open_write(&db_path, Some(&backup_dir))?);
    let recovered = db
        .recover_interrupted_scans(now_ms())
        .map_err(|e| e.to_string())?;
    if recovered > 0 {
        tracing::warn!(recovered, "recovered interrupted scans from previous run");
    }
    let settings = db.load_settings().map_err(|e| e.to_string())?;
    let engine_options = EngineOptions {
        output_device_id: settings.audio.output_device_id.clone(),
        volume: settings.audio.volume as f32,
        muted: settings.audio.muted,
        ..EngineOptions::default()
    };
    let bodian_slot: Arc<Mutex<Option<lyrion_providers::BodianClient>>> =
        Arc::new(Mutex::new(None));
    let kugou_slot: Arc<Mutex<Option<lyrion_providers::KugouClient>>> = Arc::new(Mutex::new(None));
    let netease_slot: Arc<Mutex<Option<lyrion_providers::NeteaseClient>>> =
        Arc::new(Mutex::new(None));
    let qq_slot: Arc<Mutex<Option<lyrion_providers::QqClient>>> = Arc::new(Mutex::new(None));
    let online_audio_dir = data_dir.join("online_audio");
    let bodian_resolver: Arc<dyn crate::player::OnlineResolver> =
        Arc::new(crate::player::BodianOnlineResolver::new(
            Arc::clone(&bodian_slot),
            bodian_device_id(&data_dir),
            online_audio_dir.clone(),
        ));
    let kugou_resolver: Arc<dyn crate::player::OnlineResolver> =
        Arc::new(crate::player::KugouOnlineResolver::new(
            Arc::clone(&kugou_slot),
            kugou_guid(&data_dir),
            online_audio_dir.clone(),
        ));
    let netease_resolver: Arc<dyn crate::player::OnlineResolver> =
        Arc::new(crate::player::NeteaseOnlineResolver::new(
            Arc::clone(&netease_slot),
            online_audio_dir.clone(),
        ));
    let qq_resolver: Arc<dyn crate::player::OnlineResolver> = Arc::new(
        crate::player::QqOnlineResolver::new(Arc::clone(&qq_slot), online_audio_dir),
    );
    let online_resolver: Arc<dyn crate::player::OnlineResolver> =
        Arc::new(crate::player::CompositeOnlineResolver::new(vec![
            bodian_resolver,
            kugou_resolver,
            netease_resolver,
            qq_resolver,
        ]));
    let player = PlayerService::start(
        handle.clone(),
        Arc::clone(&db),
        engine_options,
        Some(online_resolver),
    )?;

    tracing::info!(
        data_dir = %data_dir.display(),
        db_path = %db_path.display(),
        schema_version = db.schema_version().unwrap_or(-1),
        "Lyrion host started (M2-C: audio engine and player service initialized)"
    );

    Ok(AppState {
        db,
        scan: Arc::new(ScanManager::new()),
        log_dir,
        db_path,
        _log_guard: _guard,
        player: Some(player),
        bodian: bodian_slot,
        kugou: kugou_slot,
        netease: netease_slot,
        qq: qq_slot,
    })
}

fn app_info(app: &tauri::AppHandle) -> AppInfo {
    let package = app.package_info();
    AppInfo {
        name: package.name.clone(),
        version: package.version.to_string(),
        tauri_version: tauri::VERSION.to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Pure player/queue selection for `app_bootstrap`: use the engine snapshot when
/// available, otherwise serve an idle snapshot carrying the persisted audio
/// settings.
fn bootstrap_player_and_queue(
    player_state: Option<ApiResult<PlayerStateView>>,
    settings: &SettingValues,
) -> (PlaybackStateSnapshot, QueueSnapshot) {
    match player_state {
        Some(Ok(view)) => (view.playback, view.queue),
        Some(Err(error)) => {
            tracing::warn!("player state unavailable, serving idle: {error}");
            let mut snap = PlaybackStateSnapshot::idle(now_ms());
            snap.volume = settings.audio.volume;
            snap.muted = settings.audio.muted;
            (snap, QueueSnapshot::empty())
        }
        None => {
            let mut snap = PlaybackStateSnapshot::idle(now_ms());
            snap.volume = settings.audio.volume;
            snap.muted = settings.audio.muted;
            (snap, QueueSnapshot::empty())
        }
    }
}

/// Pure player-state mapping for `diagnostics_get`. The getter is consumed once
/// by `FnOnce`, so one state read derives both the audio status and device name.
fn diagnostics_audio_fields<F>(get_player_state: Option<F>) -> (String, Option<String>)
where
    F: FnOnce() -> ApiResult<PlayerStateView>,
{
    match get_player_state {
        Some(get_state) => match get_state() {
            Ok(view) => (
                "initialized".into(),
                view.playback.output_device.map(|device| device.name),
            ),
            Err(_) => ("error".into(), None),
        },
        None => ("not_initialized".into(), None),
    }
}

#[tauri::command]
async fn app_bootstrap(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> ApiResult<BootstrapData> {
    let db = Arc::clone(&state.db);
    let scan = Arc::clone(&state.scan);
    let player = state.player.as_ref().map(|p| p.handle());
    run_blocking(move || {
        let settings = db.load_settings()?;
        let (track_count, album_count, artist_count, playlist_count, missing_count) =
            db.library_counts()?;
        let root_count = db.root_count()?;
        let providers = db.list_provider_infos()?;
        let latest_scan = db.latest_scan_task()?;
        let active_scan = scan.active_snapshot();

        let (player, queue) =
            bootstrap_player_and_queue(player.map(|handle| handle.get_state()), &settings);

        tracing::info!(
            track_count,
            root_count,
            provider_count = providers.len(),
            "IPC app_bootstrap served"
        );

        Ok(BootstrapData {
            api_version: API_VERSION,
            app: app_info(&app),
            settings,
            library_summary: LibrarySummary {
                track_count,
                album_count,
                artist_count,
                playlist_count,
                missing_count,
                root_count,
                last_scan: latest_scan,
                revision: 0,
            },
            player,
            queue,
            providers,
            active_scan,
        })
    })
    .await
}

#[tauri::command]
async fn settings_get(state: State<'_, AppState>) -> ApiResult<SettingValues> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.load_settings()).await
}

#[tauri::command]
async fn library_list_roots(state: State<'_, AppState>) -> ApiResult<Vec<LibraryRoot>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_roots()).await
}

#[tauri::command]
async fn library_add_root(state: State<'_, AppState>, path: String) -> ApiResult<LibraryRoot> {
    let db = Arc::clone(&state.db);
    run_blocking(move || {
        let display = scan::validate_root_path(&path)?;
        db.add_root(&display, now_ms())
    })
    .await
}

#[tauri::command]
async fn library_remove_root(state: State<'_, AppState>, root_id: String) -> ApiResult<()> {
    if root_id.trim().is_empty() {
        return Err(ApiError::validation("rootId must not be empty"));
    }
    let db = Arc::clone(&state.db);
    let scan = Arc::clone(&state.scan);
    run_blocking(move || scan::remove_root_guarded(&db, &scan, &root_id)).await
}

#[tauri::command]
async fn scan_start(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
    root_ids: Option<Vec<String>>,
    mode: Option<ScanMode>,
) -> ApiResult<ScanInfo> {
    let db = Arc::clone(&state.db);
    let scan = Arc::clone(&state.scan);
    run_blocking(move || {
        let info = scan::begin_scan(&db, &scan, root_ids, mode, now_ms())?;
        scan::emit_state(&app, &info);
        scan::spawn_scan_job(app, Arc::clone(&db), Arc::clone(&scan), info.clone());
        Ok(info)
    })
    .await
}

#[tauri::command]
async fn scan_cancel(state: State<'_, AppState>, scan_id: String) -> ApiResult<()> {
    if scan_id.trim().is_empty() {
        return Err(ApiError::validation("scanId must not be empty"));
    }
    let scan = Arc::clone(&state.scan);
    run_blocking(move || scan.request_cancel(&scan_id)).await
}

#[tauri::command]
async fn scan_get(state: State<'_, AppState>, scan_id: String) -> ApiResult<Option<ScanInfo>> {
    if scan_id.trim().is_empty() {
        return Err(ApiError::validation("scanId must not be empty"));
    }
    let db = Arc::clone(&state.db);
    let scan = Arc::clone(&state.scan);
    run_blocking(move || {
        if let Some(active) = scan.active_snapshot() {
            if active.id == scan_id {
                return Ok(Some(active));
            }
        }
        db.get_scan_task(&scan_id)
    })
    .await
}

#[tauri::command]
async fn scan_latest(state: State<'_, AppState>) -> ApiResult<Option<ScanInfo>> {
    let db = Arc::clone(&state.db);
    let scan = Arc::clone(&state.scan);
    run_blocking(move || {
        if let Some(active) = scan.active_snapshot() {
            return Ok(Some(active));
        }
        db.latest_scan_task()
    })
    .await
}

#[tauri::command]
async fn library_list_tracks(
    state: State<'_, AppState>,
    query: TrackQuery,
) -> ApiResult<Page<TrackSummary>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_tracks(&query)).await
}

#[tauri::command]
async fn library_get_track(state: State<'_, AppState>, id: String) -> ApiResult<TrackDetail> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let db = Arc::clone(&state.db);
    run_blocking(move || db.get_track(&id)).await
}

#[tauri::command]
async fn library_list_albums(
    state: State<'_, AppState>,
    query: AlbumQuery,
) -> ApiResult<Page<AlbumSummary>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_albums(&query)).await
}

#[tauri::command]
async fn library_get_album(state: State<'_, AppState>, id: String) -> ApiResult<AlbumDetail> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let db = Arc::clone(&state.db);
    run_blocking(move || db.get_album(&id)).await
}

#[tauri::command]
async fn library_list_artists(
    state: State<'_, AppState>,
    query: ArtistQuery,
) -> ApiResult<Page<ArtistSummary>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_artists(&query)).await
}

#[tauri::command]
async fn library_get_artist(state: State<'_, AppState>, id: String) -> ApiResult<ArtistDetail> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let db = Arc::clone(&state.db);
    run_blocking(move || db.get_artist(&id)).await
}

#[tauri::command]
async fn library_get_album_tracks(
    state: State<'_, AppState>,
    album_id: String,
    offset: Option<i64>,
    limit: Option<i64>,
) -> ApiResult<Page<TrackSummary>> {
    if album_id.trim().is_empty() {
        return Err(ApiError::validation("albumId must not be empty"));
    }
    let db = Arc::clone(&state.db);
    let page = PageQuery { offset, limit };
    run_blocking(move || db.list_album_tracks(&album_id, &page)).await
}

#[tauri::command]
async fn library_get_artist_tracks(
    state: State<'_, AppState>,
    artist_id: String,
    offset: Option<i64>,
    limit: Option<i64>,
) -> ApiResult<Page<TrackSummary>> {
    if artist_id.trim().is_empty() {
        return Err(ApiError::validation("artistId must not be empty"));
    }
    let db = Arc::clone(&state.db);
    let page = PageQuery { offset, limit };
    run_blocking(move || db.list_artist_tracks(&artist_id, &page)).await
}

#[tauri::command]
async fn library_list_playlists(state: State<'_, AppState>) -> ApiResult<Vec<PlaylistSummary>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_playlists()).await
}

#[tauri::command]
async fn library_get_playlist(state: State<'_, AppState>, id: String) -> ApiResult<PlaylistDetail> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let db = Arc::clone(&state.db);
    run_blocking(move || db.get_playlist(&id)).await
}

#[tauri::command]
async fn library_get_playlist_tracks(
    state: State<'_, AppState>,
    playlist_id: String,
    offset: Option<i64>,
    limit: Option<i64>,
) -> ApiResult<Page<PlaylistTrackItem>> {
    if playlist_id.trim().is_empty() {
        return Err(ApiError::validation("playlistId must not be empty"));
    }
    let db = Arc::clone(&state.db);
    let page = PageQuery { offset, limit };
    run_blocking(move || db.list_playlist_tracks(&playlist_id, &page)).await
}

#[tauri::command]
async fn library_get_history(
    state: State<'_, AppState>,
    query: Option<PageQuery>,
) -> ApiResult<Page<HistoryEntry>> {
    let db = Arc::clone(&state.db);
    let page = query.unwrap_or_default();
    run_blocking(move || db.list_history(&page)).await
}

#[tauri::command]
async fn lyrics_parse(content: String, format: String) -> ApiResult<lyrion_lyrics::LyricTimeline> {
    run_blocking(move || {
        let parsed: Result<lyrion_lyrics::LyricTimeline, lyrion_lyrics::LyricParseError> =
            match format.as_str() {
                "plain" => Ok(lyrion_lyrics::parse_plain(&content)),
                _ => lyrion_lyrics::parse_lrc(&content),
            };
        parsed.map_err(|e| ApiError::validation(format!("lyrics parse failed: {e}")))
    })
    .await
}

#[tauri::command]
async fn providers_list(state: State<'_, AppState>) -> ApiResult<Vec<ProviderInfo>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_provider_infos()).await
}

fn bodian_device_id(data_dir: &Path) -> String {
    let file = data_dir.join("bodian_device_id.txt");
    if let Ok(existing) = fs::read_to_string(&file) {
        let trimmed = existing.trim().to_string();
        if trimmed.len() == 32 && trimmed.chars().all(|c| c.is_ascii_hexdigit()) {
            return trimmed.to_ascii_lowercase();
        }
    }
    let seed = format!("lyrion-bodian:{}", uuid::Uuid::new_v4());
    let id = lyrion_providers::derive_device_id(&seed);
    let _ = fs::write(&file, &id);
    id
}

fn bodian_slot(state: &AppState) -> Arc<Mutex<Option<lyrion_providers::BodianClient>>> {
    Arc::clone(&state.bodian)
}

fn bodian_data_dir(state: &AppState) -> PathBuf {
    state
        .log_dir
        .parent()
        .unwrap_or(&state.log_dir)
        .to_path_buf()
}

/// Run `f` against the lazily-created Bodian client inside `run_blocking`.
fn run_bodian<T, F>(
    slot: Arc<Mutex<Option<lyrion_providers::BodianClient>>>,
    device_id: String,
    f: F,
) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut lyrion_providers::BodianClient) -> ApiResult<T> + Send + 'static,
{
    let mut guard = slot
        .lock()
        .map_err(|_| ApiError::internal("bodian state lock poisoned"))?;
    if guard.is_none() {
        *guard = Some(lyrion_providers::BodianClient::new(device_id)?);
    }
    let client = guard
        .as_mut()
        .ok_or_else(|| ApiError::internal("bodian client not initialized"))?;
    f(client)
}

#[tauri::command]
async fn bodian_login_qr_key(state: State<'_, AppState>) -> ApiResult<String> {
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || run_bodian(slot, device_id, |client| client.login_qr_key())).await
}

#[tauri::command]
async fn bodian_login_qr_url(key: String) -> ApiResult<String> {
    run_blocking(move || Ok(lyrion_providers::BodianClient::login_qr_url(&key))).await
}

#[tauri::command]
async fn bodian_login_qr_check(
    state: State<'_, AppState>,
    key: String,
) -> ApiResult<lyrion_providers::BodianLoginState> {
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || run_bodian(slot, device_id, move |client| client.login_qr_check(&key)))
        .await
}

#[tauri::command]
async fn bodian_login_qr_cancel(state: State<'_, AppState>, key: String) -> ApiResult<()> {
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || {
        run_bodian(slot, device_id, move |client| {
            client.login_qr_cancel(&key);
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn bodian_login_status(
    state: State<'_, AppState>,
) -> ApiResult<Option<lyrion_providers::BodianUser>> {
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || run_bodian(slot, device_id, |client| Ok(client.login_status()))).await
}

#[tauri::command]
async fn bodian_logout(state: State<'_, AppState>) -> ApiResult<()> {
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || {
        run_bodian(slot, device_id, |client| {
            client.logout();
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn bodian_user_playlists(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::BodianPage<lyrion_providers::BodianCollection>> {
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_bodian(slot, device_id, move |client| {
            client.user_playlists(limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn bodian_playlist_tracks(
    state: State<'_, AppState>,
    id: String,
    source: Option<i64>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::BodianPage<lyrion_providers::BodianSong>> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    let source = source.unwrap_or(4);
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_bodian(slot, device_id, move |client| {
            client.playlist_tracks(&id, source, limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn bodian_song_detail(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<lyrion_providers::BodianSong> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || run_bodian(slot, device_id, move |client| client.song_detail(&id))).await
}

#[tauri::command]
async fn bodian_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::BodianPage<lyrion_providers::BodianSong>> {
    if query.trim().is_empty() {
        return Err(ApiError::validation("query must not be empty"));
    }
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_bodian(slot, device_id, move |client| {
            client.search(&query, limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn bodian_audio_source(
    state: State<'_, AppState>,
    music_id: String,
    free_sign: Option<String>,
    quality: Option<String>,
) -> ApiResult<lyrion_providers::BodianAudioSource> {
    if music_id.trim().is_empty() {
        return Err(ApiError::validation("musicId must not be empty"));
    }
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    let free_sign = free_sign.unwrap_or_default();
    let quality = quality.unwrap_or_else(|| "high".to_string());
    run_blocking(move || {
        run_bodian(slot, device_id, move |client| {
            client.audio_source(&music_id, &free_sign, &quality)
        })
    })
    .await
}

fn kugou_guid(data_dir: &Path) -> String {
    let file = data_dir.join("kugou_guid.txt");
    if let Ok(existing) = fs::read_to_string(&file) {
        let trimmed = existing.trim().to_string();
        if (8..=64).contains(&trimmed.len())
            && trimmed
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return trimmed.to_ascii_lowercase();
        }
    }
    let id = uuid::Uuid::new_v4().to_string();
    let _ = fs::write(&file, &id);
    id
}

fn kugou_slot(state: &AppState) -> Arc<Mutex<Option<lyrion_providers::KugouClient>>> {
    Arc::clone(&state.kugou)
}

/// Run `f` against the lazily-created KuGou client inside `run_blocking`.
fn run_kugou<T, F>(
    slot: Arc<Mutex<Option<lyrion_providers::KugouClient>>>,
    guid: String,
    f: F,
) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut lyrion_providers::KugouClient) -> ApiResult<T> + Send + 'static,
{
    let mut guard = slot
        .lock()
        .map_err(|_| ApiError::internal("kugou state lock poisoned"))?;
    if guard.is_none() {
        *guard = Some(lyrion_providers::KugouClient::new(guid)?);
    }
    let client = guard
        .as_mut()
        .ok_or_else(|| ApiError::internal("kugou client not initialized"))?;
    f(client)
}

#[tauri::command]
async fn kugou_login_qr_key(state: State<'_, AppState>) -> ApiResult<String> {
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    run_blocking(move || run_kugou(slot, guid, |client| client.login_qr_key())).await
}

#[tauri::command]
async fn kugou_login_qr_url(key: String) -> ApiResult<String> {
    run_blocking(move || Ok(lyrion_providers::KugouClient::login_qr_url(&key))).await
}

#[tauri::command]
async fn kugou_login_qr_check(
    state: State<'_, AppState>,
    key: String,
) -> ApiResult<lyrion_providers::KugouLoginState> {
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    run_blocking(move || run_kugou(slot, guid, move |client| client.login_qr_check(&key))).await
}

#[tauri::command]
async fn kugou_login_qr_cancel(state: State<'_, AppState>, key: String) -> ApiResult<()> {
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    run_blocking(move || {
        run_kugou(slot, guid, move |client| {
            client.login_qr_cancel(&key);
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn kugou_login_status(
    state: State<'_, AppState>,
) -> ApiResult<Option<lyrion_providers::KugouUser>> {
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    run_blocking(move || run_kugou(slot, guid, |client| Ok(client.login_status()))).await
}

#[tauri::command]
async fn kugou_logout(state: State<'_, AppState>) -> ApiResult<()> {
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    run_blocking(move || {
        run_kugou(slot, guid, |client| {
            client.logout();
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn kugou_user_playlists(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::KugouPage<lyrion_providers::KugouCollection>> {
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_kugou(slot, guid, move |client| {
            client.user_playlists(limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn kugou_playlist_tracks(
    state: State<'_, AppState>,
    id: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::KugouPage<lyrion_providers::KugouSong>> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_kugou(slot, guid, move |client| {
            client.playlist_tracks(&id, limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn kugou_song_detail(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<lyrion_providers::KugouSong> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    run_blocking(move || run_kugou(slot, guid, move |client| client.song_detail(&id))).await
}

#[tauri::command]
async fn kugou_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::KugouPage<lyrion_providers::KugouSong>> {
    if query.trim().is_empty() {
        return Err(ApiError::validation("query must not be empty"));
    }
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_kugou(slot, guid, move |client| {
            client.search(&query, limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn kugou_audio_source(
    state: State<'_, AppState>,
    hash: String,
    album_audio_id: Option<String>,
    quality: Option<String>,
) -> ApiResult<lyrion_providers::KugouAudioSource> {
    if hash.trim().is_empty() {
        return Err(ApiError::validation("hash must not be empty"));
    }
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    let album_audio_id = album_audio_id.unwrap_or_default();
    let quality = quality.unwrap_or_else(|| "high".to_string());
    run_blocking(move || {
        run_kugou(slot, guid, move |client| {
            client.audio_source(&hash, &album_audio_id, &quality)
        })
    })
    .await
}

fn netease_slot(state: &AppState) -> Arc<Mutex<Option<lyrion_providers::NeteaseClient>>> {
    Arc::clone(&state.netease)
}

/// Run `f` against the lazily-created NetEase client inside `run_blocking`.
fn run_netease<T, F>(
    slot: Arc<Mutex<Option<lyrion_providers::NeteaseClient>>>,
    f: F,
) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut lyrion_providers::NeteaseClient) -> ApiResult<T> + Send + 'static,
{
    let mut guard = slot
        .lock()
        .map_err(|_| ApiError::internal("netease state lock poisoned"))?;
    if guard.is_none() {
        *guard = Some(lyrion_providers::NeteaseClient::new()?);
    }
    let client = guard
        .as_mut()
        .ok_or_else(|| ApiError::internal("netease client not initialized"))?;
    f(client)
}

#[tauri::command]
async fn netease_login_qr_key(state: State<'_, AppState>) -> ApiResult<String> {
    let slot = netease_slot(&state);
    run_blocking(move || run_netease(slot, |client| client.login_qr_key())).await
}

#[tauri::command]
async fn netease_login_qr_url(key: String) -> ApiResult<String> {
    run_blocking(move || Ok(lyrion_providers::NeteaseClient::login_qr_url(&key))).await
}

#[tauri::command]
async fn netease_login_qr_check(
    state: State<'_, AppState>,
    key: String,
) -> ApiResult<lyrion_providers::NeteaseLoginState> {
    let slot = netease_slot(&state);
    run_blocking(move || run_netease(slot, move |client| client.login_qr_check(&key))).await
}

#[tauri::command]
async fn netease_login_qr_cancel(state: State<'_, AppState>, key: String) -> ApiResult<()> {
    let slot = netease_slot(&state);
    run_blocking(move || {
        run_netease(slot, move |client| {
            client.login_qr_cancel(&key);
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn netease_login_status(
    state: State<'_, AppState>,
) -> ApiResult<Option<lyrion_providers::NeteaseUser>> {
    let slot = netease_slot(&state);
    run_blocking(move || run_netease(slot, |client| client.login_status())).await
}

#[tauri::command]
async fn netease_logout(state: State<'_, AppState>) -> ApiResult<()> {
    let slot = netease_slot(&state);
    run_blocking(move || {
        run_netease(slot, |client| {
            client.logout();
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn netease_user_playlists(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::NeteasePage<lyrion_providers::NeteaseCollection>> {
    let slot = netease_slot(&state);
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || run_netease(slot, move |client| client.user_playlists(limit, offset)))
        .await
}

#[tauri::command]
async fn netease_playlist_tracks(
    state: State<'_, AppState>,
    id: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::NeteasePage<lyrion_providers::NeteaseSong>> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = netease_slot(&state);
    let limit = limit.unwrap_or(50).clamp(1, 200);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_netease(slot, move |client| {
            client.playlist_tracks(&id, limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn netease_song_detail(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<lyrion_providers::NeteaseSong> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = netease_slot(&state);
    run_blocking(move || run_netease(slot, move |client| client.song_detail(&id))).await
}

#[tauri::command]
async fn netease_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::NeteasePage<lyrion_providers::NeteaseSong>> {
    if query.trim().is_empty() {
        return Err(ApiError::validation("query must not be empty"));
    }
    let slot = netease_slot(&state);
    let limit = limit.unwrap_or(30).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || run_netease(slot, move |client| client.search(&query, limit, offset)))
        .await
}

#[tauri::command]
async fn netease_audio_source(
    state: State<'_, AppState>,
    id: String,
    quality: Option<String>,
) -> ApiResult<lyrion_providers::NeteaseAudioSource> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = netease_slot(&state);
    let quality = quality.unwrap_or_else(|| "high".to_string());
    run_blocking(move || run_netease(slot, move |client| client.audio_source(&id, &quality))).await
}

fn qq_slot(state: &AppState) -> Arc<Mutex<Option<lyrion_providers::QqClient>>> {
    Arc::clone(&state.qq)
}

/// Run `f` against the lazily-created QQ Music client inside `run_blocking`.
fn run_qq<T, F>(slot: Arc<Mutex<Option<lyrion_providers::QqClient>>>, f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce(&mut lyrion_providers::QqClient) -> ApiResult<T> + Send + 'static,
{
    let mut guard = slot
        .lock()
        .map_err(|_| ApiError::internal("qq state lock poisoned"))?;
    if guard.is_none() {
        *guard = Some(lyrion_providers::QqClient::new()?);
    }
    let client = guard
        .as_mut()
        .ok_or_else(|| ApiError::internal("qq client not initialized"))?;
    f(client)
}

#[tauri::command]
async fn qq_login_qr_key(state: State<'_, AppState>) -> ApiResult<String> {
    let slot = qq_slot(&state);
    run_blocking(move || run_qq(slot, |client| client.login_qr_key())).await
}

#[tauri::command]
async fn qq_login_qr_url(state: State<'_, AppState>, key: String) -> ApiResult<String> {
    let slot = qq_slot(&state);
    run_blocking(move || run_qq(slot, move |client| Ok(client.login_qr_url(&key)))).await
}

#[tauri::command]
async fn qq_login_qr_check(
    state: State<'_, AppState>,
    key: String,
) -> ApiResult<lyrion_providers::QqLoginState> {
    let slot = qq_slot(&state);
    run_blocking(move || run_qq(slot, move |client| client.login_qr_check(&key))).await
}

#[tauri::command]
async fn qq_login_qr_cancel(state: State<'_, AppState>, key: String) -> ApiResult<()> {
    let slot = qq_slot(&state);
    run_blocking(move || {
        run_qq(slot, move |client| {
            client.login_qr_cancel(&key);
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn qq_login_status(
    state: State<'_, AppState>,
) -> ApiResult<Option<lyrion_providers::QqUser>> {
    let slot = qq_slot(&state);
    run_blocking(move || run_qq(slot, |client| client.login_status())).await
}

#[tauri::command]
async fn qq_logout(state: State<'_, AppState>) -> ApiResult<()> {
    let slot = qq_slot(&state);
    run_blocking(move || {
        run_qq(slot, |client| {
            client.logout();
            Ok(())
        })
    })
    .await
}

#[tauri::command]
async fn qq_user_playlists(
    state: State<'_, AppState>,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::QqPage<lyrion_providers::QqCollection>> {
    let slot = qq_slot(&state);
    let limit = limit.unwrap_or(50).clamp(1, 100);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || run_qq(slot, move |client| client.user_playlists(limit, offset))).await
}

#[tauri::command]
async fn qq_playlist_tracks(
    state: State<'_, AppState>,
    id: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::QqPage<lyrion_providers::QqSong>> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = qq_slot(&state);
    let limit = limit.unwrap_or(100).clamp(1, 1000);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || {
        run_qq(slot, move |client| {
            client.playlist_tracks(&id, limit, offset)
        })
    })
    .await
}

#[tauri::command]
async fn qq_song_detail(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<lyrion_providers::QqSong> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = qq_slot(&state);
    run_blocking(move || run_qq(slot, move |client| client.song_detail(&id))).await
}

#[tauri::command]
async fn qq_search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<i64>,
    offset: Option<i64>,
) -> ApiResult<lyrion_providers::QqPage<lyrion_providers::QqSong>> {
    if query.trim().is_empty() {
        return Err(ApiError::validation("query must not be empty"));
    }
    let slot = qq_slot(&state);
    let limit = limit.unwrap_or(10).clamp(1, 20);
    let offset = offset.unwrap_or(0).max(0);
    run_blocking(move || run_qq(slot, move |client| client.search(&query, limit, offset))).await
}

#[tauri::command]
async fn qq_audio_source(
    state: State<'_, AppState>,
    songmid: String,
    media_id: Option<String>,
    quality: Option<String>,
) -> ApiResult<lyrion_providers::QqAudioSource> {
    if songmid.trim().is_empty() {
        return Err(ApiError::validation("songmid must not be empty"));
    }
    let slot = qq_slot(&state);
    let media_id = media_id.unwrap_or_default();
    let quality = quality.unwrap_or_else(|| "high".to_string());
    run_blocking(move || {
        run_qq(slot, move |client| {
            client.audio_source(&songmid, &media_id, &quality)
        })
    })
    .await
}

#[tauri::command]
async fn bodian_lyric(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<lyrion_providers::BodianLyric> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = bodian_slot(&state);
    let device_id = bodian_device_id(&bodian_data_dir(&state));
    run_blocking(move || run_bodian(slot, device_id, move |client| client.lyric(&id))).await
}

#[tauri::command]
async fn kugou_lyric(
    state: State<'_, AppState>,
    hash: String,
    album_audio_id: Option<String>,
    duration_ms: Option<i64>,
    keyword: Option<String>,
) -> ApiResult<lyrion_providers::KugouLyric> {
    if hash.trim().is_empty() {
        return Err(ApiError::validation("hash must not be empty"));
    }
    let slot = kugou_slot(&state);
    let guid = kugou_guid(&bodian_data_dir(&state));
    let album_audio_id = album_audio_id.unwrap_or_default();
    let duration_ms = duration_ms.unwrap_or(0).max(0);
    let keyword = keyword.unwrap_or_default();
    run_blocking(move || {
        run_kugou(slot, guid, move |client| {
            client.lyric(&hash, &album_audio_id, duration_ms, &keyword)
        })
    })
    .await
}

#[tauri::command]
async fn netease_lyric(
    state: State<'_, AppState>,
    id: String,
) -> ApiResult<lyrion_providers::NeteaseLyric> {
    if id.trim().is_empty() {
        return Err(ApiError::validation("id must not be empty"));
    }
    let slot = netease_slot(&state);
    run_blocking(move || run_netease(slot, move |client| client.lyric(&id))).await
}

#[tauri::command]
async fn qq_lyric(
    state: State<'_, AppState>,
    songmid: String,
) -> ApiResult<lyrion_providers::QqLyric> {
    if songmid.trim().is_empty() {
        return Err(ApiError::validation("songmid must not be empty"));
    }
    let slot = qq_slot(&state);
    run_blocking(move || run_qq(slot, move |client| client.lyric(&songmid))).await
}

#[tauri::command]
async fn diagnostics_get(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> ApiResult<DiagnosticsData> {
    let db = Arc::clone(&state.db);
    let scan = Arc::clone(&state.scan);
    let db_path = state.db_path.clone();
    let log_dir = state.log_dir.clone();
    let player = state.player.as_ref().map(|p| p.handle());
    run_blocking(move || {
        let latest_scan = db.latest_scan_task()?;
        let active = scan.active_snapshot();
        let schema_version = db.schema_version().map_err(|e| e.to_api_error())?;
        let size_bytes = fs::metadata(&db_path).ok().map(|m| m.len());
        let providers = db
            .list_provider_infos()?
            .into_iter()
            .map(|p| DiagnosticsProvider {
                id: p.id,
                kind: p.kind,
                name: p.name,
                enabled: p.enabled,
                removed: p.removed,
                status: p.status,
                status_message: p.status_message,
                last_error_code: p.last_error_code,
            })
            .collect();

        let settings = db.load_settings()?;
        // Read the engine's real underrun counter (was previously hardcoded 0).
        let underrun_count = player
            .as_ref()
            .and_then(|handle| handle.diagnostics().ok())
            .map(|d| d.underrun_frames);
        // One player state read derives both the audio status and the device
        // name, avoiding two blocking player calls.
        let (audio_status, device_name) =
            diagnostics_audio_fields(player.map(|handle| move || handle.get_state()));
        Ok(DiagnosticsData {
            app: app_info(&app),
            db: DiagnosticsDb {
                schema_version,
                path_hint: db_path.display().to_string(),
                size_bytes,
            },
            log_dir: log_dir.display().to_string(),
            audio: DiagnosticsAudio {
                status: audio_status,
                device_id: settings.audio.output_device_id,
                device_name,
                underrun_count: underrun_count.unwrap_or(0),
            },
            scan: DiagnosticsScan {
                active,
                last: latest_scan,
            },
            providers,
        })
    })
    .await
}

fn player_handle(state: &AppState) -> ApiResult<PlayerServiceHandle> {
    state
        .player
        .as_ref()
        .map(|p| p.handle())
        .ok_or_else(|| ApiError::internal("player service is not initialized"))
}

/// Run a blocking operation on the async runtime's blocking pool so Tauri's
/// main thread and async workers never block on slow commands (R-01). The
/// closure must own everything it needs (`'static + Send`); extract owned
/// clones from `State` before creating it.
async fn run_blocking<T, F>(f: F) -> ApiResult<T>
where
    T: Send + 'static,
    F: FnOnce() -> ApiResult<T> + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(result) => result,
        Err(_) => Err(ApiError::internal("blocking task failed or was cancelled")),
    }
}

#[tauri::command]
async fn player_get_state(state: State<'_, AppState>) -> ApiResult<PlayerStateView> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.get_state()).await
}

#[tauri::command]
async fn player_get_queue(state: State<'_, AppState>) -> ApiResult<QueueSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.get_queue()).await
}

#[tauri::command]
async fn player_load(
    state: State<'_, AppState>,
    track_id: String,
    start_ms: Option<i64>,
    autoplay: Option<bool>,
) -> ApiResult<PlaybackStateSnapshot> {
    if track_id.trim().is_empty() {
        return Err(ApiError::validation("trackId must not be empty"));
    }
    let start_ms = start_ms.unwrap_or(0);
    if start_ms < 0 {
        return Err(ApiError::validation("startMs must be >= 0"));
    }
    let handle = player_handle(&state)?;
    let start_ms = start_ms as u64;
    let autoplay = autoplay.unwrap_or(true);
    run_blocking(move || handle.load(&track_id, start_ms, autoplay)).await
}

#[tauri::command]
async fn player_play(state: State<'_, AppState>) -> ApiResult<PlaybackStateSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.play()).await
}

#[tauri::command]
async fn player_pause(state: State<'_, AppState>) -> ApiResult<PlaybackStateSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.pause()).await
}

#[tauri::command]
async fn player_stop(state: State<'_, AppState>) -> ApiResult<PlaybackStateSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.stop()).await
}

#[tauri::command]
async fn player_seek(
    state: State<'_, AppState>,
    position_ms: i64,
) -> ApiResult<PlaybackStateSnapshot> {
    if position_ms < 0 {
        return Err(ApiError::validation("positionMs must be >= 0"));
    }
    let handle = player_handle(&state)?;
    let position_ms = position_ms as u64;
    run_blocking(move || handle.seek(position_ms)).await
}

#[tauri::command]
async fn player_set_volume(
    state: State<'_, AppState>,
    volume: f64,
) -> ApiResult<PlaybackStateSnapshot> {
    if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
        return Err(ApiError::validation(
            "volume must be a finite number in [0.0, 1.0]",
        ));
    }
    let handle = player_handle(&state)?;
    let volume = volume as f32;
    run_blocking(move || handle.set_volume(volume)).await
}

#[tauri::command]
async fn player_set_muted(
    state: State<'_, AppState>,
    muted: bool,
) -> ApiResult<PlaybackStateSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.set_muted(muted)).await
}

#[tauri::command]
async fn player_set_output_device(
    state: State<'_, AppState>,
    device_id: Option<String>,
) -> ApiResult<PlaybackStateSnapshot> {
    if let Some(id) = device_id.as_ref() {
        if id.trim().is_empty() {
            return Err(ApiError::validation(
                "deviceId must not be empty (use null for the system default)",
            ));
        }
    }
    let handle = player_handle(&state)?;
    run_blocking(move || handle.set_output_device(device_id)).await
}

#[tauri::command]
async fn player_next(state: State<'_, AppState>) -> ApiResult<PlayerStateView> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.next()).await
}

#[tauri::command]
async fn player_previous(state: State<'_, AppState>) -> ApiResult<PlayerStateView> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.previous()).await
}

#[tauri::command]
async fn player_set_repeat(
    state: State<'_, AppState>,
    mode: RepeatMode,
) -> ApiResult<QueueSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.set_repeat(mode)).await
}

#[tauri::command]
async fn player_set_shuffle(state: State<'_, AppState>, shuffle: bool) -> ApiResult<QueueSnapshot> {
    let handle = player_handle(&state)?;
    run_blocking(move || handle.set_shuffle(shuffle)).await
}

#[tauri::command]
async fn player_set_queue(
    state: State<'_, AppState>,
    track_ids: Vec<String>,
    context: Option<QueueContext>,
    start_index: Option<i64>,
    autoplay: Option<bool>,
) -> ApiResult<PlayerStateView> {
    if track_ids.is_empty() {
        return Err(ApiError::validation("trackIds must not be empty"));
    }
    if track_ids.iter().any(|id| id.trim().is_empty()) {
        return Err(ApiError::validation("trackIds must not contain empty ids"));
    }
    let start = start_index.unwrap_or(0);
    if start < 0 {
        return Err(ApiError::validation("startIndex must be >= 0"));
    }
    let start =
        u32::try_from(start).map_err(|_| ApiError::validation("startIndex is too large"))?;
    let handle = player_handle(&state)?;
    let autoplay = autoplay.unwrap_or(true);
    run_blocking(move || handle.set_queue(&track_ids, context, Some(start), autoplay)).await
}

fn validate_remove_queue_item_args(queue_item_id: &str, expected_revision: i64) -> ApiResult<()> {
    if queue_item_id.trim().is_empty() {
        return Err(ApiError::validation("queueItemId must not be empty"));
    }
    if expected_revision < 0 {
        return Err(ApiError::validation("expectedRevision must be >= 0"));
    }
    Ok(())
}

fn validate_move_queue_item_args(
    queue_item_id: &str,
    to_index: i64,
    expected_revision: i64,
) -> ApiResult<()> {
    if queue_item_id.trim().is_empty() {
        return Err(ApiError::validation("queueItemId must not be empty"));
    }
    if to_index < 0 || u32::try_from(to_index).is_err() {
        return Err(ApiError::validation("queue index is out of range"));
    }
    if expected_revision < 0 {
        return Err(ApiError::validation("expectedRevision must be >= 0"));
    }
    Ok(())
}

#[tauri::command]
async fn player_remove_queue_item(
    state: State<'_, AppState>,
    queue_item_id: String,
    expected_revision: i64,
) -> ApiResult<QueueSnapshot> {
    validate_remove_queue_item_args(&queue_item_id, expected_revision)?;
    let handle = player_handle(&state)?;
    run_blocking(move || handle.remove_queue_item(&queue_item_id, expected_revision)).await
}

#[tauri::command]
async fn player_move_queue_item(
    state: State<'_, AppState>,
    queue_item_id: String,
    to_index: i64,
    expected_revision: i64,
) -> ApiResult<QueueSnapshot> {
    validate_move_queue_item_args(&queue_item_id, to_index, expected_revision)?;
    let handle = player_handle(&state)?;
    run_blocking(move || handle.move_queue_item(&queue_item_id, to_index, expected_revision)).await
}

#[tauri::command]
async fn player_list_output_devices() -> ApiResult<Vec<OutputDevice>> {
    run_blocking(|| {
        list_audio_output_devices()
            .map(|devices| {
                devices
                    .into_iter()
                    .map(|d| OutputDevice {
                        id: Some(d.id),
                        name: d.name,
                    })
                    .collect()
            })
            .map_err(|e| ApiError::new(ApiErrorCode::AudioDeviceUnavailable, format!("{e}")))
    })
    .await
}

pub fn run() {
    tauri::Builder::default()
        .register_uri_scheme_protocol("lyrion-cover", |_ctx, request| {
            cover_protocol_response(&request)
        })
        .plugin(tauri_plugin_single_instance::init(|_app, _args, _cwd| {}))
        .plugin(tauri_plugin_dialog::init())
        // F1-C.1: external links are opened by the official opener plugin, which
        // hands the URL to the system default browser. The frontend facade only
        // forwards http/https URLs; see src/adapters/lyrion/electronFacade.ts.
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            let state = setup_state(app)?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_bootstrap,
            settings_get,
            library_list_roots,
            library_add_root,
            library_remove_root,
            scan_start,
            scan_cancel,
            scan_get,
            scan_latest,
            library_list_tracks,
            library_get_track,
            library_list_albums,
            library_get_album,
            library_list_artists,
            library_get_artist,
            library_get_album_tracks,
            library_get_artist_tracks,
            library_list_playlists,
            library_get_playlist,
            library_get_playlist_tracks,
            library_get_history,
            lyrics_parse,
            bodian_login_qr_key,
            bodian_login_qr_url,
            bodian_login_qr_check,
            bodian_login_qr_cancel,
            bodian_login_status,
            bodian_logout,
            bodian_user_playlists,
            bodian_playlist_tracks,
            bodian_song_detail,
            bodian_search,
            bodian_audio_source,
            kugou_login_qr_key,
            kugou_login_qr_url,
            kugou_login_qr_check,
            kugou_login_qr_cancel,
            kugou_login_status,
            kugou_logout,
            kugou_user_playlists,
            kugou_playlist_tracks,
            kugou_song_detail,
            kugou_search,
            kugou_audio_source,
            netease_login_qr_key,
            netease_login_qr_url,
            netease_login_qr_check,
            netease_login_qr_cancel,
            netease_login_status,
            netease_logout,
            netease_user_playlists,
            netease_playlist_tracks,
            netease_song_detail,
            netease_search,
            netease_audio_source,
            qq_login_qr_key,
            qq_login_qr_url,
            qq_login_qr_check,
            qq_login_qr_cancel,
            qq_login_status,
            qq_logout,
            qq_user_playlists,
            qq_playlist_tracks,
            qq_song_detail,
            qq_search,
            qq_audio_source,
            bodian_lyric,
            kugou_lyric,
            netease_lyric,
            qq_lyric,
            providers_list,
            diagnostics_get,
            player_get_state,
            player_get_queue,
            player_load,
            player_play,
            player_pause,
            player_stop,
            player_seek,
            player_set_volume,
            player_set_muted,
            player_set_output_device,
            player_next,
            player_previous,
            player_set_repeat,
            player_set_shuffle,
            player_set_queue,
            player_remove_queue_item,
            player_move_queue_item,
            player_list_output_devices
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lyrion");
}

fn cover_protocol_response(
    request: &tauri::http::Request<Vec<u8>>,
) -> tauri::http::Response<Vec<u8>> {
    let error_response = |status: u16, message: &str| {
        tauri::http::Response::builder()
            .status(status)
            .header("Content-Type", "text/plain; charset=utf-8")
            .header("Access-Control-Allow-Origin", "*")
            .body(message.as_bytes().to_vec())
            .unwrap_or_else(|_| tauri::http::Response::new(Vec::new()))
    };
    let url = match lyrion_providers::cover::cover_proxy_target(request.uri().query()) {
        Ok(url) => url,
        Err(error) => {
            let status = if error.code == ApiErrorCode::Validation {
                400
            } else {
                502
            };
            return error_response(status, &error.message);
        }
    };
    match lyrion_providers::cover::fetch_cover(&url) {
        Ok(image) => tauri::http::Response::builder()
            .status(200)
            .header("Content-Type", image.content_type)
            .header("Cache-Control", "public, max-age=3600")
            .header("Access-Control-Allow-Origin", "*")
            .body(image.bytes)
            .unwrap_or_else(|_| error_response(500, "cover response build failed")),
        Err(error) => error_response(502, &error.message),
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        if let Some(player) = self.player.take() {
            player.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn data_dir_override_only_used_when_non_empty() {
        // The real path resolution lives in Tauri's `app_data_dir`; here we
        // assert the configuration file declares the override to $DATA/Lyrion.
        let conf = include_str!("../tauri.conf.json");
        let parsed: serde_json::Value = serde_json::from_str(conf).unwrap();
        assert_eq!(
            parsed["app"]["appDirectoriesOverride"]["data"],
            serde_json::json!("$DATA/Lyrion")
        );
    }

    #[test]
    fn run_blocking_runs_off_calling_thread_passes_values_and_maps_panic_to_internal() {
        let caller = std::thread::current().id();
        let ran_on = tauri::async_runtime::block_on(run_blocking(move || {
            Ok::<_, ApiError>(std::thread::current().id())
        }))
        .expect("Ok passthrough");
        assert_ne!(
            ran_on, caller,
            "run_blocking closure must run on a different thread"
        );

        let value = tauri::async_runtime::block_on(run_blocking(|| Ok::<_, ApiError>(42)))
            .expect("value passthrough");
        assert_eq!(value, 42);

        let err = tauri::async_runtime::block_on(run_blocking(|| {
            Err::<u32, _>(ApiError::validation("bad input"))
        }))
        .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "bad input");

        let err = tauri::async_runtime::block_on(run_blocking::<(), _>(|| {
            panic!("blocking task panic for test");
        }))
        .unwrap_err();
        assert_eq!(
            err.code,
            ApiErrorCode::Internal,
            "JoinError must map to INTERNAL"
        );
        assert!(err.message.contains("blocking task"));
    }

    #[test]
    fn diagnostics_audio_fields_reads_player_state_exactly_once() {
        let calls = AtomicUsize::new(0);
        let (status, device) = diagnostics_audio_fields(Some(|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(PlayerStateView {
                playback: PlaybackStateSnapshot {
                    output_device: Some(OutputDevice {
                        id: Some("dev-1".into()),
                        name: "Speakers".into(),
                    }),
                    ..PlaybackStateSnapshot::idle(0)
                },
                queue: QueueSnapshot::empty(),
            })
        }));
        assert_eq!(status, "initialized");
        assert_eq!(device.as_deref(), Some("Speakers"));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            1,
            "diagnostics_get must call get_state exactly once"
        );

        let (status, device) = diagnostics_audio_fields(Some(|| {
            Err::<PlayerStateView, _>(ApiError::internal("player unavailable"))
        }));
        assert_eq!(status, "error");
        assert_eq!(device, None);

        let (status, device) = diagnostics_audio_fields::<fn() -> ApiResult<PlayerStateView>>(None);
        assert_eq!(status, "not_initialized");
        assert_eq!(device, None);
    }

    #[test]
    fn bootstrap_player_and_queue_prefers_engine_and_falls_back_to_idle_settings() {
        let mut settings = SettingValues::default();
        settings.audio.volume = 0.35;
        settings.audio.muted = true;

        let playback = PlaybackStateSnapshot {
            status: lyrion_core::PlaybackStatus::Playing,
            volume: 0.35,
            muted: true,
            ..PlaybackStateSnapshot::idle(0)
        };
        let queue = QueueSnapshot {
            revision: 7,
            ..QueueSnapshot::empty()
        };
        let (selected_playback, selected_queue) = bootstrap_player_and_queue(
            Some(Ok(PlayerStateView {
                playback: playback.clone(),
                queue: queue.clone(),
            })),
            &settings,
        );
        assert_eq!(selected_playback, playback);
        assert_eq!(selected_queue, queue);

        for player_state in [Some(Err(ApiError::internal("player unavailable"))), None] {
            let (idle_playback, idle_queue) = bootstrap_player_and_queue(player_state, &settings);
            assert_eq!(idle_playback.status, lyrion_core::PlaybackStatus::Idle);
            assert_eq!(idle_playback.volume, 0.35);
            assert!(idle_playback.muted);
            assert!(idle_queue.items.is_empty());
        }
    }

    fn strip_comments_and_strings(source: &str) -> String {
        let mut out = String::with_capacity(source.len());
        let mut chars = source.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '/' && chars.peek() == Some(&'/') {
                for next in chars.by_ref() {
                    if next == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            } else if c == '"' {
                out.push(' ');
                while let Some(next) = chars.next() {
                    if next == '\\' {
                        let _ = chars.next();
                    } else if next == '"' {
                        break;
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    fn command_bodies(source: &str) -> Vec<(String, String)> {
        let stripped = strip_comments_and_strings(source);
        let mut out = Vec::new();
        let mut search = 0usize;
        while let Some(rel) = stripped[search..].find("#[tauri::command]") {
            let attr = search + rel;
            let after = attr + "#[tauri::command]".len();
            let fn_kw = stripped[after..]
                .find("fn ")
                .map(|offset| after + offset)
                .expect("command function");
            let head = stripped[after..fn_kw].trim();
            assert!(
                head.starts_with("async"),
                "Tauri command near byte {attr} must be an async fn"
            );
            let name_start = fn_kw + 3;
            let name_end = stripped[name_start..]
                .find('(')
                .map(|offset| name_start + offset)
                .expect("command name");
            let name = stripped[name_start..name_end].trim().to_string();
            let open = stripped[name_end..]
                .find('{')
                .map(|offset| name_end + offset)
                .expect("command body");
            let mut depth = 1usize;
            let mut close = None;
            for (offset, ch) in stripped[open + 1..].char_indices() {
                match ch {
                    '{' => depth += 1,
                    '}' => {
                        depth -= 1;
                        if depth == 0 {
                            close = Some(open + 1 + offset);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let close = close.unwrap_or_else(|| panic!("unbalanced braces in command {name}"));
            out.push((name, stripped[open + 1..close].to_string()));
            search = close + 1;
        }
        out
    }

    #[test]
    fn tauri_commands_are_async_and_blocking_work_runs_inside_run_blocking() {
        let bodies = command_bodies(include_str!("lib.rs"));
        assert_eq!(bodies.len(), 90, "expected 90 Tauri commands");
        let blocking_calls = [
            "db.load_settings(",
            "db.add_root(",
            "db.remove_root(",
            "db.get_root(",
            "db.upsert_scan_task(",
            "db.get_scan_task(",
            "db.library_counts(",
            "db.root_count(",
            "db.list_provider_infos(",
            "db.latest_scan_task(",
            "db.list_roots(",
            "db.list_tracks(",
            "db.get_track(",
            "db.list_albums(",
            "db.get_album(",
            "db.list_artists(",
            "db.get_artist(",
            "db.list_album_tracks(",
            "db.list_artist_tracks(",
            "db.list_playlists(",
            "db.get_playlist(",
            "db.list_playlist_tracks(",
            "db.list_history(",
            "db.schema_version(",
            "handle.get_state(",
            "handle.get_queue(",
            "handle.load(",
            "handle.play(",
            "handle.pause(",
            "handle.stop(",
            "handle.seek(",
            "handle.set_volume(",
            "handle.set_muted(",
            "handle.set_output_device(",
            "handle.next(",
            "handle.previous(",
            "handle.set_repeat(",
            "handle.set_shuffle(",
            "handle.set_queue(",
            "handle.remove_queue_item(",
            "handle.move_queue_item(",
            "p.get_state(",
            "list_audio_output_devices(",
        ];
        for (name, body) in &bodies {
            let pos = body.find("run_blocking(").unwrap_or_else(|| {
                panic!("command {name} must run blocking work via run_blocking")
            });
            let direct = &body[..pos];
            for pattern in blocking_calls {
                assert!(
                    !direct.contains(pattern),
                    "command {name} calls {pattern} outside run_blocking"
                );
            }
        }
        let diagnostics = bodies
            .iter()
            .find(|(name, _)| name == "diagnostics_get")
            .map(|(_, body)| body)
            .expect("diagnostics_get command");
        assert_eq!(
            diagnostics.matches("get_state()").count(),
            1,
            "diagnostics_get must call get_state() exactly once"
        );

        let source = include_str!("lib.rs");
        let handler_start = source
            .find("tauri::generate_handler![")
            .expect("generate_handler! registration");
        let handler_end = source[handler_start..]
            .find("])")
            .map(|offset| handler_start + offset)
            .expect("generate_handler! terminator");
        let handler_list = &source[handler_start..handler_end];
        for (name, _) in &bodies {
            let registered = handler_list
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .any(|token| token == name);
            assert!(
                registered,
                "command {name} must be registered in tauri::generate_handler!"
            );
        }
        assert!(handler_list.contains("player_remove_queue_item"));
        assert!(handler_list.contains("player_move_queue_item"));
    }

    #[test]
    fn queue_edit_tauri_argument_validation_maps_to_api_errors() {
        assert!(validate_remove_queue_item_args("qi-1", 0).is_ok());
        assert!(validate_move_queue_item_args("qi-1", 0, 0).is_ok());
        assert!(validate_move_queue_item_args("qi-1", i64::from(u32::MAX), 7).is_ok());

        for (input, expected) in [
            ("", "queueItemId must not be empty"),
            ("   ", "queueItemId must not be empty"),
        ] {
            let err = validate_remove_queue_item_args(input, 0).unwrap_err();
            assert_eq!(err.code, ApiErrorCode::Validation);
            assert_eq!(err.message, expected);
            let err = validate_move_queue_item_args(input, 0, 0).unwrap_err();
            assert_eq!(err.code, ApiErrorCode::Validation);
            assert_eq!(err.message, expected);
        }

        let err = validate_remove_queue_item_args("qi-1", -1).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "expectedRevision must be >= 0");

        let err = validate_move_queue_item_args("qi-1", 0, -1).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "expectedRevision must be >= 0");

        for bad_to_index in [-1, i64::from(u32::MAX) + 1] {
            let err = validate_move_queue_item_args("qi-1", bad_to_index, 0).unwrap_err();
            assert_eq!(err.code, ApiErrorCode::Validation);
            assert_eq!(err.message, "queue index is out of range");
        }
    }

    #[test]
    fn lyrics_parse_returns_timeline_for_lrc_and_plain() {
        let lrc = "[00:01.00]first\n[00:03.50]second";
        let timeline =
            tauri::async_runtime::block_on(lyrics_parse(lrc.to_string(), "lrc".to_string()))
                .unwrap();
        assert_eq!(timeline.lines.len(), 2);
        assert_eq!(timeline.lines[0].time_ms, 1000);
        assert_eq!(timeline.lines[1].time_ms, 3500);
        assert!(timeline.is_timed());

        let plain = "line one\nline two";
        let plain_timeline =
            tauri::async_runtime::block_on(lyrics_parse(plain.to_string(), "plain".to_string()))
                .unwrap();
        assert_eq!(plain_timeline.lines.len(), 2);
        assert!(plain_timeline.lines.iter().all(|l| l.time_ms == -1));
        assert!(!plain_timeline.is_timed());
    }

    #[test]
    fn lyrics_parse_maps_malformed_lrc_to_validation_error() {
        let err = tauri::async_runtime::block_on(lyrics_parse(
            "[00:xx]bad".to_string(),
            "lrc".to_string(),
        ))
        .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert!(err.message.contains("lyrics parse failed"));
    }
}
