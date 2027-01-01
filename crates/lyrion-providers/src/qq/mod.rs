//! QQ Music (QQ 音乐) online provider.
//!
//! Rust port of the QQ Music protocol used by Folia's bundled QQ source
//! (`@yakult-green-tea/qq-music-api` 3.3.9):
//!
//! - QR login over QQ Connect ptlogin (`ptqrshow` → `ptqrlogin` → `check_sig`
//!   → `login_jump` → `oauth2.0/authorize` → musicu `QQConnectLogin.LoginServer
//!   / QQLogin`), which returns a `musickey` / `musicid` credential;
//! - credential stored in the OS keyring (`com.sorenlorn.lyrion.qq` /
//!   `session`);
//! - anonymous lite search, anonymous song detail, anonymous `CgiGetVkey`
//!   playback URLs;
//! - authenticated musicu calls under the official web-player identity
//!   (`ct: 24, platform: yqq.json`, `g_tk` derived from `musickey`) for account
//!   playlists, playlist tracks and `UrlGetVkey` playback URLs.
//!
//! Scope mirrors the other Lyrion online providers: QR login, account
//! playlists, playlist tracks, search, song detail, audio URL and local cache
//! playback.

use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use lyrion_core::{ApiError, ApiErrorCode, ApiResult};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

mod qrc;

const MUSICU_URL: &str = "https://u.y.qq.com/cgi-bin/musicu.fcg";
const PTLOGIN_HOST: &str = "https://xui.ptlogin2.qq.com";
const LOGIN_JUMP: &str = "https://graph.qq.com/oauth2.0/login_jump";
const AUTHORIZE_URL: &str = "https://graph.qq.com/oauth2.0/authorize";
const CHECK_SIG_ORIGIN: &str = "https://ssl.ptlogin2.graph.qq.com";
const PTLOGIN_APP_ID: &str = "716027609";
const CONNECT_CLIENT_ID: &str = "100497308";
const SCOPE: &str = "get_user_info,get_app_friends";
const PTLOGIN_QR_TTL_SECS: u64 = 120;
const ANONYMOUS_SIGN: &str = "zzannc1o6o9b4i971602f3554385022046ab796512b7012";
const DEFAULT_STREAM_DOMAIN: &str = "http://dl.stream.qqmusic.qq.com/";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
const LITE_UA: &str = "okhttp/3.14.9";
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PNG_BYTES: usize = 8192;
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

const KEYRING_SERVICE: &str = "com.sorenlorn.lyrion.qq";
const KEYRING_ACCOUNT: &str = "session";

const PNG_SIGNATURE: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).ok();
                if let Some(value) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    out.push(value);
                    index += 3;
                } else {
                    out.push(bytes[index]);
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// QQ hash33: `hash = hash + (hash << 5) + charCode` (32-bit wrap), `& 0x7fffffff`.
fn hash33(value: &str, initial: u32) -> u32 {
    let mut result = initial;
    for ch in value.chars() {
        let code = ch as u32;
        result = result.wrapping_add((result.wrapping_shl(5)).wrapping_add(code));
    }
    result & 0x7fff_ffff
}

fn is_http_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

fn value_to_string(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => String::new(),
    }
}

fn value_to_i64(value: Option<&Value>) -> Option<i64> {
    match value {
        Some(Value::Number(number)) => number.as_i64(),
        Some(Value::String(text)) => text.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn first_string_of(value: &Value, keys: &[&str]) -> String {
    for key in keys {
        let text = value_to_string(value.get(*key));
        if !text.is_empty() {
            return text;
        }
    }
    String::new()
}

fn random_digits(count: usize) -> String {
    let uuid = Uuid::new_v4();
    let mut out = String::with_capacity(count);
    let mut index = 0;
    while out.len() < count {
        let byte = uuid.as_bytes()[index % 16];
        if out.is_empty() {
            // First digit must be 1-9 so the JSON value is a valid positive
            // number (QQ's search_id / guid expectations).
            out.push(char::from(b'1' + (byte % 9)));
        } else {
            out.push(char::from(b'0' + (byte % 10)));
        }
        index += 1;
    }
    out
}

fn random_hex(len: usize) -> String {
    let mut out = String::with_capacity(len);
    let mut counter = 0u32;
    while out.len() < len {
        let uuid = Uuid::new_v4();
        for byte in uuid.as_bytes() {
            out.push_str(&format!("{byte:02x}"));
            if out.len() >= len {
                break;
            }
        }
        counter = counter.wrapping_add(1);
        if counter > 64 {
            break;
        }
    }
    out.truncate(len);
    out
}

fn is_trusted_host_path(url: &str, origin: &str, path: &str) -> bool {
    let Some(rest) = url.strip_prefix(origin) else {
        return false;
    };
    if rest.contains('#') || rest.contains('@') {
        return false;
    }
    let Some(after_path) = rest.strip_prefix(path) else {
        return false;
    };
    after_path.is_empty() || after_path.starts_with('?')
}

fn query_values(url: &str, key: &str) -> Vec<String> {
    let Some((_, query)) = url.split_once('?') else {
        return Vec::new();
    };
    let mut values = Vec::new();
    for pair in query.split('&') {
        let Some((name, value)) = pair.split_once('=') else {
            if pair == key {
                values.push(String::new());
            }
            continue;
        };
        if name == key {
            values.push(percent_decode(value));
        }
    }
    values
}

fn is_cookie_value(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 512
        && value.bytes().all(|b| {
            (0x21..=0x7e).contains(&b) && b != b'"' && b != b',' && b != b';' && b != b'\\'
        })
}

fn strip_prefix_ascii_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    if value.len() >= prefix.len() && value[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&value[prefix.len()..])
    } else {
        None
    }
}

fn set_cookie_value(
    headers: &reqwest::header::HeaderMap,
    name: &str,
    domain: &str,
) -> Option<String> {
    let mut found: Option<String> = None;
    for header in headers.get_all(reqwest::header::SET_COOKIE) {
        let Ok(text) = header.to_str() else {
            continue;
        };
        // Some servers fold several cookies into one header line.
        for entry in text.split(',') {
            let parts: Vec<&str> = entry.split(';').map(str::trim).collect();
            let Some((cookie_name, cookie_value)) = parts.first().and_then(|p| p.split_once('='))
            else {
                continue;
            };
            if cookie_name.trim() != name {
                continue;
            }
            let declared = parts[1..].iter().find_map(|part| {
                strip_prefix_ascii_case(part, "domain=")
                    .map(|value| value.trim().trim_start_matches('.').to_ascii_lowercase())
            });
            if declared.as_deref() != Some(domain) {
                continue;
            }
            let expired = parts[1..].iter().any(|part| {
                strip_prefix_ascii_case(part, "max-age=")
                    .map(|v| v.trim() == "0")
                    .unwrap_or(false)
            });
            let value = cookie_value.trim();
            if expired || !is_cookie_value(value) {
                found = None;
            } else {
                found = Some(value.to_string());
            }
        }
    }
    found
}

/// Parse `ptuiCB('code','b','url', ...)` responses.
fn parse_ptui_cb(body: &str) -> ApiResult<Vec<String>> {
    let trimmed = body.trim().trim_end_matches(';').trim();
    let Some(inner) = trimmed
        .strip_prefix("ptuiCB(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            "qq ptlogin returned a malformed response",
        ));
    };
    let mut values = Vec::new();
    let chars: Vec<char> = inner.chars().collect();
    let mut index = 0usize;
    loop {
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] != '\'' {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq ptlogin response argument is malformed",
            ));
        }
        index += 1;
        let mut value = String::new();
        let mut closed = false;
        while index < chars.len() {
            let ch = chars[index];
            if ch == '\\' && index + 1 < chars.len() {
                let next = chars[index + 1];
                match next {
                    'n' => value.push('\n'),
                    'r' => value.push('\r'),
                    't' => value.push('\t'),
                    'x' if index + 3 < chars.len() => {
                        let hex: String = chars[index + 2..index + 4].iter().collect();
                        if let Ok(byte) = u8::from_str_radix(&hex, 16) {
                            value.push(byte as char);
                            index += 4;
                            continue;
                        }
                        value.push(next);
                    }
                    'u' if index + 5 < chars.len() => {
                        let hex: String = chars[index + 2..index + 6].iter().collect();
                        if let Ok(code) = u32::from_str_radix(&hex, 16) {
                            if let Some(decoded) = char::from_u32(code) {
                                value.push(decoded);
                                index += 6;
                                continue;
                            }
                        }
                        value.push(next);
                    }
                    other => value.push(other),
                }
                index += 2;
                continue;
            }
            if ch == '\'' {
                closed = true;
                index += 1;
                break;
            }
            value.push(ch);
            index += 1;
        }
        if !closed {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq ptlogin response string is unterminated",
            ));
        }
        values.push(value);
        while index < chars.len() && chars[index].is_whitespace() {
            index += 1;
        }
        if index >= chars.len() {
            break;
        }
        if chars[index] != ',' || values.len() >= 7 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq ptlogin response separator is malformed",
            ));
        }
        index += 1;
    }
    if values.len() < 6
        || values.len() > 7
        || !values[0].chars().all(|c| c.is_ascii_digit())
        || values[0].is_empty()
    {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            "qq ptlogin response has unexpected arguments",
        ));
    }
    Ok(values)
}

// ---------------------------------------------------------------------------
// DTOs
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqLoginState {
    /// `waiting` | `scanned` | `confirmed` | `expired`
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqSession {
    /// Resolved numeric account id (`str_musicid` preferred over `musicid`).
    pub musicid: String,
    #[serde(default)]
    pub nickname: String,
    #[serde(default)]
    pub avatar_url: String,
    pub musickey: String,
    #[serde(default = "default_login_type")]
    pub login_type: i64,
    #[serde(default)]
    pub encrypt_uin: String,
}

fn default_login_type() -> i64 {
    2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqUser {
    pub id: String,
    pub nickname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqNamedRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqAlbumRef {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqSong {
    /// Song mid (the canonical QQ media id used in track ids).
    pub id: String,
    /// `file.media_mid` used to build vkey filenames.
    #[serde(default)]
    pub media_mid: String,
    pub title: String,
    pub artists: Vec<QqNamedRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<QqAlbumRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqCollection {
    pub id: String,
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_count: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_owned: Option<bool>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqPage<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    pub has_more: bool,
    pub next_offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqAudioSource {
    pub url: String,
    pub quality: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QqLyric {
    /// `qrc` (word-timed) or `lrc` (line-timed).
    pub format: String,
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub romanization_text: Option<String>,
}

#[derive(Debug, Clone)]
struct QrSession {
    key: String,
    image_url: String,
    check_sig_url: Option<String>,
    expires_at: Instant,
}

/// Rust-side QQ Music client.
pub struct QqClient {
    http: reqwest::blocking::Client,
    http_manual: reqwest::blocking::Client,
    qr_sessions: Vec<QrSession>,
    session: Option<QqSession>,
}

impl QqClient {
    pub fn new() -> ApiResult<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(25))
            .build()
            .map_err(|e| {
                ApiError::new(ApiErrorCode::ProviderNetwork, format!("http client: {e}"))
            })?;
        let http_manual = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(25))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| {
                ApiError::new(ApiErrorCode::ProviderNetwork, format!("http client: {e}"))
            })?;
        let session = Self::load_persisted_session();
        Ok(Self {
            http,
            http_manual,
            qr_sessions: Vec::new(),
            session,
        })
    }

    fn keyring_entry() -> ApiResult<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|e| ApiError::internal(format!("qq keyring unavailable: {e}")))
    }

    fn load_persisted_session() -> Option<QqSession> {
        let entry = Self::keyring_entry().ok()?;
        let raw = entry.get_password().ok()?;
        let parsed: QqSession = serde_json::from_str(&raw).ok()?;
        if parsed.musickey.trim().is_empty() || parsed.musicid.trim().is_empty() {
            return None;
        }
        Some(parsed)
    }

    fn persist_session(&self, session: &QqSession) -> ApiResult<()> {
        let entry = Self::keyring_entry()?;
        let payload = serde_json::to_string(session)
            .map_err(|e| ApiError::internal(format!("serialize qq session: {e}")))?;
        entry.set_password(&payload).map_err(|e| {
            ApiError::new(
                ApiErrorCode::KeyringUnavailable,
                format!("keyring store: {e}"),
            )
        })
    }

    fn delete_persisted_session(&self) {
        if let Ok(entry) = Self::keyring_entry() {
            let _ = entry.delete_credential();
        }
    }

    fn require_session(&self) -> ApiResult<&QqSession> {
        self.session.as_ref().ok_or_else(|| {
            ApiError::new(ApiErrorCode::ProviderAuthFailed, "qq sign-in is required")
        })
    }

    // -----------------------------------------------------------------------
    // musicu transport
    // -----------------------------------------------------------------------

    fn parse_musicu_reply(&self, text: &str, phase: &str) -> ApiResult<Value> {
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} response exceeded size limit"),
            ));
        }
        let body: Value = serde_json::from_str(text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} response is not JSON: {e}"),
            )
        })?;
        musicu_data_from(&body, phase)
    }

    fn post_musicu_root(
        &self,
        body: &Value,
        headers: &[(&str, String)],
        phase: &str,
    ) -> ApiResult<Value> {
        let mut request = self
            .http
            .post(MUSICU_URL)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::REFERER, "https://y.qq.com/");
        for (name, value) in headers {
            request = request.header(*name, value);
        }
        let body_text = serde_json::to_string(body)
            .map_err(|e| ApiError::internal(format!("serialize qq {phase} request: {e}")))?;
        let response = request.body(body_text).send().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} request: {e}"),
            )
        })?;
        let status = response.status();
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} response: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} HTTP {}", status.as_u16()),
            ));
        }
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} response exceeded size limit"),
            ));
        }
        serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} response is not JSON: {e}"),
            )
        })
    }

    fn post_musicu(
        &self,
        body: &Value,
        headers: &[(&str, String)],
        phase: &str,
    ) -> ApiResult<Value> {
        let root = self.post_musicu_root(body, headers, phase)?;
        musicu_data_from(&root, phase)
    }

    /// Authenticated musicu RPC under the official web-player identity.
    fn call_web_player_musicu(
        &self,
        module: &str,
        method: &str,
        param: Value,
        phase: &str,
    ) -> ApiResult<Value> {
        let session = self.require_session()?;
        let gtk = hash33(&session.musickey, 5381);
        let body = json!({
            "comm": {
                "ct": 24,
                "cv": 4747474,
                "platform": "yqq.json",
                "format": "json",
                "inCharset": "utf-8",
                "outCharset": "utf-8",
                "notice": 0,
                "needNewCode": 1,
                "uin": session.musicid,
                "g_tk": gtk,
                "g_tk_new_20200303": gtk,
            },
            "req_0": {
                "module": module,
                "method": method,
                "param": param,
            }
        });
        let cookie = format!(
            "uin={uid}; qqmusic_uin={uid}; qm_keyst={key}; qqmusic_key={key}",
            uid = session.musicid,
            key = session.musickey
        );
        self.post_musicu(
            &body,
            &[
                ("Cookie", cookie),
                ("Referer", "https://y.qq.com/".to_string()),
            ],
            phase,
        )
    }

    fn call_lite_search(&self, query: &str, limit: i64, page: i64) -> ApiResult<Value> {
        let body = json!({
            "comm": {
                "ct": 11,
                "cv": "1003006",
                "v": "1003006",
                "tmeAppID": "qqmusiclight",
                "nettype": "NETWORK_WIFI",
                "udid": "0",
                "uid": "0",
            },
            "req_0": {
                "module": "music.search.SearchCgiService",
                "method": "DoSearchForQQMusicLite",
                "param": {
                    "search_id": random_digits(18),
                    "remoteplace": "search.android.keyboard",
                    "query": query,
                    "search_type": 7,
                    "num_per_page": limit,
                    "page_num": page,
                    "highlight": 0,
                    "nqc_flag": 0,
                    "page_id": 1,
                    "grp": 1,
                }
            }
        });
        self.post_musicu(
            &body,
            &[
                ("Cookie", "tmeLoginType=-1".to_string()),
                ("User-Agent", LITE_UA.to_string()),
            ],
            "search",
        )
    }

    fn call_anonymous_detail(&self, songmid: &str) -> ApiResult<Value> {
        let body = json!({
            "comm": { "ct": 24, "cv": 0 },
            "req_0": {
                "module": "music.pf_song_detail_svr",
                "method": "get_song_detail_yqq",
                "param": { "song_type": 0, "song_mid": songmid },
            }
        });
        self.post_musicu(&body, &[], "song_detail")
    }

    // -----------------------------------------------------------------------
    // QR login (ptlogin)
    // -----------------------------------------------------------------------

    /// Start a QR login: fetches a PNG QR from ptlogin, stores it for
    /// `login_qr_url`, and returns the opaque key (`qrsig`).
    pub fn login_qr_key(&mut self) -> ApiResult<String> {
        let now = Instant::now();
        self.qr_sessions.retain(|session| session.expires_at > now);
        let t = format!("0.{}", random_digits(16));
        let url = format!(
            "{PTLOGIN_HOST}/ssl/ptqrshow?appid={PTLOGIN_APP_ID}&e=2&l=M&s=3&d=72&v=4&t={t}&daid=383&pt_3rd_aid={CONNECT_CLIENT_ID}&u1={}",
            urlencode(LOGIN_JUMP)
        );
        let response = self
            .http_manual
            .get(&url)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq ptqrshow request: {e}"),
                )
            })?;
        let status = response.status();
        if status.as_u16() != 200 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq ptqrshow HTTP {}", status.as_u16()),
            ));
        }
        let qrsig =
            set_cookie_value(response.headers(), "qrsig", "ptlogin2.qq.com").ok_or_else(|| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    "qq ptqrshow response has no qrsig cookie",
                )
            })?;
        let bytes = response.bytes().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq ptqrshow body: {e}"),
            )
        })?;
        if bytes.len() < 32 || bytes.len() > MAX_PNG_BYTES || bytes[..8] != PNG_SIGNATURE {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq ptqrshow response is not a PNG",
            ));
        }
        use base64::Engine as _;
        let image_url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&bytes)
        );
        let key = qrsig.clone();
        self.qr_sessions.push(QrSession {
            key: key.clone(),
            image_url,
            check_sig_url: None,
            expires_at: now + Duration::from_secs(PTLOGIN_QR_TTL_SECS),
        });
        Ok(key)
    }

    /// The QR image data URL captured for `key`.
    pub fn login_qr_url(&self, key: &str) -> String {
        if let Some(session) = self
            .qr_sessions
            .iter()
            .rev()
            .find(|session| session.key == key)
        {
            return session.image_url.clone();
        }
        crate::qr::qr_svg_data_url(key).unwrap_or_else(|_| key.to_string())
    }

    fn current_qr(&self, key: &str) -> Option<QrSession> {
        self.qr_sessions
            .iter()
            .rev()
            .find(|session| session.key == key)
            .cloned()
    }

    fn poll_ptlogin_qr(&self, qrsig: &str) -> ApiResult<PtloginPoll> {
        if !is_cookie_value(qrsig) {
            return Err(ApiError::validation("qq qr key is invalid"));
        }
        let token = hash33(qrsig, 0);
        let url = format!(
            "{PTLOGIN_HOST}/ssl/ptqrlogin?u1={}&from_ui=1&aid={PTLOGIN_APP_ID}&daid=383&pt_3rd_aid={CONNECT_CLIENT_ID}&ptqrtoken={token}",
            urlencode(LOGIN_JUMP)
        );
        let response = self
            .http_manual
            .get(&url)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::COOKIE, format!("qrsig={qrsig}"))
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq ptqrlogin request: {e}"),
                )
            })?;
        let status = response.status();
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq ptqrlogin response: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq ptqrlogin HTTP {}", status.as_u16()),
            ));
        }
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq ptqrlogin response exceeded size limit",
            ));
        }
        let args = parse_ptui_cb(&text)?;
        let code = args[0].parse::<i64>().unwrap_or(-1);
        match code {
            66 => Ok(PtloginPoll::Waiting),
            67 => Ok(PtloginPoll::Scanned),
            65 => Ok(PtloginPoll::Expired),
            0 => {
                let signature = args.get(2).cloned().unwrap_or_default();
                if !is_trusted_host_path(&signature, CHECK_SIG_ORIGIN, "/check_sig") {
                    return Err(ApiError::new(
                        ApiErrorCode::ProviderNetwork,
                        "qq ptlogin confirmed redirect is not trusted",
                    ));
                }
                Ok(PtloginPoll::Confirmed(signature))
            }
            other => Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq ptqrlogin returned unexpected code {other}"),
            )),
        }
    }

    fn exchange_ptlogin_credential(&self, check_sig_url: &str) -> ApiResult<QqSession> {
        if !is_trusted_host_path(check_sig_url, CHECK_SIG_ORIGIN, "/check_sig") {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq ptlogin check_sig URL is not trusted",
            ));
        }
        let checked = self
            .http_manual
            .get(check_sig_url)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq check_sig request: {e}"),
                )
            })?;
        if checked.status().as_u16() != 302 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!(
                    "qq check_sig HTTP {} (expected 302)",
                    checked.status().as_u16()
                ),
            ));
        }
        let jump = checked
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !is_trusted_host_path(&jump, "https://graph.qq.com", "/oauth2.0/login_jump") {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq check_sig redirect is not trusted",
            ));
        }
        let p_uin = set_cookie_value(checked.headers(), "p_uin", "graph.qq.com");
        let p_skey = set_cookie_value(checked.headers(), "p_skey", "graph.qq.com");
        let pt_oauth_token = set_cookie_value(checked.headers(), "pt_oauth_token", "graph.qq.com");
        let (Some(p_uin), Some(p_skey), Some(pt_oauth_token)) = (p_uin, p_skey, pt_oauth_token)
        else {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq check_sig returned incomplete auth cookies",
            ));
        };
        let graph_cookie =
            format!("p_uin={p_uin}; p_skey={p_skey}; pt_oauth_token={pt_oauth_token}");
        let jumped = self
            .http_manual
            .get(&jump)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq login_jump request: {e}"),
                )
            })?;
        if jumped.status().as_u16() != 200 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq login_jump HTTP {}", jumped.status().as_u16()),
            ));
        }
        let state = random_hex(32);
        let redirect_uri =
            "https://y.qq.com/portal/wx_redirect.html?login_type=1&surl=https%3A%2F%2Fy.qq.com%2F";
        let g_tk = hash33(&p_skey, 5381);
        let auth_time = now_millis();
        let ui = Uuid::new_v4().to_string();
        let form = format!(
            "response_type=code&client_id={CONNECT_CLIENT_ID}&redirect_uri={}&scope={}&state={state}&switch=&from_ptlogin=1&src=1&update_auth=1&openapi=1010_1030&g_tk={g_tk}&auth_time={auth_time}&ui={ui}",
            urlencode(redirect_uri),
            urlencode(SCOPE)
        );
        let authorized = self
            .http_manual
            .post(AUTHORIZE_URL)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(reqwest::header::COOKIE, graph_cookie)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq authorize request: {e}"),
                )
            })?;
        if authorized.status().as_u16() != 302 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!(
                    "qq authorize HTTP {} (expected 302)",
                    authorized.status().as_u16()
                ),
            ));
        }
        let back = authorized
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|value| value.to_str().ok())
            .unwrap_or("")
            .to_string();
        if !is_trusted_host_path(&back, "https://y.qq.com", "/portal/wx_redirect.html") {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq authorize redirect is not trusted",
            ));
        }
        let codes = query_values(&back, "code");
        let states = query_values(&back, "state");
        if codes.len() != 1
            || codes[0].len() != 32
            || !codes[0].chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq authorize did not return an authorization code",
            ));
        }
        if states.len() != 1 || states[0] != state {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq authorize state mismatch",
            ));
        }
        let login_body = json!({
            "comm": { "g_tk": 5381, "platform": "yqq", "ct": 24, "cv": 0 },
            "req": {
                "module": "QQConnectLogin.LoginServer",
                "method": "QQLogin",
                "param": { "code": codes[0] },
            }
        });
        let response = self
            .http
            .post(MUSICU_URL)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(
                serde_json::to_string(&login_body)
                    .map_err(|e| ApiError::internal(format!("serialize qq login: {e}")))?,
            )
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq QQLogin request: {e}"),
                )
            })?;
        let status = response.status();
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq QQLogin response: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq QQLogin HTTP {}", status.as_u16()),
            ));
        }
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq QQLogin response exceeded size limit",
            ));
        }
        let body: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq QQLogin response is not JSON: {e}"),
            )
        })?;
        let global_code = value_to_i64(body.get("code")).unwrap_or(-1);
        let req = body.get("req").filter(|value| value.is_object());
        let req_code = req
            .and_then(|item| value_to_i64(item.get("code")))
            .unwrap_or(-1);
        if global_code != 0 || req_code != 0 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderAuthFailed,
                format!("qq QQLogin was rejected (global={global_code}, code={req_code})"),
            ));
        }
        let data = req.and_then(|item| item.get("data")).ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderAuthFailed,
                "qq QQLogin response is missing credential data",
            )
        })?;
        credential_from(data)
    }

    /// Poll the QR login state. On `confirmed`, exchanges the ptlogin ticket
    /// for a QQ Music credential and persists it to the OS keyring.
    pub fn login_qr_check(&mut self, key: &str) -> ApiResult<QqLoginState> {
        let Some(session) = self.current_qr(key) else {
            return Ok(QqLoginState {
                state: "expired".to_string(),
                message: Some("qq qr session is unknown or expired".to_string()),
            });
        };
        if session.expires_at <= Instant::now() && session.check_sig_url.is_none() {
            self.qr_sessions.retain(|item| item.key != key);
            return Ok(QqLoginState {
                state: "expired".to_string(),
                message: None,
            });
        }
        let check_sig_url = match session.check_sig_url {
            Some(url) => url,
            None => match self.poll_ptlogin_qr(&session.key)? {
                PtloginPoll::Waiting => {
                    return Ok(QqLoginState {
                        state: "waiting".to_string(),
                        message: None,
                    })
                }
                PtloginPoll::Scanned => {
                    return Ok(QqLoginState {
                        state: "scanned".to_string(),
                        message: None,
                    })
                }
                PtloginPoll::Expired => {
                    self.qr_sessions.retain(|item| item.key != key);
                    return Ok(QqLoginState {
                        state: "expired".to_string(),
                        message: None,
                    });
                }
                PtloginPoll::Confirmed(url) => {
                    if let Some(entry) = self.qr_sessions.iter_mut().find(|item| item.key == key) {
                        entry.check_sig_url = Some(url.clone());
                    }
                    url
                }
            },
        };
        let credential = self.exchange_ptlogin_credential(&check_sig_url)?;
        if let Err(error) = self.persist_session(&credential) {
            // Keyring failures degrade to the in-memory session.
            let _ = error;
        }
        self.session = Some(credential);
        self.qr_sessions.retain(|item| item.key != key);
        Ok(QqLoginState {
            state: "confirmed".to_string(),
            message: None,
        })
    }

    /// Cancel a pending QR login.
    pub fn login_qr_cancel(&mut self, key: &str) {
        self.qr_sessions.retain(|item| item.key != key);
    }

    /// Current logged-in user, verifying the stored credential against the server.
    pub fn login_status(&mut self) -> ApiResult<Option<QqUser>> {
        let Some(session) = self.session.clone() else {
            return Ok(None);
        };
        match self.call_web_player_musicu(
            "music.UserInfo.userInfoServer",
            "GetLoginUserInfo",
            json!({}),
            "get-login-user",
        ) {
            Ok(data) => {
                let mut updated = session.clone();
                if let Some(info) = data.get("info").filter(|value| value.is_object()) {
                    let nick = first_string_of(info, &["nickname", "nick", "name"]);
                    if !nick.is_empty() {
                        updated.nickname = nick;
                    }
                    let avatar = first_string_of(info, &["avatarUrl", "avatar", "logo", "headPic"]);
                    if !avatar.is_empty() {
                        updated.avatar_url = avatar;
                    }
                }
                if updated.nickname != session.nickname || updated.avatar_url != session.avatar_url
                {
                    let _ = self.persist_session(&updated);
                    self.session = Some(updated.clone());
                }
                Ok(Some(session_to_user(&updated)))
            }
            Err(error) if error.code == ApiErrorCode::ProviderAuthFailed => {
                self.clear_auth_state();
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    fn clear_auth_state(&mut self) {
        self.session = None;
        self.delete_persisted_session();
    }

    /// Sign out and clear the stored session.
    pub fn logout(&mut self) {
        self.clear_auth_state();
    }

    // -----------------------------------------------------------------------
    // Library / catalog / search
    // -----------------------------------------------------------------------

    fn fetch_owned_playlists(&self) -> ApiResult<Vec<QqCollection>> {
        let session = self.require_session()?;
        let data = self.call_web_player_musicu(
            "music.musicasset.PlaylistBaseRead",
            "GetPlaylistByUin",
            json!({ "uin": session.musicid }),
            "get-user-playlists",
        )?;
        let items = data
            .get("v_playlist")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(items
            .iter()
            .filter_map(|item| normalize_collection(item, true))
            .collect())
    }

    fn fetch_favorite_playlists(&self) -> Vec<QqCollection> {
        let Some(session) = self.session.as_ref() else {
            return Vec::new();
        };
        if session.encrypt_uin.trim().is_empty() {
            return Vec::new();
        }
        let data = match self.call_web_player_musicu(
            "music.musicasset.PlaylistFavRead",
            "CgiGetPlaylistFavInfo",
            json!({
                "uin": session.encrypt_uin,
                "offset": 0,
                "size": 100,
            }),
            "get-user-favorite-playlists",
        ) {
            Ok(data) => data,
            Err(_) => return Vec::new(),
        };
        data.get("v_list")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| normalize_collection(item, false))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Account playlists (owned + collected favorites).
    pub fn user_playlists(&self, limit: i64, offset: i64) -> ApiResult<QqPage<QqCollection>> {
        let _ = self.require_session()?;
        let limit = limit.clamp(1, 100);
        let offset = offset.max(0);
        let mut combined: Vec<QqCollection> = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for collection in self
            .fetch_owned_playlists()?
            .into_iter()
            .chain(self.fetch_favorite_playlists())
        {
            if !collection.id.is_empty() && seen.contains(&collection.id) {
                continue;
            }
            if !collection.id.is_empty() {
                seen.push(collection.id.clone());
            }
            combined.push(collection);
        }
        let total = combined.len() as i64;
        let start = (offset as usize).min(combined.len());
        let end = (start + limit as usize).min(combined.len());
        let items: Vec<QqCollection> = combined[start..end].to_vec();
        let next_offset = offset + items.len() as i64;
        Ok(QqPage {
            has_more: (end as i64) < total,
            total: Some(total),
            items,
            next_offset,
        })
    }

    /// Playlist tracks by `disstid` (authenticated).
    pub fn playlist_tracks(&self, id: &str, limit: i64, offset: i64) -> ApiResult<QqPage<QqSong>> {
        let _ = self.require_session()?;
        let trimmed = id.trim();
        let disstid = trimmed
            .parse::<i64>()
            .map_err(|_| ApiError::validation("qq playlist id must be numeric"))?;
        if disstid <= 0 {
            return Err(ApiError::validation("qq playlist id must be positive"));
        }
        let limit = limit.clamp(1, 1000);
        let offset = offset.max(0);
        let data = self.call_web_player_musicu(
            "music.srfDissInfo.aiDissInfo",
            "uniform_get_Dissinfo",
            json!({
                "disstid": disstid,
                "userinfo": 1,
                "tag": 1,
                "orderlist": 1,
                "song_begin": offset,
                "song_num": limit,
                "onlysonglist": 0,
                "enc_host_uin": "",
            }),
            "get-song-list-detail",
        )?;
        let items = data
            .get("songlist")
            .and_then(Value::as_array)
            .map(|songs| songs.iter().filter_map(normalize_song).collect::<Vec<_>>())
            .unwrap_or_default();
        let total = value_to_i64(data.get("total_song_num"));
        let upstream_more = data
            .get("hasmore")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                value_to_i64(data.get("hasmore"))
                    .map(|v| v == 1)
                    .unwrap_or(false)
            });
        let next_offset = offset + items.len() as i64;
        let has_more = upstream_more || total.map(|value| next_offset < value).unwrap_or(false);
        Ok(QqPage {
            items,
            total,
            has_more,
            next_offset,
        })
    }

    /// Search songs by keyword (anonymous lite search; works with or without sign-in).
    pub fn search(&self, query: &str, limit: i64, offset: i64) -> ApiResult<QqPage<QqSong>> {
        let query = query.trim();
        if query.is_empty() {
            return Err(ApiError::validation("qq search query must not be empty"));
        }
        let limit = limit.clamp(1, 20);
        let offset = offset.max(0);
        let page = offset / limit + 1;
        let data = self.call_lite_search(query, limit, page)?;
        let items = data
            .pointer("/body/item_song")
            .and_then(Value::as_array)
            .map(|songs| songs.iter().filter_map(normalize_song).collect::<Vec<_>>())
            .unwrap_or_default();
        let total = value_to_i64(data.pointer("/meta/sum"));
        let nextpage = value_to_i64(data.pointer("/meta/nextpage")).unwrap_or(0);
        let next_offset = offset + items.len() as i64;
        let has_more = nextpage > 0;
        Ok(QqPage {
            items,
            total,
            has_more,
            next_offset,
        })
    }

    /// Song detail by song mid.
    pub fn song_detail(&self, mid: &str) -> ApiResult<QqSong> {
        let mid = validate_songmid(mid)?;
        let data = self.call_anonymous_detail(mid)?;
        let track = data
            .get("track_info")
            .filter(|value| value.is_object())
            .ok_or_else(|| {
                ApiError::new(ApiErrorCode::NotFound, format!("qq song not found: {mid}"))
            })?;
        normalize_song(track).ok_or_else(|| {
            ApiError::new(ApiErrorCode::NotFound, format!("qq song not found: {mid}"))
        })
    }

    /// Fetch lyrics for a song mid (anonymous lite-client `GetPlayLyricInfo`).
    pub fn lyric(&self, songmid: &str) -> ApiResult<QqLyric> {
        let mid = validate_songmid(songmid)?;
        let song = self.song_detail(mid)?;
        let song_id = song
            .data
            .get("songId")
            .and_then(|value| value_to_i64(Some(value)))
            .ok_or_else(|| ApiError::validation("qq song detail is missing numeric songId"))?;
        if song_id <= 0 {
            return Err(ApiError::validation("qq song detail has invalid songId"));
        }
        use base64::Engine as _;
        let b64 = |text: &str| base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
        let artist_name = song
            .artists
            .iter()
            .map(|artist| artist.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let album_name = song
            .album
            .as_ref()
            .map(|album| album.name.as_str())
            .unwrap_or("");
        let interval = (song.duration_ms.unwrap_or(0) / 1000).clamp(0, 10_000_000);
        let body = json!({
            "comm": {
                "ct": 11,
                "cv": "1003006",
                "v": "1003006",
                "os_ver": "15",
                "phonetype": "24122RKC7C",
                "rom": "Redmi/miro/miro:15/AE3A.240806.005/OS2.0.102.0.VOMCNXM:user/release-keys",
                "tmeAppID": "qqmusiclight",
                "nettype": "NETWORK_WIFI",
                "udid": "0",
                "uid": "0",
            },
            "request": {
                "module": "music.musichallSong.PlayLyricInfo",
                "method": "GetPlayLyricInfo",
                "param": {
                    "albumName": b64(album_name),
                    "crypt": 1,
                    "ct": 19,
                    "cv": 2111,
                    "interval": interval,
                    "lrc_t": 0,
                    "qrc": 1,
                    "qrc_t": 0,
                    "roma": 1,
                    "roma_t": 0,
                    "singerName": b64(&artist_name),
                    "songID": song_id,
                    "songName": b64(&song.title),
                    "trans": 1,
                    "trans_t": 0,
                    "type": 0,
                }
            }
        });
        let root = self.post_musicu_root(&body, &[], "lyrics")?;
        let global_code = value_to_i64(root.get("code")).unwrap_or(0);
        let request = root
            .get("request")
            .filter(|value| value.is_object())
            .ok_or_else(|| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    "qq lyrics response is missing request",
                )
            })?;
        let request_code = value_to_i64(request.get("code")).unwrap_or(0);
        if global_code != 0 || request_code != 0 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq lyrics failed (global={global_code}, code={request_code})"),
            ));
        }
        let data = request
            .get("data")
            .filter(|value| value.is_object())
            .ok_or_else(|| ApiError::new(ApiErrorCode::NotFound, "qq lyric data is missing"))?;
        let encrypted_lyric = value_to_string(data.get("lyric"));
        if encrypted_lyric.is_empty() {
            return Err(ApiError::new(ApiErrorCode::NotFound, "qq lyric is empty"));
        }
        let text = qrc_decrypt(&encrypted_lyric)?;
        let format = if has_qrc_timing(&text) {
            "qrc"
        } else if looks_like_lrc(&text) {
            "lrc"
        } else {
            return Err(ApiError::new(
                ApiErrorCode::NotFound,
                "qq lyric has an unknown format",
            ));
        };
        let translation = value_to_string(data.get("trans"));
        let translation_text = if translation.is_empty() {
            None
        } else {
            qrc_decrypt(&translation)
                .ok()
                .filter(|text| !text.trim().is_empty())
        };
        let romanization = value_to_string(data.get("roma"));
        let romanization_text = if romanization.is_empty() {
            None
        } else {
            qrc_decrypt(&romanization)
                .ok()
                .filter(|text| !text.trim().is_empty())
        };
        Ok(QqLyric {
            format: format.to_string(),
            text,
            translation_text,
            romanization_text,
        })
    }

    // -----------------------------------------------------------------------
    // Playback URL + download
    // -----------------------------------------------------------------------

    fn anonymous_vkey(&self, songmid: &str, filename: &str, guid: &str) -> ApiResult<Value> {
        let data = json!({
            "req_0": {
                "module": "vkey.GetVkeyServer",
                "method": "CgiGetVkey",
                "param": {
                    "filename": [filename],
                    "guid": guid,
                    "songmid": [songmid],
                    "songtype": [0],
                    "uin": "0",
                    "loginflag": 1,
                    "platform": "20",
                }
            },
            "loginUin": "0",
            "comm": { "uin": "0", "format": "json", "ct": 24, "cv": 0 },
        });
        let data_text = serde_json::to_string(&data)
            .map_err(|e| ApiError::internal(format!("serialize qq vkey data: {e}")))?;
        let url = format!(
            "{MUSICU_URL}?format=json&sign={ANONYMOUS_SIGN}&data={}&g_tk=1124214810&loginUin=0&hostUin=0&inCharset=utf8&outCharset=utf-8&notice=0&platform=yqq.json&needNewCode=0",
            urlencode(&data_text)
        );
        let response = self
            .http
            .get(&url)
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .header(
                reqwest::header::REFERER,
                "https://y.qq.com/portal/player.html",
            )
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq anonymous vkey request: {e}"),
                )
            })?;
        let status = response.status();
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq anonymous vkey response: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq anonymous vkey HTTP {}", status.as_u16()),
            ));
        }
        self.parse_musicu_reply(&text, "get-music-play-anonymous")
    }

    fn authenticated_vkey(&self, songmid: &str, filename: &str, guid: &str) -> ApiResult<Value> {
        let session = self.require_session()?;
        self.call_web_player_musicu(
            "music.vkey.GetVkey",
            "UrlGetVkey",
            json!({
                "filename": [filename],
                "guid": guid,
                "songmid": [songmid],
                "songtype": [0],
                "uin": session.musicid,
                "loginflag": 1,
                "platform": "20",
            }),
            "get-music-play",
        )
    }

    /// Resolve the playable audio URL for a song.
    pub fn audio_source(
        &self,
        songmid: &str,
        media_id: &str,
        quality: &str,
    ) -> ApiResult<QqAudioSource> {
        let songmid = validate_songmid(songmid)?;
        let media_mid = media_id.trim();
        let media_part = if media_mid.is_empty() {
            songmid
        } else {
            media_mid
        };
        let requested = normalize_quality(quality);
        let (prefix, ext, quality_name) = file_type_for_quality(requested);
        let guid = format!("{}0000000000", random_digits(1))
            .chars()
            .take(10)
            .collect::<String>();
        let guid = if guid.len() == 10 {
            guid
        } else {
            "1429839143".to_string()
        };
        let filename = format!("{prefix}{songmid}{media_part}{ext}");

        if self.session.is_some() {
            if let Ok(data) = self.authenticated_vkey(songmid, &filename, &guid) {
                if let Some(source) = parse_vkey_result(&data, quality_name) {
                    return Ok(source);
                }
            }
        }

        // Anonymous fallback: try the requested quality first, then 128 kbps.
        let mut attempts: Vec<(&'static str, &'static str, &'static str)> =
            vec![(prefix, ext, quality_name)];
        if prefix != "M500" {
            attempts.push(("M500", ".mp3", "128"));
        }
        for (attempt_prefix, attempt_ext, attempt_quality) in attempts {
            let attempt_filename = format!("{attempt_prefix}{songmid}{media_part}{attempt_ext}");
            let data = self.anonymous_vkey(songmid, &attempt_filename, &guid)?;
            if let Some(source) = parse_vkey_result(&data, attempt_quality) {
                return Ok(source);
            }
        }
        Err(ApiError::new(
            ApiErrorCode::AudioSourceNotFound,
            "qq audio unavailable (song may require sign-in, VIP or copyright)",
        ))
    }

    /// Download an audio URL to `dest` (atomic write via a temporary file).
    /// Refuses non-http(s) URLs and caps the download at 512 MiB.
    pub fn download_audio(&self, url: &str, dest: &std::path::Path) -> ApiResult<u64> {
        if !is_http_url(url) {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "qq returned a non-http audio URL",
            ));
        }
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(120))
            .header(reqwest::header::USER_AGENT, BROWSER_UA)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("qq audio download: {e}"),
                )
            })?;
        if !response.status().is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq audio HTTP {}", response.status().as_u16()),
            ));
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                ApiError::new(ApiErrorCode::IoError, format!("create cache dir: {e}"))
            })?;
        }
        let tmp = dest.with_extension(format!(
            "{}.part",
            dest.extension().and_then(|e| e.to_str()).unwrap_or("bin")
        ));
        let mut file = std::fs::File::create(&tmp)
            .map_err(|e| ApiError::new(ApiErrorCode::IoError, format!("create cache file: {e}")))?;
        let mut reader = response;
        let mut total: u64 = 0;
        let mut buf = [0u8; 64 * 1024];
        loop {
            let n = std::io::Read::read(&mut reader, &mut buf).map_err(|e| {
                ApiError::new(ApiErrorCode::ProviderNetwork, format!("download read: {e}"))
            })?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_DOWNLOAD_BYTES {
                let _ = std::fs::remove_file(&tmp);
                return Err(ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    "qq audio download exceeded size limit",
                ));
            }
            std::io::Write::write_all(&mut file, &buf[..n])
                .map_err(|e| ApiError::new(ApiErrorCode::IoError, format!("cache write: {e}")))?;
        }
        drop(file);
        std::fs::rename(&tmp, dest)
            .map_err(|e| ApiError::new(ApiErrorCode::IoError, format!("cache rename: {e}")))?;
        Ok(total)
    }

    /// Metadata + audio for a media id (`online:qq:<songmid>`).
    pub fn resolve_online_track(
        &self,
        media_id: &str,
        quality: &str,
        cache_dir: &std::path::Path,
    ) -> ApiResult<(QqSong, std::path::PathBuf)> {
        let (songmid, hash_media) = media_id.split_once('|').unwrap_or((media_id, ""));
        let song = self.song_detail(songmid)?;
        let media_mid = if hash_media.trim().is_empty() {
            song.media_mid.clone()
        } else {
            hash_media.to_string()
        };
        let audio = self.audio_source(&song.id, &media_mid, quality)?;
        let ext = match audio.quality.as_str() {
            "flac" | "lossless" | "hires" => "flac",
            "ape" => "ape",
            _ => "mp3",
        };
        let dest = cache_dir.join(format!("qq-{}.{ext}", song.id));
        let needs_download = match std::fs::metadata(&dest) {
            Ok(meta) => meta.len() == 0,
            Err(_) => true,
        };
        if needs_download {
            self.download_audio(&audio.url, &dest)?;
        }
        let _ = crate::cache::prune_cache_dir(
            cache_dir,
            crate::cache::DEFAULT_CACHE_LIMIT_BYTES,
            Some(&dest),
        );
        Ok((song, dest))
    }
}

fn musicu_data_from(body: &Value, phase: &str) -> ApiResult<Value> {
    let global_code = value_to_i64(body.get("code")).unwrap_or(0);
    let item = body
        .get("req_0")
        .filter(|value| value.is_object())
        .ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("qq {phase} response is missing req_0"),
            )
        })?;
    let item_code = value_to_i64(item.get("code")).unwrap_or(0);
    if global_code != 0 || item_code != 0 {
        let code = if item_code != 0 {
            item_code
        } else {
            global_code
        };
        let error_code = match code {
            1000 | 104400 | 104401 => ApiErrorCode::ProviderAuthFailed,
            _ => ApiErrorCode::ProviderNetwork,
        };
        return Err(ApiError::new(
            error_code,
            format!("qq {phase} failed (global={global_code}, code={item_code})"),
        ));
    }
    Ok(item.get("data").cloned().unwrap_or(Value::Null))
}

/// Decrypt a QQ Music encrypted lyric hex string into plain QRC/LRC text.
fn qrc_decrypt(encrypted_hex: &str) -> ApiResult<String> {
    qrc::qrc_decrypt(encrypted_hex)
}

fn has_qrc_timing(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'[' {
            continue;
        }
        let mut cursor = index + 1;
        let first = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor == first || cursor >= bytes.len() || bytes[cursor] != b',' {
            continue;
        }
        cursor += 1;
        let second = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor > second && cursor < bytes.len() && bytes[cursor] == b']' {
            return true;
        }
    }
    false
}

fn looks_like_lrc(text: &str) -> bool {
    for line in text.lines() {
        let trimmed = line.trim_start();
        let bytes = trimmed.as_bytes();
        if bytes.first() != Some(&b'[') {
            continue;
        }
        let mut cursor = 1;
        let minute_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor == minute_start
            || cursor - minute_start > 3
            || cursor >= bytes.len()
            || bytes[cursor] != b':'
        {
            continue;
        }
        cursor += 1;
        let second_start = cursor;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
        if cursor == second_start || cursor - second_start > 2 || cursor >= bytes.len() {
            continue;
        }
        if bytes[cursor] == b']' {
            return true;
        }
        if bytes[cursor] == b'.' || bytes[cursor] == b':' {
            cursor += 1;
            let frac_start = cursor;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                cursor += 1;
            }
            if cursor > frac_start
                && cursor - frac_start <= 3
                && cursor < bytes.len()
                && bytes[cursor] == b']'
            {
                return true;
            }
        }
    }
    false
}

enum PtloginPoll {
    Waiting,
    Scanned,
    Expired,
    Confirmed(String),
}

fn session_to_user(session: &QqSession) -> QqUser {
    QqUser {
        id: session.musicid.clone(),
        nickname: session.nickname.clone(),
        avatar_url: if session.avatar_url.is_empty() {
            None
        } else {
            Some(session.avatar_url.clone())
        },
    }
}

fn credential_from(data: &Value) -> ApiResult<QqSession> {
    let musicid = value_to_string(data.get("musicid"));
    let str_musicid = value_to_string(data.get("str_musicid"));
    let resolved_id = if !str_musicid.trim().is_empty() && str_musicid.trim() != "0" {
        str_musicid.trim().to_string()
    } else if !musicid.trim().is_empty() && musicid.trim() != "0" {
        musicid.trim().to_string()
    } else {
        return Err(ApiError::new(
            ApiErrorCode::ProviderAuthFailed,
            "qq QQLogin credential is missing musicid",
        ));
    };
    if !resolved_id.chars().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::new(
            ApiErrorCode::ProviderAuthFailed,
            "qq QQLogin credential has an invalid musicid",
        ));
    }
    let musickey = value_to_string(data.get("musickey"));
    if musickey.trim().is_empty() {
        return Err(ApiError::new(
            ApiErrorCode::ProviderAuthFailed,
            "qq QQLogin credential is missing musickey",
        ));
    }
    let nickname = first_string_of(data, &["nick", "nickname"]);
    let nickname = if nickname.is_empty() {
        format!("QQ音乐用户 {}", &resolved_id)
    } else {
        nickname
    };
    let avatar_url = first_string_of(data, &["logo", "avatarUrl", "avatar"]);
    let login_type = value_to_i64(data.get("loginType")).unwrap_or(2);
    let encrypt_uin = first_string_of(data, &["encryptUin"]);
    Ok(QqSession {
        musicid: resolved_id,
        nickname,
        avatar_url,
        musickey,
        login_type,
        encrypt_uin,
    })
}

fn validate_songmid(mid: &str) -> ApiResult<&str> {
    let trimmed = mid.trim();
    if trimmed.is_empty()
        || trimmed.len() > 64
        || !trimmed.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(ApiError::validation("qq songmid is invalid"));
    }
    Ok(trimmed)
}

fn normalize_quality(quality: &str) -> &str {
    match quality.trim().to_ascii_lowercase().as_str() {
        "high" | "exhigh" | "320" => "320",
        "lossless" | "flac" => "flac",
        "hires" | "hi-res" | "hi_res" => "hires",
        "ape" => "ape",
        _ => "128",
    }
}

fn file_type_for_quality(quality: &str) -> (&'static str, &'static str, &'static str) {
    match quality {
        "320" => ("M800", ".mp3", "320"),
        "flac" => ("F000", ".flac", "flac"),
        "hires" => ("F000", ".flac", "flac"),
        "ape" => ("A000", ".ape", "ape"),
        _ => ("M500", ".mp3", "128"),
    }
}

fn stream_domain_from(sip: Option<&Value>) -> String {
    let domains: Vec<String> = sip
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .filter(|value| is_http_url(value))
                .map(|value| value.to_string())
                .collect()
        })
        .unwrap_or_default();
    domains
        .iter()
        .find(|value| !value.starts_with("http://ws"))
        .or_else(|| domains.first())
        .cloned()
        .unwrap_or_else(|| DEFAULT_STREAM_DOMAIN.to_string())
}

fn normalize_stream_base(base: &str) -> String {
    if base.ends_with('/') {
        base.to_string()
    } else {
        format!("{base}/")
    }
}

fn parse_vkey_result(data: &Value, quality: &str) -> Option<QqAudioSource> {
    let entries = data.get("midurlinfo").and_then(Value::as_array)?;
    let entry = entries.first()?;
    let purl = value_to_string(entry.get("purl"));
    if purl.trim().is_empty() {
        return None;
    }
    let base = normalize_stream_base(&stream_domain_from(data.get("sip")));
    let purl = purl.trim_start_matches('/');
    Some(QqAudioSource {
        url: format!("{base}{purl}"),
        quality: quality.to_string(),
        preview: None,
    })
}

fn normalize_song(value: &Value) -> Option<QqSong> {
    if !value.is_object() {
        return None;
    }
    let mid = first_string_of(value, &["mid", "songmid"]);
    if mid.is_empty() {
        return None;
    }
    let title = first_string_of(value, &["name", "title"]);
    let artists = value
        .get("singer")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|artist| {
                    let id = first_string_of(artist, &["mid", "id"]);
                    let name = first_string_of(artist, &["name", "title"]);
                    if id.is_empty() && name.is_empty() {
                        return None;
                    }
                    Some(QqNamedRef { id, name })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let album_val = value.get("album").filter(|item| item.is_object());
    let album_mid = album_val
        .map(|album| first_string_of(album, &["mid"]))
        .unwrap_or_default();
    let album_id = album_val
        .map(|album| first_string_of(album, &["id", "mid"]))
        .unwrap_or_default();
    let album_name = album_val
        .map(|album| first_string_of(album, &["name", "title"]))
        .unwrap_or_default();
    let album_cover = if album_mid.is_empty() {
        None
    } else {
        Some(format!(
            "https://y.gtimg.cn/music/photo_new/T002R300x300M000{album_mid}.jpg"
        ))
    };
    let album = if album_name.is_empty() && album_id.is_empty() && album_cover.is_none() {
        None
    } else {
        Some(QqAlbumRef {
            id: album_id,
            name: album_name,
            cover_url: album_cover.clone(),
        })
    };
    let interval_secs = value_to_i64(value.get("interval")).filter(|value| *value > 0);
    let duration_ms = interval_secs.map(|seconds| seconds * 1000);
    let media_mid = value
        .pointer("/file/media_mid")
        .and_then(Value::as_str)
        .map(|value| value.to_string())
        .unwrap_or_default();
    let numeric_id = value_to_string(value.get("id"));
    let mut data = Map::new();
    if !numeric_id.is_empty() {
        data.insert("songId".into(), json!(numeric_id));
    }
    if !mid.is_empty() {
        data.insert("songmid".into(), json!(mid));
    }
    if !album_mid.is_empty() {
        data.insert("albumMid".into(), json!(album_mid));
    }
    Some(QqSong {
        id: mid,
        media_mid,
        title,
        artists,
        album,
        duration_ms,
        cover_url: album_cover,
        data,
    })
}

fn normalize_collection(value: &Value, is_owned: bool) -> Option<QqCollection> {
    if !value.is_object() {
        return None;
    }
    let id = first_string_of(value, &["tid", "dissid", "id", "dirId", "dirid"]);
    if id.is_empty() {
        return None;
    }
    let name = first_string_of(value, &["diss_name", "name", "title"]);
    let cover = first_string_of(
        value,
        &["bigpicUrl", "picUrl", "picurl", "logo", "albumPicUrl"],
    );
    let description = first_string_of(value, &["diss_desc", "desc", "description"]);
    let track_count = value_to_i64(value.get("song_cnt"))
        .or_else(|| value_to_i64(value.get("songnum")))
        .or_else(|| value_to_i64(value.get("total_song_num")));
    Some(QqCollection {
        id,
        kind: "playlist".to_string(),
        name,
        cover_url: if cover.is_empty() { None } else { Some(cover) },
        description: if description.is_empty() {
            None
        } else {
            Some(description)
        },
        track_count,
        is_owned: Some(is_owned),
        data: Map::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qrc_decrypt_matches_reference_vector() {
        let hex = "AD2567E86B6BF74CE5A37568D01D53B770D9BE6A71F1A71279613196DE723B9E9FB1682F463962FEE49FD3EF8AAEBAEE";
        let text = qrc_decrypt(hex).unwrap();
        assert_eq!(text, "[ti:测试]\n[1000,500]你好世界\n");
    }

    #[test]
    fn detects_qq_lyric_formats() {
        assert!(has_qrc_timing("[1000,500]hi(0,500)"));
        assert!(!has_qrc_timing("[00:01.000]hello"));
        assert!(looks_like_lrc("[00:01.000]hello\n[00:02.50]world"));
        assert!(!looks_like_lrc("plain text"));
    }

    #[test]
    fn invalid_hex_is_rejected() {
        assert!(qrc_decrypt("zz").is_err());
        assert!(qrc_decrypt("abc").is_err());
    }

    #[test]
    fn hash33_matches_reference_values() {
        assert_eq!(hash33("ABCDEF1234", 0), 2_088_318_591);
        assert_eq!(hash33("Q_H_L_sampleKey", 5381), 9_528_210);
    }

    #[test]
    fn parses_ptlogin_callback_arguments() {
        let waiting = "ptuiCB('66','0','','0','二维码未失效。', '')";
        let args = parse_ptui_cb(waiting).unwrap();
        assert_eq!(args[0], "66");
        let confirmed = "ptuiCB('0','0','https://ssl.ptlogin2.graph.qq.com/check_sig?pttype=1&uin=123&service=abc&s_url=xyz','0','登录成功！', '')";
        let args = parse_ptui_cb(confirmed).unwrap();
        assert_eq!(args[0], "0");
        assert_eq!(
            args[2],
            "https://ssl.ptlogin2.graph.qq.com/check_sig?pttype=1&uin=123&service=abc&s_url=xyz"
        );
        assert!(parse_ptui_cb("not a callback").is_err());
        assert!(parse_ptui_cb("ptuiCB('0','1')").is_err());
    }

    #[test]
    fn trusted_url_checks_reject_foreign_hosts() {
        assert!(is_trusted_host_path(
            "https://ssl.ptlogin2.graph.qq.com/check_sig?pttype=1",
            CHECK_SIG_ORIGIN,
            "/check_sig"
        ));
        assert!(!is_trusted_host_path(
            "https://evil.example/check_sig",
            CHECK_SIG_ORIGIN,
            "/check_sig"
        ));
        assert!(!is_trusted_host_path(
            "https://ssl.ptlogin2.graph.qq.com/check_sig#frag",
            CHECK_SIG_ORIGIN,
            "/check_sig"
        ));
        assert!(is_trusted_host_path(
            "https://y.qq.com/portal/wx_redirect.html?code=abc&state=def",
            "https://y.qq.com",
            "/portal/wx_redirect.html"
        ));
    }

    #[test]
    fn query_values_decodes_parameters() {
        let url = "https://y.qq.com/portal/wx_redirect.html?code=ABCDEF0123456789ABCDEF0123456789&state=xyz";
        assert_eq!(
            query_values(url, "code"),
            vec!["ABCDEF0123456789ABCDEF0123456789"]
        );
        assert_eq!(query_values(url, "state"), vec!["xyz"]);
        assert_eq!(query_values(url, "missing"), Vec::<String>::new());
        assert_eq!(percent_decode("a%2Bb+c"), "a+b c");
    }

    #[test]
    fn quality_mapping_covers_qq_file_types() {
        assert_eq!(normalize_quality("standard"), "128");
        assert_eq!(normalize_quality("high"), "320");
        assert_eq!(normalize_quality("lossless"), "flac");
        assert_eq!(normalize_quality("hires"), "hires");
        assert_eq!(file_type_for_quality("128"), ("M500", ".mp3", "128"));
        assert_eq!(file_type_for_quality("320"), ("M800", ".mp3", "320"));
        assert_eq!(file_type_for_quality("flac"), ("F000", ".flac", "flac"));
        assert_eq!(file_type_for_quality("ape"), ("A000", ".ape", "ape"));
    }

    #[test]
    fn normalize_song_maps_search_items() {
        let value = json!({
            "id": 97773,
            "mid": "0039MnYb0qxYhV",
            "name": "晴天",
            "singer": [{ "id": 4558, "mid": "0025NhlN2yWrP4", "name": "周杰伦" }],
            "album": { "id": 8220, "mid": "000MkMni19ClKG", "name": "叶惠美" },
            "interval": 269,
            "file": { "media_mid": "003Qui1q2u1Zho" }
        });
        let song = normalize_song(&value).unwrap();
        assert_eq!(song.id, "0039MnYb0qxYhV");
        assert_eq!(song.media_mid, "003Qui1q2u1Zho");
        assert_eq!(song.title, "晴天");
        assert_eq!(song.artists.len(), 1);
        assert_eq!(song.artists[0].id, "0025NhlN2yWrP4");
        assert_eq!(song.duration_ms, Some(269_000));
        let album = song.album.unwrap();
        assert_eq!(album.id, "8220");
        assert_eq!(album.name, "叶惠美");
        assert!(album
            .cover_url
            .unwrap()
            .contains("T002R300x300M000000MkMni19ClKG"));
        assert_eq!(
            song.data.get("songId").and_then(Value::as_str),
            Some("97773")
        );
    }

    #[test]
    fn parse_vkey_result_combines_sip_and_purl() {
        let payload = json!({
            "sip": ["http://ws.stream.qqmusic.qq.com/", "http://aqqmusic.tc.qq.com/"],
            "midurlinfo": [{ "purl": "M5000039MnYb0qxYhV.mp3?vkey=abc" }]
        });
        let source = parse_vkey_result(&payload, "128").unwrap();
        assert_eq!(
            source.url,
            "http://aqqmusic.tc.qq.com/M5000039MnYb0qxYhV.mp3?vkey=abc"
        );
        assert_eq!(source.quality, "128");

        let empty = json!({ "midurlinfo": [{ "purl": "" }] });
        assert!(parse_vkey_result(&empty, "128").is_none());
    }

    #[test]
    fn normalize_collection_maps_qq_playlists() {
        let owned = json!({
            "tid": 123456,
            "diss_name": "我喜欢的音乐",
            "song_cnt": 88,
            "bigpicUrl": "https://y.gtimg.cn/a.jpg"
        });
        let collection = normalize_collection(&owned, true).unwrap();
        assert_eq!(collection.id, "123456");
        assert_eq!(collection.name, "我喜欢的音乐");
        assert_eq!(collection.track_count, Some(88));
        assert_eq!(collection.is_owned, Some(true));
        let favorite =
            json!({ "dissid": "999", "name": "Collected", "logo": "https://y.gtimg.cn/b.jpg" });
        let collection = normalize_collection(&favorite, false).unwrap();
        assert_eq!(collection.id, "999");
        assert_eq!(
            collection.cover_url.as_deref(),
            Some("https://y.gtimg.cn/b.jpg")
        );
        assert_eq!(collection.is_owned, Some(false));
    }

    #[test]
    fn credential_requires_musicid_and_musickey() {
        let data = json!({
            "musicid": 123456,
            "musickey": "Q_H_L_test_key",
            "loginType": 2,
            "nick": "Listener",
            "logo": "https://y.gtimg.cn/avatar.jpg"
        });
        let credential = credential_from(&data).unwrap();
        assert_eq!(credential.musicid, "123456");
        assert_eq!(credential.nickname, "Listener");
        assert_eq!(credential.avatar_url, "https://y.gtimg.cn/avatar.jpg");
        assert_eq!(credential.login_type, 2);
        assert!(credential_from(&json!({ "musicid": 1 })).is_err());
        assert!(credential_from(&json!({ "musickey": "k" })).is_err());
    }

    #[test]
    fn validates_songmid() {
        assert_eq!(
            validate_songmid(" 0039MnYb0qxYhV ").unwrap(),
            "0039MnYb0qxYhV"
        );
        assert!(validate_songmid("").is_err());
        assert!(validate_songmid("bad mid").is_err());
        assert!(validate_songmid("bad/mid").is_err());
    }

    #[test]
    fn cookie_extraction_checks_domain() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.append(
            reqwest::header::SET_COOKIE,
            "qrsig=abcd1234; Path=/; Domain=ptlogin2.qq.com; HttpOnly"
                .parse()
                .unwrap(),
        );
        assert_eq!(
            set_cookie_value(&headers, "qrsig", "ptlogin2.qq.com").as_deref(),
            Some("abcd1234")
        );
        assert_eq!(set_cookie_value(&headers, "qrsig", "graph.qq.com"), None);
    }
}
