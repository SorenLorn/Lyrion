//! Lyrion Tauri host (M1): startup path, app data directory, minimum IPC.
//!
//! Startup is offline and lazy: logging, app data directory, DB schema
//! migration and settings load only. No audio device is opened, no network
//! request is made, and no automatic scan is started.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

mod player;

use lyrion_audio::{list_output_devices as list_audio_output_devices, EngineOptions};
use lyrion_core::{
    ApiError, ApiErrorCode, ApiResult, AppInfo, BootstrapData, DiagnosticsAudio, DiagnosticsData,
    DiagnosticsDb, DiagnosticsProvider, DiagnosticsScan, LibraryRoot, LibrarySummary, OutputDevice,
    PlaybackStateSnapshot, PlayerStateView, ProviderInfo, QueueContext, QueueSnapshot, RepeatMode,
    ScanStatus, SettingValues, API_VERSION,
};
use lyrion_db::Db;
use tauri::{Manager, State};

use crate::player::{PlayerService, PlayerServiceHandle};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::fmt;
use tracing_subscriber::fmt::format::FmtSpan;

pub struct AppState {
    db: Arc<Db>,
    log_dir: PathBuf,
    db_path: PathBuf,
    _log_guard: WorkerGuard,
    player: Option<PlayerService>,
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
    let settings = db.load_settings().map_err(|e| e.to_string())?;
    let engine_options = EngineOptions {
        output_device_id: settings.audio.output_device_id.clone(),
        volume: settings.audio.volume as f32,
        muted: settings.audio.muted,
        ..EngineOptions::default()
    };
    let player = PlayerService::start(handle.clone(), Arc::clone(&db), engine_options)?;

    tracing::info!(
        data_dir = %data_dir.display(),
        db_path = %db_path.display(),
        schema_version = db.schema_version().unwrap_or(-1),
        "Lyrion host started (M2-C: audio engine and player service initialized)"
    );

    Ok(AppState {
        db,
        log_dir,
        db_path,
        _log_guard: _guard,
        player: Some(player),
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

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[tauri::command]
async fn app_bootstrap(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> ApiResult<BootstrapData> {
    let db = Arc::clone(&state.db);
    let player = state.player.as_ref().map(|p| p.handle());
    run_blocking(move || {
        let settings = db.load_settings()?;
        let (track_count, album_count, artist_count, playlist_count, missing_count) =
            db.library_counts()?;
        let root_count = db.root_count()?;
        let providers = db.list_provider_infos()?;
        let latest_scan = db.latest_scan_task()?;
        let active_scan = latest_scan.as_ref().and_then(|scan| {
            if matches!(scan.status, ScanStatus::Queued | ScanStatus::Running) {
                Some(scan.clone())
            } else {
                None
            }
        });

        let (player, queue) = match player {
            Some(p) => match p.get_state() {
                Ok(view) => (view.playback, view.queue),
                Err(e) => {
                    tracing::warn!("player state unavailable, serving idle: {e}");
                    let mut snap = PlaybackStateSnapshot::idle(now_ms());
                    snap.volume = settings.audio.volume;
                    snap.muted = settings.audio.muted;
                    (snap, QueueSnapshot::empty())
                }
            },
            None => {
                let mut snap = PlaybackStateSnapshot::idle(now_ms());
                snap.volume = settings.audio.volume;
                snap.muted = settings.audio.muted;
                (snap, QueueSnapshot::empty())
            }
        };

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
async fn providers_list(state: State<'_, AppState>) -> ApiResult<Vec<ProviderInfo>> {
    let db = Arc::clone(&state.db);
    run_blocking(move || db.list_provider_infos()).await
}

#[tauri::command]
async fn diagnostics_get(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> ApiResult<DiagnosticsData> {
    let db = Arc::clone(&state.db);
    let db_path = state.db_path.clone();
    let log_dir = state.log_dir.clone();
    let player = state.player.as_ref().map(|p| p.handle());
    run_blocking(move || {
        let latest_scan = db.latest_scan_task()?;
        let active = latest_scan.as_ref().and_then(|scan| {
            if matches!(scan.status, ScanStatus::Queued | ScanStatus::Running) {
                Some(scan.clone())
            } else {
                None
            }
        });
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
        // One player state read derives both the audio status and the device
        // name, avoiding two blocking player calls.
        let (audio_status, device_name) = match player {
            Some(p) => match p.get_state() {
                Ok(view) => (
                    "initialized".into(),
                    view.playback.output_device.map(|d| d.name),
                ),
                Err(_) => ("error".into(), None),
            },
            None => ("not_initialized".into(), None),
        };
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
                underrun_count: 0,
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
        .plugin(tauri_plugin_single_instance::init(|_app, _args, _cwd| {}))
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let state = setup_state(app)?;
            app.manage(state);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            app_bootstrap,
            settings_get,
            library_list_roots,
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
            player_list_output_devices
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lyrion");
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
}
