//! End-to-end (no UI) local scan -> SQLite tests using the real scanner and Db.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lyrion_core::{
    ProviderRepository, RootScanOutcome, ScanMode, ScanRootStatus, ScanTrackAction, ScannedTrack,
    TrackAvailability,
};
use lyrion_db::Db;
use lyrion_providers::{compute_fingerprint, scan_root};

fn temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("lyrion-e2e-scan-{tag}-{nanos}"));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_wav(path: &Path, samples: &[i16]) {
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
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, bytes).unwrap();
}

fn tone() -> Vec<i16> {
    (0..800)
        .map(|i| ((i as f32 * 0.1).sin() * 4000.0) as i16)
        .collect()
}

fn scan_and_persist(
    db: &Db,
    root_id: &str,
    root_path: &Path,
    mode: ScanMode,
    now_ms: i64,
) -> RootScanOutcome {
    let existing = db.list_tracks_for_scan(root_id).unwrap();
    let outcome = scan_root(root_id, root_path, &existing, mode, &|| false);
    db.apply_root_scan_outcome(&outcome, Some("scan-id"), now_ms)
        .unwrap();
    outcome
}

#[test]
fn scan_to_sqlite_add_and_incremental_skip_roundtrip() {
    let dir = temp_dir("roundtrip");
    let root_path = dir.join("Music");
    fs::create_dir_all(&root_path).unwrap();
    write_wav(&root_path.join("alpha.wav"), &tone());
    write_wav(&root_path.join("beta.wav"), &tone());

    let db = Db::open_in_memory().unwrap();
    let root = db.add_root(&root_path.to_string_lossy(), 100).unwrap();

    let first = scan_and_persist(&db, &root.id, &root_path, ScanMode::Incremental, 1_000);
    assert_eq!(first.status, ScanRootStatus::Completed);
    assert_eq!(first.added, 2);
    let tracks = db.list_tracks_for_provider("local").unwrap();
    assert_eq!(tracks.len(), 2);
    assert_eq!(db.get_root(&root.id).unwrap().unwrap().track_count, 2);

    let second = scan_and_persist(&db, &root.id, &root_path, ScanMode::Incremental, 2_000);
    assert_eq!(second.skipped, 2);
    assert_eq!(second.missing_marked, 0);

    let _ = fs::remove_dir_all(dir);
}

#[test]
fn move_preserves_id_and_delete_marks_missing() {
    let dir = temp_dir("move");
    let root_path = dir.join("Music");
    fs::create_dir_all(&root_path).unwrap();
    let old_path = root_path.join("alpha.wav");
    let new_path = root_path.join("alpha-renamed.wav");
    write_wav(&new_path, &tone());
    let fp = compute_fingerprint(&new_path).unwrap();
    let size = fs::metadata(&new_path).unwrap().len() as i64;

    let db = Db::open_in_memory().unwrap();
    let root = db.add_root(&root_path.to_string_lossy(), 100).unwrap();

    // Seed an existing track whose old path is gone and whose fingerprint matches
    // the file now found at the new path (candidate for same-root move).
    let seeded = ScannedTrack {
        id: "keep-alpha".into(),
        external_id: lyrion_core::path_key(&old_path.to_string_lossy()),
        action: ScanTrackAction::Added,
        title: "alpha".into(),
        sort_title: "alpha".into(),
        artist_display: "Artist".into(),
        artists: vec!["Artist".into()],
        album_title: Some("Album".into()),
        album_artist: Some("Artist".into()),
        track_no: Some(1),
        disc_no: Some(1),
        duration_ms: Some(100),
        year: Some(2026),
        genre: None,
        format: Some("wav".into()),
        sample_rate: Some(8000),
        bit_depth: Some(16),
        channels: Some(1),
        bitrate_kbps: Some(128),
        file_size_bytes: size,
        file_mtime_ms: Some(1),
        file_path: old_path.to_string_lossy().into(),
        file_fingerprint: Some(fp),
        availability: TrackAvailability::Playable,
        availability_reason: None,
    };
    let seed = RootScanOutcome {
        root_id: root.id.clone(),
        status: ScanRootStatus::Completed,
        discovered: 1,
        processed: 1,
        added: 1,
        updated: 0,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 0,
        error_message: None,
        tracks: vec![seeded],
        missing_track_ids: vec![],
    };
    db.apply_root_scan_outcome(&seed, Some("scan-seed"), 1_000)
        .unwrap();

    let moved = scan_and_persist(&db, &root.id, &root_path, ScanMode::Incremental, 2_000);
    assert_eq!(moved.moved, 1);
    assert_eq!(moved.missing_marked, 0);
    let detail = db.get_track_detail("keep-alpha").unwrap().unwrap();
    // Same track id survives; file-derived metadata is refreshed from the new path.
    assert_eq!(detail.summary.title, "alpha-renamed");
    assert!(detail.summary.availability == TrackAvailability::Playable);
    assert!(detail.file_path.unwrap().ends_with("alpha-renamed.wav"));

    // Deleting the file and completing a scan soft-deletes (missing) but keeps id.
    fs::remove_file(&new_path).unwrap();
    let missing = scan_and_persist(&db, &root.id, &root_path, ScanMode::Incremental, 3_000);
    assert_eq!(missing.missing_marked, 1);
    assert_eq!(missing.missing_track_ids, vec!["keep-alpha".to_string()]);
    let beta = db.get_track_detail("keep-alpha").unwrap().unwrap();
    assert_eq!(beta.summary.availability, TrackAvailability::Missing);
    assert_eq!(beta.summary.provider_id.as_deref(), Some("local"));

    let _ = fs::remove_dir_all(dir);
}
