//! Downloaded-media cache housekeeping shared by the online providers.
//!
//! Providers download a full audio file before handing it to the local
//! `AudioEngine`. Each provider keeps its cache under
//! `<data_dir>/online_audio/<provider>/`; this helper bounds that directory by
//! removing least-recently-modified files once the total exceeds the cap.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use lyrion_core::{ApiError, ApiErrorCode, ApiResult};

/// Default per-provider cap for downloaded online audio (512 MiB).
pub const DEFAULT_CACHE_LIMIT_BYTES: u64 = 512 * 1024 * 1024;

/// Prune files under `dir` until their total size is at most `max_bytes`,
/// deleting the least recently modified files first. Partial downloads
/// (`*.part`) are always removed. `keep` (typically the file about to play) is
/// never deleted. Returns the number of deleted files.
pub fn prune_cache_dir(dir: &Path, max_bytes: u64, keep: Option<&Path>) -> ApiResult<u64> {
    let read_dir = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => {
            return Err(ApiError::new(
                ApiErrorCode::IoError,
                format!("read cache dir: {error}"),
            ))
        }
    };
    let mut deleted: u64 = 0;
    let mut files: Vec<(PathBuf, u64, SystemTime)> = Vec::new();
    let keep_canonical = keep.and_then(|path| path.file_name().map(|name| name.to_os_string()));
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if !metadata.is_file() {
            continue;
        }
        let file_name = entry.file_name();
        let name = file_name.to_string_lossy();
        if name.ends_with(".part") {
            if std::fs::remove_file(&path).is_ok() {
                deleted += 1;
            }
            continue;
        }
        if keep_canonical.as_deref() == Some(file_name.as_os_str()) {
            continue;
        }
        files.push((
            path,
            metadata.len(),
            metadata.modified().unwrap_or(SystemTime::UNIX_EPOCH),
        ));
    }
    let mut total: u64 = files.iter().map(|(_, size, _)| *size).sum();
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if total <= max_bytes {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
            deleted += 1;
        }
    }
    Ok(deleted)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::time::{Duration, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lyrion-cache-{tag}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(path: &Path, size: usize, modified_secs: u64) {
        let mut file = File::create(path).unwrap();
        file.write_all(&vec![b'a'; size]).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(modified_secs))
            .unwrap();
    }

    #[test]
    fn evicts_oldest_files_over_cap() {
        let dir = temp_dir("evict");
        let old = dir.join("a.mp3");
        let mid = dir.join("b.mp3");
        let new = dir.join("c.mp3");
        write_file(&old, 100, 1_000);
        write_file(&mid, 100, 2_000);
        write_file(&new, 100, 3_000);

        let deleted = prune_cache_dir(&dir, 150, None).unwrap();
        assert_eq!(deleted, 2);
        assert!(!old.exists());
        assert!(!mid.exists());
        assert!(new.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keeps_the_protected_file_and_cleans_parts() {
        let dir = temp_dir("keep");
        let old = dir.join("a.mp3");
        let kept = dir.join("b.mp3");
        let part = dir.join("c.mp3.part");
        write_file(&old, 100, 1_000);
        write_file(&kept, 100, 2_000);
        write_file(&part, 50, 3_000);

        let deleted = prune_cache_dir(&dir, 0, Some(&kept)).unwrap();
        assert_eq!(deleted, 2);
        assert!(!old.exists());
        assert!(!part.exists());
        assert!(kept.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_directory_is_not_an_error() {
        let dir =
            std::env::temp_dir().join(format!("lyrion-cache-missing-{}", uuid::Uuid::new_v4()));
        assert_eq!(prune_cache_dir(&dir, 1024, None).unwrap(), 0);
    }
}
