//! Library roots, scan tasks, settings and scan-result persistence.

use lyrion_core::{
    ApiError, ApiResult, LibraryRoot, LibraryRootScanStatus, LibraryRootStatus, RootScanOutcome,
    ScanInfo, ScanMode, ScanPhase, ScanRootResult, ScanRootStatus, ScanStatus, ScanTrackAction,
    ScanTrackRef, ScannedTrack, SettingValues, TrackAvailability,
};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use uuid::Uuid;

use crate::db::Db;
use crate::error::DbError;

fn api<T>(result: Result<T, DbError>) -> ApiResult<T> {
    result.map_err(|e| e.to_api_error())
}

impl Db {
    pub fn list_roots(&self) -> ApiResult<Vec<LibraryRoot>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT r.id, r.path, r.last_scan_id, r.last_scan_status, r.last_complete_scan_at,
                        r.last_scan_error, r.created_at,
                        (SELECT count(*) FROM tracks t WHERE t.library_root_id = r.id)
                 FROM library_roots r
                 ORDER BY r.created_at ASC, r.id ASC",
            )?;
            let rows = stmt.query_map([], root_from_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })())
    }

    pub fn get_root(&self, root_id: &str) -> ApiResult<Option<LibraryRoot>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT r.id, r.path, r.last_scan_id, r.last_scan_status, r.last_complete_scan_at,
                        r.last_scan_error, r.created_at,
                        (SELECT count(*) FROM tracks t WHERE t.library_root_id = r.id)
                 FROM library_roots r WHERE r.id = ?1",
            )?;
            Ok(stmt.query_row([root_id], root_from_row).optional()?)
        })())
    }

    /// Add a local library root. `path` should already be an absolute path;
    /// duplicates and nested roots are rejected with `CONFLICT`.
    pub fn add_root(&self, path: &str, now_ms: i64) -> ApiResult<LibraryRoot> {
        let display = lyrion_core::strip_windows_verbatim(path);
        let key = lyrion_core::path_key(&display);
        if display.trim().is_empty() || key.is_empty() {
            return Err(ApiError::validation("Root path must not be empty"));
        }
        let result = (|| -> Result<LibraryRoot, DbError> {
            let mut conn = self.lock()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let existing: Vec<String> = {
                let mut stmt =
                    tx.prepare("SELECT path_key FROM library_roots WHERE provider_id = 'local'")?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            if existing.iter().any(|k| {
                lyrion_core::path_is_same_or_nested(&key, k)
                    || lyrion_core::path_is_same_or_nested(k, &key)
            }) {
                return Err(DbError::Conflict(
                    "Library root already exists or is nested with another root".into(),
                ));
            }
            let id = Uuid::new_v4().to_string();
            tx.execute(
                "INSERT INTO library_roots(id, provider_id, path, path_key, enabled, last_scan_status, created_at)
                 VALUES (?1, 'local', ?2, ?3, 1, 'never', ?4)",
                params![id, display, key, now_ms],
            )?;
            let root = tx.query_row(
                "SELECT r.id, r.path, r.last_scan_id, r.last_scan_status, r.last_complete_scan_at,
                        r.last_scan_error, r.created_at,
                        (SELECT count(*) FROM tracks t WHERE t.library_root_id = r.id)
                 FROM library_roots r WHERE r.id = ?1",
                [&id],
                root_from_row,
            )?;
            tx.commit()?;
            Ok(root)
        })();
        result.map_err(|e| match e {
            DbError::Sqlite(rusqlite::Error::SqliteFailure(err, _))
                if err.code == rusqlite::ErrorCode::ConstraintViolation =>
            {
                ApiError::conflict("Library root already exists or is nested with another root")
            }
            other => other.to_api_error(),
        })
    }

    /// Remove one library root together with the tracks that belong to it.
    ///
    /// Tracks of this root are deleted first (their associations cascade), then
    /// local albums/artists that are no longer referenced by any remaining track
    /// or album are pruned. Other roots and their records are untouched. Files on
    /// disk are never modified.
    pub fn remove_root(&self, root_id: &str) -> ApiResult<()> {
        api((|| {
            let mut conn = self.lock()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let exists: i64 = tx.query_row(
                "SELECT count(*) FROM library_roots WHERE id = ?1",
                [root_id],
                |r| r.get(0),
            )?;
            if exists == 0 {
                return Err(DbError::NotFound(format!(
                    "library root not found: {root_id}"
                )));
            }
            // Defense in depth: even a direct call that bypasses the scan
            // manager must not delete a root referenced by a persisted
            // queued/running scan task. The manager guard is the primary
            // synchronization boundary; this check closes the DB-only path.
            let active_scan_roots: Vec<String> = {
                let mut stmt = tx.prepare(
                    "SELECT root_ids_json FROM scan_tasks WHERE status IN ('queued', 'running')",
                )?;
                let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            for raw in active_scan_roots {
                let root_ids: Vec<String> = serde_json::from_str(&raw).unwrap_or_default();
                if root_ids.iter().any(|id| id == root_id) {
                    return Err(DbError::ScanInProgress(format!(
                        "cannot remove library root while a scan is active: {root_id}"
                    )));
                }
            }
            tx.execute(
                "DELETE FROM tracks WHERE provider_id = 'local' AND library_root_id = ?1",
                [root_id],
            )?;
            tx.execute(
                "DELETE FROM albums
                 WHERE provider_id = 'local'
                   AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = albums.id)",
                [],
            )?;
            tx.execute(
                "DELETE FROM artists
                 WHERE provider_id = 'local'
                   AND NOT EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = artists.id)
                   AND NOT EXISTS (SELECT 1 FROM album_artists aa WHERE aa.artist_id = artists.id)",
                [],
            )?;
            tx.execute("DELETE FROM library_roots WHERE id = ?1", [root_id])?;
            tx.commit()?;
            Ok(())
        })())
    }

    pub fn list_tracks_for_scan(&self, root_id: &str) -> ApiResult<Vec<ScanTrackRef>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT id, external_id, file_path, availability, file_size_bytes, file_mtime_ms, file_fingerprint
                 FROM tracks
                 WHERE provider_id = 'local' AND library_root_id = ?1",
            )?;
            let rows = stmt.query_map([root_id], |row| {
                let availability_raw: String = row.get(3)?;
                Ok(ScanTrackRef {
                    id: row.get(0)?,
                    external_id: row.get(1)?,
                    file_path: row.get(2)?,
                    availability: TrackAvailability::parse(&availability_raw)
                        .unwrap_or(TrackAvailability::Unsupported),
                    file_size_bytes: row.get(4)?,
                    file_mtime_ms: row.get(5)?,
                    file_fingerprint: row.get(6)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })())
    }

    /// Persist a root's scan outcome atomically.
    ///
    /// Only `Completed` roots apply missing markers; `Failed`/`Cancelled`
    /// outcomes never touch existing availability (DATABASE_SCHEMA §7.2).
    /// Returns the number of existing tracks that were actually transitioned
    /// to `missing` by this transaction.
    pub fn apply_root_scan_outcome(
        &self,
        outcome: &RootScanOutcome,
        scan_id: Option<&str>,
        now_ms: i64,
    ) -> ApiResult<u64> {
        api((|| {
            let mut conn = self.lock()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            let root_exists: i64 = tx.query_row(
                "SELECT count(*) FROM library_roots WHERE id = ?1",
                [&outcome.root_id],
                |r| r.get(0),
            )?;
            if root_exists == 0 {
                return Err(DbError::NotFound(format!(
                    "library root not found: {}",
                    outcome.root_id
                )));
            }

            // Only a fully completed root persists parsed tracks. Cancelled or
            // failed roots must never leave partial results behind.
            if outcome.status == ScanRootStatus::Completed {
                for track in &outcome.tracks {
                    persist_scanned_track(&tx, &outcome.root_id, track, now_ms)?;
                }
            }

            let mut missing_marked = 0u64;
            if outcome.status == ScanRootStatus::Completed {
                for track_id in &outcome.missing_track_ids {
                    let changed = tx.execute(
                        "UPDATE tracks
                         SET availability = 'missing',
                             missing_since = COALESCE(missing_since, ?3),
                             updated_at = ?3
                         WHERE id = ?1 AND library_root_id = ?2 AND provider_id = 'local'
                           AND availability <> 'missing'",
                        params![track_id, outcome.root_id, now_ms],
                    )?;
                    missing_marked += changed as u64;
                }
            }

            let last_complete: Option<i64> = if outcome.status == ScanRootStatus::Completed {
                Some(now_ms)
            } else {
                tx.query_row(
                    "SELECT last_complete_scan_at FROM library_roots WHERE id = ?1",
                    [&outcome.root_id],
                    |r| r.get(0),
                )?
            };
            tx.execute(
                "UPDATE library_roots
                 SET last_scan_id = COALESCE(?2, last_scan_id),
                     last_scan_status = ?3,
                     last_complete_scan_at = ?4,
                     last_scan_error = ?5
                 WHERE id = ?1",
                params![
                    outcome.root_id,
                    scan_id,
                    outcome.status.as_str(),
                    last_complete,
                    outcome.error_message,
                ],
            )?;

            tx.commit()?;
            Ok(missing_marked)
        })())
    }

    pub fn upsert_scan_task(&self, scan: &ScanInfo, now_ms: i64) -> ApiResult<()> {
        api((|| {
            let conn = self.lock()?;
            conn.execute(
                "INSERT INTO scan_tasks(
                    id, provider_id, root_ids_json, mode, status, phase,
                    total_files, processed_files, added_count, updated_count, moved_count,
                    missing_marked_count, skipped_count, error_count, error_message,
                    root_results_json, created_at, started_at, finished_at, updated_at)
                 VALUES (?1, 'local', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?16)
                 ON CONFLICT(id) DO UPDATE SET
                    status = excluded.status,
                    phase = excluded.phase,
                    total_files = excluded.total_files,
                    processed_files = excluded.processed_files,
                    added_count = excluded.added_count,
                    updated_count = excluded.updated_count,
                    moved_count = excluded.moved_count,
                    missing_marked_count = excluded.missing_marked_count,
                    skipped_count = excluded.skipped_count,
                    error_count = excluded.error_count,
                    error_message = excluded.error_message,
                    root_results_json = excluded.root_results_json,
                    started_at = excluded.started_at,
                    finished_at = excluded.finished_at,
                    updated_at = excluded.updated_at",
                params![
                    scan.id,
                    serde_json::to_string(&scan.root_ids).unwrap_or_else(|_| "[]".into()),
                    scan.mode.as_str(),
                    scan.status.as_str(),
                    scan.phase.map(|p| p.as_str()),
                    scan.discovered as i64,
                    scan.processed as i64,
                    scan.added as i64,
                    scan.updated as i64,
                    scan.moved as i64,
                    scan.missing_marked as i64,
                    scan.skipped as i64,
                    scan.errors as i64,
                    scan.error_message,
                    serde_json::to_string(&scan.root_results).unwrap_or_else(|_| "[]".into()),
                    now_ms,
                    scan.started_at,
                    scan.finished_at,
                ],
            )?;
            Ok(())
        })())
    }

    pub fn get_scan_task(&self, scan_id: &str) -> ApiResult<Option<ScanInfo>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT id, root_ids_json, mode, status, phase, total_files, processed_files,
                        added_count, updated_count, moved_count, missing_marked_count,
                        skipped_count, error_count, error_message, root_results_json,
                        started_at, finished_at
                 FROM scan_tasks WHERE id = ?1",
            )?;
            Ok(stmt.query_row([scan_id], scan_info_from_row).optional()?)
        })())
    }

    pub fn latest_scan_task(&self) -> ApiResult<Option<ScanInfo>> {
        api((|| {
            let conn = self.lock()?;
            let mut stmt = conn.prepare(
                "SELECT id, root_ids_json, mode, status, phase, total_files, processed_files,
                        added_count, updated_count, moved_count, missing_marked_count,
                        skipped_count, error_count, error_message, root_results_json,
                        started_at, finished_at
                 FROM scan_tasks ORDER BY created_at DESC, id DESC LIMIT 1",
            )?;
            Ok(stmt.query_row([], scan_info_from_row).optional()?)
        })())
    }

    /// Converge scan state left behind by an unclean shutdown.
    ///
    /// Any persisted `queued`/`running` scan task becomes `failed`, and any root
    /// still marked `running` becomes `failed`. Returns the number of scan tasks
    /// updated.
    pub fn recover_interrupted_scans(&self, now_ms: i64) -> ApiResult<u64> {
        api((|| {
            let mut conn = self.lock()?;
            let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute(
                "UPDATE library_roots
                 SET last_scan_status = 'failed',
                     last_scan_error = COALESCE(last_scan_error, 'scan interrupted by application exit')
                 WHERE last_scan_status = 'running'",
                [],
            )?;
            let changed = tx.execute(
                "UPDATE scan_tasks
                 SET status = 'failed',
                     error_message = COALESCE(error_message, 'scan interrupted by application exit'),
                     finished_at = COALESCE(finished_at, ?1),
                     updated_at = ?1
                 WHERE status IN ('queued', 'running')",
                [now_ms],
            )?;
            tx.commit()?;
            Ok(changed as u64)
        })())
    }

    pub fn load_settings(&self) -> ApiResult<SettingValues> {
        api((|| {
            let conn = self.lock()?;
            let raw: Option<String> = conn
                .query_row(
                    "SELECT value_json FROM app_settings WHERE key = 'settings.v1'",
                    [],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(raw) = raw else {
                return Ok(SettingValues::default());
            };
            Ok(serde_json::from_str(&raw).unwrap_or_default())
        })())
    }

    pub fn save_settings(&self, settings: &SettingValues, now_ms: i64) -> ApiResult<()> {
        api((|| {
            let conn = self.lock()?;
            let raw = serde_json::to_string(settings).unwrap_or_else(|_| "{}".into());
            conn.execute(
                "INSERT INTO app_settings(key, value_json, updated_at) VALUES('settings.v1', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value_json = excluded.value_json, updated_at = excluded.updated_at",
                params![raw, now_ms],
            )?;
            Ok(())
        })())
    }
}

fn root_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<LibraryRoot> {
    let status_raw: String = row.get(3)?;
    Ok(LibraryRoot {
        id: row.get(0)?,
        path: row.get(1)?,
        display_name: lyrion_core::display_name_from_path(&row.get::<_, String>(1)?),
        track_count: row.get(7)?,
        status: LibraryRootStatus::Ok,
        last_scan_id: row.get(2)?,
        last_scan_status: LibraryRootScanStatus::parse(&status_raw)
            .unwrap_or(LibraryRootScanStatus::Never),
        last_complete_scan_at: row.get(4)?,
        last_scan_error: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn scan_info_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ScanInfo> {
    let root_ids_raw: String = row.get(1)?;
    let mode_raw: String = row.get(2)?;
    let status_raw: String = row.get(3)?;
    let phase_raw: Option<String> = row.get(4)?;
    let results_raw: String = row.get(14)?;
    Ok(ScanInfo {
        id: row.get(0)?,
        root_ids: serde_json::from_str(&root_ids_raw).unwrap_or_default(),
        mode: ScanMode::parse(&mode_raw).unwrap_or(ScanMode::Incremental),
        status: ScanStatus::parse(&status_raw).unwrap_or(ScanStatus::Failed),
        phase: phase_raw.as_deref().and_then(|p| match p {
            "traverse" => Some(ScanPhase::Traverse),
            "parse" => Some(ScanPhase::Parse),
            "persist" => Some(ScanPhase::Persist),
            "finalize" => Some(ScanPhase::Finalize),
            _ => None,
        }),
        started_at: row.get(15)?,
        finished_at: row.get(16)?,
        discovered: row.get::<_, i64>(5)? as u64,
        processed: row.get::<_, i64>(6)? as u64,
        added: row.get::<_, i64>(7)? as u64,
        updated: row.get::<_, i64>(8)? as u64,
        moved: row.get::<_, i64>(9)? as u64,
        missing_marked: row.get::<_, i64>(10)? as u64,
        skipped: row.get::<_, i64>(11)? as u64,
        errors: row.get::<_, i64>(12)? as u64,
        error_message: row.get(13)?,
        current_path_hint: None,
        root_results: serde_json::from_str::<Vec<ScanRootResult>>(&results_raw).unwrap_or_default(),
    })
}

fn upsert_album(
    tx: &rusqlite::Transaction<'_>,
    title: &str,
    album_artist: &str,
    year: Option<i64>,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let artist_display = if album_artist.trim().is_empty() {
        "Unknown Artist"
    } else {
        album_artist.trim()
    };
    let ext = format!(
        "{}|{}",
        lyrion_core::normalize_lower(artist_display),
        lyrion_core::normalize_lower(title)
    );
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM albums WHERE provider_id = 'local' AND external_id = ?1",
            [&ext],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        tx.execute(
            "UPDATE albums SET title = ?2, sort_title = ?3, artist_display = ?4,
                year = COALESCE(?5, year), updated_at = ?6
             WHERE id = ?1",
            params![
                id,
                title,
                lyrion_core::sort_title(title),
                artist_display,
                year,
                now_ms
            ],
        )?;
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO albums(id, provider_id, external_id, title, sort_title, artist_display, year, created_at, updated_at)
         VALUES (?1, 'local', ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
        params![id, ext, title, lyrion_core::sort_title(title), artist_display, year, now_ms],
    )?;
    Ok(id)
}

fn upsert_artist(
    tx: &rusqlite::Transaction<'_>,
    name: &str,
    now_ms: i64,
) -> rusqlite::Result<String> {
    let ext = lyrion_core::normalize_lower(name);
    let existing: Option<String> = tx
        .query_row(
            "SELECT id FROM artists WHERE provider_id = 'local' AND external_id = ?1",
            [&ext],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(id) = existing {
        tx.execute(
            "UPDATE artists SET name = ?2, sort_name = ?3, updated_at = ?4 WHERE id = ?1",
            params![id, name, lyrion_core::sort_title(name), now_ms],
        )?;
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    tx.execute(
        "INSERT INTO artists(id, provider_id, external_id, name, sort_name, created_at, updated_at)
         VALUES (?1, 'local', ?2, ?3, ?4, ?5, ?5)",
        params![id, ext, name, lyrion_core::sort_title(name), now_ms],
    )?;
    Ok(id)
}

fn persist_scanned_track(
    tx: &rusqlite::Transaction<'_>,
    root_id: &str,
    track: &ScannedTrack,
    now_ms: i64,
) -> Result<(), DbError> {
    let album_title = track
        .album_title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let album_id = match album_title {
        Some(title) => Some(upsert_album(
            tx,
            title,
            track.album_artist.as_deref().unwrap_or(""),
            track.year,
            now_ms,
        )?),
        None => None,
    };
    let album_title_for_search = album_title.unwrap_or("");
    let search =
        lyrion_core::search_text(&track.title, &track.artist_display, album_title_for_search);

    let artist_names = if track.artists.is_empty() {
        if track.artist_display.trim().is_empty() {
            vec!["Unknown Artist".to_string()]
        } else {
            vec![track.artist_display.clone()]
        }
    } else {
        track.artists.clone()
    };
    let artist_ids = artist_names
        .iter()
        .map(|name| upsert_artist(tx, name, now_ms))
        .collect::<rusqlite::Result<Vec<_>>>()?;

    match track.action {
        ScanTrackAction::Added => {
            tx.execute(
                "INSERT INTO tracks(
                    id, provider_id, external_id, library_root_id, title, sort_title, artist_display,
                    album_id, search_text, track_no, disc_no, duration_ms, year, genre, format,
                    sample_rate, bit_depth, channels, bitrate_kbps, file_size_bytes, file_mtime_ms,
                    file_path, file_fingerprint, availability, availability_reason,
                    added_at, updated_at, last_scanned_at, missing_since)
                 VALUES (?1, 'local', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14,
                         ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?25, ?25, NULL)",
                params![
                    track.id,
                    track.external_id,
                    root_id,
                    track.title,
                    track.sort_title,
                    track.artist_display,
                    album_id,
                    search,
                    track.track_no,
                    track.disc_no,
                    track.duration_ms,
                    track.year,
                    track.genre,
                    track.format,
                    track.sample_rate,
                    track.bit_depth,
                    track.channels,
                    track.bitrate_kbps,
                    track.file_size_bytes,
                    track.file_mtime_ms,
                    track.file_path,
                    track.file_fingerprint,
                    track.availability.as_str(),
                    track.availability_reason,
                    now_ms,
                ],
            )?;
        }
        ScanTrackAction::Updated | ScanTrackAction::Moved => {
            tx.execute(
                "UPDATE tracks SET
                    external_id = ?2, library_root_id = ?3, title = ?4, sort_title = ?5,
                    artist_display = ?6, album_id = ?7, search_text = ?8, track_no = ?9,
                    disc_no = ?10, duration_ms = ?11, year = ?12, genre = ?13, format = ?14,
                    sample_rate = ?15, bit_depth = ?16, channels = ?17, bitrate_kbps = ?18,
                    file_size_bytes = ?19, file_mtime_ms = ?20, file_path = ?21,
                    file_fingerprint = ?22, availability = ?23, availability_reason = ?24,
                    updated_at = ?25, last_scanned_at = ?25,
                    missing_since = CASE WHEN ?23 = 'playable' THEN NULL ELSE missing_since END
                 WHERE id = ?1 AND provider_id = 'local'",
                params![
                    track.id,
                    track.external_id,
                    root_id,
                    track.title,
                    track.sort_title,
                    track.artist_display,
                    album_id,
                    search,
                    track.track_no,
                    track.disc_no,
                    track.duration_ms,
                    track.year,
                    track.genre,
                    track.format,
                    track.sample_rate,
                    track.bit_depth,
                    track.channels,
                    track.bitrate_kbps,
                    track.file_size_bytes,
                    track.file_mtime_ms,
                    track.file_path,
                    track.file_fingerprint,
                    track.availability.as_str(),
                    track.availability_reason,
                    now_ms,
                ],
            )?;
        }
    }

    // Rebuild artist associations for this track.
    tx.execute(
        "DELETE FROM track_artists WHERE track_id = ?1 AND role = 'artist'",
        [&track.id],
    )?;
    for (position, artist_id) in artist_ids.iter().enumerate() {
        tx.execute(
            "INSERT OR REPLACE INTO track_artists(track_id, artist_id, provider_id, role, position)
             VALUES (?1, ?2, 'local', 'artist', ?3)",
            params![track.id, artist_id, position as i64],
        )?;
    }
    // Album artists: keep association to primary/first artist for local albums.
    if let (Some(album_id), Some(first_artist)) = (&album_id, artist_ids.first()) {
        tx.execute(
            "INSERT OR IGNORE INTO album_artists(album_id, artist_id, provider_id, role, position)
             VALUES (?1, ?2, 'local', 'album_artist', 0)",
            params![album_id, first_artist],
        )?;
    }
    Ok(())
}
