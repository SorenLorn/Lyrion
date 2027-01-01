//! Remote cover/avatar image proxy for the desktop WebView.
//!
//! The Tauri WebView's CSP allows images only from `'self'`, `data:`, `blob:`
//! and the `lyrion-cover` custom scheme (served at
//! `http://lyrion-cover.localhost` on Windows). Online source songs and
//! collections carry remote cover URLs; the frontend rewrites them to
//! `http://lyrion-cover.localhost/online?url=<encoded>`, and the Tauri host
//! registers the `lyrion-cover` scheme which calls [`fetch_cover`]. Only hosts
//! belonging to the supported music platforms are allowed through.

use std::io::Read as _;
use std::sync::OnceLock;
use std::time::Duration;

use lyrion_core::{ApiError, ApiErrorCode, ApiResult};

/// Maximum accepted cover image size (8 MiB).
pub const MAX_COVER_BYTES: usize = 8 * 1024 * 1024;

const ALLOWED_COVER_HOST_SUFFIXES: &[&str] = &[
    ".music.126.net", // NetEase covers/avatars
    ".gtimg.cn",      // QQ Music covers
    ".qlogo.cn",      // QQ avatars
    ".qq.com",        // QQ CDN avatars
    ".kugou.com",     // KuGou covers/avatars
    ".kugoucdn.com",  // KuGou CDN
    ".kuwo.cn",       // Bodian/Kuwo covers/avatars
    ".kwcdn.com",     // Kuwo CDN
];

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
            if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        if bytes[index] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[index]);
        }
        index += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Extract and validate the `url` query parameter from a cover proxy request.
pub fn cover_proxy_target(query: Option<&str>) -> ApiResult<String> {
    let query = query.ok_or_else(|| ApiError::validation("cover proxy query is missing"))?;
    let raw = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("url="))
        .ok_or_else(|| ApiError::validation("cover proxy query is missing the url parameter"))?;
    let url = percent_decode(raw);
    validate_cover_url(&url)?;
    Ok(url)
}

/// Validate that a cover URL is http(s) and targets a supported platform CDN.
pub fn validate_cover_url(url: &str) -> ApiResult<()> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or_else(|| ApiError::validation("cover url must use http or https"))?;
    let authority = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if authority.is_empty() || authority.contains('@') {
        return Err(ApiError::validation("cover url authority is invalid"));
    }
    let host = authority.split(':').next().unwrap_or("");
    if !ALLOWED_COVER_HOST_SUFFIXES
        .iter()
        .any(|suffix| host.ends_with(suffix))
    {
        return Err(ApiError::validation(
            "cover url host is not an allowed music platform CDN",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct CoverImage {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

fn cover_http() -> ApiResult<&'static reqwest::blocking::Client> {
    static CLIENT: OnceLock<reqwest::blocking::Client> = OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| ApiError::new(ApiErrorCode::ProviderNetwork, format!("cover client: {e}")))?;
    let _ = CLIENT.set(client);
    CLIENT
        .get()
        .ok_or_else(|| ApiError::internal("cover client is not initialized"))
}

/// Fetch a cover image from an allowed platform CDN.
pub fn fetch_cover(url: &str) -> ApiResult<CoverImage> {
    validate_cover_url(url)?;
    let response = cover_http()?
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
        )
        .send()
        .map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("cover fetch failed: {e}"),
            )
        })?;
    if !response.status().is_success() {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            format!("cover fetch HTTP {}", response.status().as_u16()),
        ));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("image/jpeg")
        .split(';')
        .next()
        .unwrap_or("image/jpeg")
        .trim()
        .to_string();
    if !content_type.starts_with("image/") {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            "cover response is not an image",
        ));
    }
    let mut bytes = Vec::new();
    response
        .take((MAX_COVER_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("cover read failed: {e}"),
            )
        })?;
    if bytes.len() > MAX_COVER_BYTES {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            "cover image exceeded size limit",
        ));
    }
    Ok(CoverImage {
        content_type,
        bytes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates_cover_proxy_query() {
        let target = cover_proxy_target(Some(
            "url=https%3A%2F%2Fp1.music.126.net%2Fa.jpg%3Fparam%3D300y300",
        ))
        .unwrap();
        assert_eq!(target, "https://p1.music.126.net/a.jpg?param=300y300");

        let target = cover_proxy_target(Some(
            "url=https%3A%2F%2Fy.gtimg.cn%2Fmusic%2Fphoto_new%2FT002R300x300M000abc.jpg",
        ))
        .unwrap();
        assert!(target.contains("y.gtimg.cn"));
    }

    #[test]
    fn rejects_untrusted_or_invalid_cover_urls() {
        assert!(cover_proxy_target(None).is_err());
        assert!(cover_proxy_target(Some("other=1")).is_err());
        assert!(cover_proxy_target(Some("url=javascript%3Aalert(1)")).is_err());
        assert!(cover_proxy_target(Some("url=https%3A%2F%2Fevil.example%2Fa.png")).is_err());
        assert!(cover_proxy_target(Some(
            "url=https%3A%2F%2Fevilmusic.126.net.evil.example%2Fa.png"
        ))
        .is_err());
        assert!(
            cover_proxy_target(Some("url=https%3A%2F%2Fuser%40p1.music.126.net%2Fa.png")).is_err()
        );
        assert!(validate_cover_url("https://img.kugou.com/a.jpg").is_ok());
        assert!(validate_cover_url("https://thirdqq.qlogo.cn/a.jpg").is_ok());
        assert!(validate_cover_url("https://img.kuwo.cn/a.jpg").is_ok());
    }
}
