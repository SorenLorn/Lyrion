//! P1-3 desktop validation seed program (not part of the product).
//! Creates an isolated Lyrion data directory with short WAV fixtures and seeds
//! the SQLite library through the real lyrion-db public API.

use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use lyrion_core::{
    ProviderRepository, RootScanOutcome, ScanRootStatus, ScanTrackAction, ScannedTrack,
    TrackAvailability,
};
use lyrion_db::Db;

const RATE: u32 = 44_100;
const CHANNELS: u16 = 2;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn write_wav(path: &Path, seconds: f32, freq: f64) {
    let frames = (RATE as f32 * seconds) as u32;
    let data_len = frames * u32::from(CHANNELS) * 2;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&CHANNELS.to_le_bytes());
    bytes.extend_from_slice(&RATE.to_le_bytes());
    bytes.extend_from_slice(&(RATE * u32::from(CHANNELS) * 2).to_le_bytes());
    bytes.extend_from_slice(&(CHANNELS * 2).to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..frames {
        let t = f64::from(i) / f64::from(RATE);
        let sample = ((2.0 * std::f64::consts::PI * freq * t).sin() * 3000.0) as i16;
        for _ in 0..CHANNELS {
            bytes.extend_from_slice(&sample.to_le_bytes());
        }
    }
    fs::write(path, bytes).expect("write wav");
}

fn track(
    id: &str,
    track_no: i64,
    path: &Path,
    duration_ms: Option<i64>,
) -> ScannedTrack {
    let path_str = path.to_string_lossy().to_string();
    let (size, mtime) = match fs::metadata(path) {
        Ok(meta) => {
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(1);
            (meta.len() as i64, Some(mtime))
        }
        Err(_) => (0, Some(1)),
    };
    ScannedTrack {
        id: id.to_string(),
        external_id: lyrion_core::path_key(&path_str),
        action: ScanTrackAction::Added,
        title: format!("P13 {id}"),
        sort_title: format!("P13 {id}"),
        artist_display: "P13 Artist".into(),
        artists: vec!["P13 Artist".into()],
        album_title: Some("P13 Album".into()),
        album_artist: Some("P13 Artist".into()),
        track_no: Some(track_no),
        disc_no: Some(1),
        duration_ms,
        year: Some(2026),
        genre: None,
        format: Some("wav".into()),
        sample_rate: Some(i64::from(RATE)),
        bit_depth: Some(16),
        channels: Some(i64::from(CHANNELS)),
        bitrate_kbps: Some(1411),
        file_size_bytes: size,
        file_mtime_ms: mtime,
        file_path: path_str,
        file_fingerprint: Some(format!("p13-fp-{id}")),
        availability: TrackAvailability::Playable,
        availability_reason: None,
    }
}

fn main() {
    let data_dir = std::env::args()
        .nth(1)
        .expect("usage: p13_seed <data_dir>");
    let data_dir = std::path::PathBuf::from(data_dir);
    let music_dir = data_dir.join("music");
    let backups = data_dir.join("backups");
    fs::create_dir_all(&music_dir).expect("create music dir");
    fs::create_dir_all(&backups).expect("create backups dir");

    let long = music_dir.join("p13-long.wav");
    let short_a = music_dir.join("p13-short-a.wav");
    let short_b = music_dir.join("p13-short-b.wav");
    let short_c = music_dir.join("p13-short-c.wav");
    let corrupt = music_dir.join("p13-corrupt.wav");
    let missing = music_dir.join("p13-missing.wav");

    write_wav(&long, 120.0, 440.0);
    write_wav(&short_a, 3.0, 440.0);
    write_wav(&short_b, 3.0, 554.0);
    write_wav(&short_c, 3.0, 659.0);
    // Malformed payload for async decode failure coverage.
    let mut garbage = Vec::with_capacity(4096);
    for i in 0..4096u32 {
        garbage.push(((i * 37 + 11) % 251) as u8);
    }
    fs::write(&corrupt, garbage).expect("write corrupt wav");
    if missing.exists() {
        fs::remove_file(&missing).expect("remove missing fixture");
    }

    let db_path = data_dir.join("lyrion.db");
    let db = Db::open_write(&db_path, Some(&backups)).expect("open db");
    let now = now_ms();
    // Re-running against an existing seeded DB: clear prior tracks by using a
    // fresh data dir (documented). Root add may fail on duplicate; ignore if
    // already there via list_roots.
    let root = match db.list_roots() {
        Ok(roots) if !roots.is_empty() => roots[0].clone(),
        _ => db
            .add_root(&music_dir.to_string_lossy(), now)
            .expect("add root"),
    };

    let tracks = vec![
        track("p13-long", 1, &long, Some(120_000)),
        track("p13-short-a", 2, &short_a, Some(3_000)),
        track("p13-short-b", 3, &short_b, Some(3_000)),
        track("p13-short-c", 4, &short_c, Some(3_000)),
        track("p13-corrupt", 5, &corrupt, Some(1_000)),
        track("p13-missing", 6, &missing, Some(3_000)),
    ];
    let outcome = RootScanOutcome {
        root_id: root.id.clone(),
        status: ScanRootStatus::Completed,
        discovered: tracks.len() as u64,
        processed: tracks.len() as u64,
        added: tracks.len() as u64,
        updated: 0,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 0,
        error_message: None,
        tracks,
        missing_track_ids: vec![],
    };
    db.apply_root_scan_outcome(&outcome, Some("p13-seed"), now + 1)
        .expect("apply scan outcome");

    println!("seeded db: {}", db_path.display());
    for id in [
        "p13-long",
        "p13-short-a",
        "p13-short-b",
        "p13-short-c",
        "p13-corrupt",
        "p13-missing",
    ] {
        let detail = db.get_track_detail(id).expect("query detail");
        match detail {
            Some(d) => println!(
                "  track {id}: availability={:?} file_path={:?}",
                d.summary.availability, d.file_path
            ),
            None => println!("  track {id}: MISSING"),
        }
    }
}
