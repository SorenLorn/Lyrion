//! Lyrion lyrics parser and timeline helpers.
//!
//! Parses LRC (and plain) lyrics into a timed line timeline. This is the
//! authoritative Rust-side lyrics parsing capability; the frontend is
//! responsible only for rendering and never re-implements parsing.
//!
//! Supported input:
//! - Standard LRC with one or more `[mm:ss.xx]` timestamps per line.
//! - LRC metadata tags (`ti`, `ar`, `al`, `by`, `offset`).
//! - Plain text (no timestamps): lines are kept but flagged as untimelined.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A single timed lyric line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricLine {
    /// Start time of the line in milliseconds. `-1` means the line has no
    /// timing (plain lyrics).
    pub time_ms: i64,
    pub text: String,
}

/// Lyric metadata carried by the LRC header tags.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricMeta {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub author: Option<String>,
    /// Global time offset in milliseconds applied to every timestamp.
    pub offset_ms: i64,
}

/// A parsed lyric timeline.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LyricTimeline {
    pub meta: LyricMeta,
    pub lines: Vec<LyricLine>,
}

/// Error returned when a lyric payload cannot be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LyricParseError {
    /// A timestamp token was malformed (e.g. `[xx:xx]` or out-of-range).
    BadTimestamp(String),
    /// A timestamp value was negative or exceeded the supported range.
    OutOfRangeTimestamp(i64),
}

impl fmt::Display for LyricParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LyricParseError::BadTimestamp(token) => {
                write!(f, "malformed LRC timestamp: {token}")
            }
            LyricParseError::OutOfRangeTimestamp(ms) => {
                write!(f, "LRC timestamp out of range: {ms} ms")
            }
        }
    }
}

impl std::error::Error for LyricParseError {}

impl LyricTimeline {
    /// Whether every line carries a real timestamp.
    pub fn is_timed(&self) -> bool {
        !self.lines.is_empty() && self.lines.iter().all(|l| l.time_ms >= 0)
    }

    /// The index of the last line whose start time is `<= time_ms`, or `None`
    /// when the timeline is empty or the time precedes the first line.
    ///
    /// Offset is applied before the comparison, matching LRC `offset` semantics.
    pub fn line_index_at(&self, time_ms: i64) -> Option<usize> {
        let adjusted = time_ms - self.meta.offset_ms;
        self.lines
            .iter()
            .rposition(|l| l.time_ms <= adjusted && l.time_ms >= 0)
    }

    /// The line active at `time_ms`, if any.
    pub fn line_at(&self, time_ms: i64) -> Option<&LyricLine> {
        self.line_index_at(time_ms).map(|i| &self.lines[i])
    }
}

/// Parse an LRC payload into a [`LyricTimeline`].
pub fn parse_lrc(content: &str) -> Result<LyricTimeline, LyricParseError> {
    let mut meta = LyricMeta::default();
    let mut lines: Vec<LyricLine> = Vec::new();

    for raw in content.lines() {
        let line = raw.trim_end();
        if line.is_empty() {
            continue;
        }

        // Collect every leading bracket token. Digit-led tokens are
        // timestamps; letter-led tokens are metadata tags (`[ti:...]` etc.).
        let mut rest = line;
        let mut timestamps: Vec<i64> = Vec::new();
        while let Some(open) = rest.find('[') {
            let close = match rest[open..].find(']') {
                Some(rel) => open + rel,
                None => break,
            };
            let token = &rest[open + 1..close];
            if token.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                match parse_timestamp(token) {
                    Ok(ms) => timestamps.push(ms),
                    Err(e) => return Err(e),
                }
            } else if let Some(value) = parse_meta_tag(token) {
                apply_meta_tag(&mut meta, value);
            }
            rest = &rest[close + 1..];
        }

        // A line that had brackets but no remaining text is pure metadata
        // or a timestamp with no lyric text; skip it entirely.
        if rest.trim().is_empty() {
            continue;
        }

        if timestamps.is_empty() {
            // Non-timestamped line: metadata tag or plain text.
            if let Some(value) = parse_meta_tag(rest) {
                apply_meta_tag(&mut meta, value);
            } else {
                lines.push(LyricLine {
                    time_ms: -1,
                    text: rest.trim().to_string(),
                });
            }
            continue;
        }

        let text = rest.trim();
        // A line with several timestamps produces one entry per timestamp,
        // keeping the shared text; the earliest timestamp wins for ordering.
        let mut ordered: Vec<i64> = timestamps.clone();
        ordered.sort_unstable();
        for t in ordered {
            lines.push(LyricLine {
                time_ms: t,
                text: text.to_string(),
            });
        }
    }

    Ok(LyricTimeline { meta, lines })
}

/// Parse a plain (untimelined) lyric payload. Every non-empty line is kept with
/// `time_ms = -1`; no offset or metadata is produced.
pub fn parse_plain(content: &str) -> LyricTimeline {
    let lines = content
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(|l| LyricLine {
            time_ms: -1,
            text: l.to_string(),
        })
        .collect();
    LyricTimeline {
        meta: LyricMeta::default(),
        lines,
    }
}

fn parse_timestamp(token: &str) -> Result<i64, LyricParseError> {
    // Accept [mm:ss], [mm:ss.xx] and [mm:ss.xxx].
    let (minutes_part, seconds_part) = match token.split_once(':') {
        Some(parts) => parts,
        None => return Err(LyricParseError::BadTimestamp(token.to_string())),
    };
    let minutes: i64 = minutes_part
        .trim()
        .parse()
        .map_err(|_| LyricParseError::BadTimestamp(token.to_string()))?;
    let seconds: f64 = seconds_part
        .trim()
        .parse()
        .map_err(|_| LyricParseError::BadTimestamp(token.to_string()))?;
    if minutes < 0 || seconds < 0.0 {
        return Err(LyricParseError::BadTimestamp(token.to_string()));
    }
    let ms = minutes
        .checked_mul(60_000)
        .and_then(|m| m.checked_add((seconds * 1000.0) as i64))
        .ok_or(LyricParseError::OutOfRangeTimestamp(0))?;
    if ms < 0 {
        return Err(LyricParseError::OutOfRangeTimestamp(ms));
    }
    Ok(ms)
}

fn parse_meta_tag(text: &str) -> Option<(String, String)> {
    let (key, value) = text.split_once(':')?;
    let key = key.trim().to_ascii_lowercase();
    let value = value.trim().to_string();
    if value.is_empty() {
        return None;
    }
    match key.as_str() {
        "ti" | "ar" | "al" | "by" | "offset" => Some((key, value)),
        _ => None,
    }
}

fn apply_meta_tag(meta: &mut LyricMeta, (key, value): (String, String)) {
    match key.as_str() {
        "ti" => meta.title = Some(value.to_string()),
        "ar" => meta.artist = Some(value.to_string()),
        "al" => meta.album = Some(value.to_string()),
        "by" => meta.author = Some(value.to_string()),
        "offset" => {
            if let Ok(ms) = value.parse::<i64>() {
                meta.offset_ms = ms;
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_lrc_with_timestamps() {
        let lrc = "[ti:Song]\n[ar:Artist]\n[00:01.00]first\n[00:03.50]second\n";
        let tl = parse_lrc(lrc).expect("parse ok");
        assert_eq!(tl.meta.title.as_deref(), Some("Song"));
        assert_eq!(tl.meta.artist.as_deref(), Some("Artist"));
        assert_eq!(tl.lines.len(), 2);
        assert_eq!(tl.lines[0].time_ms, 1_000);
        assert_eq!(tl.lines[0].text, "first");
        assert_eq!(tl.lines[1].time_ms, 3_500);
        assert!(tl.is_timed());
    }

    #[test]
    fn applies_offset_to_lookup() {
        let lrc = "[offset:500]\n[00:01.00]first\n[00:03.00]second\n";
        let tl = parse_lrc(lrc).expect("parse ok");
        assert_eq!(tl.meta.offset_ms, 500);
        // At 1500ms (adjusted 1000ms) the first line is active.
        assert_eq!(tl.line_at(1_500).map(|l| l.text.as_str()), Some("first"));
        // At 3500ms (adjusted 3000ms) the second line is active.
        assert_eq!(tl.line_at(3_500).map(|l| l.text.as_str()), Some("second"));
    }

    #[test]
    fn handles_multiple_timestamps_per_line() {
        let lrc = "[00:01.00][00:02.00]chorus\n";
        let tl = parse_lrc(lrc).expect("parse ok");
        assert_eq!(tl.lines.len(), 2);
        assert_eq!(tl.lines[0].time_ms, 1_000);
        assert_eq!(tl.lines[1].time_ms, 2_000);
        assert_eq!(tl.lines[0].text, "chorus");
    }

    #[test]
    fn rejects_malformed_timestamp() {
        let err = parse_lrc("[00:xx]bad\n").expect_err("must fail");
        assert!(matches!(err, LyricParseError::BadTimestamp(_)));
    }

    #[test]
    fn plain_text_is_untimelined() {
        let tl = parse_plain("line one\n\nline two\n");
        assert_eq!(tl.lines.len(), 2);
        assert!(tl.lines.iter().all(|l| l.time_ms == -1));
        assert!(!tl.is_timed());
        assert_eq!(tl.line_at(0), None);
    }

    #[test]
    fn line_index_at_returns_none_before_first_line() {
        let lrc = "[00:02.00]second\n";
        let tl = parse_lrc(lrc).expect("parse ok");
        assert_eq!(tl.line_index_at(1_000), None);
        assert_eq!(tl.line_index_at(2_000), Some(0));
    }
}
