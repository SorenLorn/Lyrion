//! Extension classification and local audio metadata/probe inspection.

use std::fs::File;
use std::path::Path;

use lofty::prelude::*;
use lofty::tag::ItemKey;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtensionClass {
    /// Supported in M1 (decodable probe + metadata). Tuple is the format label.
    Supported(&'static str),
    /// Known audio extension not supported in this build. Tuple is (format, reason).
    Unsupported(&'static str, &'static str),
    /// Not an audio file we care about.
    Ignore,
}

/// Classify a lowercase/any-case file extension (without the dot).
///
/// `.opus` is intentionally `Unsupported` because `symphonia-opus` remains a
/// candidate dependency gated by O-31 and is not part of Lyrion M1.
pub fn classify_extension(ext: &str) -> ExtensionClass {
    match ext.to_ascii_lowercase().as_str() {
        "mp3" => ExtensionClass::Supported("mp3"),
        "flac" => ExtensionClass::Supported("flac"),
        "wav" => ExtensionClass::Supported("wav"),
        "m4a" => ExtensionClass::Supported("m4a"),
        "aac" => ExtensionClass::Supported("aac"),
        "alac" => ExtensionClass::Supported("alac"),
        "ogg" | "oga" => ExtensionClass::Supported("vorbis"),
        "opus" => ExtensionClass::Unsupported("opus", "opus_candidate_pending_poc"),
        "wma" => ExtensionClass::Unsupported("wma", "unsupported_format"),
        "ape" => ExtensionClass::Unsupported("ape", "unsupported_format"),
        "wv" => ExtensionClass::Unsupported("wavpack", "unsupported_format"),
        "dsf" | "dff" => ExtensionClass::Unsupported("dsd", "unsupported_format"),
        "aiff" | "aif" => ExtensionClass::Unsupported("aiff", "unsupported_format"),
        "mpc" => ExtensionClass::Unsupported("musepack", "unsupported_format"),
        "tak" => ExtensionClass::Unsupported("tak", "unsupported_format"),
        _ => ExtensionClass::Ignore,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedAudio {
    pub title: String,
    pub sort_title: String,
    pub artist_display: String,
    pub artists: Vec<String>,
    pub album_title: Option<String>,
    pub album_artist: Option<String>,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub duration_ms: Option<i64>,
    pub year: Option<i64>,
    pub genre: Option<String>,
    pub format: String,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub bitrate_kbps: Option<i64>,
}

fn file_stem(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Unknown Title")
        .to_string()
}

fn parse_year(raw: Option<&str>) -> Option<i64> {
    let raw = raw?;
    let digits: String = raw.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 4 {
        digits[..4].parse().ok()
    } else {
        None
    }
}

/// Build fallback metadata (filename title, Unknown Artist/Album).
pub fn fallback_metadata(path: &Path, format: &str) -> ParsedAudio {
    let title = file_stem(path);
    ParsedAudio {
        sort_title: lyrion_core::sort_title(&title),
        title,
        artist_display: "Unknown Artist".into(),
        artists: vec!["Unknown Artist".into()],
        album_title: Some("Unknown Album".into()),
        album_artist: Some("Unknown Artist".into()),
        track_no: None,
        disc_no: None,
        duration_ms: None,
        year: None,
        genre: None,
        format: format.to_string(),
        sample_rate: None,
        bit_depth: None,
        channels: None,
        bitrate_kbps: None,
    }
}

fn metadata_from_lofty(path: &Path, format: &str) -> Option<ParsedAudio> {
    let tagged = lofty::read_from_path(path).ok()?;
    let properties = tagged.properties();
    let tag = tagged.primary_tag().or_else(|| tagged.first_tag());

    let title = tag
        .and_then(|t| t.title())
        .map(|c| c.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| file_stem(path));
    let artist = tag
        .and_then(|t| t.artist())
        .map(|c| c.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown Artist".into());
    let album = tag
        .and_then(|t| t.album())
        .map(|c| c.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Unknown Album".into());
    let album_artist = tag
        .and_then(|t| t.get_string(ItemKey::AlbumArtist))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| Some(artist.clone()));

    let mut artists: Vec<String> = tag
        .map(|t| {
            t.get_strings(ItemKey::TrackArtist)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if artists.is_empty() {
        artists.push(artist.clone());
    }

    let year = tag
        .and_then(|t| {
            t.get_string(ItemKey::RecordingDate)
                .or_else(|| t.get_string(ItemKey::Year))
        })
        .and_then(|s| parse_year(Some(s)));

    Some(ParsedAudio {
        sort_title: lyrion_core::sort_title(&title),
        title,
        artist_display: artist,
        artists,
        album_title: Some(album),
        album_artist,
        track_no: tag.and_then(|t| t.track()).map(i64::from),
        disc_no: tag.and_then(|t| t.disk()).map(i64::from),
        duration_ms: Some(properties.duration().as_millis() as i64),
        year,
        genre: tag
            .and_then(|t| t.genre())
            .map(|c| c.trim().to_string())
            .filter(|s| !s.is_empty()),
        format: format.to_string(),
        sample_rate: properties.sample_rate().map(i64::from),
        bit_depth: properties.bit_depth().map(i64::from),
        channels: properties.channels().map(i64::from),
        bitrate_kbps: properties
            .audio_bitrate()
            .or_else(|| properties.overall_bitrate())
            .map(i64::from),
    })
}

/// Best-effort metadata for unsupported files (tags if lofty can read them).
pub fn inspect_unsupported(path: &Path, format: &str) -> ParsedAudio {
    metadata_from_lofty(path, format).unwrap_or_else(|| fallback_metadata(path, format))
}

/// Probe a supported file with Symphonia (decodability/container check) and
/// read tags/properties with lofty. Any I/O, probe or parse failure is an error;
/// the scanner marks such files `unsupported`/`probe_failed`.
pub fn inspect_supported(path: &Path, format: &str) -> Result<ParsedAudio, String> {
    // Container/codec probe via Symphonia. We require an audio track.
    let file = File::open(path).map_err(|e| format!("read_error: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| format!("probe_failed: {e}"))?;
    if probed.default_track(TrackType::Audio).is_none() {
        return Err("probe_failed: no audio track".into());
    }

    // Read metadata (lofty failure alone is tolerated with fallback fields,
    // because the probe already proved the file is a supported container).
    Ok(metadata_from_lofty(path, format).unwrap_or_else(|| fallback_metadata(path, format)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extension_classification_matches_scope() {
        assert_eq!(classify_extension("MP3"), ExtensionClass::Supported("mp3"));
        assert_eq!(
            classify_extension("ogg"),
            ExtensionClass::Supported("vorbis")
        );
        assert_eq!(
            classify_extension("opus"),
            ExtensionClass::Unsupported("opus", "opus_candidate_pending_poc")
        );
        assert_eq!(
            classify_extension("wma"),
            ExtensionClass::Unsupported("wma", "unsupported_format")
        );
        assert_eq!(classify_extension("txt"), ExtensionClass::Ignore);
        assert_eq!(classify_extension("jpg"), ExtensionClass::Ignore);
    }

    #[test]
    fn year_parsing() {
        assert_eq!(parse_year(Some("2026-01-02")), Some(2026));
        assert_eq!(parse_year(Some("1999")), Some(1999));
        assert_eq!(parse_year(Some("abc")), None);
        assert_eq!(parse_year(None), None);
    }
}
