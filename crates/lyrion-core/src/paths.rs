//! Deterministic normalization helpers (no I/O).

/// Collapse whitespace and lowercase. Full Unicode NFC normalization is not
/// available without an extra dependency; M1 intentionally stays dependency-free
/// and uses Rust's Unicode-aware lowercase conversion.
pub fn normalize_lower(input: &str) -> String {
    input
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

/// Normalized path key for local tracks and library roots: Windows separator,
/// lowercase, no trailing separator (except drive root like `c:\`).
pub fn path_key(path: &str) -> String {
    let stripped = strip_windows_verbatim(path);
    let mut key = stripped.replace('/', "\\").to_lowercase();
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

    #[test]
    fn normalization_and_sort_title() {
        assert_eq!(normalize_lower("  Hello   WORLD\t"), "hello world");
        assert_eq!(sort_title("The  Beatles"), "beatles");
        assert_eq!(sort_title("A Song"), "song");
        assert_eq!(sort_title("The"), "the");
        assert_eq!(search_text("Song", "Artist", "Album"), "song artist album");
    }

    #[test]
    fn windows_path_keys_are_case_insensitive_and_slash_normalized() {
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
    fn display_name_handles_trailing_separator() {
        assert_eq!(display_name_from_path(r"C:\Music\Album\"), "Album");
        assert_eq!(display_name_from_path(r"\\?\C:\Music"), "Music");
    }
}
