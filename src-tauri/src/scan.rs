//! D1/D4: scan task manager, path validation, background scan job and events.
//!
//! The database is the source of truth for scan history; the in-memory
//! [`ScanManager`] is the source of truth for whether a scan is currently
//! active. Only one scan may be active at a time, which also guarantees that
//! the same root is never scanned concurrently.
//!
//! P1-A/P1-B concurrency boundaries (F4-D.1):
//!
//! * Cancellation and per-root persistence are synchronized by
//!   [`ScanControl`]. The commit boundary is the atomic transition into
//!   `Committing { root_index, root_count }` under its mutex: a cancel
//!   request observed before the claim wins and the root is applied as
//!   `Cancelled` (never persisted, never marked missing); a cancel request
//!   after the claim is either deferred to after the current root commit or
//!   rejected when the commit is already the final root.
//! * `scan_start` first reserves the requested roots in the manager (blocking
//!   concurrent `remove_root`), then validates them against the DB, then
//!   activates the scan atomically. `remove_root` must claim the root in the
//!   same manager state before the DB transaction, so a delete can never race
//!   into a scan that already registered the root.

use std::collections::HashSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use lyrion_core::{
    ApiError, ApiErrorCode, ApiResult, LibraryRoot, RootScanOutcome, ScanInfo, ScanMode, ScanPhase,
    ScanProgressEvent, ScanRootResult, ScanRootStatus, ScanStatus,
};
use lyrion_db::Db;
use lyrion_providers::{scan_root_with_progress, ScanProgress};
use tauri::{AppHandle, Emitter};
use uuid::Uuid;

const PROGRESS_THROTTLE_MS: i64 = 100;

fn now_ms() -> i64 {
    crate::now_ms()
}

/// Coordination between cancellation requests and the per-root commit
/// boundary. All state transitions are guarded by one short mutex; DB
/// transactions happen outside every manager/control lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CommitPhase {
    /// No root commit in progress; cancellation is allowed.
    Active,
    /// A root is being applied atomically through `Db::apply_root_scan_outcome`.
    Committing {
        root_index: usize,
        root_count: usize,
    },
    /// The final root commit has finished (or the job is finalizing);
    /// cancellation is too late.
    Finished,
}

#[derive(Debug)]
struct ScanControlState {
    commit: CommitPhase,
    cancel_requested: bool,
}

/// Per-active-scan synchronization point. Scanner polls [`ScanControl`] as
/// the cancel predicate; `request_cancel` and commit claims use the same
/// mutex, so the cancel-before-commit, cancel-during-commit and
/// cancel-after-commit outcomes are deterministic rather than one AtomicBool
/// load in a single race window.
pub struct ScanControl {
    state: Mutex<ScanControlState>,
}

impl ScanControl {
    fn new() -> Self {
        Self {
            state: Mutex::new(ScanControlState {
                commit: CommitPhase::Active,
                cancel_requested: false,
            }),
        }
    }

    pub fn cancel_requested(&self) -> bool {
        // A poisoned control lock means the scan control is untrustworthy;
        // treating it as cancelled is the safe-on-cancel choice.
        match self.state.lock() {
            Ok(state) => state.cancel_requested,
            Err(_) => true,
        }
    }

    fn request_cancel(&self) -> ApiResult<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| ApiError::internal("scan control lock poisoned"))?;
        match state.commit {
            CommitPhase::Finished => {
                return Err(ApiError::conflict("scan has already finished committing"));
            }
            CommitPhase::Committing {
                root_index,
                root_count,
            } if root_index + 1 >= root_count => {
                return Err(ApiError::conflict(
                    "scan is committing its final root; cancellation is too late",
                ));
            }
            CommitPhase::Active | CommitPhase::Committing { .. } => {}
        }
        // Before a commit claim this wins immediately; during a commit of a
        // non-final root it is deferred and applies to the roots after the
        // current commit completes.
        state.cancel_requested = true;
        Ok(())
    }

    /// Atomic claim of the root commit boundary. Returns `false` when
    /// cancellation won the race, in which case the outcome must be applied as
    /// `Cancelled` (tracks cleared, missing markers zeroed).
    fn try_begin_commit(&self, root_index: usize, root_count: usize) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.cancel_requested || !matches!(state.commit, CommitPhase::Active) {
            return false;
        }
        state.commit = CommitPhase::Committing {
            root_index,
            root_count,
        };
        true
    }

    /// Close the root commit boundary. Returns the deferred cancel flag
    /// observed while the commit was in progress.
    fn finish_commit(&self, root_index: usize, root_count: usize) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return true;
        };
        state.commit = if root_index + 1 >= root_count {
            CommitPhase::Finished
        } else {
            CommitPhase::Active
        };
        state.cancel_requested
    }

    /// Mark the scan as finished once the job leaves the root loop, so a cancel
    /// request arriving during finalization is rejected instead of being
    /// recorded against a terminal scan.
    fn finish_scan(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.commit = CommitPhase::Finished;
        }
    }
}

struct ActiveScan {
    scan_id: String,
    root_ids: Vec<String>,
    control: Arc<ScanControl>,
    info: ScanInfo,
}

#[derive(Default)]
struct ScanState {
    active: Option<ActiveScan>,
    /// Roots reserved by an in-flight `scan_start` before the scan becomes
    /// active; they block both concurrent starts and deletes.
    pending_scan_roots: Vec<String>,
    /// Roots claimed for deletion; `remove_root` cannot complete for these
    /// roots, and `scan_start` cannot register them.
    removing_roots: HashSet<String>,
}

/// Tracks the single active scan. State transitions are constrained to
/// `Queued -> Running -> Completed | Failed | Cancelled`; the active entry is
/// cleared on every terminal state.
pub struct ScanManager {
    state: Mutex<ScanState>,
}

impl Default for ScanManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ScanManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(ScanState::default()),
        }
    }

    fn lock(&self) -> ApiResult<std::sync::MutexGuard<'_, ScanState>> {
        self.state
            .lock()
            .map_err(|_| ApiError::internal("scan manager lock poisoned"))
    }

    /// Reserve roots for an upcoming scan before any DB work. A concurrent
    /// `remove_root` for any reserved root is rejected.
    pub fn reserve_scan(&self, root_ids: &[String]) -> ApiResult<ScanReservation<'_>> {
        if root_ids.is_empty() {
            return Err(ApiError::validation("scan must target at least one root"));
        }
        let mut state = self.lock()?;
        if state.active.is_some() || !state.pending_scan_roots.is_empty() {
            return Err(ApiError::new(
                ApiErrorCode::ScanInProgress,
                "scan already in progress",
            ));
        }
        if let Some(root_id) = root_ids
            .iter()
            .find(|id| state.removing_roots.contains(*id))
        {
            return Err(ApiError::conflict(format!(
                "library root is being removed: {root_id}"
            )));
        }
        state.pending_scan_roots = root_ids.to_vec();
        Ok(ScanReservation {
            manager: self,
            root_ids: root_ids.to_vec(),
            activated: false,
        })
    }

    pub fn release_scan_reservation(&self, root_ids: &[String]) {
        if let Ok(mut state) = self.state.lock() {
            if state.pending_scan_roots == root_ids {
                state.pending_scan_roots.clear();
            }
        }
    }

    /// Register a new scan. Rejects a second concurrent scan (including a
    /// duplicate request for the same root) and any root being removed.
    pub fn try_begin(&self, info: ScanInfo) -> ApiResult<()> {
        if !matches!(info.status, ScanStatus::Queued) {
            return Err(ApiError::validation("scan must start in queued status"));
        }
        let mut state = self.lock()?;
        if let Some(active) = state.active.as_ref() {
            return Err(ApiError::new(
                ApiErrorCode::ScanInProgress,
                format!("scan already in progress: {}", active.scan_id),
            ));
        }
        if !state.pending_scan_roots.is_empty() && state.pending_scan_roots != info.root_ids {
            return Err(ApiError::new(
                ApiErrorCode::ScanInProgress,
                "scan registration already in progress",
            ));
        }
        if let Some(root_id) = info
            .root_ids
            .iter()
            .find(|id| state.removing_roots.contains(*id))
        {
            return Err(ApiError::conflict(format!(
                "library root is being removed: {root_id}"
            )));
        }
        state.pending_scan_roots.clear();
        state.active = Some(ActiveScan {
            scan_id: info.id.clone(),
            root_ids: info.root_ids.clone(),
            control: Arc::new(ScanControl::new()),
            info,
        });
        Ok(())
    }

    pub fn active_snapshot(&self) -> Option<ScanInfo> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.active.as_ref().map(|active| active.info.clone()))
    }

    #[cfg(test)]
    pub fn active_id(&self) -> Option<String> {
        self.state
            .lock()
            .ok()
            .and_then(|state| state.active.as_ref().map(|active| active.scan_id.clone()))
    }

    #[cfg(test)]
    pub fn is_root_active(&self, root_id: &str) -> bool {
        self.state
            .lock()
            .ok()
            .map(|state| {
                state
                    .active
                    .as_ref()
                    .is_some_and(|active| active.root_ids.iter().any(|id| id == root_id))
                    || state.pending_scan_roots.iter().any(|id| id == root_id)
            })
            .unwrap_or(false)
    }

    pub fn update_info(&self, scan_id: &str, mutate: impl FnOnce(&mut ScanInfo)) {
        if let Ok(mut state) = self.state.lock() {
            if let Some(active) = state.active.as_mut() {
                if active.scan_id == scan_id {
                    mutate(&mut active.info);
                }
            }
        }
    }

    pub fn request_cancel(&self, scan_id: &str) -> ApiResult<()> {
        let control = {
            let state = self.lock()?;
            let Some(active) = state.active.as_ref() else {
                return Err(ApiError::not_found("no active scan"));
            };
            if active.scan_id != scan_id {
                return Err(ApiError::not_found(format!(
                    "scan is not active: {scan_id}"
                )));
            }
            Arc::clone(&active.control)
        };
        control.request_cancel()
    }

    pub fn control_for(&self, scan_id: &str) -> Option<Arc<ScanControl>> {
        let state = self.state.lock().ok()?;
        let active = state.active.as_ref()?;
        if active.scan_id == scan_id {
            Some(Arc::clone(&active.control))
        } else {
            None
        }
    }

    /// Claim a root for deletion. The claim is held for the duration of the DB
    /// transaction and prevents any new scan registration and any second
    /// delete claim for the same root.
    pub fn try_claim_remove(&self, root_id: &str) -> ApiResult<RootRemovalGuard<'_>> {
        let mut state = self.lock()?;
        if let Some(active) = state.active.as_ref() {
            if active.root_ids.iter().any(|id| id == root_id) {
                return Err(ApiError::new(
                    ApiErrorCode::ScanInProgress,
                    "cannot remove a root while it is being scanned",
                ));
            }
        }
        if state.pending_scan_roots.iter().any(|id| id == root_id) {
            return Err(ApiError::new(
                ApiErrorCode::ScanInProgress,
                "cannot remove a root while its scan is being registered",
            ));
        }
        if state.removing_roots.contains(root_id) {
            return Err(ApiError::conflict("root removal already in progress"));
        }
        state.removing_roots.insert(root_id.to_string());
        Ok(RootRemovalGuard {
            manager: self,
            root_id: root_id.to_string(),
        })
    }

    fn release_remove(&self, root_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            state.removing_roots.remove(root_id);
        }
    }

    /// Clear the active entry when a scan reaches a terminal state.
    pub fn clear(&self, scan_id: &str) {
        if let Ok(mut state) = self.state.lock() {
            let matches = state
                .active
                .as_ref()
                .map(|active| active.scan_id == scan_id)
                .unwrap_or(false);
            if matches {
                state.active.take();
            }
        }
    }
}

/// RAII reservation for `scan_start` roots. Releases the reservation if the
/// registration fails before the scan becomes active.
pub struct ScanReservation<'a> {
    manager: &'a ScanManager,
    root_ids: Vec<String>,
    activated: bool,
}

impl<'a> ScanReservation<'a> {
    pub fn root_ids(&self) -> &[String] {
        &self.root_ids
    }

    pub fn activate(mut self, info: ScanInfo) -> ApiResult<()> {
        self.manager.try_begin(info)?;
        self.activated = true;
        Ok(())
    }
}

impl<'a> Drop for ScanReservation<'a> {
    fn drop(&mut self) {
        if !self.activated {
            self.manager.release_scan_reservation(&self.root_ids);
        }
    }
}

/// RAII claim held while `Db::remove_root` runs for one root.
pub struct RootRemovalGuard<'a> {
    manager: &'a ScanManager,
    root_id: String,
}

impl<'a> Drop for RootRemovalGuard<'a> {
    fn drop(&mut self) {
        self.manager.release_remove(&self.root_id);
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

/// Test/consistency hooks used by deterministic concurrency tests to pause a
/// scan thread at exact lifecycle points. Production paths use [`NoopHooks`].
/// Hooks must never be called while the manager or control mutex is held.
pub trait ScanHooks: Send + Sync {
    fn after_reserve(&self, _root_ids: &[String]) {}
    fn after_validate(&self, _root_ids: &[String]) {}
    fn remove_claimed(&self, _root_id: &str) {}
    fn before_scan_root(&self, _root_id: &str, _root_index: usize) {}
    fn on_scan_progress(&self, _root_id: &str, _progress: &ScanProgress) {}
    fn before_root_commit(&self, _root_id: &str, _root_index: usize) {}
    fn after_commit_begin(&self, _root_id: &str, _root_index: usize) {}
    fn after_db_commit(&self, _root_id: &str, _root_index: usize) {}
    fn after_commit_finish(&self, _root_id: &str, _root_index: usize) {}
}

pub struct NoopHooks;

impl ScanHooks for NoopHooks {}

/// Event sink abstraction so the scan job can run both against a real Tauri
/// app (emitting `scan:state` / `scan:progress`) and in deterministic unit
/// tests without constructing an `AppHandle`.
pub trait ScanEventSink {
    fn emit_state(&self, info: &ScanInfo);
    fn emit_progress(&self, event: &ScanProgressEvent);
}

impl ScanEventSink for AppHandle {
    fn emit_state(&self, info: &ScanInfo) {
        crate::scan::emit_state(self, info);
    }

    fn emit_progress(&self, event: &ScanProgressEvent) {
        crate::scan::emit_progress(self, event);
    }
}

/// Reserve the target roots, validate them against the DB, activate the scan
/// and persist the queued task. The reservation blocks `remove_root` for all
/// requested roots from before validation until the active scan is cleared.
pub fn begin_scan(
    db: &Db,
    manager: &ScanManager,
    root_ids: Option<Vec<String>>,
    mode: Option<ScanMode>,
    now_ms: i64,
) -> ApiResult<ScanInfo> {
    begin_scan_with_hooks(db, manager, root_ids, mode, now_ms, &NoopHooks)
}

fn begin_scan_with_hooks(
    db: &Db,
    manager: &ScanManager,
    root_ids: Option<Vec<String>>,
    mode: Option<ScanMode>,
    now_ms: i64,
    hooks: &dyn ScanHooks,
) -> ApiResult<ScanInfo> {
    let ids: Vec<String> = match root_ids {
        None => db.list_roots()?.into_iter().map(|root| root.id).collect(),
        Some(ids) => {
            let mut cleaned = Vec::new();
            for raw in ids {
                let id = raw.trim().to_string();
                if id.is_empty() {
                    return Err(ApiError::validation("rootIds must not contain empty ids"));
                }
                if !cleaned.contains(&id) {
                    cleaned.push(id);
                }
            }
            if cleaned.is_empty() {
                return Err(ApiError::validation("rootIds must not be empty"));
            }
            cleaned
        }
    };
    if ids.is_empty() {
        return Err(ApiError::validation("no library roots configured"));
    }

    // Reserve before validation: a concurrent remove_root cannot delete a root
    // between the existence check and scan activation.
    let reservation = manager.reserve_scan(&ids)?;
    hooks.after_reserve(reservation.root_ids());
    let ids = reservation.root_ids().to_vec();
    for id in &ids {
        if db.get_root(id)?.is_none() {
            return Err(ApiError::not_found(format!("library root not found: {id}")));
        }
    }
    hooks.after_validate(&ids);

    let info = ScanInfo {
        id: Uuid::new_v4().to_string(),
        root_ids: ids,
        mode: mode.unwrap_or(ScanMode::Incremental),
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
    };
    reservation.activate(info.clone())?;
    if let Err(err) = db.upsert_scan_task(&info, now_ms) {
        manager.clear(&info.id);
        return Err(err);
    }
    Ok(info)
}

/// Guarded root removal: claims the root in the manager state before running
/// the DB transaction, so it can neither bypass an active scan nor race with
/// an in-flight `scan_start`.
pub fn remove_root_guarded(db: &Db, manager: &ScanManager, root_id: &str) -> ApiResult<()> {
    remove_root_guarded_with_hooks(db, manager, root_id, &NoopHooks)
}

fn remove_root_guarded_with_hooks(
    db: &Db,
    manager: &ScanManager,
    root_id: &str,
    hooks: &dyn ScanHooks,
) -> ApiResult<()> {
    let root_id = root_id.trim();
    if root_id.is_empty() {
        return Err(ApiError::validation("rootId must not be empty"));
    }
    let _guard = manager.try_claim_remove(root_id)?;
    hooks.remove_claimed(root_id);
    db.remove_root(root_id)
}

fn persist_task(db: &Db, info: &ScanInfo, scan_id: &str) {
    if let Err(err) = db.upsert_scan_task(info, now_ms()) {
        tracing::warn!(scan_id, error = %err, "failed to persist scan task state");
    }
}

fn publish_state<S: ScanEventSink + ?Sized>(
    sink: &S,
    db: &Db,
    manager: &ScanManager,
    info: &ScanInfo,
) {
    let snapshot = info.clone();
    manager.update_info(&info.id, |current| *current = snapshot);
    persist_task(db, info, &info.id);
    sink.emit_state(info);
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

fn apply_result<S: ScanEventSink + ?Sized>(
    sink: &S,
    db: &Db,
    manager: &ScanManager,
    info: &mut ScanInfo,
    result: ScanRootResult,
) {
    accumulate(info, &result);
    info.root_results.push(result);
    info.current_path_hint = None;
    publish_state(sink, db, manager, info);
}

/// Start the background scan job. The closure runs on a blocking worker so it
/// never blocks Tauri's main thread or async workers.
pub fn spawn_scan_job(app: AppHandle, db: Arc<Db>, manager: Arc<ScanManager>, info: ScanInfo) {
    tauri::async_runtime::spawn_blocking(move || {
        run_scan_job_with_sink(&db, &manager, info, &app, &NoopHooks);
    });
}

fn run_scan_job_with_sink<S: ScanEventSink + ?Sized>(
    db: &Db,
    manager: &ScanManager,
    mut info: ScanInfo,
    sink: &S,
    hooks: &dyn ScanHooks,
) {
    let scan_id = info.id.clone();
    let root_count = info.root_ids.len();
    let root_count_u32 = root_count as u32;

    info.status = ScanStatus::Running;
    info.phase = Some(ScanPhase::Traverse);
    info.started_at = Some(now_ms());
    publish_state(sink, db, manager, &info);

    let Some(control) = manager.control_for(&scan_id) else {
        return;
    };

    let mut cancelled = false;
    let roots = info.root_ids.clone();

    for (index, root_id) in roots.iter().enumerate() {
        hooks.before_scan_root(root_id, index);
        if control.cancel_requested() {
            cancelled = true;
            break;
        }
        let root: LibraryRoot = match db.get_root(root_id) {
            Ok(Some(root)) => root,
            Ok(None) => {
                apply_result(
                    sink,
                    db,
                    manager,
                    &mut info,
                    failed_result(root_id, "library root not found"),
                );
                continue;
            }
            Err(err) => {
                apply_result(
                    sink,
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
                    sink,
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
            &|| control.cancel_requested(),
            &|progress: &ScanProgress| {
                hooks.on_scan_progress(root_id, progress);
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
                sink.emit_progress(&ScanProgressEvent {
                    scan_id: scan_id.clone(),
                    status: ScanStatus::Running,
                    phase: Some(phase),
                    root_id: Some(root_id.clone()),
                    root_index,
                    root_count: root_count_u32,
                    discovered,
                    processed,
                    current_path_hint: current_path,
                    at_unix_ms: now,
                });
            },
        );

        if outcome.status != ScanRootStatus::Cancelled {
            hooks.before_root_commit(root_id, index);
            if control.try_begin_commit(index, root_count) {
                hooks.after_commit_begin(root_id, index);
                let applied = db.apply_root_scan_outcome(&outcome, Some(&scan_id), now_ms());
                hooks.after_db_commit(root_id, index);
                let (status, error_message, errors, missing_marked, added, updated, moved) =
                    match applied {
                        Ok(changed_missing) => (
                            outcome.status,
                            outcome.error_message.clone(),
                            outcome.errors,
                            changed_missing,
                            outcome.added,
                            outcome.updated,
                            outcome.moved,
                        ),
                        Err(err) => (
                            ScanRootStatus::Failed,
                            Some(err.message),
                            outcome.errors.saturating_add(1),
                            0,
                            0,
                            0,
                            0,
                        ),
                    };
                let deferred_cancel = control.finish_commit(index, root_count);
                hooks.after_commit_finish(root_id, index);
                let result = ScanRootResult {
                    root_id: root_id.clone(),
                    status,
                    discovered: outcome.discovered,
                    processed: outcome.processed,
                    added,
                    updated,
                    moved,
                    missing_marked,
                    skipped: outcome.skipped,
                    errors,
                    error_message,
                };
                apply_result(sink, db, manager, &mut info, result);
                // A cancel accepted while the commit was in progress applies to
                // the roots that would have followed this committed root.
                if deferred_cancel {
                    cancelled = true;
                    break;
                }
                continue;
            }
            // Cancellation won the commit-boundary race: downgrade the outcome
            // to Cancelled so nothing from the scan is persisted or marked
            // missing.
        }

        outcome.status = ScanRootStatus::Cancelled;
        outcome.error_message = Some("cancelled".into());
        outcome.tracks.clear();
        outcome.missing_track_ids.clear();
        outcome.missing_marked = 0;
        let (status, error_message, errors, missing_marked) =
            match db.apply_root_scan_outcome(&outcome, Some(&scan_id), now_ms()) {
                Ok(changed_missing) => (
                    ScanRootStatus::Cancelled,
                    outcome.error_message.clone(),
                    outcome.errors,
                    changed_missing,
                ),
                Err(err) => (
                    ScanRootStatus::Failed,
                    Some(err.message),
                    outcome.errors.saturating_add(1),
                    0,
                ),
            };
        let result = ScanRootResult {
            root_id: root_id.clone(),
            status,
            discovered: outcome.discovered,
            processed: outcome.processed,
            added: 0,
            updated: 0,
            moved: 0,
            missing_marked,
            skipped: outcome.skipped,
            errors,
            error_message,
        };
        apply_result(sink, db, manager, &mut info, result);
        cancelled = true;
        break;
    }

    control.finish_scan();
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
    // Keep the active snapshot consistent with the terminal info while the
    // final state is persisted and before the manager entry is cleared.
    manager.update_info(&scan_id, |current| *current = info.clone());
    persist_task(db, &info, &scan_id);
    manager.clear(&scan_id);
    sink.emit_state(&info);
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyrion_core::{
        LibraryRootScanStatus, ScanInfo, ScanMode, ScanRootStatus, ScanStatus, TrackAvailability,
    };
    use std::collections::HashMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    #[derive(Default)]
    struct TestSink {
        states: Mutex<Vec<ScanInfo>>,
        progress: Mutex<Vec<ScanProgressEvent>>,
    }

    impl TestSink {
        fn states(&self) -> Vec<ScanInfo> {
            self.states.lock().unwrap().clone()
        }

        fn final_state(&self) -> ScanInfo {
            self.states
                .lock()
                .unwrap()
                .last()
                .expect("at least one scan:state event")
                .clone()
        }

        fn progress_count(&self) -> usize {
            self.progress.lock().unwrap().len()
        }
    }

    impl ScanEventSink for TestSink {
        fn emit_state(&self, info: &ScanInfo) {
            self.states.lock().unwrap().push(info.clone());
        }

        fn emit_progress(&self, event: &ScanProgressEvent) {
            self.progress.lock().unwrap().push(event.clone());
        }
    }

    #[derive(Default)]
    struct GateState {
        entered: bool,
        released: bool,
    }

    /// Deterministic barrier for one hook point: the scan thread announces it
    /// entered the point, then blocks until the test thread calls `release`.
    struct Gate {
        state: Mutex<GateState>,
        entered_cv: Condvar,
        released_cv: Condvar,
    }

    impl Gate {
        fn new() -> Self {
            Self {
                state: Mutex::new(GateState::default()),
                entered_cv: Condvar::new(),
                released_cv: Condvar::new(),
            }
        }

        fn enter_and_wait(&self) {
            let mut state = self.state.lock().unwrap();
            state.entered = true;
            self.entered_cv.notify_all();
            while !state.released {
                state = self.released_cv.wait(state).unwrap();
            }
        }

        fn wait_entered(&self) {
            let mut state = self.state.lock().unwrap();
            while !state.entered {
                state = self.entered_cv.wait(state).unwrap();
            }
        }

        fn release(&self) {
            let mut state = self.state.lock().unwrap();
            state.released = true;
            self.released_cv.notify_all();
        }
    }

    struct GateHooks {
        gates: HashMap<String, Gate>,
    }

    impl GateHooks {
        fn new(points: &[&str]) -> Self {
            let mut gates = HashMap::new();
            for point in points {
                gates.insert((*point).to_string(), Gate::new());
            }
            Self { gates }
        }

        fn hit(&self, point: &str, index: Option<usize>) {
            if let Some(index) = index {
                let indexed = format!("{point}:{index}");
                if let Some(gate) = self.gates.get(&indexed) {
                    gate.enter_and_wait();
                    return;
                }
            }
            if let Some(gate) = self.gates.get(point) {
                gate.enter_and_wait();
            }
        }

        fn wait_entered(&self, point: &str) {
            self.gates
                .get(point)
                .unwrap_or_else(|| panic!("gate not armed: {point}"))
                .wait_entered();
        }

        fn release(&self, point: &str) {
            self.gates
                .get(point)
                .unwrap_or_else(|| panic!("gate not armed: {point}"))
                .release();
        }
    }

    impl ScanHooks for GateHooks {
        fn after_reserve(&self, _root_ids: &[String]) {
            self.hit("after_reserve", None);
        }

        fn after_validate(&self, _root_ids: &[String]) {
            self.hit("after_validate", None);
        }

        fn remove_claimed(&self, _root_id: &str) {
            self.hit("remove_claimed", None);
        }

        fn before_scan_root(&self, _root_id: &str, root_index: usize) {
            self.hit("before_scan_root", Some(root_index));
        }

        fn on_scan_progress(&self, _root_id: &str, _progress: &ScanProgress) {
            self.hit("on_scan_progress", None);
        }

        fn before_root_commit(&self, _root_id: &str, root_index: usize) {
            self.hit("before_root_commit", Some(root_index));
        }

        fn after_commit_begin(&self, _root_id: &str, root_index: usize) {
            self.hit("after_commit_begin", Some(root_index));
        }

        fn after_db_commit(&self, _root_id: &str, root_index: usize) {
            self.hit("after_db_commit", Some(root_index));
        }

        fn after_commit_finish(&self, _root_id: &str, root_index: usize) {
            self.hit("after_commit_finish", Some(root_index));
        }
    }

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lyrion-scan-host-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Minimal 16-bit mono PCM WAV understood by the local metadata probe.
    fn write_wav(path: &Path) {
        let samples: Vec<i16> = (0..800)
            .map(|i| ((i as f32 * 0.1).sin() * 4000.0) as i16)
            .collect();
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes());
        bytes.extend_from_slice(&8000u32.to_le_bytes());
        bytes.extend_from_slice(&16000u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&16u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for sample in samples {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
        fs::write(path, bytes).unwrap();
    }

    fn add_temp_root(db: &Db, dir: &Path) -> lyrion_core::LibraryRoot {
        db.add_root(&dir.to_string_lossy(), 100).unwrap()
    }

    fn run_job_sync(db: &Db, manager: &ScanManager, info: ScanInfo) -> ScanInfo {
        let sink = TestSink::default();
        run_scan_job_with_sink(db, manager, info, &sink, &NoopHooks);
        sink.final_state()
    }

    fn seed_scan(db: &Db, manager: &ScanManager, root_ids: &[String]) -> ScanInfo {
        let info = begin_scan(db, manager, Some(root_ids.to_vec()), None, 100).unwrap();
        let final_info = run_job_sync(db, manager, info);
        assert_eq!(final_info.status, ScanStatus::Completed);
        final_info
    }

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
            .control_for("scan-1")
            .expect("scan control")
            .cancel_requested());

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
            validate_root_path(&file.to_string_lossy())
                .unwrap_err()
                .code,
            ApiErrorCode::Validation
        );

        let missing = base.join("does-not-exist");
        assert_eq!(
            validate_root_path(&missing.to_string_lossy())
                .unwrap_err()
                .code,
            ApiErrorCode::NotFound
        );

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn control_cancel_boundaries_are_explicit() {
        let pre = ScanControl::new();
        pre.request_cancel().unwrap();
        assert!(!pre.try_begin_commit(0, 2));

        let during = ScanControl::new();
        assert!(during.try_begin_commit(0, 2));
        during.request_cancel().unwrap();
        // Non-final commit: cancellation is deferred until the commit finishes.
        assert!(during.finish_commit(0, 2));

        let last = ScanControl::new();
        assert!(last.try_begin_commit(1, 2));
        assert_eq!(
            last.request_cancel().unwrap_err().code,
            ApiErrorCode::Conflict
        );
        assert!(!last.finish_commit(1, 2));
        assert_eq!(
            last.request_cancel().unwrap_err().code,
            ApiErrorCode::Conflict
        );
        last.finish_scan();
        assert_eq!(
            last.request_cancel().unwrap_err().code,
            ApiErrorCode::Conflict
        );
    }

    #[test]
    fn cancel_before_commit_persists_nothing_and_never_marks_missing() {
        let dir = temp_root("cancel-before-commit");
        write_wav(&dir.join("keep.wav"));
        write_wav(&dir.join("gone.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let first = seed_scan(&db, &manager, std::slice::from_ref(&root.id));
        assert_eq!(first.added, 2);
        let first_complete = db
            .get_root(&root.id)
            .unwrap()
            .unwrap()
            .last_complete_scan_at;
        assert!(first_complete.is_some());
        fs::remove_file(dir.join("gone.wav")).unwrap();

        let info = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 200).unwrap();
        let scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["before_root_commit:0"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("before_root_commit:0");
        manager.request_cancel(&scan_id).unwrap();
        hooks.release("before_root_commit:0");
        handle.join().unwrap();

        let final_info = sink.final_state();
        assert!(sink.states().len() >= 3);
        assert_eq!(final_info.status, ScanStatus::Cancelled);
        assert_eq!(final_info.root_results.len(), 1);
        let result = &final_info.root_results[0];
        assert_eq!(result.status, ScanRootStatus::Cancelled);
        assert_eq!(result.missing_marked, 0);
        assert_eq!(result.error_message.as_deref(), Some("cancelled"));

        let root_after = db.get_root(&root.id).unwrap().unwrap();
        assert_eq!(
            root_after.last_scan_status,
            LibraryRootScanStatus::Cancelled
        );
        assert_eq!(root_after.last_complete_scan_at, first_complete);
        let tracks = db.list_tracks_for_scan(&root.id).unwrap();
        assert_eq!(tracks.len(), 2);
        assert!(tracks
            .iter()
            .all(|t| t.availability == TrackAvailability::Playable));
        let task = db.get_scan_task(&scan_id).unwrap().unwrap();
        assert_eq!(task.status, ScanStatus::Cancelled);
        assert!(manager.active_snapshot().is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_during_non_final_root_commit_commits_that_root_and_skips_remaining() {
        let dir_a = temp_root("commit-a");
        let dir_b = temp_root("commit-b");
        write_wav(&dir_a.join("a.wav"));
        write_wav(&dir_b.join("b.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root_a = add_temp_root(&db, &dir_a);
        let root_b = add_temp_root(&db, &dir_b);
        let manager = Arc::new(ScanManager::new());
        let info = begin_scan(
            &db,
            &manager,
            Some(vec![root_a.id.clone(), root_b.id.clone()]),
            None,
            100,
        )
        .unwrap();
        let scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["after_commit_begin:0"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("after_commit_begin:0");
        manager
            .request_cancel(&scan_id)
            .expect("deferred cancel accepted during non-final root commit");
        hooks.release("after_commit_begin:0");
        handle.join().unwrap();

        let final_info = sink.final_state();
        assert_eq!(final_info.status, ScanStatus::Cancelled);
        assert_eq!(final_info.root_results.len(), 1);
        assert_eq!(final_info.root_results[0].status, ScanRootStatus::Completed);
        assert_eq!(final_info.root_results[0].added, 1);
        assert_eq!(final_info.root_results[0].missing_marked, 0);

        let roots = db.list_roots().unwrap();
        let root_a_after = roots.iter().find(|r| r.id == root_a.id).unwrap();
        let root_b_after = roots.iter().find(|r| r.id == root_b.id).unwrap();
        assert_eq!(
            root_a_after.last_scan_status,
            LibraryRootScanStatus::Completed
        );
        assert_eq!(root_a_after.track_count, 1);
        assert_eq!(root_b_after.last_scan_status, LibraryRootScanStatus::Never);
        assert_eq!(root_b_after.track_count, 0);
        assert_eq!(db.list_tracks_for_scan(&root_a.id).unwrap().len(), 1);
        assert_eq!(db.list_tracks_for_scan(&root_b.id).unwrap().len(), 0);
        assert_eq!(
            db.get_scan_task(&scan_id).unwrap().unwrap().status,
            ScanStatus::Cancelled
        );
        assert!(manager.active_snapshot().is_none());
        let _ = fs::remove_dir_all(dir_a);
        let _ = fs::remove_dir_all(dir_b);
    }

    #[test]
    fn cancel_during_final_root_commit_is_rejected_and_scan_completes() {
        let dir = temp_root("commit-final");
        write_wav(&dir.join("a.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let info = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap();
        let scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["after_commit_begin:0"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("after_commit_begin:0");
        let err = manager.request_cancel(&scan_id).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        hooks.release("after_commit_begin:0");
        handle.join().unwrap();

        let final_info = sink.final_state();
        assert_eq!(final_info.status, ScanStatus::Completed);
        assert_eq!(final_info.root_results.len(), 1);
        assert_eq!(final_info.root_results[0].status, ScanRootStatus::Completed);
        assert_eq!(final_info.root_results[0].missing_marked, 0);
        let root_after = db.get_root(&root.id).unwrap().unwrap();
        assert_eq!(
            root_after.last_scan_status,
            LibraryRootScanStatus::Completed
        );
        assert_eq!(root_after.track_count, 1);
        assert_eq!(
            db.get_scan_task(&scan_id).unwrap().unwrap().status,
            ScanStatus::Completed
        );
        assert!(manager.active_snapshot().is_none());
        assert_eq!(
            manager.request_cancel(&scan_id).unwrap_err().code,
            ApiErrorCode::NotFound
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_after_commit_finished_is_rejected_while_scan_is_finalizing() {
        let dir = temp_root("commit-post");
        write_wav(&dir.join("a.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let info = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap();
        let scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["after_commit_finish:0"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("after_commit_finish:0");
        let err = manager.request_cancel(&scan_id).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        hooks.release("after_commit_finish:0");
        handle.join().unwrap();

        let final_info = sink.final_state();
        assert_eq!(final_info.status, ScanStatus::Completed);
        assert_eq!(final_info.root_results[0].status, ScanRootStatus::Completed);
        assert_eq!(db.list_tracks_for_scan(&root.id).unwrap().len(), 1);
        assert_eq!(
            db.get_scan_task(&scan_id).unwrap().unwrap().status,
            ScanStatus::Completed
        );
        assert!(manager.active_snapshot().is_none());
        assert_eq!(
            manager.request_cancel(&scan_id).unwrap_err().code,
            ApiErrorCode::NotFound
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cancel_after_first_root_commit_finished_skips_remaining_roots() {
        let dir_a = temp_root("post-a");
        let dir_b = temp_root("post-b");
        write_wav(&dir_a.join("a.wav"));
        write_wav(&dir_b.join("b.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root_a = add_temp_root(&db, &dir_a);
        let root_b = add_temp_root(&db, &dir_b);
        let manager = Arc::new(ScanManager::new());
        let info = begin_scan(
            &db,
            &manager,
            Some(vec![root_a.id.clone(), root_b.id.clone()]),
            None,
            100,
        )
        .unwrap();
        let scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["after_commit_finish:0"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("after_commit_finish:0");
        manager.request_cancel(&scan_id).unwrap();
        hooks.release("after_commit_finish:0");
        handle.join().unwrap();

        let final_info = sink.final_state();
        assert_eq!(final_info.status, ScanStatus::Cancelled);
        assert_eq!(final_info.root_results.len(), 1);
        assert_eq!(final_info.root_results[0].status, ScanRootStatus::Completed);
        let roots = db.list_roots().unwrap();
        let root_a_after = roots.iter().find(|r| r.id == root_a.id).unwrap();
        let root_b_after = roots.iter().find(|r| r.id == root_b.id).unwrap();
        assert_eq!(
            root_a_after.last_scan_status,
            LibraryRootScanStatus::Completed
        );
        assert_eq!(root_a_after.track_count, 1);
        assert_eq!(root_b_after.last_scan_status, LibraryRootScanStatus::Never);
        assert_eq!(root_b_after.track_count, 0);
        assert_eq!(
            db.get_scan_task(&scan_id).unwrap().unwrap().status,
            ScanStatus::Cancelled
        );
        assert!(manager.active_snapshot().is_none());
        let _ = fs::remove_dir_all(dir_a);
        let _ = fs::remove_dir_all(dir_b);
    }

    #[test]
    fn cancel_mid_multi_root_scan_marks_cancelled_root_without_missing_and_leaves_second_root_untouched(
    ) {
        let dir_a = temp_root("mid-a");
        let dir_b = temp_root("mid-b");
        write_wav(&dir_a.join("keep.wav"));
        write_wav(&dir_a.join("gone.wav"));
        write_wav(&dir_b.join("b.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root_a = add_temp_root(&db, &dir_a);
        let root_b = add_temp_root(&db, &dir_b);
        let manager = Arc::new(ScanManager::new());
        let first = seed_scan(&db, &manager, &[root_a.id.clone(), root_b.id.clone()]);
        assert_eq!(first.added, 3);
        fs::remove_file(dir_a.join("gone.wav")).unwrap();
        let root_b_before = db.get_root(&root_b.id).unwrap().unwrap();

        let info = begin_scan(
            &db,
            &manager,
            Some(vec![root_a.id.clone(), root_b.id.clone()]),
            Some(ScanMode::Full),
            200,
        )
        .unwrap();
        let scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["on_scan_progress"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("on_scan_progress");
        manager.request_cancel(&scan_id).unwrap();
        hooks.release("on_scan_progress");
        handle.join().unwrap();

        let final_info = sink.final_state();
        assert!(sink.progress_count() > 0);
        assert_eq!(final_info.status, ScanStatus::Cancelled);
        assert_eq!(final_info.root_results.len(), 1);
        assert_eq!(final_info.root_results[0].root_id, root_a.id);
        assert_eq!(final_info.root_results[0].status, ScanRootStatus::Cancelled);
        assert_eq!(final_info.root_results[0].missing_marked, 0);

        let root_a_after = db.get_root(&root_a.id).unwrap().unwrap();
        assert_eq!(
            root_a_after.last_scan_status,
            LibraryRootScanStatus::Cancelled
        );
        let root_a_tracks = db.list_tracks_for_scan(&root_a.id).unwrap();
        assert_eq!(root_a_tracks.len(), 2);
        assert!(root_a_tracks
            .iter()
            .all(|t| t.availability == TrackAvailability::Playable));

        let root_b_after = db.get_root(&root_b.id).unwrap().unwrap();
        assert_eq!(
            root_b_after.last_scan_status,
            LibraryRootScanStatus::Completed
        );
        assert_eq!(root_b_after.last_scan_id, root_b_before.last_scan_id);
        assert_eq!(root_b_after.track_count, 1);
        assert_eq!(
            db.get_scan_task(&scan_id).unwrap().unwrap().status,
            ScanStatus::Cancelled
        );
        assert!(manager.active_snapshot().is_none());
        let _ = fs::remove_dir_all(dir_a);
        let _ = fs::remove_dir_all(dir_b);
    }

    #[test]
    fn cancelled_scan_releases_manager_and_restart_succeeds() {
        let dir = temp_root("restart");
        write_wav(&dir.join("a.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let info = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap();
        let first_scan_id = info.id.clone();
        let sink = Arc::new(TestSink::default());
        let hooks = Arc::new(GateHooks::new(&["before_root_commit:0"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let sink = Arc::clone(&sink);
            let hooks = Arc::clone(&hooks);
            std::thread::spawn(move || {
                run_scan_job_with_sink(&db, &manager, info, &*sink, &*hooks);
            })
        };
        hooks.wait_entered("before_root_commit:0");
        manager.request_cancel(&first_scan_id).unwrap();
        hooks.release("before_root_commit:0");
        handle.join().unwrap();
        assert_eq!(sink.final_state().status, ScanStatus::Cancelled);
        assert!(manager.active_snapshot().is_none());
        assert!(db.list_tracks_for_scan(&root.id).unwrap().is_empty());
        assert_eq!(
            db.get_root(&root.id).unwrap().unwrap().last_scan_status,
            LibraryRootScanStatus::Cancelled
        );

        let info2 = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 200).unwrap();
        assert_ne!(info2.id, first_scan_id);
        let final2 = run_job_sync(&db, &manager, info2);
        assert_eq!(final2.status, ScanStatus::Completed);
        assert_eq!(final2.added, 1);
        assert_eq!(db.list_tracks_for_scan(&root.id).unwrap().len(), 1);
        assert_eq!(
            db.get_root(&root.id).unwrap().unwrap().last_scan_status,
            LibraryRootScanStatus::Completed
        );
        assert!(manager.active_snapshot().is_none());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn repeated_completed_scan_reports_only_newly_marked_missing_tracks() {
        let dir = temp_root("missing-count");
        write_wav(&dir.join("keep.wav"));
        write_wav(&dir.join("gone.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let first = seed_scan(&db, &manager, std::slice::from_ref(&root.id));
        assert_eq!(first.added, 2);
        fs::remove_file(dir.join("gone.wav")).unwrap();

        let info = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 200).unwrap();
        let second = run_job_sync(&db, &manager, info);
        assert_eq!(second.status, ScanStatus::Completed);
        assert_eq!(second.root_results[0].status, ScanRootStatus::Completed);
        assert_eq!(second.root_results[0].missing_marked, 1);

        let info = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 300).unwrap();
        let third = run_job_sync(&db, &manager, info);
        assert_eq!(third.status, ScanStatus::Completed);
        assert_eq!(third.root_results[0].missing_marked, 0);
        let tracks = db.list_tracks_for_scan(&root.id).unwrap();
        let missing_count = tracks
            .iter()
            .filter(|t| t.availability == TrackAvailability::Missing)
            .count();
        assert_eq!(missing_count, 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn scan_registration_blocks_remove_root_until_scan_finishes() {
        let dir = temp_root("register-vs-remove");
        write_wav(&dir.join("a.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let hooks = Arc::new(GateHooks::new(&["after_reserve"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let hooks = Arc::clone(&hooks);
            let root_id = root.id.clone();
            std::thread::spawn(move || {
                begin_scan_with_hooks(&db, &manager, Some(vec![root_id]), None, 100, &*hooks)
            })
        };
        hooks.wait_entered("after_reserve");
        // The scan is reserved but not active yet; remove must already fail.
        assert!(manager.active_snapshot().is_none());
        let err = remove_root_guarded(&db, &manager, &root.id).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::ScanInProgress);
        hooks.release("after_reserve");
        let info = handle.join().unwrap().unwrap();
        assert!(db.get_root(&root.id).unwrap().is_some());
        assert!(manager.is_root_active(&root.id));
        // An activated scan also blocks remove.
        let err = remove_root_guarded(&db, &manager, &root.id).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::ScanInProgress);
        // Terminal task update as the job finalizer would do, then clear.
        let mut finished = info.clone();
        finished.status = ScanStatus::Cancelled;
        finished.finished_at = Some(200);
        db.upsert_scan_task(&finished, 200).unwrap();
        manager.clear(&info.id);
        remove_root_guarded(&db, &manager, &root.id).unwrap();
        assert!(db.get_root(&root.id).unwrap().is_none());
        assert!(
            dir.join("a.wav").exists(),
            "removing a root must not delete files on disk"
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn remove_root_claim_blocks_scan_start_until_removal_completes() {
        let dir = temp_root("remove-vs-register");
        write_wav(&dir.join("a.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let hooks = Arc::new(GateHooks::new(&["remove_claimed"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let hooks = Arc::clone(&hooks);
            let root_id = root.id.clone();
            std::thread::spawn(move || {
                remove_root_guarded_with_hooks(&db, &manager, &root_id, &*hooks)
            })
        };
        hooks.wait_entered("remove_claimed");
        let err = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        let err = begin_scan(&db, &manager, None, None, 100).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        let err = remove_root_guarded(&db, &manager, &root.id).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        hooks.release("remove_claimed");
        handle.join().unwrap().unwrap();
        assert!(db.get_root(&root.id).unwrap().is_none());
        let err = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert!(manager.active_snapshot().is_none());
        assert!(!manager.is_root_active(&root.id));
        assert!(dir.join("a.wav").exists());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn concurrent_scan_starts_accept_only_one_registration() {
        let dir = temp_root("concurrent-start");
        write_wav(&dir.join("a.wav"));
        let db = Arc::new(Db::open_in_memory().unwrap());
        let root = add_temp_root(&db, &dir);
        let manager = Arc::new(ScanManager::new());
        let hooks = Arc::new(GateHooks::new(&["after_reserve"]));
        let handle = {
            let db = Arc::clone(&db);
            let manager = Arc::clone(&manager);
            let hooks = Arc::clone(&hooks);
            let root_id = root.id.clone();
            std::thread::spawn(move || {
                begin_scan_with_hooks(&db, &manager, Some(vec![root_id]), None, 100, &*hooks)
            })
        };
        hooks.wait_entered("after_reserve");
        let err = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::ScanInProgress);
        let err = begin_scan(&db, &manager, None, None, 100).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::ScanInProgress);
        hooks.release("after_reserve");
        let info = handle.join().unwrap().unwrap();
        let err = begin_scan(&db, &manager, Some(vec![root.id.clone()]), None, 100).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::ScanInProgress);
        let mut finished = info.clone();
        finished.status = ScanStatus::Cancelled;
        db.upsert_scan_task(&finished, 200).unwrap();
        manager.clear(&info.id);
        let _ = fs::remove_dir_all(dir);
    }
}
