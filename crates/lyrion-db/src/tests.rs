//! Schema constraint, foreign-key, playlist-protection and scan-persistence tests.
//! These tests run against the real bundled SQLite engine.

use lyrion_core::{
    ProviderKind, ProviderRecord, ProviderRepository, RootScanOutcome, ScanRootStatus, ScanStatus,
    ScanTrackAction, ScannedTrack, TrackAvailability,
};
use rusqlite::params;

use crate::Db;

fn insert_track(
    db: &Db,
    id: &str,
    provider: &str,
    external_id: &str,
    root: Option<&str>,
    album: Option<&str>,
) {
    let conn = db.lock().unwrap();
    conn.execute(
        "INSERT INTO tracks(id, provider_id, external_id, library_root_id, title, sort_title, added_at, updated_at, album_id)
         VALUES (?1, ?2, ?3, ?4, 'T', 't', 1, 1, ?5)",
        params![id, provider, external_id, root, album],
    )
    .unwrap();
}

fn make_outcome(
    root_id: &str,
    status: ScanRootStatus,
    track: ScannedTrack,
    missing: Vec<String>,
) -> RootScanOutcome {
    RootScanOutcome {
        root_id: root_id.into(),
        status,
        discovered: 1,
        processed: 1,
        added: u64::from(track.action == ScanTrackAction::Added),
        updated: u64::from(track.action == ScanTrackAction::Updated),
        moved: u64::from(track.action == ScanTrackAction::Moved),
        missing_marked: missing.len() as u64,
        skipped: 0,
        errors: 0,
        error_message: None,
        tracks: vec![track],
        missing_track_ids: missing,
    }
}

fn scanned(id: &str, path: &str, action: ScanTrackAction) -> ScannedTrack {
    let key = lyrion_core::path_key(path);
    ScannedTrack {
        id: id.into(),
        external_id: key,
        action,
        title: "Song".into(),
        sort_title: "song".into(),
        artist_display: "Artist".into(),
        artists: vec!["Artist".into()],
        album_title: Some("Album".into()),
        album_artist: Some("Artist".into()),
        track_no: Some(1),
        disc_no: Some(1),
        duration_ms: Some(1000),
        year: Some(2026),
        genre: Some("Pop".into()),
        format: Some("wav".into()),
        sample_rate: Some(8000),
        bit_depth: Some(16),
        channels: Some(1),
        bitrate_kbps: Some(128),
        file_size_bytes: 100,
        file_mtime_ms: Some(10),
        file_path: path.into(),
        file_fingerprint: Some("v1:100:abc".into()),
        availability: TrackAvailability::Playable,
        availability_reason: None,
    }
}

#[test]
fn foreign_keys_are_enforced_on_every_connection() {
    let db = Db::open_in_memory().unwrap();
    let conn = db.lock().unwrap();
    let fk: i64 = conn
        .query_row("PRAGMA foreign_keys", [], |r| r.get(0))
        .unwrap();
    assert_eq!(fk, 1);
    assert!(conn
        .execute(
            "INSERT INTO tracks(id, provider_id, external_id, title, sort_title, added_at, updated_at)
             VALUES('t1','missing-provider','ext','T','t',1,1)",
            [],
        )
        .is_err());
}

#[test]
fn composite_fks_reject_cross_provider_links() {
    let db = Db::open_in_memory().unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO providers(id, kind, display_name, enabled, created_at, updated_at)
             VALUES('navidrome:p1','navidrome','N',1,1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO albums(id, provider_id, external_id, title, sort_title, created_at, updated_at)
             VALUES('alb-remote','navidrome:p1','a1','A','a',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO artists(id, provider_id, external_id, name, sort_name, created_at, updated_at)
             VALUES('art-remote','navidrome:p1','ar1','Ar','ar',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO library_roots(id, provider_id, path, path_key, created_at)
             VALUES('root-remote','navidrome:p1','/r','/r',1)",
            [],
        )
        .unwrap();
    }
    // Local track cannot reference remote album.
    let err = {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO tracks(id, provider_id, external_id, album_id, title, sort_title, added_at, updated_at)
             VALUES('t-local','local','ext','alb-remote','T','t',1,1)",
            [],
        )
    };
    assert!(err.is_err(), "cross-provider album FK must be rejected");

    // Local track cannot reference remote library root.
    let err = {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO tracks(id, provider_id, external_id, library_root_id, title, sort_title, added_at, updated_at)
             VALUES('t-local2','local','ext2','root-remote','T','t',1,1)",
            [],
        )
    };
    assert!(err.is_err(), "cross-provider root FK must be rejected");

    // Local track-artist association cannot link local track to remote artist.
    insert_track(&db, "t-local3", "local", "ext3", None, None);
    let err = {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO track_artists(track_id, artist_id, provider_id, role, position)
             VALUES('t-local3','art-remote','local','artist',0)",
            [],
        )
    };
    assert!(err.is_err(), "cross-provider artist FK must be rejected");
}

#[test]
fn playlist_constraints_enforce_no_duplicate_track_and_unique_position() {
    let db = Db::open_in_memory().unwrap();
    insert_track(&db, "t1", "local", "e1", None, None);
    insert_track(&db, "t2", "local", "e2", None, None);
    let conn = db.lock().unwrap();
    conn.execute(
        "INSERT INTO playlists(id, name, created_at, updated_at) VALUES('p1','List',1,1)",
        [],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES('p1','t1',0,1)",
        [],
    )
    .unwrap();
    // Same track twice in one playlist: rejected by PK(playlist_id, track_id).
    assert!(conn
        .execute(
            "INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES('p1','t1',1,1)",
            [],
        )
        .is_err());
    // Same position for a different track: rejected by UNIQUE(playlist_id, position).
    assert!(conn
        .execute(
            "INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES('p1','t2',0,1)",
            [],
        )
        .is_err());
    conn.execute(
        "INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES('p1','t2',1,1)",
        [],
    )
    .unwrap();
    // Naive one-phase swap violates UNIQUE; a two-phase update works.
    assert!(conn
        .execute(
            "UPDATE playlist_tracks SET position = 1 WHERE playlist_id='p1' AND track_id='t1'",
            []
        )
        .is_err());
    conn.execute(
        "UPDATE playlist_tracks SET position = position + 100 WHERE playlist_id='p1'",
        [],
    )
    .unwrap();
    conn.execute(
        "UPDATE playlist_tracks SET position = 1 - (position - 100) WHERE playlist_id='p1'",
        [],
    )
    .unwrap();
    let order: Vec<String> = {
        let mut stmt = conn
            .prepare(
                "SELECT track_id FROM playlist_tracks WHERE playlist_id='p1' ORDER BY position",
            )
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.map(|r| r.unwrap()).collect()
    };
    assert_eq!(order, vec!["t2", "t1"]);
}

#[test]
fn deleting_track_cascades_lyrics_playlist_and_keeps_history_snapshot() {
    let db = Db::open_in_memory().unwrap();
    insert_track(&db, "t1", "local", "e1", None, None);
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO lyrics(track_id, source, format, content, updated_at)
             VALUES('t1','sidecar','lrc','[00:00]hi',1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlists(id, name, created_at, updated_at) VALUES('p1','List',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES('p1','t1',0,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playback_history(track_id, track_title, artist_display, album_title, started_at)
             VALUES('t1','Song','Artist','Album',100)",
            [],
        )
        .unwrap();
        conn.execute("DELETE FROM tracks WHERE id='t1'", [])
            .unwrap();
        let lyrics: i64 = conn
            .query_row("SELECT count(*) FROM lyrics WHERE track_id='t1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        let playlist_items: i64 = conn
            .query_row(
                "SELECT count(*) FROM playlist_tracks WHERE track_id='t1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(lyrics, 0);
        assert_eq!(playlist_items, 0);
        let (track_id, title): (Option<String>, String) = conn
            .query_row(
                "SELECT track_id, track_title FROM playback_history",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(track_id, None);
        assert_eq!(title, "Song");
    }
}

#[test]
fn provider_rows_are_restricted_not_cascade_deleted() {
    let db = Db::open_in_memory().unwrap();
    insert_track(&db, "t1", "local", "e1", None, None);
    let conn = db.lock().unwrap();
    let result = conn.execute("DELETE FROM providers WHERE id='local'", []);
    assert!(
        result.is_err(),
        "RESTRICT must block deleting providers in use"
    );
    // Local provider invariants in schema.
    assert!(conn
        .execute(
            "INSERT INTO providers(id, kind, display_name, enabled, created_at, updated_at)
             VALUES('not-local','local','Bad',1,1,1)",
            [],
        )
        .is_err());
}

#[test]
fn provider_disconnect_and_purge_protect_playlist_tracks_and_history() {
    let db = Db::open_in_memory().unwrap();
    let now = 1_000i64;
    let record = ProviderRecord {
        id: "navidrome:p1".into(),
        kind: ProviderKind::Navidrome,
        display_name: "Remote".into(),
        base_url: Some("https://music.example".into()),
        username: Some("user".into()),
        secret_ref: Some("navidrome:p1".into()),
        enabled: true,
        config_json: "{}".into(),
        removed_at: None,
        created_at: now,
        updated_at: now,
    };
    db.upsert_provider(&record).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO tracks(id, provider_id, external_id, title, sort_title, added_at, updated_at)
             VALUES('kept','navidrome:p1','r1','Kept','kept',1,1),
                   ('dropped','navidrome:p1','r2','Dropped','dropped',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO albums(id, provider_id, external_id, title, sort_title, created_at, updated_at)
             VALUES('alb','navidrome:p1','a1','Album','album',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE tracks SET album_id='alb' WHERE provider_id='navidrome:p1'",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO artists(id, provider_id, external_id, name, sort_name, created_at, updated_at)
             VALUES('art','navidrome:p1','ar1','Artist','artist',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlists(id, name, created_at, updated_at) VALUES('p1','List',1,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playlist_tracks(playlist_id, track_id, position, added_at) VALUES('p1','kept',0,1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO playback_history(track_id, track_title, started_at) VALUES('dropped','Dropped',1)",
            [],
        )
        .unwrap();
    }
    // Cannot purge while enabled.
    let err = db.purge_provider_cache("navidrome:p1").unwrap_err();
    assert_eq!(err.code, lyrion_core::ApiErrorCode::Validation);

    let disconnected = db.disconnect_provider("navidrome:p1", 2_000).unwrap();
    assert!(disconnected.removed_at.is_some());
    assert!(!disconnected.enabled);
    assert!(disconnected.base_url.is_none());
    assert!(disconnected.username.is_none());
    assert!(disconnected.secret_ref.is_none());
    assert!(
        db.get_provider("navidrome:p1").unwrap().is_some(),
        "tombstone row must remain"
    );

    // Disconnect marks all provider tracks unavailable, preserves playlist entry.
    let tracks = db.list_tracks_for_provider("navidrome:p1").unwrap();
    assert_eq!(tracks.len(), 2);
    assert!(tracks
        .iter()
        .all(|t| t.availability == lyrion_core::TrackAvailability::Unavailable));
    assert!(tracks[0].artists.is_empty()); // no track_artists rows in this raw test

    let purge = db.purge_provider_cache("navidrome:p1").unwrap();
    assert_eq!(purge.removed_tracks, 1);
    assert_eq!(purge.kept_referenced_tracks, 1);
    // The kept playlist track still references the album, so it must survive.
    assert_eq!(purge.removed_albums, 0);
    let remaining = db.list_tracks_for_provider("navidrome:p1").unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].id, "kept");
    assert_eq!(
        remaining[0].availability_reason.as_deref(),
        Some("provider_removed_cache")
    );
    // Playlist entry still present, history snapshot preserved with NULL track_id.
    {
        let conn = db.lock().unwrap();
        let playlist_refs: i64 = conn
            .query_row(
                "SELECT count(*) FROM playlist_tracks WHERE track_id='kept'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(playlist_refs, 1);
        let (track_id, title): (Option<String>, String) = conn
            .query_row(
                "SELECT track_id, track_title FROM playback_history",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(track_id, None);
        assert_eq!(title, "Dropped");
        let provider_count: i64 = conn
            .query_row(
                "SELECT count(*) FROM providers WHERE id='navidrome:p1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(provider_count, 1);
    }
}

#[test]
fn apply_scan_outcome_marks_missing_only_for_completed_roots() {
    let db = Db::open_in_memory().unwrap();
    let root = db.add_root(r"C:\Music\Test", 100).unwrap();
    // Nested/duplicate roots are rejected.
    assert_eq!(
        db.add_root(r"C:\Music\Test", 101).unwrap_err().code,
        lyrion_core::ApiErrorCode::Conflict
    );
    assert_eq!(
        db.add_root(r"C:\Music\Test\Sub", 101).unwrap_err().code,
        lyrion_core::ApiErrorCode::Conflict
    );

    let track = scanned("t1", r"C:\Music\Test\a.wav", ScanTrackAction::Added);
    let outcome = make_outcome(&root.id, ScanRootStatus::Completed, track, vec![]);
    db.apply_root_scan_outcome(&outcome, Some("scan-1"), 1_000)
        .unwrap();
    let detail = db.get_track_detail("t1").unwrap().unwrap();
    assert_eq!(detail.summary.title, "Song");
    assert_eq!(detail.summary.artists, vec!["Artist".to_string()]);
    assert_eq!(detail.summary.album_title.as_deref(), Some("Album"));
    let roots = db.list_roots().unwrap();
    assert_eq!(
        roots[0].last_scan_status,
        lyrion_core::LibraryRootScanStatus::Completed
    );
    assert_eq!(roots[0].track_count, 1);
    assert_eq!(roots[0].last_complete_scan_at, Some(1_000));

    // Failed scan outcome must not mark the existing track missing.
    let failed = RootScanOutcome {
        root_id: root.id.clone(),
        status: ScanRootStatus::Failed,
        discovered: 0,
        processed: 0,
        added: 0,
        updated: 0,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 1,
        error_message: Some("permission denied".into()),
        tracks: vec![],
        missing_track_ids: vec!["t1".into()],
    };
    db.apply_root_scan_outcome(&failed, Some("scan-2"), 2_000)
        .unwrap();
    assert_eq!(
        db.get_track_detail("t1")
            .unwrap()
            .unwrap()
            .summary
            .availability,
        TrackAvailability::Playable
    );
    let roots = db.list_roots().unwrap();
    assert_eq!(
        roots[0].last_scan_status,
        lyrion_core::LibraryRootScanStatus::Failed
    );
    assert_eq!(roots[0].last_complete_scan_at, Some(1_000));

    // Cancelled scan outcome also must not mark missing.
    let cancelled = RootScanOutcome {
        root_id: root.id.clone(),
        status: ScanRootStatus::Cancelled,
        discovered: 0,
        processed: 0,
        added: 0,
        updated: 0,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 0,
        error_message: Some("cancelled".into()),
        tracks: vec![],
        missing_track_ids: vec!["t1".into()],
    };
    db.apply_root_scan_outcome(&cancelled, None, 2_500).unwrap();
    assert_eq!(
        db.get_track_detail("t1")
            .unwrap()
            .unwrap()
            .summary
            .availability,
        TrackAvailability::Playable
    );

    // Completed scan marks unseen track missing.
    let completed_missing = RootScanOutcome {
        root_id: root.id.clone(),
        status: ScanRootStatus::Completed,
        discovered: 0,
        processed: 0,
        added: 0,
        updated: 0,
        moved: 0,
        missing_marked: 1,
        skipped: 0,
        errors: 0,
        error_message: None,
        tracks: vec![],
        missing_track_ids: vec!["t1".into()],
    };
    db.apply_root_scan_outcome(&completed_missing, Some("scan-3"), 3_000)
        .unwrap();
    let detail = db.get_track_detail("t1").unwrap().unwrap();
    assert_eq!(detail.summary.availability, TrackAvailability::Missing);
    assert_eq!(detail.summary.availability_reason, None);
    // Row is soft-deleted, still readable and still referenced by playlist.
    let roots = db.list_roots().unwrap();
    assert_eq!(roots[0].last_complete_scan_at, Some(3_000));
}

#[test]
fn scan_task_roundtrip_and_settings_persistence() {
    let db = Db::open_in_memory().unwrap();
    let scan = lyrion_core::ScanInfo {
        id: "scan-1".into(),
        root_ids: vec!["root-1".into()],
        mode: lyrion_core::ScanMode::Full,
        status: lyrion_core::ScanStatus::Completed,
        phase: Some(lyrion_core::ScanPhase::Finalize),
        started_at: Some(1),
        finished_at: Some(2),
        discovered: 3,
        processed: 3,
        added: 2,
        updated: 1,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 0,
        error_message: None,
        current_path_hint: None,
        root_results: vec![lyrion_core::ScanRootResult {
            root_id: "root-1".into(),
            status: ScanRootStatus::Completed,
            discovered: 3,
            processed: 3,
            added: 2,
            updated: 1,
            moved: 0,
            missing_marked: 0,
            skipped: 0,
            errors: 0,
            error_message: None,
        }],
    };
    db.upsert_scan_task(&scan, 100).unwrap();
    let loaded = db.get_scan_task("scan-1").unwrap().unwrap();
    assert_eq!(loaded.id, scan.id);
    assert_eq!(loaded.status, scan.status);
    assert_eq!(loaded.root_ids, scan.root_ids);
    assert_eq!(loaded.root_results, scan.root_results);
    assert_eq!(loaded.current_path_hint, None);
    assert_eq!(db.latest_scan_task().unwrap().unwrap().id, "scan-1");

    let settings = lyrion_core::SettingValues::default();
    db.save_settings(&settings, 5).unwrap();
    assert_eq!(db.load_settings().unwrap(), settings);
    let mut changed = settings;
    changed.audio.volume = 0.5;
    db.save_settings(&changed, 6).unwrap();
    assert_eq!(db.load_settings().unwrap().audio.volume, 0.5);
}

#[test]
fn non_completed_outcomes_never_persist_partial_tracks() {
    let db = Db::open_in_memory().unwrap();
    let root = db.add_root(r"C:\Music\Partial", 100).unwrap();
    for status in [ScanRootStatus::Failed, ScanRootStatus::Cancelled] {
        let track = scanned(
            "t-partial",
            r"C:\Music\Partial\a.wav",
            ScanTrackAction::Added,
        );
        let outcome = make_outcome(&root.id, status, track, vec![]);
        db.apply_root_scan_outcome(&outcome, Some("scan-partial"), 200)
            .unwrap();
    }
    let conn = db.lock().unwrap();
    let count: i64 = conn
        .query_row(
            "SELECT count(*) FROM tracks WHERE id = 't-partial'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        count, 0,
        "failed/cancelled outcomes must not persist tracks"
    );
}

#[test]
fn remove_root_deletes_only_its_tracks_and_prunes_orphans() {
    let db = Db::open_in_memory().unwrap();
    let root_a = db.add_root(r"C:\Music\A", 100).unwrap();
    let root_b = db.add_root(r"C:\Music\B", 101).unwrap();

    let mut track_a = scanned("t-a", r"C:\Music\A\a.wav", ScanTrackAction::Added);
    track_a.album_title = Some("Only A".into());
    track_a.artists = vec!["Artist A".into()];
    track_a.artist_display = "Artist A".into();
    let outcome_a = make_outcome(&root_a.id, ScanRootStatus::Completed, track_a, vec![]);
    db.apply_root_scan_outcome(&outcome_a, Some("scan-a"), 1_000)
        .unwrap();

    let mut track_b = scanned("t-b", r"C:\Music\B\b.wav", ScanTrackAction::Added);
    track_b.album_title = Some("Only B".into());
    track_b.artists = vec!["Artist B".into()];
    track_b.artist_display = "Artist B".into();
    let outcome_b = make_outcome(&root_b.id, ScanRootStatus::Completed, track_b, vec![]);
    db.apply_root_scan_outcome(&outcome_b, Some("scan-b"), 1_001)
        .unwrap();

    // History row referencing t-a must survive with a NULL track_id.
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "INSERT INTO playback_history(track_id, track_title, started_at) VALUES('t-a', 'Song', 5)",
            [],
        )
        .unwrap();
    }

    db.remove_root(&root_a.id).unwrap();

    assert_eq!(db.list_roots().unwrap().len(), 1);
    assert_eq!(db.list_roots().unwrap()[0].id, root_b.id);
    assert!(db.get_track_detail("t-a").unwrap().is_none());
    assert!(db.get_track_detail("t-b").unwrap().is_some());

    let conn = db.lock().unwrap();
    let albums: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT title FROM albums WHERE provider_id = 'local' ORDER BY title")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<Vec<String>>>().unwrap()
    };
    assert_eq!(albums, vec!["Only B".to_string()]);
    let artists: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT name FROM artists WHERE provider_id = 'local' ORDER BY name")
            .unwrap();
        let rows = stmt.query_map([], |r| r.get(0)).unwrap();
        rows.collect::<rusqlite::Result<Vec<String>>>().unwrap()
    };
    assert_eq!(artists, vec!["Artist B".to_string()]);
    let (history_track, history_title): (Option<String>, String) = conn
        .query_row(
            "SELECT track_id, track_title FROM playback_history",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(history_track, None);
    assert_eq!(history_title, "Song");
    drop(conn);

    // Removing a missing root reports NotFound.
    assert_eq!(
        db.remove_root(&root_a.id).unwrap_err().code,
        lyrion_core::ApiErrorCode::NotFound
    );
}

#[test]
fn recover_interrupted_scans_converges_running_rows_to_failed() {
    let db = Db::open_in_memory().unwrap();
    let root_run = db.add_root(r"C:\Music\Run", 100).unwrap();
    let root_idle = db.add_root(r"C:\Music\Idle", 101).unwrap();
    {
        let conn = db.lock().unwrap();
        conn.execute(
            "UPDATE library_roots SET last_scan_status = 'running' WHERE id = ?1",
            params![root_run.id],
        )
        .unwrap();
        conn.execute(
            "UPDATE library_roots SET last_scan_status = 'completed' WHERE id = ?1",
            params![root_idle.id],
        )
        .unwrap();
    }
    let mut queued = scan_info(ScanStatus::Queued);
    queued.id = "scan-q".into();
    db.upsert_scan_task(&queued, 100).unwrap();
    let mut running = scan_info(ScanStatus::Running);
    running.id = "scan-r".into();
    running.started_at = Some(110);
    db.upsert_scan_task(&running, 110).unwrap();
    let mut done = scan_info(ScanStatus::Completed);
    done.id = "scan-c".into();
    db.upsert_scan_task(&done, 120).unwrap();

    let changed = db.recover_interrupted_scans(5_000).unwrap();
    assert_eq!(changed, 2);
    for id in ["scan-q", "scan-r"] {
        let task = db.get_scan_task(id).unwrap().unwrap();
        assert_eq!(task.status, ScanStatus::Failed);
        assert_eq!(task.finished_at, Some(5_000));
        assert_eq!(
            task.error_message.as_deref(),
            Some("scan interrupted by application exit")
        );
    }
    assert_eq!(
        db.get_scan_task("scan-c").unwrap().unwrap().status,
        ScanStatus::Completed
    );
    let roots = db.list_roots().unwrap();
    let run_root = roots.iter().find(|r| r.id == root_run.id).unwrap();
    assert_eq!(
        run_root.last_scan_status,
        lyrion_core::LibraryRootScanStatus::Failed
    );
    let idle_root = roots.iter().find(|r| r.id == root_idle.id).unwrap();
    assert_eq!(
        idle_root.last_scan_status,
        lyrion_core::LibraryRootScanStatus::Completed
    );
    // Idempotent: a second recovery finds nothing left to fix.
    assert_eq!(db.recover_interrupted_scans(6_000).unwrap(), 0);
}

#[test]
fn remove_root_refuses_while_queued_or_running_scan_references_root() {
    let db = Db::open_in_memory().unwrap();
    let root_a = db.add_root(r"C:\Music\ScanA", 100).unwrap();
    let root_b = db.add_root(r"C:\Music\ScanB", 101).unwrap();

    let mut queued = scan_info(ScanStatus::Queued);
    queued.id = "scan-q".into();
    queued.root_ids = vec![root_a.id.clone()];
    db.upsert_scan_task(&queued, 100).unwrap();
    assert_eq!(
        db.remove_root(&root_a.id).unwrap_err().code,
        lyrion_core::ApiErrorCode::ScanInProgress
    );
    // A root not referenced by the queued task is unaffected.
    db.remove_root(&root_b.id).unwrap();

    let mut running = queued.clone();
    running.id = "scan-r".into();
    running.status = ScanStatus::Running;
    db.upsert_scan_task(&running, 110).unwrap();
    assert_eq!(
        db.remove_root(&root_a.id).unwrap_err().code,
        lyrion_core::ApiErrorCode::ScanInProgress
    );

    let mut failed = running;
    failed.status = ScanStatus::Failed;
    db.upsert_scan_task(&failed, 120).unwrap();
    let mut cancelled = queued;
    cancelled.status = ScanStatus::Cancelled;
    db.upsert_scan_task(&cancelled, 121).unwrap();
    db.remove_root(&root_a.id).unwrap();
    assert!(db.get_root(&root_a.id).unwrap().is_none());
}

#[test]
fn apply_root_scan_outcome_returns_actual_newly_missing_count() {
    let db = Db::open_in_memory().unwrap();
    let root = db.add_root(r"C:\Music\MissingCount", 100).unwrap();
    let path = r"C:\Music\MissingCount\a.wav";
    let first = make_outcome(
        &root.id,
        ScanRootStatus::Completed,
        scanned("t1", path, ScanTrackAction::Added),
        vec![],
    );
    assert_eq!(
        db.apply_root_scan_outcome(&first, Some("scan-1"), 1_000)
            .unwrap(),
        0
    );

    // A repeated missing marker for an already-missing track changes 0 rows.
    let mut missing = make_outcome(
        &root.id,
        ScanRootStatus::Completed,
        scanned("t1", path, ScanTrackAction::Updated),
        vec!["t1".into()],
    );
    missing.tracks.clear();
    assert_eq!(
        db.apply_root_scan_outcome(&missing, Some("scan-2"), 2_000)
            .unwrap(),
        1
    );
    assert_eq!(
        db.apply_root_scan_outcome(&missing, Some("scan-3"), 3_000)
            .unwrap(),
        0
    );
    let detail = db.get_track_detail("t1").unwrap().unwrap();
    assert_eq!(detail.summary.availability, TrackAvailability::Missing);
}

fn scan_info(status: ScanStatus) -> lyrion_core::ScanInfo {
    lyrion_core::ScanInfo {
        id: "scan-x".into(),
        root_ids: vec!["root-1".into()],
        mode: lyrion_core::ScanMode::Full,
        status,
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
