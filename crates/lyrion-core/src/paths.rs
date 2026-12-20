//! Deterministic normalization helpers (no I/O).
//!
//! Normalization layers are deliberately distinct:
//! - [`normalize_nfc`] performs canonical Unicode composition only.
//! - [`normalize_lower`] applies NFC, collapses whitespace and lowercases.
//! - [`path_key`] applies NFC + Windows case folding + separator normalization
//!   for local path identity (`tracks.external_id`). It is NOT a file identity
//!   or content identity: track IDs are UUIDs and move detection uses the
//!   content fingerprint v1 (`lyrion-providers`), never this key alone.

use unicode_normalization::UnicodeNormalization;

/// Canonical Unicode composition (NFC). Does not change letter case, path
/// separators, or whitespace.
pub fn normalize_nfc(input: &str) -> String {
    input.nfc().collect()
}

/// Collapse whitespace and lowercase after NFC composition.
pub fn normalize_lower(input: &str) -> String {
    normalize_nfc(input)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Sort key used for titles/names/albums: normalized lowercase with leading
/// English articles removed when followed by a word.
pub fn sort_title(input: &str) -> String {
    let normalized = normalize_lower(input);
    for article in ["the ", "a ", "an "] {
        if let Some(rest) = normalized.strip_prefix(article) {
            if !rest.trim().is_empty() {
                return rest.trim().to_string();
            }
        }
    }
    normalized
}

/// Normalized search text for `tracks.search_text` (title + artist + album).
pub fn search_text(title: &str, artist: &str, album: &str) -> String {
    let mut parts = Vec::new();
    for part in [title, artist, album] {
        let n = normalize_lower(part);
        if !n.is_empty() {
            parts.push(n);
        }
    }
    parts.join(" ")
}

/// Strip the Windows verbatim prefix (`\\?\`) for display while keeping UNC
/// paths usable.
pub fn strip_windows_verbatim(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = path.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        path.to_string()
    }
}

/// Normalized path key for local tracks and library roots: Unicode NFC,
/// Windows separator, lowercase, no trailing separator (except drive root like
/// `c:\`).
///
/// NFC is used for textual equality of canonically equivalent filenames; it is
/// not the same operation as case folding or content identity. The key is only
/// one input to local path matching, never a track ID or a move-detection
/// fingerprint.
pub fn path_key(path: &str) -> String {
    let stripped = strip_windows_verbatim(path);
    let mut key = normalize_nfc(&stripped).replace('/', "\\").to_lowercase();
    while key.len() > 3 && key.ends_with('\\') {
        key.pop();
    }
    key
}

/// Whether `candidate` equals or is nested under `root` (both are path keys).
pub fn path_is_same_or_nested(candidate: &str, root: &str) -> bool {
    if candidate == root {
        return true;
    }
    if root.ends_with('\\') {
        candidate.starts_with(root)
    } else {
        candidate.starts_with(&format!("{root}\\"))
    }
}

/// Last path component for display, falling back to the full path.
pub fn display_name_from_path(path: &str) -> String {
    let stripped = strip_windows_verbatim(path);
    let trimmed = stripped.trim_end_matches(['\\', '/']);
    trimmed
        .rsplit(['\\', '/'])
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPOSED_E_ACUTE: &str = "Caf\u{00e9}";
    const DECOMPOSED_E_ACUTE: &str = "Cafe\u{0301}";

    #[test]
    fn nfc_distinguishes_composition_from_case_folding() {
        assert_eq!(normalize_nfc(DECOMPOSED_E_ACUTE), COMPOSED_E_ACUTE);
        assert_eq!(normalize_nfc(COMPOSED_E_ACUTE), COMPOSED_E_ACUTE);
        // NFC alone preserves case and separators.
        assert_eq!(normalize_nfc("C:/Music"), "C:/Music");
        assert_eq!(normalize_nfc("CAF\u{00c9}"), "CAF\u{00c9}");
    }

    #[test]
    fn normalization_and_sort_title_across_scripts() {
        assert_eq!(normalize_lower("  Hello   WORLD\t"), "hello world");
        assert_eq!(normalize_lower(DECOMPOSED_E_ACUTE), "caf\u{00e9}");
        assert_eq!(normalize_lower(COMPOSED_E_ACUTE), "caf\u{00e9}");
        assert_eq!(normalize_lower("\u{00c9}COLE"), "\u{00e9}cole");
        assert_eq!(
            normalize_lower("\u{5468}\u{6770}\u{4f26}"),
            "\u{5468}\u{6770}\u{4f26}"
        );
        assert_eq!(normalize_lower("Beyonc\u{0065}\u{0301}"), "beyonc\u{00e9}");
        assert_eq!(sort_title("The  Beatles"), "beatles");
        assert_eq!(sort_title("A Song"), "song");
        assert_eq!(sort_title("The"), "the");
        assert_eq!(search_text("Song", "Artist", "Album"), "song artist album");
    }

    #[test]
    fn artist_and_album_names_match_across_nfc_forms() {
        let artist_nfd = "Beyonc\u{0065}\u{0301}";
        let artist_nfc = "Beyonc\u{00e9}";
        assert_eq!(normalize_lower(artist_nfd), normalize_lower(artist_nfc));
        assert_eq!(sort_title(artist_nfd), sort_title(artist_nfc));

        let album_nfd = "Caf\u{0065}\u{0301} del Mar";
        let album_nfc = "Caf\u{00e9} del Mar";
        assert_eq!(normalize_lower(album_nfd), normalize_lower(album_nfc));
        assert_eq!(sort_title(album_nfd), sort_title(album_nfc));

        let chinese_album = "\u{8303}\u{7279}\u{897f}\u{4e50}\u{56fe}";
        assert_eq!(normalize_lower(chinese_album), chinese_album);
        assert_eq!(
            search_text("Song", artist_nfd, album_nfd),
            search_text("Song", artist_nfc, album_nfc)
        );
    }

    #[test]
    fn windows_path_keys_are_nfc_case_insensitive_and_slash_normalized() {
        assert_eq!(path_key(r"C:/Music/Album/"), r"c:\music\album");
        assert_eq!(path_key(r"\\?\C:\Music\Album"), r"c:\music\album");
        assert_eq!(path_key(r"C:\"), r"c:\");
        assert_eq!(
            path_key(r"\\?\UNC\server\share\Music"),
            r"\\server\share\music"
        );
        assert!(path_is_same_or_nested(r"c:\music\album", r"c:\music"));
        assert!(!path_is_same_or_nested(r"c:\music2", r"c:\music"));
        assert!(path_is_same_or_nested(r"c:\music", r"c:\music"));
    }

    #[test]
    fn path_key_composes_filenames_but_keeps_path_identity_separate() {
        // Decomposed and precomposed filenames map to the same path key.
        let nfd = format!(r"C:\Music\{DECOMPOSED_E_ACUTE}\song.flac");
        let nfc = format!(r"C:\Music\{COMPOSED_E_ACUTE}\song.flac");
        assert_eq!(path_key(&nfd), path_key(&nfc));
        assert_eq!(path_key(&nfc), "c:\\music\\caf\u{00e9}\\song.flac");

        // Chinese and English mixed file names: NFC preserves characters and
        // only path-key normalization applies Windows lowercasing/separators.
        assert_eq!(
            path_key(r"D:\Music\周杰伦\Album\Track 01.flac"),
            r"d:\music\周杰伦\album\track 01.flac"
        );

        // Different directories remain distinct identities even after NFC/case.
        assert_ne!(
            path_key(r"C:\Music\A\song.flac"),
            path_key(r"C:\Music\B\song.flac")
        );
        // NFC does not erase the distinction between different characters.
        assert_ne!(path_key(r"C:\Music\é.flac"), path_key(r"C:\Music\e.flac"));
    }

    #[test]
    fn display_name_handles_trailing_separator() {
        assert_eq!(display_name_from_path(r"C:\Music\Album\"), "Album");
        assert_eq!(display_name_from_path(r"\\?\C:\Music"), "Music");
    }
}
