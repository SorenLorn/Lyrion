//! Local library root scanner (traversal, metadata/probe, incremental/full,
//! same-root move detection, root-level missing semantics).
//!
//! The scanner performs read-only file I/O and produces a [`RootScanOutcome`].
//! Persistence is done by the Host through `lyrion-db`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use lyrion_core::{
    RootScanOutcome, ScanMode, ScanRootStatus, ScanTrackAction, ScanTrackRef, ScannedTrack,
    TrackAvailability,
};
use uuid::Uuid;
use walkdir::WalkDir;

use super::fingerprint::compute_fingerprint;
use super::metadata::{
    classify_extension, inspect_supported, inspect_unsupported, ExtensionClass, ParsedAudio,
};

#[derive(Debug, Clone)]
struct FileEntry {
    path: PathBuf,
    external_id: String,
    size: i64,
    mtime_ms: Option<i64>,
    format: &'static str,
    supported: bool,
    unsupported_reason: Option<&'static str>,
}

#[cfg(test)]
fn mtime_ms(metadata: &fs::Metadata) -> Option<i64> {
    metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64)
}

fn empty_outcome(
    root_id: &str,
    status: ScanRootStatus,
    error_message: Option<String>,
) -> RootScanOutcome {
    RootScanOutcome {
        root_id: root_id.to_string(),
        status,
        discovered: 0,
        processed: 0,
        added: 0,
        updated: 0,
        moved: 0,
        missing_marked: 0,
        skipped: 0,
        errors: 0,
        error_message,
        tracks: Vec::new(),
        missing_track_ids: Vec::new(),
    }
}

fn to_scanned(
    file: &FileEntry,
    id: String,
    action: ScanTrackAction,
    parsed: ParsedAudio,
    availability: TrackAvailability,
    availability_reason: Option<String>,
    fingerprint: Option<String>,
) -> ScannedTrack {
    ScannedTrack {
        id,
        external_id: file.external_id.clone(),
        action,
        title: parsed.title,
        sort_title: parsed.sort_title,
        artist_display: parsed.artist_display,
        artists: parsed.artists,
        album_title: parsed.album_title,
        album_artist: parsed.album_artist,
        track_no: parsed.track_no,
        disc_no: parsed.disc_no,
        duration_ms: parsed.duration_ms,
        year: parsed.year,
        genre: parsed.genre,
        format: Some(parsed.format),
        sample_rate: parsed.sample_rate,
        bit_depth: parsed.bit_depth,
        channels: parsed.channels,
        bitrate_kbps: parsed.bitrate_kbps,
        file_size_bytes: file.size,
        file_mtime_ms: file.mtime_ms,
        file_path: lyrion_core::strip_windows_verbatim(&file.path.to_string_lossy()),
        file_fingerprint: fingerprint,
        availability,
        availability_reason,
    }
}

/// Scan one library root.
///
/// `cancel` is polled during traversal and parsing. If it returns `true` the
/// root ends `Cancelled` and never marks missing. A traversal/root failure ends
/// `Failed` and also never marks missing. Only `Completed` roots emit
/// `missing_track_ids`.
pub fn scan_root(
    root_id: &str,
    root_path: &Path,
    existing: &[ScanTrackRef],
    mode: ScanMode,
    cancel: &dyn Fn() -> bool,
) -> RootScanOutcome {
    if cancel() {
        return empty_outcome(root_id, ScanRootStatus::Cancelled, Some("cancelled".into()));
    }

    match fs::metadata(root_path) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => {
            return empty_outcome(
                root_id,
                ScanRootStatus::Failed,
                Some("root path is not a directory".into()),
            )
        }
        Err(e) => {
            return empty_outcome(
                root_id,
                ScanRootStatus::Failed,
                Some(format!("root unavailable: {e}")),
            )
        }
    }

    // 1) Traverse. Any traversal error fails the root (no missing marking).
    let mut files: Vec<FileEntry> = Vec::new();
    for entry in WalkDir::new(root_path).follow_links(false) {
        if cancel() {
            let mut out =
                empty_outcome(root_id, ScanRootStatus::Cancelled, Some("cancelled".into()));
            out.discovered = files.len() as u64;
            return out;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let mut out = empty_outcome(
                    root_id,
                    ScanRootStatus::Failed,
                    Some(format!("traversal error: {e}")),
                );
                out.discovered = files.len() as u64;
                return out;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or_default();
        let (format, supported, unsupported_reason) = match classify_extension(ext) {
            ExtensionClass::Ignore => continue,
            ExtensionClass::Supported(fmt) => (fmt, true, None),
            ExtensionClass::Unsupported(fmt, reason) => (fmt, false, Some(reason)),
        };
        let meta = match entry.metadata() {
            Ok(m) => m,
            Err(e) => {
                let mut out = empty_outcome(
                    root_id,
                    ScanRootStatus::Failed,
                    Some(format!("metadata error: {e}")),
                );
                out.discovered = files.len() as u64;
                return out;
            }
        };
        let size = meta.len() as i64;
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64);
        let display = lyrion_core::strip_windows_verbatim(&path.to_string_lossy());
        files.push(FileEntry {
            path: path.to_path_buf(),
            external_id: lyrion_core::path_key(&display),
            size,
            mtime_ms: mtime,
            format,
            supported,
            unsupported_reason,
        });
    }
    files.sort_by(|a, b| a.external_id.cmp(&b.external_id));

    let existing_by_key: HashMap<&str, &ScanTrackRef> = existing
        .iter()
        .map(|t| (t.external_id.as_str(), t))
        .collect();
    let file_keys: HashSet<&str> = files.iter().map(|f| f.external_id.as_str()).collect();

    // Old records not found at their recorded path are move-detection candidates.
    let candidates: Vec<&ScanTrackRef> = existing
        .iter()
        .filter(|t| !file_keys.contains(t.external_id.as_str()))
        .collect();

    // 2) Move detection: only same-root candidates with a unique fingerprint on
    //    both sides (new files and candidates). Duplicate fingerprints never match.
    let mut move_map: HashMap<String, String> = HashMap::new();
    let mut moved_candidate_ids: HashSet<String> = HashSet::new();
    if !candidates.is_empty() {
        let mut new_fps: HashMap<String, Vec<String>> = HashMap::new();
        for file in files
            .iter()
            .filter(|f| !existing_by_key.contains_key(f.external_id.as_str()))
        {
            if let Ok(fp) = compute_fingerprint(&file.path) {
                new_fps
                    .entry(fp)
                    .or_default()
                    .push(file.external_id.clone());
            }
        }
        let mut candidate_fps: HashMap<String, Vec<String>> = HashMap::new();
        for candidate in &candidates {
            if let Some(fp) = candidate.file_fingerprint.as_ref() {
                candidate_fps
                    .entry(fp.clone())
                    .or_default()
                    .push(candidate.id.clone());
            }
        }
        for (fp, new_ids) in &new_fps {
            if new_ids.len() != 1 {
                continue;
            }
            let Some(old_ids) = candidate_fps.get(fp) else {
                continue;
            };
            if old_ids.len() != 1 {
                continue;
            }
            move_map.insert(new_ids[0].clone(), old_ids[0].clone());
            moved_candidate_ids.insert(old_ids[0].clone());
        }
    }

    // 3) Parse each audio file.
    let mut out = empty_outcome(root_id, ScanRootStatus::Running, None);
    out.discovered = files.len() as u64;
    let mut seen_keys: HashSet<String> = HashSet::new();

    for file in &files {
        if cancel() {
            out.status = ScanRootStatus::Cancelled;
            out.error_message = Some("cancelled".into());
            out.missing_track_ids.clear();
            out.missing_marked = 0;
            return out;
        }
        seen_keys.insert(file.external_id.clone());

        let existing_record = existing_by_key.get(file.external_id.as_str()).copied();
        let moved_id = move_map.get(&file.external_id).cloned();

        // Incremental skip: only unchanged, already playable files.
        if let Some(record) = existing_record {
            if mode == ScanMode::Incremental
                && record.availability == TrackAvailability::Playable
                && record.file_size_bytes == Some(file.size)
                && record.file_mtime_ms == file.mtime_ms
            {
                out.processed += 1;
                out.skipped += 1;
                continue;
            }
        }

        let (id, action, fingerprint) = if let Some(record) = existing_record {
            let fp = if !candidates.is_empty() {
                compute_fingerprint(&file.path)
                    .ok()
                    .or_else(|| record.file_fingerprint.clone())
            } else {
                record.file_fingerprint.clone()
            };
            (record.id.clone(), ScanTrackAction::Updated, fp)
        } else if let Some(id) = moved_id {
            let fp = compute_fingerprint(&file.path).ok();
            (id, ScanTrackAction::Moved, fp)
        } else {
            let fp = if candidates.is_empty() {
                None
            } else {
                compute_fingerprint(&file.path).ok()
            };
            (Uuid::new_v4().to_string(), ScanTrackAction::Added, fp)
        };

        let (parsed, availability, reason, count_error) = if file.supported {
            match inspect_supported(&file.path, file.format) {
                Ok(parsed) => (parsed, TrackAvailability::Playable, None, false),
                Err(_) => {
                    // Keep lightweight fallback metadata; do not invent tags.
                    let parsed = super::metadata::inspect_unsupported(&file.path, file.format);
                    (
                        parsed,
                        TrackAvailability::Unsupported,
                        Some("probe_failed".to_string()),
                        true,
                    )
                }
            }
        } else {
            let parsed = inspect_unsupported(&file.path, file.format);
            (
                parsed,
                TrackAvailability::Unsupported,
                file.unsupported_reason.map(str::to_string),
                false,
            )
        };

        out.processed += 1;
        if count_error {
            out.errors += 1;
        }
        match action {
            ScanTrackAction::Added => out.added += 1,
            ScanTrackAction::Updated => out.updated += 1,
            ScanTrackAction::Moved => out.moved += 1,
        }
        out.tracks.push(to_scanned(
            file,
            id,
            action,
            parsed,
            availability,
            reason,
            fingerprint,
        ));
    }

    // 4) Missing marking only for a fully completed root.
    out.status = ScanRootStatus::Completed;
    let missing: Vec<String> = existing
        .iter()
        .filter(|t| !seen_keys.contains(&t.external_id) && !moved_candidate_ids.contains(&t.id))
        .map(|t| t.id.clone())
        .collect();
    out.missing_marked = missing.len() as u64;
    out.missing_track_ids = missing;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lyrion-scan-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Minimal 16-bit mono PCM WAV (8 kHz, N samples) generated in memory.
    fn write_wav(path: &Path, samples: &[i16]) {
        let data_len = (samples.len() * 2) as u32;
        let mut bytes = Vec::with_capacity(44 + data_len as usize);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt ");
        bytes.extend_from_slice(&16u32.to_le_bytes());
        bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
        bytes.extend_from_slice(&1u16.to_le_bytes()); // mono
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

    fn write_tone(path: &Path) {
        let samples: Vec<i16> = (0..800)
            .map(|i| ((i as f32 * 0.1).sin() * 4000.0) as i16)
            .collect();
        write_wav(path, &samples);
    }

    fn existing_from(outcome: &RootScanOutcome) -> Vec<ScanTrackRef> {
        outcome
            .tracks
            .iter()
            .map(|t| ScanTrackRef {
                id: t.id.clone(),
                external_id: t.external_id.clone(),
                file_path: Some(t.file_path.clone()),
                availability: t.availability,
                file_size_bytes: Some(t.file_size_bytes),
                file_mtime_ms: t.file_mtime_ms,
                file_fingerprint: t.file_fingerprint.clone(),
            })
            .collect()
    }

    #[test]
    fn first_scan_adds_supported_wav_and_ignores_non_audio() {
        let root = temp_root("first");
        write_tone(&root.join("one.wav"));
        write_tone(&root.join("two.wav"));
        fs::write(root.join("notes.txt"), b"not audio").unwrap();
        let out = scan_root("root-1", &root, &[], ScanMode::Incremental, &|| false);
        assert_eq!(out.status, ScanRootStatus::Completed);
        assert_eq!(out.discovered, 2);
        assert_eq!(out.processed, 2);
        assert_eq!(out.added, 2);
        assert_eq!(out.updated, 0);
        assert_eq!(out.moved, 0);
        assert_eq!(out.skipped, 0);
        assert_eq!(out.errors, 0);
        assert!(out.missing_track_ids.is_empty());
        assert_eq!(out.tracks.len(), 2);
        let titles: Vec<_> = out.tracks.iter().map(|t| t.title.as_str()).collect();
        assert_eq!(titles, vec!["one", "two"]);
        for t in &out.tracks {
            assert_eq!(t.availability, TrackAvailability::Playable);
            assert_eq!(t.format.as_deref(), Some("wav"));
            assert!(t.duration_ms.unwrap_or(0) > 0);
            assert_eq!(t.artist_display, "Unknown Artist");
            assert_eq!(t.album_title.as_deref(), Some("Unknown Album"));
            // First scan has no candidates -> no fingerprint read cost.
            assert!(t.file_fingerprint.is_none());
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn incremental_skips_unchanged_and_full_reparses() {
        let root = temp_root("incremental");
        write_tone(&root.join("a.wav"));
        let first = scan_root("r", &root, &[], ScanMode::Incremental, &|| false);
        let existing = existing_from(&first);

        let inc = scan_root("r", &root, &existing, ScanMode::Incremental, &|| false);
        assert_eq!(inc.status, ScanRootStatus::Completed);
        assert_eq!(inc.skipped, 1);
        assert_eq!(inc.updated, 0);
        assert_eq!(inc.added, 0);
        assert!(inc.tracks.is_empty());

        let full = scan_root("r", &root, &existing, ScanMode::Full, &|| false);
        assert_eq!(full.skipped, 0);
        assert_eq!(full.updated, 1);
        assert_eq!(full.tracks.len(), 1);

        // Changing size invalidates the incremental skip.
        write_wav(&root.join("a.wav"), &[1, 2, 3, 4, 5, 6, 7, 8]);
        let changed = scan_root("r", &root, &existing, ScanMode::Incremental, &|| false);
        assert_eq!(changed.skipped, 0);
        assert_eq!(changed.updated, 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn removed_file_is_marked_missing_only_when_root_completes() {
        let root = temp_root("missing");
        write_tone(&root.join("keep.wav"));
        write_tone(&root.join("gone.wav"));
        let first = scan_root("r", &root, &[], ScanMode::Incremental, &|| false);
        let existing = existing_from(&first);
        let gone_id = existing
            .iter()
            .find(|t| t.file_path.as_deref().unwrap_or("").ends_with("gone.wav"))
            .unwrap()
            .id
            .clone();
        fs::remove_file(root.join("gone.wav")).unwrap();

        let completed = scan_root("r", &root, &existing, ScanMode::Incremental, &|| false);
        assert_eq!(completed.status, ScanRootStatus::Completed);
        assert_eq!(completed.missing_track_ids, vec![gone_id.clone()]);
        assert_eq!(completed.missing_marked, 1);

        // Failed root (root directory removed) never marks missing.
        let failed_root = root.join("does-not-exist");
        let failed = scan_root("r", &failed_root, &existing, ScanMode::Incremental, &|| {
            false
        });
        assert_eq!(failed.status, ScanRootStatus::Failed);
        assert!(failed.missing_track_ids.is_empty());
        assert_eq!(failed.missing_marked, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn cancellation_never_marks_missing() {
        let root = temp_root("cancel");
        for i in 0..5 {
            write_tone(&root.join(format!("t{i}.wav")));
        }
        let first = scan_root("r", &root, &[], ScanMode::Incremental, &|| false);
        let existing = existing_from(&first);

        // Pre-cancelled scan.
        let pre = scan_root("r", &root, &existing, ScanMode::Incremental, &|| true);
        assert_eq!(pre.status, ScanRootStatus::Cancelled);
        assert!(pre.missing_track_ids.is_empty());
        assert_eq!(pre.missing_marked, 0);

        // Mid-way cancellation: cancel after a few polls.
        let polls = AtomicUsize::new(0);
        let cancel = || polls.fetch_add(1, Ordering::SeqCst) >= 3;
        let mid = scan_root("r", &root, &existing, ScanMode::Full, &cancel);
        assert_eq!(mid.status, ScanRootStatus::Cancelled);
        assert!(mid.missing_track_ids.is_empty());
        assert_eq!(mid.missing_marked, 0);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn same_root_move_preserves_track_id() {
        let root = temp_root("move");
        let old_path = root.join("old.wav");
        write_tone(&old_path);
        let fp = compute_fingerprint(&old_path).unwrap();
        let new_path = root.join("new.wav");
        fs::rename(&old_path, &new_path).unwrap();

        let old_key = lyrion_core::path_key(&lyrion_core::strip_windows_verbatim(
            &old_path.to_string_lossy(),
        ));
        let existing = vec![ScanTrackRef {
            id: "track-keep-id".into(),
            external_id: old_key,
            file_path: Some(old_path.to_string_lossy().into()),
            availability: TrackAvailability::Playable,
            file_size_bytes: Some(fs::metadata(&new_path).unwrap().len() as i64),
            file_mtime_ms: mtime_ms(&fs::metadata(&new_path).unwrap()),
            file_fingerprint: Some(fp),
        }];
        let out = scan_root("r", &root, &existing, ScanMode::Incremental, &|| false);
        assert_eq!(out.status, ScanRootStatus::Completed);
        assert_eq!(out.moved, 1);
        assert_eq!(out.added, 0);
        assert_eq!(out.updated, 0);
        assert_eq!(out.tracks.len(), 1);
        assert_eq!(out.tracks[0].id, "track-keep-id");
        assert_eq!(out.tracks[0].action, ScanTrackAction::Moved);
        assert!(out.missing_track_ids.is_empty());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn duplicate_fingerprint_does_not_guess_move() {
        let root = temp_root("dup");
        let old_path = root.join("old.wav");
        write_tone(&old_path);
        let fp = compute_fingerprint(&old_path).unwrap();
        let size = fs::metadata(&old_path).unwrap().len() as i64;
        fs::remove_file(&old_path).unwrap();
        write_tone(&root.join("copy1.wav"));
        write_tone(&root.join("copy2.wav"));

        let existing = vec![ScanTrackRef {
            id: "old-id".into(),
            external_id: lyrion_core::path_key(&lyrion_core::strip_windows_verbatim(
                &old_path.to_string_lossy(),
            )),
            file_path: Some(old_path.to_string_lossy().into()),
            availability: TrackAvailability::Playable,
            file_size_bytes: Some(size),
            file_mtime_ms: None,
            file_fingerprint: Some(fp),
        }];
        let out = scan_root("r", &root, &existing, ScanMode::Incremental, &|| false);
        assert_eq!(out.moved, 0);
        assert_eq!(out.added, 2);
        assert_eq!(out.missing_track_ids, vec!["old-id".to_string()]);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn unsupported_and_corrupt_files_are_marked_without_extra_dependencies() {
        let root = temp_root("unsupported");
        fs::write(root.join("song.wma"), b"fake wma bytes").unwrap();
        fs::write(root.join("song.opus"), b"fake opus bytes").unwrap();
        fs::write(root.join("broken.wav"), b"not a real wav").unwrap();
        let out = scan_root("r", &root, &[], ScanMode::Incremental, &|| false);
        assert_eq!(out.status, ScanRootStatus::Completed);
        assert_eq!(out.discovered, 3);
        assert_eq!(out.errors, 1); // broken.wav probe failure
        let opus = out
            .tracks
            .iter()
            .find(|t| t.file_path.ends_with("song.opus"))
            .unwrap();
        assert_eq!(opus.availability, TrackAvailability::Unsupported);
        assert_eq!(
            opus.availability_reason.as_deref(),
            Some("opus_candidate_pending_poc")
        );
        let wma = out
            .tracks
            .iter()
            .find(|t| t.format.as_deref() == Some("wma"))
            .unwrap();
        assert_eq!(wma.availability, TrackAvailability::Unsupported);
        assert_eq!(
            wma.availability_reason.as_deref(),
            Some("unsupported_format")
        );
        let broken = out
            .tracks
            .iter()
            .find(|t| t.file_path.ends_with("broken.wav"))
            .unwrap();
        assert_eq!(broken.availability, TrackAvailability::Unsupported);
        assert_eq!(broken.availability_reason.as_deref(), Some("probe_failed"));
        let _ = fs::remove_dir_all(root);
    }
}
