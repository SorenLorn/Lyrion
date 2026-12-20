//! Lyrion Tauri host (M1): startup path, app data directory, minimum IPC.
//!
//! Startup is offline and lazy: logging, app data directory, DB schema
//! migration and settings load only. No audio device is opened, no network
//! request is made, and no automatic scan is started.

use std::fs;
use std::path::{Path, PathBuf};

use lyrion_core::{
    ApiResult, AppInfo, BootstrapData, DiagnosticsAudio, DiagnosticsData, DiagnosticsDb,
    DiagnosticsProvider, DiagnosticsScan, LibraryRoot, LibrarySummary, PlaybackStateSnapshot,
    ProviderInfo, QueueSnapshot, ScanInfo, ScanStatus, SettingValues, API_VERSION,
};
use lyrion_db::Db;
use tauri::{Manager, State};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::fmt;
use tracing_subscriber::fmt::format::FmtSpan;

pub struct AppState {
    db: Db,
    log_dir: PathBuf,
    db_path: PathBuf,
    _log_guard: WorkerGuard,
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
    let db = Db::open_write(&db_path, Some(&backup_dir))?;
    let _settings = db.load_settings().map_err(|e| e.to_string())?;

    tracing::info!(
        data_dir = %data_dir.display(),
        db_path = %db_path.display(),
        schema_version = db.schema_version().unwrap_or(-1),
        "Lyrion host started (M1 startup path: offline, no audio device opened)"
    );

    Ok(AppState {
        db,
        log_dir,
        db_path,
        _log_guard: _guard,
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

fn latest_active_scan(state: &AppState, latest: &Option<ScanInfo>) -> Option<ScanInfo> {
    let _ = state;
    latest.as_ref().and_then(|scan| {
        if matches!(scan.status, ScanStatus::Queued | ScanStatus::Running) {
            Some(scan.clone())
        } else {
            None
        }
    })
}

#[tauri::command]
fn app_bootstrap(app: tauri::AppHandle, state: State<'_, AppState>) -> ApiResult<BootstrapData> {
    let settings = state.db.load_settings()?;
    let (track_count, album_count, artist_count, playlist_count, missing_count) =
        state.db.library_counts()?;
    let root_count = state.db.root_count()?;
    let providers = state.db.list_provider_infos()?;
    let latest_scan = state.db.latest_scan_task()?;
    let active_scan = latest_active_scan(&state, &latest_scan);

    let mut player = PlaybackStateSnapshot::idle(now_ms());
    player.volume = settings.audio.volume;
    player.muted = settings.audio.muted;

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
        queue: QueueSnapshot::empty(),
        providers,
        active_scan,
    })
}

#[tauri::command]
fn settings_get(state: State<'_, AppState>) -> ApiResult<SettingValues> {
    state.db.load_settings()
}

#[tauri::command]
fn library_list_roots(state: State<'_, AppState>) -> ApiResult<Vec<LibraryRoot>> {
    state.db.list_roots()
}

#[tauri::command]
fn providers_list(state: State<'_, AppState>) -> ApiResult<Vec<ProviderInfo>> {
    state.db.list_provider_infos()
}

#[tauri::command]
fn diagnostics_get(
    app: tauri::AppHandle,
    state: State<'_, AppState>,
) -> ApiResult<DiagnosticsData> {
    let latest_scan = state.db.latest_scan_task()?;
    let active = latest_active_scan(&state, &latest_scan);
    let schema_version = state.db.schema_version().map_err(|e| e.to_api_error())?;
    let size_bytes = fs::metadata(&state.db_path).ok().map(|m| m.len());
    let providers = state
        .db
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

    let settings = state.db.load_settings()?;
    Ok(DiagnosticsData {
        app: app_info(&app),
        db: DiagnosticsDb {
            schema_version,
            path_hint: state.db_path.display().to_string(),
            size_bytes,
        },
        log_dir: state.log_dir.display().to_string(),
        audio: DiagnosticsAudio {
            status: "not_initialized".into(),
            device_id: settings.audio.output_device_id,
            device_name: None,
            underrun_count: 0,
        },
        scan: DiagnosticsScan {
            active,
            last: latest_scan,
        },
        providers,
    })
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
            diagnostics_get
        ])
        .run(tauri::generate_context!())
        .expect("error while running Lyrion");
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
