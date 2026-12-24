//! D1/D4: scan task manager, path validation, background scan job and events.
//!
//! The database is the source of truth for scan history; the in-memory
//! [`ScanManager`] is the source of truth for whether a scan is currently
//! active. Only one scan may be active at a time, which also guarantees that
//! the same root is never scanned concurrently.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use lyrion_core::{
    ApiError, ApiErrorCode, ApiResult, LibraryRoot, RootScanOutcome, ScanInfo, ScanPhase,
    ScanProgressEvent, ScanRootResult, ScanRootStatus, ScanStatus,
};
use lyrion_db::Db;
use lyrion_providers::{scan_root_with_progress, ScanProgress};
use tauri::{AppHandle, Emitter};

const PROGRESS_THROTTLE_MS: i64 = 100;

fn now_ms() -> i64 {
    crate::now_ms()
}

struct ActiveScan {
    scan_id: String,
    root_ids: Vec<String>,
    cancel: Arc<AtomicBool>,
    info: ScanInfo,
}

/// Tracks the single active scan. State transitions are constrained to
/// `Queued -> Running -> Completed | Failed | Cancelled`; the active entry is
/// cleared on every terminal state.
pub struct ScanManager {
    active: Mutex<Option<ActiveScan>>,
}

impl Default for ScanManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ScanManager {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(None),
        }
    }

    fn lock(&self) -> ApiResult<std::sync::MutexGuard<'_, Option<ActiveScan>>> {
        self.active
            .lock()
            .map_err(|_| ApiError::internal("scan manager lock poisoned"))
    }

    /// Register a new scan. Rejects a second concurrent scan (including a
    /// duplicate request for the same root).
    pub fn try_begin(&self, info: ScanInfo) -> ApiResult<()> {
        if !matches!(info.status, ScanStatus::Queued) {
            return Err(ApiError::validation("scan must start in queued status"));
        }
        let mut guard = self.lock()?;
        if let Some(active) = guard.as_ref() {
            return Err(ApiError::new(
                ApiErrorCode::ScanInProgress,
                format!("scan already in progress: {}", active.scan_id),
            ));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *guard = Some(ActiveScan {
            scan_id: info.id.clone(),
            root_ids: info.root_ids.clone(),
            cancel,
            info,
        });
        Ok(())
    }

    pub fn active_snapshot(&self) -> Option<ScanInfo> {
        self.active
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.info.clone()))
    }

    #[cfg(test)]
    pub fn active_id(&self) -> Option<String> {
        self.active
            .lock()
            .ok()
            .and_then(|guard| guard.as_ref().map(|active| active.scan_id.clone()))
    }

    pub fn is_root_active(&self, root_id: &str) -> bool {
        self.active
            .lock()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .map(|active| active.root_ids.iter().any(|id| id == root_id))
            })
            .unwrap_or(false)
    }

    pub fn update_info(&self, scan_id: &str, mutate: impl FnOnce(&mut ScanInfo)) {
        if let Ok(mut guard) = self.active.lock() {
            if let Some(active) = guard.as_mut() {
                if active.scan_id == scan_id {
                    mutate(&mut active.info);
                }
            }
        }
    }

    pub fn request_cancel(&self, scan_id: &str) -> ApiResult<()> {
        let guard = self.lock()?;
        let Some(active) = guard.as_ref() else {
            return Err(ApiError::not_found("no active scan"));
        };
        if active.scan_id != scan_id {
            return Err(ApiError::not_found(format!(
                "scan is not active: {scan_id}"
            )));
        }
        active.cancel.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn cancel_flag(&self, scan_id: &str) -> Option<Arc<AtomicBool>> {
        let guard = self.active.lock().ok()?;
        let active = guard.as_ref()?;
        if active.scan_id == scan_id {
            Some(Arc::clone(&active.cancel))
        } else {
            None
        }
    }

    /// Clear the active entry when a scan reaches a terminal state.
    pub fn clear(&self, scan_id: &str) {
        if let Ok(mut guard) = self.active.lock() {
            let matches = guard
                .as_ref()
                .map(|active| active.scan_id == scan_id)
                .unwrap_or(false);
            if matches {
                guard.take();
            }
        }
    }
}

/// `scan:state` carries the full `ScanInfo` for each status transition.
pub fn emit_state(app: &AppHandle, info: &ScanInfo) {
    let _ = app.emit("scan:state", info);
}

/// `scan:progress` is advisory only; throttled by the scan job.
pub fn emit_progress(app: &AppHandle, event: &ScanProgressEvent) {
    let _ = app.emit("scan:progress", event);
}

/// Validate that a user-selected directory is absolute, exists, is a directory
/// and is readable. Returns the display path to persist.
pub fn validate_root_path(raw: &str) -> ApiResult<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ApiError::validation("Root path must not be empty"));
    }
    let path = Path::new(trimmed);
    if !path.is_absolute() {
        return Err(ApiError::validation("Root path must be an absolute path"));
    }
    match std::fs::metadata(path) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(ApiError::validation("Root path is not a directory")),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Err(ApiError::not_found(format!(
                "Root path does not exist: {trimmed}"
            )))
        }
        Err(err) => {
            return Err(ApiError::new(
                ApiErrorCode::IoError,
                format!("Root path is not accessible: {err}"),
            ))
        }
    }
    if let Err(err) = std::fs::read_dir(path) {
        return Err(ApiError::new(
            ApiErrorCode::IoError,
            format!("Root path is not readable: {err}"),
        ));
    }
    Ok(lyrion_core::strip_windows_verbatim(trimmed))
}

fn persist_task(db: &Db, info: &ScanInfo, scan_id: &str) {
    if let Err(err) = db.upsert_scan_task(info, now_ms()) {
        tracing::warn!(scan_id, error = %err, "failed to persist scan task state");
    }
}

fn publish_state(app: &AppHandle, db: &Db, manager: &ScanManager, info: &ScanInfo) {
    let snapshot = info.clone();
    manager.update_info(&info.id, |current| *current = snapshot);
    persist_task(db, info, &info.id);
    emit_state(app, info);
}

fn failed_result(root_id: &str, message: impl Into<String>) -> ScanRootResult {
    ScanRootResult {
        root_id: root_id.to_string(),
        status: ScanRootStatus::Failed,
        discovered: 0,
        processed: 0,
        added: 0,
        updated: 0,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 1,
        error_message: Some(message.into()),
    }
}

fn accumulate(info: &mut ScanInfo, result: &ScanRootResult) {
    info.discovered += result.discovered;
    info.processed += result.processed;
    info.added += result.added;
    info.updated += result.updated;
    info.moved += result.moved;
    info.missing_marked += result.missing_marked;
    info.skipped += result.skipped;
    info.errors += result.errors;
}

fn apply_result(
    app: &AppHandle,
    db: &Db,
    manager: &ScanManager,
    info: &mut ScanInfo,
    result: ScanRootResult,
) {
    accumulate(info, &result);
    info.root_results.push(result);
    info.current_path_hint = None;
    publish_state(app, db, manager, info);
}

/// Start the background scan job. The closure runs on a blocking worker so it
/// never blocks Tauri's main thread or async workers.
pub fn spawn_scan_job(app: AppHandle, db: Arc<Db>, manager: Arc<ScanManager>, info: ScanInfo) {
    tauri::async_runtime::spawn_blocking(move || {
        run_scan_job(&app, &db, &manager, info);
    });
}

fn run_scan_job(app: &AppHandle, db: &Db, manager: &ScanManager, mut info: ScanInfo) {
    let scan_id = info.id.clone();
    let root_count = info.root_ids.len() as u32;

    info.status = ScanStatus::Running;
    info.phase = Some(ScanPhase::Traverse);
    info.started_at = Some(now_ms());
    publish_state(app, db, manager, &info);

    let Some(cancel_flag) = manager.cancel_flag(&scan_id) else {
        return;
    };

    let mut cancelled = false;

    for (index, root_id) in info.root_ids.clone().iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            cancelled = true;
            break;
        }
        let root: LibraryRoot = match db.get_root(root_id) {
            Ok(Some(root)) => root,
            Ok(None) => {
                apply_result(
                    app,
                    db,
                    manager,
                    &mut info,
                    failed_result(root_id, "library root not found"),
                );
                continue;
            }
            Err(err) => {
                apply_result(
                    app,
                    db,
                    manager,
                    &mut info,
                    failed_result(root_id, err.message),
                );
                continue;
            }
        };
        let existing = match db.list_tracks_for_scan(root_id) {
            Ok(existing) => existing,
            Err(err) => {
                apply_result(
                    app,
                    db,
                    manager,
                    &mut info,
                    failed_result(root_id, err.message),
                );
                continue;
            }
        };

        let root_index = index as u32;
        let mode = info.mode;
        let base_discovered = info.discovered;
        let base_processed = info.processed;
        let last_emit_ms = std::cell::Cell::new(0i64);
        let last_phase = std::cell::Cell::new(None::<ScanPhase>);

        let mut outcome: RootScanOutcome = scan_root_with_progress(
            root_id,
            Path::new(&root.path),
            &existing,
            mode,
            &|| cancel_flag.load(Ordering::SeqCst),
            &|progress: &ScanProgress| {
                let now = now_ms();
                let phase_changed = last_phase.get() != Some(progress.phase);
                if !phase_changed && now - last_emit_ms.get() < PROGRESS_THROTTLE_MS {
                    return;
                }
                last_phase.set(Some(progress.phase));
                last_emit_ms.set(now);
                let discovered = base_discovered + progress.discovered;
                let processed = base_processed + progress.processed;
                let current_path = progress.current_path.clone();
                let phase = progress.phase;
                manager.update_info(&scan_id, |current| {
                    current.status = ScanStatus::Running;
                    current.phase = Some(phase);
                    current.discovered = discovered;
                    current.processed = processed;
                    current.current_path_hint = current_path.clone();
                });
                emit_progress(
                    app,
                    &ScanProgressEvent {
                        scan_id: scan_id.clone(),
                        status: ScanStatus::Running,
                        phase: Some(phase),
                        root_id: Some(root_id.clone()),
                        root_index,
                        root_count,
                        discovered,
                        processed,
                        current_path_hint: current_path,
                        at_unix_ms: now,
                    },
                );
            },
        );

        // A cancel request observed before persistence wins: never persist a
        // completed outcome or mark tracks missing after cancellation.
        if cancel_flag.load(Ordering::SeqCst) && outcome.status != ScanRootStatus::Cancelled {
            outcome.status = ScanRootStatus::Cancelled;
            outcome.error_message = Some("cancelled".into());
            outcome.tracks.clear();
            outcome.missing_track_ids.clear();
            outcome.missing_marked = 0;
        }
        if outcome.status == ScanRootStatus::Cancelled {
            cancelled = true;
        }

        let (status, error_message, errors) =
            match db.apply_root_scan_outcome(&outcome, Some(&scan_id), now_ms()) {
                Ok(()) => (outcome.status, outcome.error_message.clone(), outcome.errors),
                Err(err) => (
                    ScanRootStatus::Failed,
                    Some(err.message),
                    outcome.errors.saturating_add(1),
                ),
            };

        let result = ScanRootResult {
            root_id: root_id.clone(),
            status,
            discovered: outcome.discovered,
            processed: outcome.processed,
            added: outcome.added,
            updated: outcome.updated,
            moved: outcome.moved,
            missing_marked: outcome.missing_marked,
            skipped: outcome.skipped,
            errors,
            error_message,
        };
        apply_result(app, db, manager, &mut info, result);

        // Cancelled tasks must not submit results for later roots.
        if cancelled {
            break;
        }
    }

    let final_status = if cancelled {
        ScanStatus::Cancelled
    } else if info.root_results.is_empty()
        || info
            .root_results
            .iter()
            .all(|result| result.status == ScanRootStatus::Failed)
    {
        ScanStatus::Failed
    } else {
        ScanStatus::Completed
    };
    info.error_message = if final_status == ScanStatus::Cancelled {
        Some("cancelled".into())
    } else {
        let messages: Vec<String> = info
            .root_results
            .iter()
            .filter_map(|result| result.error_message.clone())
            .collect();
        if messages.is_empty() {
            None
        } else {
            Some(messages.join("; "))
        }
    };
    info.status = final_status;
    info.phase = Some(ScanPhase::Finalize);
    info.finished_at = Some(now_ms());
    info.current_path_hint = None;
    persist_task(db, &info, &scan_id);
    manager.clear(&scan_id);
    emit_state(app, &info);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyrion_core::ScanMode;

    fn queued(id: &str, roots: &[&str]) -> ScanInfo {
        ScanInfo {
            id: id.into(),
            root_ids: roots.iter().map(|r| r.to_string()).collect(),
            mode: ScanMode::Incremental,
            status: ScanStatus::Queued,
            phase: None,
            started_at: None,
            finished_at: None,
            discovered: 0,
            processed: 0,
            added: 0,
            updated: 0,
            moved: 0,
            missing_marked: 0,
            skipped: 0,
            errors: 0,
            error_message: None,
            current_path_hint: None,
            root_results: Vec::new(),
        }
    }

    #[test]
    fn manager_allows_one_active_scan_and_clears_on_terminal_state() {
        let manager = ScanManager::new();
        assert!(manager.try_begin(queued("scan-1", &["root-1"])).is_ok());
        assert!(manager.is_root_active("root-1"));
        assert!(!manager.is_root_active("root-2"));
        assert_eq!(manager.active_id().as_deref(), Some("scan-1"));

        // Concurrent scan (including the same root) is rejected.
        let err = manager
            .try_begin(queued("scan-2", &["root-1"]))
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::ScanInProgress);

        // Cancelling another scan id is rejected; the active one can be flagged.
        let err = manager.request_cancel("scan-2").unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        manager.request_cancel("scan-1").unwrap();
        assert!(manager
            .cancel_flag("scan-1")
            .expect("cancel flag")
            .load(Ordering::SeqCst));

        manager.clear("scan-1");
        assert!(manager.active_snapshot().is_none());
        assert!(!manager.is_root_active("root-1"));
        assert!(manager.try_begin(queued("scan-3", &["root-1"])).is_ok());
        manager.clear("scan-3");
    }

    #[test]
    fn manager_only_starts_from_queued_and_tracks_updates() {
        let manager = ScanManager::new();
        let mut running = queued("scan-1", &["root-1"]);
        running.status = ScanStatus::Running;
        assert_eq!(
            manager.try_begin(running).unwrap_err().code,
            ApiErrorCode::Validation
        );

        manager.try_begin(queued("scan-1", &["root-1"])).unwrap();
        manager.update_info("scan-1", |info| {
            info.status = ScanStatus::Running;
            info.discovered = 3;
        });
        manager.update_info("other", |info| info.discovered = 99);
        let snapshot = manager.active_snapshot().expect("active");
        assert_eq!(snapshot.status, ScanStatus::Running);
        assert_eq!(snapshot.discovered, 3);
        manager.clear("scan-1");
    }

    #[test]
    fn validate_root_path_rejects_invalid_paths_and_accepts_directories() {
        assert_eq!(
            validate_root_path("   ").unwrap_err().code,
            ApiErrorCode::Validation
        );
        assert_eq!(
            validate_root_path("relative/dir").unwrap_err().code,
            ApiErrorCode::Validation
        );

        let base = std::env::temp_dir().join(format!(
            "lyrion-root-validate-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base).unwrap();
        let dir = base.to_string_lossy().to_string();
        assert_eq!(validate_root_path(&dir).unwrap(), dir);

        let file = base.join("not-a-dir.txt");
        std::fs::write(&file, b"x").unwrap();
        assert_eq!(
            validate_root_path(&file.to_string_lossy()).unwrap_err().code,
            ApiErrorCode::Validation
        );

        let missing = base.join("does-not-exist");
        assert_eq!(
            validate_root_path(&missing.to_string_lossy()).unwrap_err().code,
            ApiErrorCode::NotFound
        );

        let _ = std::fs::remove_dir_all(&base);
    }
}
