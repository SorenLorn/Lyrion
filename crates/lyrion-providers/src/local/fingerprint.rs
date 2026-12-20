//! Unified local file fingerprint v1 (`DATABASE_SCHEMA.md` §7.1).
//!
//! Format: `v1:<size>:<sha256-hex>` where the hash input begins with the
//! little-endian `u64` size. Files <= 256 KiB hash the whole file; larger files
//! hash the first 64 KiB and last 64 KiB.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use sha2::{Digest, Sha256};

pub const SMALL_FILE_LIMIT: u64 = 256 * 1024;
pub const EDGE_BYTES: u64 = 64 * 1024;

fn hex(bytes: &[u8]) -> String {
    const TABLE: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(TABLE[(b >> 4) as usize] as char);
        out.push(TABLE[(b & 0x0f) as usize] as char);
    }
    out
}

/// Compute the fingerprint for a file path.
pub fn compute_fingerprint(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hasher = Sha256::new();
    hasher.update(size.to_le_bytes());

    if size <= SMALL_FILE_LIMIT {
        let mut buf = Vec::with_capacity(size as usize);
        file.read_to_end(&mut buf)?;
        hasher.update(&buf);
    } else {
        let mut first = vec![0u8; EDGE_BYTES as usize];
        file.read_exact(&mut first)?;
        hasher.update(&first);
        file.seek(SeekFrom::End(-(EDGE_BYTES as i64)))?;
        let mut last = vec![0u8; EDGE_BYTES as usize];
        file.read_exact(&mut last)?;
        hasher.update(&last);
    }

    Ok(format!("v1:{size}:{}", hex(&hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_file(tag: &str, bytes: &[u8]) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lyrion-fp-{tag}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.bin");
        fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn small_file_matches_known_sha256_vector() {
        // sha256(LE64(3) || "abc") computed independently with Python hashlib.
        let path = temp_file("known", b"abc");
        let fp = compute_fingerprint(&path).unwrap();
        assert_eq!(
            fp,
            "v1:3:ce91dc5eec0139adf091900d225971d6ad246a845bad791b5693a9d0d55dd391"
        );
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn fingerprint_format_and_determinism() {
        let path = temp_file("det", b"hello lyrion");
        let a = compute_fingerprint(&path).unwrap();
        let b = compute_fingerprint(&path).unwrap();
        assert_eq!(a, b);
        let parts: Vec<_> = a.split(':').collect();
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0], "v1");
        assert_eq!(parts[1], "12");
        assert_eq!(parts[2].len(), 64);
        assert!(parts[2].chars().all(|c| c.is_ascii_hexdigit()));
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn large_file_hashes_only_first_and_last_64k() {
        let mut bytes = vec![0u8; (SMALL_FILE_LIMIT + 1024) as usize];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = (i % 251) as u8;
        }
        let path = temp_file("large", &bytes);
        let fp1 = compute_fingerprint(&path).unwrap();
        // Mutate a byte in the middle: fingerprint must not change.
        bytes[(SMALL_FILE_LIMIT / 2) as usize] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        let fp2 = compute_fingerprint(&path).unwrap();
        assert_eq!(fp1, fp2);
        // Mutate a byte in the tail: fingerprint must change.
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        let fp3 = compute_fingerprint(&path).unwrap();
        assert_ne!(fp1, fp3);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn boundary_at_256k_hashes_whole_file() {
        let mut bytes = vec![7u8; SMALL_FILE_LIMIT as usize];
        let path = temp_file("edge", &bytes);
        let fp1 = compute_fingerprint(&path).unwrap();
        // For exactly 256 KiB the whole file is hashed, so a middle byte matters.
        bytes[(SMALL_FILE_LIMIT / 2) as usize] = 8;
        fs::write(&path, &bytes).unwrap();
        let fp2 = compute_fingerprint(&path).unwrap();
        assert_ne!(fp1, fp2);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
