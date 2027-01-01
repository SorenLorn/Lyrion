//! NetEase Cloud Music (网易云音乐) online provider.
//!
//! Ported from the classic `weapi` protocol used by
//! `@neteasecloudmusicapienhanced/api` (4.41.1): AES-128-CBC (twice) + raw RSA
//! for request parameters, QR login (`unikey` → `client/login`), account
//! playlists, playlist tracks, cloud search, song detail, song URL and cached
//! downloads. Rust is the single authority for the protocol; the account
//! cookie lives in the OS keyring (`com.sorenlorn.lyrion.netease` / `session`).
//!
//! Scope mirrors the other Lyrion online providers: QR login, account
//! playlists, playlist tracks, search, song detail, audio URL and local cache
//! playback. Lyrics, covers proxy, mutations and recommendations stay out of
//! scope for this milestone.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use aes::cipher::{block_padding::Pkcs7, BlockModeEncrypt, KeyIvInit};
use lyrion_core::{ApiError, ApiErrorCode, ApiResult};
use num_bigint::BigUint;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use uuid::Uuid;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;

const API_BASE: &str = "https://music.163.com";
const QR_URL_PREFIX: &str = "https://music.163.com/login?codekey=";
const QR_TTL_SECS: u64 = 300;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

const KEYRING_SERVICE: &str = "com.sorenlorn.lyrion.netease";
const KEYRING_ACCOUNT: &str = "session";

const IV: &str = "0102030405060708";
const PRESET_KEY: &str = "0CoJUm6Qyw8W8jud";
const BASE62: &[u8; 62] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
const WEAPI_USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36 Edg/124.0.0.0";

/// SubjectPublicKeyInfo DER (base64) for the NetEase `weapi` RSA public key.
/// Modulus: 128 bytes at DER offset 29..157 (after `... 30 81 89 02 81 81 00`);
/// exponent: 65537 (`02 03 01 00 01`).
const WEAPI_RSA_PUBLIC_KEY_B64: &str = "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDgtQn2JZ34ZC28NWYpAUd98iZ37BUrX/aKzmFbt7clFSs6sXqHauqKWqdtLkF2KexO40H1YTX8z2lSgBBOAxLsvaklV8k4cBFK9snQXE9/DDaFt6Rr7iVZMldczhC0JNgTz+SHXT6CBHuX3e9SdB1Ua44oncaTWz7OBGLbCiK45wIDAQAB";

const WEAPI_RSA_MODULUS_OFFSET: usize = 29;
const WEAPI_RSA_MODULUS_LEN: usize = 128;

/// PKCS7-padded AES-128-CBC encryption (raw ciphertext bytes).
fn aes_cbc_encrypt(plaintext: &[u8], key: &str, iv: &str) -> Vec<u8> {
    let key_bytes: [u8; 16] = key.as_bytes().try_into().expect("aes key must be 16 bytes");
    let iv_bytes: [u8; 16] = iv.as_bytes().try_into().expect("aes iv must be 16 bytes");
    let msg_len = plaintext.len();
    let mut buf = vec![0u8; msg_len + 16];
    buf[..msg_len].copy_from_slice(plaintext);
    let ct = Aes128CbcEnc::new(&key_bytes.into(), &iv_bytes.into())
        .encrypt_padded::<Pkcs7>(&mut buf, msg_len)
        .expect("buffer sized for PKCS7 padding");
    ct.to_vec()
}

fn aes_cbc_encrypt_base64(plaintext: &[u8], key: &str, iv: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(aes_cbc_encrypt(plaintext, key, iv))
}

fn weapi_rsa_modulus() -> ApiResult<BigUint> {
    use base64::Engine as _;
    let der = base64::engine::general_purpose::STANDARD
        .decode(WEAPI_RSA_PUBLIC_KEY_B64)
        .map_err(|e| ApiError::internal(format!("netease rsa key decode: {e}")))?;
    let start = WEAPI_RSA_MODULUS_OFFSET;
    let end = start + WEAPI_RSA_MODULUS_LEN;
    if der.len() < end {
        return Err(ApiError::internal("netease rsa public key is truncated"));
    }
    Ok(BigUint::from_bytes_be(&der[start..end]))
}

/// Raw RSA (`RSA_NO_PADDING`) of the reversed secret key as a 256-char hex
/// string (matches `node-forge` `publicKey.encrypt(str, 'NONE')`).
fn weapi_enc_sec_key(reversed_secret_key: &str) -> ApiResult<String> {
    let modulus = weapi_rsa_modulus()?;
    let exponent = BigUint::from(65537u32);
    let message = BigUint::from_bytes_be(reversed_secret_key.as_bytes());
    let cipher = message.modpow(&exponent, &modulus);
    Ok(format!("{:0>256}", cipher.to_str_radix(16)))
}

/// Encrypt a JSON payload with the `weapi` scheme using the given 16-character
/// secret key; returns `(params, encSecKey)`. Separated from random key
/// generation so unit tests can pin the secret key against a known vector.
fn weapi_encrypt_with_key(json_text: &str, secret_key: &str) -> ApiResult<(String, String)> {
    let first = aes_cbc_encrypt_base64(json_text.as_bytes(), PRESET_KEY, IV);
    let params = aes_cbc_encrypt_base64(first.as_bytes(), secret_key, IV);
    let reversed: String = secret_key.chars().rev().collect();
    let enc_sec_key = weapi_enc_sec_key(&reversed)?;
    Ok((params, enc_sec_key))
}

fn random_secret_key() -> String {
    let bytes = Uuid::new_v4();
    bytes
        .as_bytes()
        .iter()
        .map(|byte| BASE62[*byte as usize % BASE62.len()] as char)
        .collect()
}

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

fn parse_cookie_pairs(header: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for part in header.split(';') {
        let Some((name, value)) = part.split_once('=') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if !name.is_empty() && !value.is_empty() {
            pairs.push((name.to_string(), value.to_string()));
        }
    }
    pairs
}

// ---------------------------------------------------------------------------
// DTOs (mirror the Bodian / KuGou shapes so the frontend adapter stays uniform)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseLoginState {
    /// `waiting` | `scanned` | `confirmed` | `expired`
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Account snapshot persisted in the OS keyring.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseSession {
    pub user_id: String,
    pub nickname: String,
    #[serde(default)]
    pub avatar_url: String,
    /// Auth cookie header (`k=v; k=v`) captured at login.
    pub cookie: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseUser {
    pub id: String,
    pub nickname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseNamedRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseAlbumRef {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseSong {
    pub id: String,
    pub title: String,
    pub artists: Vec<NeteaseNamedRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<NeteaseAlbumRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseCollection {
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_liked: Option<bool>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub data: Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteasePage<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    pub has_more: bool,
    pub next_offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseAudioSource {
    pub url: String,
    pub quality: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_start_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NeteaseLyric {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub translation_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub romanization_text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pure_music: Option<bool>,
}

#[derive(Debug, Clone)]
struct QrSession {
    key: String,
    expires_at: Instant,
}

/// Rust-side NetEase Cloud client.
///
/// Holds the HTTP client, a cookie jar (login cookie + client defaults) and
/// pending QR sessions. The account session persists in the OS keyring.
pub struct NeteaseClient {
    http: reqwest::blocking::Client,
    cookies: Mutex<BTreeMap<String, String>>,
    qr_sessions: Vec<QrSession>,
    session: Option<NeteaseSession>,
}

impl NeteaseClient {
    pub fn new() -> ApiResult<Self> {
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| {
                ApiError::new(ApiErrorCode::ProviderNetwork, format!("http client: {e}"))
            })?;
        let mut cookies = default_cookies();
        let session = Self::load_persisted_session();
        if let Some(existing) = &session {
            for (name, value) in parse_cookie_pairs(&existing.cookie) {
                cookies.insert(name, value);
            }
        }
        Ok(Self {
            http,
            cookies: Mutex::new(cookies),
            qr_sessions: Vec::new(),
            session,
        })
    }

    fn keyring_entry() -> ApiResult<keyring::Entry> {
        keyring::Entry::new(KEYRING_SERVICE, KEYRING_ACCOUNT)
            .map_err(|e| ApiError::internal(format!("netease keyring unavailable: {e}")))
    }

    fn load_persisted_session() -> Option<NeteaseSession> {
        let entry = Self::keyring_entry().ok()?;
        let raw = entry.get_password().ok()?;
        let parsed: NeteaseSession = serde_json::from_str(&raw).ok()?;
        if parsed.cookie.trim().is_empty() {
            return None;
        }
        Some(parsed)
    }

    fn persist_session(&self, session: &NeteaseSession) -> ApiResult<()> {
        let entry = Self::keyring_entry()?;
        let payload = serde_json::to_string(session)
            .map_err(|e| ApiError::internal(format!("serialize netease session: {e}")))?;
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

    fn cookie_header(&self) -> String {
        let guard = self.cookies.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join("; ")
    }

    fn cookie_value(&self, name: &str) -> String {
        let guard = self.cookies.lock().unwrap_or_else(|e| e.into_inner());
        guard.get(name).cloned().unwrap_or_default()
    }

    fn update_cookies_from_headers(&self, headers: &reqwest::header::HeaderMap) {
        let mut guard = self.cookies.lock().unwrap_or_else(|e| e.into_inner());
        for value in headers.get_all(reqwest::header::SET_COOKIE) {
            let Ok(text) = value.to_str() else {
                continue;
            };
            let first = text.split(';').next().unwrap_or(text).trim();
            let Some((name, value)) = first.split_once('=') else {
                continue;
            };
            let name = name.trim();
            let value = value.trim();
            if name.is_empty() {
                continue;
            }
            if value.is_empty() || text.to_ascii_lowercase().contains("max-age=0") {
                guard.remove(name);
            } else {
                guard.insert(name.to_string(), value.to_string());
            }
        }
    }

    fn persist_current_session(&mut self, user: (String, String, String)) -> ApiResult<()> {
        let session = NeteaseSession {
            user_id: user.0,
            nickname: user.1,
            avatar_url: user.2,
            cookie: self.cookie_header(),
        };
        if let Err(error) = self.persist_session(&session) {
            // Keyring failures degrade to the in-memory session (same policy
            // as the Bodian / KuGou providers).
            let _ = error;
        }
        self.session = Some(session);
        Ok(())
    }

    fn clear_auth_state(&mut self) {
        {
            let mut guard = self.cookies.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove("MUSIC_U");
            guard.remove("__csrf");
        }
        self.session = None;
        self.delete_persisted_session();
    }

    fn require_session(&self) -> ApiResult<&NeteaseSession> {
        self.session.as_ref().ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderAuthFailed,
                "netease sign-in is required",
            )
        })
    }

    /// POST a `weapi` call and return the parsed JSON body without enforcing a
    /// `code == 200` check (needed by the QR login state machine).
    fn call_weapi_raw(&self, path: &str, data: &Value) -> ApiResult<Value> {
        let rest = path
            .strip_prefix("/api/")
            .or_else(|| path.strip_prefix('/'))
            .unwrap_or(path);
        let endpoint = format!("{API_BASE}/weapi/{rest}");
        let mut payload = match data {
            Value::Object(map) => map.clone(),
            _ => Map::new(),
        };
        payload.insert(
            "csrf_token".to_string(),
            Value::String(self.cookie_value("__csrf")),
        );
        let json_text = serde_json::to_string(&Value::Object(payload))
            .map_err(|e| ApiError::internal(format!("serialize weapi body: {e}")))?;
        let secret_key = random_secret_key();
        let (params, enc_sec_key) = weapi_encrypt_with_key(&json_text, &secret_key)?;
        let form_body = format!(
            "params={}&encSecKey={}",
            urlencode(&params),
            urlencode(&enc_sec_key)
        );
        let response = self
            .http
            .post(&endpoint)
            .header(reqwest::header::REFERER, API_BASE)
            .header(reqwest::header::USER_AGENT, WEAPI_USER_AGENT)
            .header(reqwest::header::COOKIE, self.cookie_header())
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(form_body)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("netease request: {e}"),
                )
            })?;
        let status = response.status();
        self.update_cookies_from_headers(response.headers());
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease response: {e}"),
            )
        })?;
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "netease response exceeded size limit",
            ));
        }
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease HTTP {}", status.as_u16()),
            ));
        }
        serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease response is not JSON: {e}"),
            )
        })
    }

    fn call_weapi(&self, path: &str, data: &Value) -> ApiResult<Value> {
        let body = self.call_weapi_raw(path, data)?;
        let code = value_to_i64(body.get("code")).unwrap_or(200);
        if code == 200 {
            return Ok(body);
        }
        let message = body
            .get("message")
            .or_else(|| body.get("msg"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let error_code = match code {
            301 | 302 => ApiErrorCode::ProviderAuthFailed,
            -460 | -462 | 405 => ApiErrorCode::ProviderRateLimited,
            _ => ApiErrorCode::ProviderNetwork,
        };
        let detail = if message.is_empty() {
            format!("netease request failed (code {code})")
        } else {
            format!("netease request failed (code {code}: {message})")
        };
        Err(ApiError::new(error_code, detail))
    }

    fn fetch_account_profile(&self) -> ApiResult<Option<(String, String, String)>> {
        let body = self.call_weapi("/api/w/nuser/account/get", &json!({}))?;
        let Some(profile) = body.get("profile").filter(|value| value.is_object()) else {
            return Ok(None);
        };
        let user_id = value_to_string(profile.get("userId"));
        if user_id.is_empty() {
            return Ok(None);
        }
        let nickname = value_to_string(profile.get("nickname"));
        let avatar = value_to_string(profile.get("avatarUrl"));
        Ok(Some((user_id, nickname, avatar)))
    }

    /// Fetch a fresh QR login key (`unikey`).
    pub fn login_qr_key(&mut self) -> ApiResult<String> {
        let now = Instant::now();
        self.qr_sessions.retain(|session| session.expires_at > now);
        let body = self.call_weapi("/api/login/qrcode/unikey", &json!({ "type": 3 }))?;
        let key = value_to_string(body.get("unikey"));
        if key.is_empty() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "netease did not return a QR login key",
            ));
        }
        self.qr_sessions.push(QrSession {
            key: key.clone(),
            expires_at: now + Duration::from_secs(QR_TTL_SECS),
        });
        Ok(key)
    }

    /// The QR content URL encoded in the QR image (what the phone scans).
    pub fn qr_content_url(key: &str) -> String {
        format!("{QR_URL_PREFIX}{}", urlencode(key))
    }

    /// Build the scannable QR image data URL for `key`.
    pub fn login_qr_url(key: &str) -> String {
        let content = Self::qr_content_url(key);
        crate::qr::qr_svg_data_url(&content).unwrap_or(content)
    }

    fn current_qr(&mut self, key: &str) -> Option<QrSession> {
        let now = Instant::now();
        self.qr_sessions.retain(|session| session.expires_at > now);
        self.qr_sessions
            .iter()
            .find(|session| session.key == key)
            .cloned()
    }

    /// Poll the QR login state. On `confirmed`, the auth cookies are persisted
    /// to the OS keyring.
    pub fn login_qr_check(&mut self, key: &str) -> ApiResult<NeteaseLoginState> {
        if key.trim().is_empty() {
            return Err(ApiError::validation("netease qr key must not be empty"));
        }
        // A pending session is removed once it is confirmed or expired.
        let _ = self.current_qr(key);
        let body = self.call_weapi_raw(
            "/api/login/qrcode/client/login",
            &json!({ "key": key, "type": 3 }),
        )?;
        let code = value_to_i64(body.get("code")).unwrap_or(0);
        let map = |code: i64| {
            let message = value_to_string(body.get("message"));
            NeteaseLoginState {
                state: match code {
                    800 => "expired",
                    801 => "waiting",
                    802 => "scanned",
                    803 => "confirmed",
                    _ => "waiting",
                }
                .to_string(),
                message: if message.is_empty() {
                    None
                } else {
                    Some(message)
                },
            }
        };
        match code {
            800 => {
                self.qr_sessions.retain(|session| session.key != key);
                Ok(map(code))
            }
            801 => Ok(map(code)),
            802 => Ok(map(code)),
            803 => {
                self.qr_sessions.retain(|session| session.key != key);
                let profile = self.fetch_account_profile()?;
                let Some(user) = profile else {
                    return Err(ApiError::new(
                        ApiErrorCode::ProviderAuthFailed,
                        "netease login confirmed but account profile was unavailable",
                    ));
                };
                self.persist_current_session(user)?;
                Ok(map(code))
            }
            other => {
                let message = value_to_string(body.get("message"));
                Err(ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    if message.is_empty() {
                        format!("netease qr check failed (code {other})")
                    } else {
                        format!("netease qr check failed (code {other}: {message})")
                    },
                ))
            }
        }
    }

    /// Cancel a pending QR login.
    pub fn login_qr_cancel(&mut self, key: &str) {
        self.qr_sessions.retain(|session| session.key != key);
    }

    /// Current logged-in user, verifying the stored cookie against the server.
    pub fn login_status(&mut self) -> ApiResult<Option<NeteaseUser>> {
        if self.session.is_none() {
            return Ok(None);
        }
        match self.fetch_account_profile()? {
            Some((user_id, nickname, avatar)) => {
                self.persist_current_session((user_id.clone(), nickname.clone(), avatar.clone()))?;
                Ok(Some(NeteaseUser {
                    id: user_id,
                    nickname,
                    avatar_url: if avatar.is_empty() {
                        None
                    } else {
                        Some(avatar)
                    },
                }))
            }
            None => {
                self.clear_auth_state();
                Ok(None)
            }
        }
    }

    /// Sign out and clear the stored session.
    pub fn logout(&mut self) {
        self.clear_auth_state();
    }

    /// Account playlists (created + collected).
    pub fn user_playlists(
        &self,
        limit: i64,
        offset: i64,
    ) -> ApiResult<NeteasePage<NeteaseCollection>> {
        let session = self.require_session()?;
        let uid = session.user_id.clone();
        let limit = limit.clamp(1, 100);
        let offset = offset.max(0);
        let uid_value = uid
            .parse::<i64>()
            .map(Value::from)
            .unwrap_or_else(|_| Value::String(uid.clone()));
        let body = self.call_weapi(
            "/api/user/playlist",
            &json!({
                "uid": uid_value,
                "limit": limit,
                "offset": offset,
                "includeVideo": true,
            }),
        )?;
        let items = body
            .get("playlist")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter_map(|item| normalize_collection(item, &uid))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let has_more = body
            .get("more")
            .and_then(Value::as_bool)
            .unwrap_or(items.len() as i64 >= limit);
        let next_offset = offset + items.len() as i64;
        Ok(NeteasePage {
            total: if has_more { None } else { Some(next_offset) },
            items,
            has_more,
            next_offset,
        })
    }

    fn song_detail_batch(&self, ids: &[i64]) -> ApiResult<Vec<NeteaseSong>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let c = Value::Array(ids.iter().map(|id| json!({ "id": id })).collect());
        let c_text = serde_json::to_string(&c)
            .map_err(|e| ApiError::internal(format!("serialize song ids: {e}")))?;
        let body = self.call_weapi("/api/v3/song/detail", &json!({ "c": c_text }))?;
        Ok(body
            .get("songs")
            .and_then(Value::as_array)
            .map(|songs| songs.iter().filter_map(normalize_song).collect())
            .unwrap_or_default())
    }

    /// Playlist tracks by playlist id (paged from `playlist.trackIds`).
    pub fn playlist_tracks(
        &self,
        id: &str,
        limit: i64,
        offset: i64,
    ) -> ApiResult<NeteasePage<NeteaseSong>> {
        let playlist_id = parse_positive_id(id, "netease playlist id")?;
        let limit = limit.clamp(1, 200);
        let offset = offset.max(0);
        let detail = self.call_weapi(
            "/api/v6/playlist/detail",
            &json!({ "id": playlist_id, "n": 100000, "s": 8 }),
        )?;
        let track_ids: Vec<i64> = detail
            .pointer("/playlist/trackIds")
            .and_then(Value::as_array)
            .map(|ids| {
                ids.iter()
                    .filter_map(|entry| value_to_i64(entry.get("id")))
                    .collect()
            })
            .unwrap_or_default();
        let total = track_ids.len() as i64;
        let start = offset.min(total) as usize;
        let end = (start + limit as usize).min(track_ids.len());
        let page_ids: Vec<i64> = track_ids[start..end].to_vec();
        let items = self.song_detail_batch(&page_ids)?;
        let has_more = (end as i64) < total;
        Ok(NeteasePage {
            next_offset: offset + items.len() as i64,
            total: Some(total),
            items,
            has_more,
        })
    }

    /// Search songs by keyword (cloud search).
    pub fn search(
        &self,
        query: &str,
        limit: i64,
        offset: i64,
    ) -> ApiResult<NeteasePage<NeteaseSong>> {
        let query = query.trim();
        if query.is_empty() {
            return Err(ApiError::validation(
                "netease search query must not be empty",
            ));
        }
        let limit = limit.clamp(1, 100);
        let offset = offset.max(0);
        let body = self.call_weapi(
            "/api/cloudsearch/pc",
            &json!({
                "s": query,
                "type": 1,
                "limit": limit,
                "offset": offset,
                "total": true,
            }),
        )?;
        let items = body
            .pointer("/result/songs")
            .and_then(Value::as_array)
            .map(|songs| songs.iter().filter_map(normalize_song).collect::<Vec<_>>())
            .unwrap_or_default();
        let total = body
            .pointer("/result/songCount")
            .and_then(|value| value_to_i64(Some(value)))
            .unwrap_or(items.len() as i64);
        let next_offset = offset + items.len() as i64;
        Ok(NeteasePage {
            has_more: next_offset < total,
            total: Some(total),
            items,
            next_offset,
        })
    }

    /// Song detail by numeric NetEase song id.
    pub fn song_detail(&self, id: &str) -> ApiResult<NeteaseSong> {
        let song_id = parse_positive_id(id, "netease song id")?;
        let mut songs = self.song_detail_batch(&[song_id])?;
        let song = songs.drain(..).next();
        song.ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::NotFound,
                format!("netease song not found: {id}"),
            )
        })
    }

    /// Resolve the playable audio URL for a song.
    pub fn audio_source(&self, id: &str, quality: &str) -> ApiResult<NeteaseAudioSource> {
        let song_id = parse_positive_id(id, "netease song id")?;
        let (level, encode_type, output_quality) = quality_params(quality);
        let body = self.call_weapi(
            "/api/song/enhance/player/url/v1",
            &json!({
                "ids": format!("[{song_id}]"),
                "level": level,
                "encodeType": encode_type,
            }),
        )?;
        let entry = body
            .get("data")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .ok_or_else(|| {
                ApiError::new(
                    ApiErrorCode::AudioSourceNotFound,
                    "netease returned no audio entries",
                )
            })?;
        let url = value_to_string(entry.get("url"));
        if url.is_empty() || !is_http_url(&url) {
            let reason = value_to_string(entry.get("code"));
            return Err(ApiError::new(
                ApiErrorCode::AudioSourceNotFound,
                if reason.is_empty() || reason == "200" {
                    "netease audio unavailable (song may require sign-in, VIP or copyright)"
                        .to_string()
                } else {
                    format!("netease audio unavailable (code {reason})")
                },
            ));
        }
        let preview_info = entry.get("freeTrialInfo").filter(|value| value.is_object());
        let (preview, clip_start_ms) = match preview_info {
            Some(info) => {
                let start = value_to_i64(info.get("start"));
                (Some(true), start.map(|seconds| seconds * 1000))
            }
            None => (None, None),
        };
        let level_from_response = value_to_string(entry.get("level"));
        let quality_out = if level_from_response.is_empty() {
            output_quality.to_string()
        } else {
            level_from_response
        };
        Ok(NeteaseAudioSource {
            url,
            quality: quality_out,
            preview,
            clip_start_ms,
        })
    }

    /// Fetch lyrics for a numeric NetEase song id (classic public lyric API).
    pub fn lyric(&self, id: &str) -> ApiResult<NeteaseLyric> {
        let song_id = parse_positive_id(id, "netease song id")?;
        let url = format!("{API_BASE}/api/song/lyric?id={song_id}&lv=1&kv=1&tv=-1&rv=1");
        let response = self
            .http
            .get(&url)
            .timeout(Duration::from_secs(20))
            .header(reqwest::header::REFERER, API_BASE)
            .header(reqwest::header::USER_AGENT, WEAPI_USER_AGENT)
            .header(reqwest::header::COOKIE, self.cookie_header())
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("netease lyric request: {e}"),
                )
            })?;
        let status = response.status();
        self.update_cookies_from_headers(response.headers());
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease lyric response: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease lyric HTTP {}", status.as_u16()),
            ));
        }
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "netease lyric response exceeded size limit",
            ));
        }
        let body: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease lyric response is not JSON: {e}"),
            )
        })?;
        normalize_lyric_response(&body)
    }

    /// Download an audio URL to `dest` (atomic write via a temporary file).
    /// Refuses non-http(s) URLs and caps the download at 512 MiB.
    pub fn download_audio(&self, url: &str, dest: &std::path::Path) -> ApiResult<u64> {
        if !is_http_url(url) {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "netease returned a non-http audio URL",
            ));
        }
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(120))
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("netease audio download: {e}"),
                )
            })?;
        if !response.status().is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("netease audio HTTP {}", response.status().as_u16()),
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
                    "netease audio download exceeded size limit",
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

    /// Metadata + audio for a media id (`online:netease:<songId>`).
    pub fn resolve_online_track(
        &self,
        media_id: &str,
        quality: &str,
        cache_dir: &std::path::Path,
    ) -> ApiResult<(NeteaseSong, std::path::PathBuf)> {
        let song_id = parse_positive_id(media_id, "netease song id")?;
        let song = self.song_detail(&song_id.to_string())?;
        let audio = self.audio_source(&song_id.to_string(), quality)?;
        let ext = if audio.quality.eq_ignore_ascii_case("lossless")
            || audio.quality.eq_ignore_ascii_case("hires")
            || audio.quality.eq_ignore_ascii_case("flac")
        {
            "flac"
        } else {
            "mp3"
        };
        let dest = cache_dir.join(format!("netease-{song_id}.{ext}"));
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

fn normalize_lyric_response(body: &Value) -> ApiResult<NeteaseLyric> {
    let code = value_to_i64(body.get("code")).unwrap_or(200);
    if code != 200 {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            format!("netease lyric failed (code {code})"),
        ));
    }
    let non_empty = |pointer: &str| {
        body.pointer(pointer)
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string)
    };
    let main_text = non_empty("/lrc/lyric");
    let translation_text = non_empty("/tlyric/lyric");
    let romanization_text = non_empty("/romalrc/lyric");
    let pure_music = if body.get("pureMusic").and_then(Value::as_bool) == Some(true)
        || body.get("nolyric").and_then(Value::as_bool) == Some(true)
    {
        Some(true)
    } else {
        None
    };
    Ok(NeteaseLyric {
        main_text,
        translation_text,
        romanization_text,
        pure_music,
    })
}

fn default_cookies() -> BTreeMap<String, String> {
    let mut cookies = BTreeMap::new();
    let millis = now_millis();
    let nuid = Uuid::new_v4().simple().to_string();
    let mut nmtid_bytes = [0u8; 19];
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    nmtid_bytes[..16].copy_from_slice(first.as_bytes());
    nmtid_bytes[16..].copy_from_slice(&second.as_bytes()[..3]);
    use base64::Engine as _;
    let nmtid = format!(
        "00O{}",
        base64::engine::general_purpose::STANDARD.encode(nmtid_bytes)
    );
    let wnmcid_seed = Uuid::new_v4().simple().to_string();
    let wnmcid: String = wnmcid_seed
        .chars()
        .filter(|c| c.is_ascii_lowercase())
        .take(6)
        .collect();
    cookies.insert("os".into(), "pc".into());
    cookies.insert("appver".into(), "3.1.17.204416".into());
    cookies.insert(
        "osver".into(),
        "Microsoft-Windows-10-Professional-build-19045-64bit".into(),
    );
    cookies.insert("channel".into(), "netease".into());
    cookies.insert("versioncode".into(), "140".into());
    cookies.insert("resolution".into(), "1920x1080".into());
    cookies.insert(
        "buildver".into(),
        millis.to_string().chars().take(10).collect(),
    );
    cookies.insert("deviceId".into(), Uuid::new_v4().simple().to_string());
    cookies.insert("__remember_me".into(), "true".into());
    cookies.insert("ntes_kaola_ad".into(), "1".into());
    cookies.insert("WEVNSM".into(), "1.0.0".into());
    cookies.insert("_ntes_nuid".into(), nuid.clone());
    cookies.insert("_ntes_nnid".into(), format!("{nuid},{millis}"));
    cookies.insert("WNMCID".into(), format!("{wnmcid}.{millis}.01.0"));
    cookies.insert("NMTID".into(), nmtid);
    cookies
}

fn quality_params(quality: &str) -> (&'static str, &'static str, &'static str) {
    match quality.trim().to_ascii_lowercase().as_str() {
        "high" | "exhigh" | "320" => ("exhigh", "mp3", "exhigh"),
        "lossless" | "flac" => ("lossless", "flac", "lossless"),
        "hires" | "hi-res" | "hi_res" => ("hires", "flac", "hires"),
        _ => ("standard", "mp3", "standard"),
    }
}

fn parse_positive_id(id: &str, label: &str) -> ApiResult<i64> {
    let trimmed = id.trim();
    if trimmed.is_empty() || !trimmed.chars().all(|c| c.is_ascii_digit()) {
        return Err(ApiError::validation(format!("{label} must be numeric")));
    }
    let parsed = trimmed
        .parse::<i64>()
        .map_err(|_| ApiError::validation(format!("{label} is out of range")))?;
    if parsed <= 0 {
        return Err(ApiError::validation(format!("{label} must be positive")));
    }
    Ok(parsed)
}

fn normalize_song(value: &Value) -> Option<NeteaseSong> {
    if !value.is_object() {
        return None;
    }
    let id = value_to_string(value.get("id"));
    if id.is_empty() {
        return None;
    }
    let title = value_to_string(value.get("name"));
    let artists = value
        .get("ar")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|artist| {
                    let artist_id = value_to_string(artist.get("id"));
                    let name = value_to_string(artist.get("name"));
                    if name.is_empty() && artist_id.is_empty() {
                        return None;
                    }
                    Some(NeteaseNamedRef {
                        id: artist_id,
                        name,
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let album = value.get("al").and_then(|album| {
        if !album.is_object() {
            return None;
        }
        let album_id = value_to_string(album.get("id"));
        let name = value_to_string(album.get("name"));
        let cover = value_to_string(album.get("picUrl"));
        if album_id.is_empty() && name.is_empty() {
            return None;
        }
        Some(NeteaseAlbumRef {
            id: album_id,
            name,
            cover_url: if cover.is_empty() { None } else { Some(cover) },
        })
    });
    let duration_ms = value_to_i64(value.get("dt")).filter(|dt| *dt > 0);
    let cover_url = album.as_ref().and_then(|album| album.cover_url.clone());
    let mut data = Map::new();
    if let Some(fee) = value_to_i64(value.get("fee")) {
        data.insert("fee".into(), json!(fee));
    }
    if let Some(dt) = duration_ms {
        data.insert("durationMs".into(), json!(dt));
    }
    Some(NeteaseSong {
        id,
        title,
        artists,
        album,
        duration_ms,
        cover_url,
        data,
    })
}

fn normalize_collection(value: &Value, uid: &str) -> Option<NeteaseCollection> {
    if !value.is_object() {
        return None;
    }
    let id = value_to_string(value.get("id"));
    if id.is_empty() {
        return None;
    }
    let name = value_to_string(value.get("name"));
    let cover = value_to_string(value.get("coverImgUrl"));
    let description = value_to_string(value.get("description"));
    let track_count = value_to_i64(value.get("trackCount"));
    let owner_id = value_to_string(value.get("userId"));
    let is_owned = if owner_id.is_empty() {
        None
    } else {
        Some(owner_id == uid)
    };
    let special_type = value_to_i64(value.get("specialType"));
    let is_liked = special_type.map(|kind| kind == 5);
    let mut data = Map::new();
    if let Some(kind) = special_type {
        data.insert("specialType".into(), json!(kind));
    }
    Some(NeteaseCollection {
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
        is_owned,
        is_liked,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weapi_matches_reference_vector() {
        // Vector generated with the reference CryptoJS/forge algorithm using
        // secret key "abcdefghijklmnop" over {"type":3,"csrf_token":""}.
        let (params, enc_sec_key) =
            weapi_encrypt_with_key(r#"{"type":3,"csrf_token":""}"#, "abcdefghijklmnop").unwrap();
        assert_eq!(
            params,
            "hF6PNHJUfpyQ63BomrD9i6sXEl/V/fqlWv5Gp/XPf1samRTRnO6XuhmaZv1dEHl2"
        );
        assert_eq!(
            enc_sec_key,
            "d15a1683c992095d0c234c19966605c5c5964911268bbeda8cb8d08d834913e59d53b32358903a121b5fca784c1f5ae44951fd02524df58ecc98e52cc7cf8689b42c2e93ddf05b0592512d87f5960467e2f086c018849d76014d323500e30f13ef4cafbb0cf5a66731a3f1776c75ca35d0062dac70a3e33245afabcf47938487"
        );
    }

    #[test]
    fn rsa_modulus_decodes_from_spki() {
        let modulus = weapi_rsa_modulus().unwrap();
        assert_eq!(
            modulus.to_str_radix(16),
            "e0b509f6259df8642dbc35662901477df22677ec152b5ff68ace615bb7b725152b3ab17a876aea8a5aa76d2e417629ec4ee341f56135fccf695280104e0312ecbda92557c93870114af6c9d05c4f7f0c3685b7a46bee255932575cce10b424d813cfe4875d3e82047b97ddef52741d546b8e289dc6935b3ece0462db0a22b8e7"
        );
    }

    #[test]
    fn random_secret_key_is_base62_and_sixteen_chars() {
        let key = random_secret_key();
        assert_eq!(key.len(), 16);
        assert!(key.bytes().all(|byte| BASE62.contains(&byte)));
    }

    #[test]
    fn qr_url_returns_svg_image() {
        assert_eq!(
            NeteaseClient::qr_content_url("abc-123"),
            "https://music.163.com/login?codekey=abc-123"
        );
        let image = NeteaseClient::login_qr_url("abc-123");
        assert!(image.starts_with("data:image/svg+xml;base64,"));
    }

    #[test]
    fn normalizes_netease_lyric() {
        let body = json!({
            "code": 200,
            "lrc": { "lyric": "[00:00.000]hello\n" },
            "tlyric": { "lyric": "[00:00.000]你好\n" },
            "romalrc": { "lyric": "[00:00.000]ha lo\n" }
        });
        let lyric = normalize_lyric_response(&body).unwrap();
        assert_eq!(lyric.main_text.as_deref(), Some("[00:00.000]hello\n"));
        assert_eq!(lyric.translation_text.as_deref(), Some("[00:00.000]你好\n"));
        assert_eq!(
            lyric.romanization_text.as_deref(),
            Some("[00:00.000]ha lo\n")
        );
        assert!(lyric.pure_music.is_none());

        let instrumental = json!({ "code": 200, "pureMusic": true, "lrc": { "lyric": "" } });
        let lyric = normalize_lyric_response(&instrumental).unwrap();
        assert!(lyric.main_text.is_none());
        assert!(lyric.translation_text.is_none());
        assert_eq!(lyric.pure_music, Some(true));
    }

    #[test]
    fn quality_mapping_covers_levels() {
        assert_eq!(quality_params("standard"), ("standard", "mp3", "standard"));
        assert_eq!(quality_params("high"), ("exhigh", "mp3", "exhigh"));
        assert_eq!(quality_params("lossless"), ("lossless", "flac", "lossless"));
        assert_eq!(quality_params("hires"), ("hires", "flac", "hires"));
        assert_eq!(quality_params("unknown"), ("standard", "mp3", "standard"));
    }

    #[test]
    fn normalize_song_maps_fields() {
        let value = json!({
            "id": 492833245,
            "name": "Bittersweet Chocolate",
            "ar": [{ "id": 123, "name": "Artist A" }, { "id": 456, "name": "Artist B" }],
            "al": { "id": 789, "name": "Album", "picUrl": "https://p1.music.126.net/a.jpg" },
            "dt": 215000,
            "fee": 8
        });
        let song = normalize_song(&value).unwrap();
        assert_eq!(song.id, "492833245");
        assert_eq!(song.title, "Bittersweet Chocolate");
        assert_eq!(song.artists.len(), 2);
        assert_eq!(song.artists[1].name, "Artist B");
        let album = song.album.unwrap();
        assert_eq!(album.id, "789");
        assert_eq!(
            album.cover_url.as_deref(),
            Some("https://p1.music.126.net/a.jpg")
        );
        assert_eq!(song.duration_ms, Some(215000));
        assert_eq!(
            song.cover_url.as_deref(),
            Some("https://p1.music.126.net/a.jpg")
        );
    }

    #[test]
    fn normalize_collection_marks_liked_and_owned() {
        let owned = json!({
            "id": 1001,
            "name": "我喜欢的音乐",
            "coverImgUrl": "https://p1.music.126.net/c.jpg",
            "description": "",
            "trackCount": 42,
            "userId": "777",
            "specialType": 5
        });
        let collection = normalize_collection(&owned, "777").unwrap();
        assert_eq!(collection.id, "1001");
        assert_eq!(collection.is_owned, Some(true));
        assert_eq!(collection.is_liked, Some(true));
        assert_eq!(collection.track_count, Some(42));

        let other = json!({ "id": "2002", "name": "Collected", "userId": 888, "specialType": 0 });
        let collection = normalize_collection(&other, "777").unwrap();
        assert_eq!(collection.is_owned, Some(false));
        assert_eq!(collection.is_liked, Some(false));
    }

    #[test]
    fn parses_positive_ids_only() {
        assert_eq!(parse_positive_id(" 123 ", "id").unwrap(), 123);
        assert!(parse_positive_id("0", "id").is_err());
        assert!(parse_positive_id("-5", "id").is_err());
        assert!(parse_positive_id("abc", "id").is_err());
        assert!(parse_positive_id("", "id").is_err());
    }

    #[test]
    fn cookie_pairs_and_url_validation() {
        let pairs = parse_cookie_pairs("MUSIC_U=abc; __csrf=def; empty=");
        assert_eq!(pairs.len(), 2);
        assert_eq!(pairs[0].0, "MUSIC_U");
        assert!(is_http_url("https://m801.music.126.net/a.mp3"));
        assert!(!is_http_url("file:///C:/a.mp3"));
        assert_eq!(urlencode("k+1/2"), "k%2B1%2F2");
    }
}
