//! Bodian (波点) online music provider — Rust port of the `bodian-music-api`
//! protocol used by Folia's `sources/bodian` source mod.
//!
//! Scope (A-direction, in-Rust online provider):
//! - QR code login (`login_qr_key` / `login_qr_create` / `login_qr_check` / `logout`);
//! - account playlists (`user_playlists`) and playlist tracks (`playlist_tracks`);
//! - song detail (`song_detail`) and audio source lookup (`audio`);
//! - search (`search`);
//! - local encrypted session persistence via the OS keyring (`keyring` crate).
//!
//! Requests are signed with the desktop protocol (`signQuery`, md5) and sent with
//! the desktop headers. `GET` requests may carry a JSON body (the playback
//! endpoints require it); `reqwest` blocking client is used from the blocking
//! pool (`run_blocking` in `src-tauri`).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use lyrion_core::{ApiError, ApiErrorCode, ApiResult};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

const API_ORIGIN: &str = "https://bd-api.kuwo.cn";
const LYRIC_ORIGIN: &str = "https://mlyric.kuwo.cn";
const MAX_RESPONSE_BYTES: usize = 8 * 1024 * 1024;
const QR_TTL_SECS: u64 = 5 * 60;

fn md5_hex(text: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest.iter() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Desktop protocol query signature (mirrors `bodian-music-api` `signQuery`).
fn sign_query(path: &str, params: &BTreeMap<String, String>, body: &str) -> String {
    let mut pairs: Vec<String> = params.iter().map(|(k, v)| format!("{k}={v}")).collect();
    pairs.sort();
    let joined: String = pairs
        .join("&")
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    let mut seed = format!("kuwotest{joined}");
    if !body.is_empty() {
        seed.push_str(&md5_hex(&format!("{body}kuwotest")));
    }
    md5_hex(&format!("{seed}{path}"))
}

fn desktop_headers(device_id: &str) -> Vec<(&'static str, String)> {
    vec![
        ("User-Agent", "Dart/3.3 (dart:io)".to_string()),
        ("plat", "win".to_string()),
        ("channel", "W1".to_string()),
        ("ver", "1.1.7".to_string()),
        ("svrver", "13".to_string()),
        ("api-ver", "application/json".to_string()),
        ("brand", "Windows".to_string()),
        ("net", "wifi".to_string()),
        ("devid", device_id.to_string()),
        ("qimei36", device_id.to_string()),
        ("Content-Type", "application/json".to_string()),
    ]
}

/// A pending QR login session derived from `login_qr_key`.
#[derive(Debug, Clone)]
struct QrSession {
    key: String,
    expires_at: Instant,
    revision: u64,
}

/// Result of `login_qr_check`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianLoginState {
    /// `waiting` | `scanned` | `confirmed` | `expired`
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Account snapshot persisted in the OS keyring.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianSession {
    pub uid: String,
    pub nickname: String,
    #[serde(default)]
    pub avatar_url: String,
    pub token: String,
}

/// Public user DTO (mirrors `FoliumSourceUser` / `ProviderUser`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianUser {
    pub id: String,
    pub nickname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

/// Source song DTO (mirrors `FoliumSourceSong`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianSong {
    pub id: String,
    pub title: String,
    pub artists: Vec<BodianNamedRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<BodianAlbumRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub data: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianNamedRef {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianAlbumRef {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#ref: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianCollection {
    pub id: String,
    #[serde(rename = "type")]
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
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub data: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianPage<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    pub has_more: bool,
    pub next_offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianAudioSource {
    pub url: String,
    pub quality: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clip_start_ms: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BodianLyric {
    /// Line-timed LRC text (word-timing tags stripped).
    pub main_text: String,
    /// Word-timed `awlrc` text when the source carries `<kuwo>` timing pairs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word_by_word_text: Option<String>,
}

/// Call shape flags for `BodianClient::call`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallKind {
    /// GET + signed, no account session (login endpoints).
    SignedPublic,
    /// POST + signed, no account session (login exchange).
    SignedPost,
    /// GET + signed, carries the account session (playback rights / audio URL).
    SignedAuth,
    /// GET unsigned, carries the account session (account library).
    Authed,
    /// GET unsigned, no account session (anonymous catalog).
    Public,
    /// GET unsigned, no account session, lyric origin (`mlyric.kuwo.cn`).
    Lyric,
}

impl CallKind {
    fn flags(self) -> (&'static str, bool, bool, bool) {
        match self {
            Self::SignedPublic => ("GET", true, true, false),
            Self::SignedPost => ("POST", true, true, false),
            Self::SignedAuth => ("GET", true, false, false),
            Self::Authed => ("GET", false, false, false),
            Self::Public => ("GET", false, true, false),
            Self::Lyric => ("GET", false, true, true),
        }
    }
}

/// Rust-side Bodian client.
///
/// Holds only the device id and pending QR sessions; the account session lives
/// in the OS keyring and is loaded on demand.
pub struct BodianClient {
    device_id: String,
    http: reqwest::blocking::Client,
    qr_sessions: Vec<QrSession>,
    revision: u64,
    /// In-memory session override used when the keyring is unavailable or
    /// when the caller wants to hold a session without persisting.
    session: Option<BodianSession>,
}

impl BodianClient {
    /// Create a client with a stable 32-char lowercase hex device id.
    pub fn new(device_id: String) -> ApiResult<Self> {
        let cleaned: String = device_id
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        if cleaned.len() != 32 {
            return Err(ApiError::validation(
                "bodian device id must be 32 hex characters",
            ));
        }
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| {
                ApiError::new(ApiErrorCode::ProviderNetwork, format!("http client: {e}"))
            })?;
        Ok(Self {
            device_id: cleaned,
            http,
            qr_sessions: Vec::new(),
            revision: 0,
            session: None,
        })
    }

    fn keyring_entry(uid: &str) -> ApiResult<keyring::Entry> {
        keyring::Entry::new("com.sorenlorn.lyrion.bodian", uid).map_err(|e| {
            ApiError::new(
                ApiErrorCode::KeyringUnavailable,
                format!("keyring entry unavailable: {e}"),
            )
        })
    }

    fn load_persisted_session(&self) -> Option<BodianSession> {
        let entry = Self::keyring_entry("session").ok()?;
        let raw = entry.get_password().ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn persist_session(&self, session: &BodianSession) -> ApiResult<()> {
        let entry = Self::keyring_entry("session")?;
        let raw = serde_json::to_string(session)
            .map_err(|e| ApiError::internal(format!("serialize session: {e}")))?;
        entry.set_password(&raw).map_err(|e| {
            ApiError::new(
                ApiErrorCode::KeyringUnavailable,
                format!("keyring write failed: {e}"),
            )
        })
    }

    fn delete_persisted_session(&self) {
        if let Ok(entry) = Self::keyring_entry("session") {
            let _ = entry.delete_credential();
        }
    }

    fn current_session(&self) -> Option<BodianSession> {
        self.session
            .clone()
            .or_else(|| self.load_persisted_session())
    }

    /// Execute one protocol call and return the `data` field.
    fn call(
        &self,
        kind: CallKind,
        path: &str,
        params: &[(&str, String)],
        body: Option<&Value>,
        session: Option<&BodianSession>,
    ) -> ApiResult<Value> {
        let (method, signed, anonymous, lyric) = kind.flags();
        if !path.starts_with('/') || path.contains("..") {
            return Err(ApiError::validation("invalid bodian path"));
        }
        let session = if anonymous { None } else { session };
        let mut query: BTreeMap<String, String> = BTreeMap::new();
        query.insert(
            "uid".to_string(),
            session
                .map(|s| s.uid.clone())
                .unwrap_or_else(|| "-1".into()),
        );
        query.insert(
            "token".to_string(),
            session.map(|s| s.token.clone()).unwrap_or_default(),
        );
        for (k, v) in params {
            query.insert((*k).to_string(), v.clone());
        }
        let body_text = match body {
            Some(v) => serde_json::to_string(v)
                .map_err(|e| ApiError::validation(format!("body encode: {e}")))?,
            None => String::new(),
        };
        if signed {
            query.insert(
                "timestamp".to_string(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
                    .to_string(),
            );
            let sign = sign_query(path, &query, &body_text);
            query.insert("sign".to_string(), sign);
        }
        let origin = if lyric { LYRIC_ORIGIN } else { API_ORIGIN };
        let mut url = format!("{origin}{path}");
        let qs = query
            .iter()
            .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
            .collect::<Vec<_>>()
            .join("&");
        if !qs.is_empty() {
            url.push('?');
            url.push_str(&qs);
        }

        let mut request = if method.eq_ignore_ascii_case("POST") {
            self.http.post(&url)
        } else {
            self.http.get(&url)
        };
        for (k, v) in desktop_headers(&self.device_id) {
            request = request.header(k, v);
        }
        if let Some(s) = session {
            request = request.header("uid", &s.uid).header("token", &s.token);
        }
        if !body_text.is_empty() {
            request = request.body(body_text);
        }
        let response = request.send().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("bodian request: {e}"),
            )
        })?;
        let status = response.status();
        if !status.is_success() {
            let code = if status.as_u16() == 401 {
                ApiErrorCode::ProviderAuthFailed
            } else {
                ApiErrorCode::ProviderNetwork
            };
            return Err(ApiError::new(
                code,
                format!("bodian HTTP {}", status.as_u16()),
            ));
        }
        let text = response.text().map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("bodian body: {e}"))
        })?;
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "bodian response exceeded size limit",
            ));
        }
        let root: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("bodian json: {e}"))
        })?;
        let code = root.get("code").and_then(Value::as_i64).unwrap_or(200);
        if code != 200 {
            let message = root
                .get("msg")
                .or_else(|| root.get("message"))
                .and_then(Value::as_str)
                .map(str::to_string);
            if code == 407 {
                return Err(ApiError::new(
                    ApiErrorCode::ProviderUnsupported,
                    message.unwrap_or_else(|| "region restricted".into()),
                ));
            }
            let api_code = match code {
                11012 => ApiErrorCode::ProviderAuthFailed,
                20018 => ApiErrorCode::ProviderUnsupported,
                _ => ApiErrorCode::ProviderNetwork,
            };
            return Err(ApiError::new(
                api_code,
                message.unwrap_or_else(|| format!("bodian rejected request (code {code})")),
            ));
        }
        Ok(root.get("data").cloned().unwrap_or(Value::Null))
    }

    // ---------------- auth ----------------

    /// Start a QR login: returns the QR key.
    pub fn login_qr_key(&mut self) -> ApiResult<String> {
        self.qr_sessions.retain(|s| s.expires_at > Instant::now());
        if self.qr_sessions.len() >= 5 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderRateLimited,
                "too many pending bodian logins",
            ));
        }
        let data = self.call(
            CallKind::SignedPublic,
            "/api/ucenter/login/qrCode",
            &[],
            None,
            None,
        )?;
        let key = data
            .get("qrCode")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ApiError::new(ApiErrorCode::ProviderNetwork, "bodian QR key is missing")
            })?
            .to_string();
        self.qr_sessions.push(QrSession {
            key: key.clone(),
            expires_at: Instant::now() + Duration::from_secs(QR_TTL_SECS),
            revision: self.revision,
        });
        Ok(key)
    }

    /// The QR content URL encoded in the QR image (what the phone scans).
    fn qr_content_url(key: &str) -> String {
        format!(
            "https://bodian-oia.kuwo.cn/bodian/download.html?pageName=login_pc&pt=3&id={}",
            urlencode(key)
        )
    }

    /// Build the scannable QR image data URL for `key`.
    pub fn login_qr_url(key: &str) -> String {
        let content = Self::qr_content_url(key);
        crate::qr::qr_svg_data_url(&content).unwrap_or(content)
    }

    fn current_qr(&mut self, key: &str) -> Option<QrSession> {
        let now = Instant::now();
        self.qr_sessions.retain(|s| s.expires_at > now);
        self.qr_sessions.iter().find(|s| s.key == key).cloned()
    }

    /// Poll the QR login state.
    pub fn login_qr_check(&mut self, key: &str) -> ApiResult<BodianLoginState> {
        let Some(qr) = self.current_qr(key) else {
            return Ok(BodianLoginState {
                state: "expired".into(),
                message: None,
            });
        };
        let data = self.call(
            CallKind::SignedPublic,
            "/api/ucenter/login/qrCodeStatus",
            &[("qrCode", key.to_string())],
            None,
            None,
        )?;
        let status = data.get("status").and_then(Value::as_i64).unwrap_or(-1);
        match status {
            1 => Ok(BodianLoginState {
                state: "waiting".into(),
                message: None,
            }),
            2 => {
                self.qr_sessions.retain(|s| s.key != key);
                Ok(BodianLoginState {
                    state: "expired".into(),
                    message: None,
                })
            }
            3 => {
                let body = json!({ "authType": 10, "qrCode": key });
                match self.call(
                    CallKind::SignedPost,
                    "/api/ucenter/users/login",
                    &[],
                    Some(&body),
                    None,
                ) {
                    Ok(login) => {
                        if self.current_qr(key).map(|q| q.revision) != Some(qr.revision)
                            || self.revision != qr.revision
                        {
                            return Ok(BodianLoginState {
                                state: "expired".into(),
                                message: None,
                            });
                        }
                        let uid = login
                            .get("uid")
                            .or_else(|| login.get("id"))
                            .or_else(|| login.pointer("/userInfo/uid"))
                            .or_else(|| login.pointer("/user/uid"))
                            .and_then(Value::as_str)
                            .map(str::to_string)
                            .or_else(|| {
                                login
                                    .get("uid")
                                    .and_then(Value::as_i64)
                                    .map(|v| v.to_string())
                            })
                            .unwrap_or_default();
                        let token = login
                            .get("token")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if uid.is_empty() || token.is_empty() {
                            return Err(ApiError::new(
                                ApiErrorCode::ProviderNetwork,
                                "bodian login identity missing",
                            ));
                        }
                        let user = login.get("userInfo").or_else(|| login.get("user"));
                        let nickname = user
                            .and_then(|u| u.get("nickname"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let avatar_url = user
                            .and_then(|u| u.get("headImg").or_else(|| u.get("avatarUrl")))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let session = BodianSession {
                            uid: uid.clone(),
                            nickname,
                            avatar_url,
                            token,
                        };
                        self.revision += 1;
                        self.qr_sessions.clear();
                        self.session = Some(session.clone());
                        // Best-effort persistence; a missing keyring must not lose this run's login.
                        let _ = self.persist_session(&session);
                        Ok(BodianLoginState {
                            state: "confirmed".into(),
                            message: None,
                        })
                    }
                    Err(e) if e.message.contains("11027") => Ok(BodianLoginState {
                        state: "scanned".into(),
                        message: None,
                    }),
                    Err(e) => Err(e),
                }
            }
            _ => Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "unrecognized bodian QR status",
            )),
        }
    }

    /// Cancel a pending QR login.
    pub fn login_qr_cancel(&mut self, key: &str) {
        self.qr_sessions.retain(|s| s.key != key);
    }

    /// Current logged-in user, or `None`.
    pub fn login_status(&self) -> Option<BodianUser> {
        self.current_session().map(|s| BodianUser {
            id: s.uid,
            nickname: s.nickname,
            avatar_url: if s.avatar_url.is_empty() {
                None
            } else {
                Some(s.avatar_url)
            },
        })
    }

    /// Sign out and clear the stored session.
    pub fn logout(&mut self) {
        self.qr_sessions.clear();
        self.session = None;
        self.revision += 1;
        self.delete_persisted_session();
    }

    // ---------------- library / catalog ----------------

    fn require_session(&self) -> ApiResult<BodianSession> {
        self.current_session().ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderAuthFailed,
                "Bodian sign-in is required",
            )
        })
    }

    /// Account playlists (owned + liked + collected).
    pub fn user_playlists(
        &self,
        limit: i64,
        offset: i64,
    ) -> ApiResult<BodianPage<BodianCollection>> {
        let session = self.require_session()?;
        let uid = session.uid.clone();
        let owned = self.call(
            CallKind::Authed,
            "/api/service/playlist/userCreate",
            &[("userId", uid.clone()), ("fromUid", uid.clone())],
            None,
            Some(&session),
        )?;
        let liked = self.call(
            CallKind::Authed,
            "/api/service/playlist/fond",
            &[("userId", uid.clone()), ("fromUid", uid.clone())],
            None,
            Some(&session),
        )?;
        let pn = (offset / limit) + 1;
        let collected = self.call(
            CallKind::Authed,
            "/api/service/collect/4/list",
            &[
                ("userId", uid.clone()),
                ("fromUid", uid.clone()),
                ("pn", pn.to_string()),
                ("rn", limit.to_string()),
            ],
            None,
            Some(&session),
        )?;
        let mut items: Vec<BodianCollection> = Vec::new();
        if let Some(id) = liked.get("id").and_then(value_id) {
            let mut c = normalize_collection(&liked, "playlist", Some(true), Some(true));
            c.id = id;
            items.push(c);
        }
        for raw in owned.as_array().cloned().unwrap_or_default() {
            items.push(normalize_collection(&raw, "playlist", Some(true), None));
        }
        let collected_items = collected
            .get("playLists")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let collected_total = collected
            .get("total")
            .and_then(Value::as_i64)
            .or_else(|| collected.get("count").and_then(Value::as_i64));
        let known_total = collected_total.is_some();
        let collected_len = collected_items.len() as i64;
        for raw in &collected_items {
            items.push(normalize_collection(raw, "playlist", Some(false), None));
        }
        let next_offset = offset + collected_len;
        let has_more = if let Some(total) = collected_total {
            next_offset < total
        } else {
            collected_len == limit
        };
        let _ = known_total;
        Ok(BodianPage {
            items,
            total: None,
            has_more,
            next_offset,
        })
    }

    /// Playlist tracks. `source` is the collection's source id (default 4).
    pub fn playlist_tracks(
        &self,
        id: &str,
        source: i64,
        limit: i64,
        offset: i64,
    ) -> ApiResult<BodianPage<BodianSong>> {
        let pn = offset / limit + 1;
        let data = self.call(
            CallKind::Public,
            &format!("/api/service/playlist/{id}/musicList"),
            &[
                ("source", source.to_string()),
                ("pn", pn.to_string()),
                ("rn", limit.to_string()),
            ],
            None,
            None,
        )?;
        let raw = data
            .get("list")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = data.get("total").and_then(Value::as_i64);
        let items: Vec<BodianSong> = raw.iter().filter_map(|r| normalize_song(r).ok()).collect();
        let raw_len = raw.len() as i64;
        let page_end = (offset / limit + 1) * limit;
        let has_more = raw_len > 0
            && if let Some(t) = total {
                page_end < t
            } else {
                raw_len == limit
            };
        Ok(BodianPage {
            items,
            total,
            has_more,
            next_offset: if has_more { page_end } else { offset + raw_len },
        })
    }

    /// Song detail by id.
    pub fn song_detail(&self, id: &str) -> ApiResult<BodianSong> {
        let data = self.call(
            CallKind::Public,
            "/api/service/music/info",
            &[("musicId", id.to_string())],
            None,
            None,
        )?;
        normalize_song(&data)
    }

    /// Search songs by keyword.
    pub fn search(
        &self,
        query: &str,
        limit: i64,
        offset: i64,
    ) -> ApiResult<BodianPage<BodianSong>> {
        let pn = offset / limit + 1;
        let data = self.call(
            CallKind::Public,
            "/api/search/music/list",
            &[
                ("keyword", query.to_string()),
                ("correct", "1".to_string()),
                ("pn", pn.to_string()),
                ("rn", limit.to_string()),
            ],
            None,
            None,
        )?;
        let raw = data
            .get("resultList")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = data.get("total").and_then(Value::as_i64);
        let items: Vec<BodianSong> = raw.iter().filter_map(|r| normalize_song(r).ok()).collect();
        let raw_len = raw.len() as i64;
        let page_end = (offset / limit + 1) * limit;
        let has_more = raw_len > 0
            && if let Some(t) = total {
                page_end < t
            } else {
                raw_len == limit
            };
        Ok(BodianPage {
            items,
            total,
            has_more,
            next_offset: if has_more { page_end } else { offset + raw_len },
        })
    }

    /// Resolve the playable audio URL for a song.
    pub fn audio_source(
        &self,
        music_id: &str,
        free_sign: &str,
        quality: &str,
    ) -> ApiResult<BodianAudioSource> {
        let quality = match quality {
            "hires" => "lossless",
            "standard" | "high" | "lossless" => quality,
            _ => "high",
        };
        let format = match quality {
            "standard" => ("mp3", "128kmp3"),
            "lossless" => ("flac", "2000kflac"),
            _ => ("mp3", "320kmp3"),
        };
        let session = self.current_session();
        let right = self.call(
            CallKind::SignedAuth,
            "/api/play/music/v2/checkRight",
            &[
                ("musicId", music_id.to_string()),
                ("freeSign", free_sign.to_string()),
            ],
            Some(
                &json!({ "musicId": music_id.parse::<i64>().unwrap_or(0), "freeSign": free_sign }),
            ),
            session.as_ref(),
        )?;
        let status = right.get("status").and_then(Value::as_i64);
        if status == Some(3) {
            let preview = right.get("audition");
            let url = preview
                .and_then(|p| p.get("https").or_else(|| p.get("url")))
                .and_then(Value::as_str)
                .filter(|s| is_http_url(s))
                .ok_or_else(|| {
                    ApiError::new(
                        ApiErrorCode::ProviderPreviewOnly,
                        "bodian preview unavailable",
                    )
                })?;
            let start = preview
                .and_then(|p| p.get("start"))
                .and_then(Value::as_i64)
                .map(|ms| ms * 1000);
            return Ok(BodianAudioSource {
                url: url.to_string(),
                quality: "standard".into(),
                preview: Some(true),
                clip_start_ms: start,
            });
        }
        if status == Some(7) {
            let code = if session.is_some() {
                ApiErrorCode::ProviderUnsupported
            } else {
                ApiErrorCode::ProviderAuthFailed
            };
            return Err(ApiError::new(
                code,
                "Bodian requires additional playback rights",
            ));
        }
        if status.is_none() {
            let code = if session.is_some() {
                ApiErrorCode::ProviderUnsupported
            } else {
                ApiErrorCode::ProviderAuthFailed
            };
            return Err(ApiError::new(code, "Bodian playback rights unavailable"));
        }
        let body = json!({
            "devId": self.device_id,
            "musicId": music_id.parse::<i64>().unwrap_or(0),
            "format": format.0,
            "br": format.1,
            "freeSign": free_sign,
        });
        let audio = self.call(
            CallKind::SignedAuth,
            "/api/play/music/v2/audioUrl",
            &[
                ("devId", self.device_id.clone()),
                ("musicId", music_id.to_string()),
                ("format", format.0.to_string()),
                ("br", format.1.to_string()),
                ("freeSign", free_sign.to_string()),
            ],
            Some(&body),
            session.as_ref(),
        )?;
        let url = audio
            .get("audioHttpsUrl")
            .or_else(|| audio.get("audioUrl"))
            .and_then(Value::as_str)
            .filter(|s| is_http_url(s))
            .ok_or_else(|| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    "bodian returned an invalid audio URL",
                )
            })?;
        Ok(BodianAudioSource {
            url: url.to_string(),
            quality: quality.to_string(),
            preview: None,
            clip_start_ms: None,
        })
    }
}

fn is_http_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

impl BodianClient {
    /// Download an audio URL to `dest` (atomic write via a temporary file).
    ///
    /// Refuses non-http(s) URLs and caps the download at 512 MiB so a bad
    /// answer cannot fill the disk. Returns the number of bytes written.
    pub fn download_audio(&self, url: &str, dest: &std::path::Path) -> ApiResult<u64> {
        if !is_http_url(url) {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "bodian returned a non-http audio URL",
            ));
        }
        const MAX: u64 = 512 * 1024 * 1024;
        let response = self
            .http
            .get(url)
            .timeout(Duration::from_secs(120))
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("bodian audio download: {e}"),
                )
            })?;
        if !response.status().is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("bodian audio HTTP {}", response.status().as_u16()),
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
            if total > MAX {
                let _ = std::fs::remove_file(&tmp);
                return Err(ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    "bodian audio download exceeded size limit",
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

    /// Fetch lyrics for a song id (`bodian-music-api` `lyrics` operation).
    pub fn lyric(&self, id: &str) -> ApiResult<BodianLyric> {
        let id = id.trim();
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_digit()) {
            return Err(ApiError::validation("bodian lyric id must be numeric"));
        }
        use base64::Engine as _;
        let query = format!(
            "type=lyric&req=2&lrcx=1&rid={id}&songname=&artist=&corp=kuwo&fromchannel=bodian"
        );
        let q = base64::engine::general_purpose::STANDARD.encode(query.as_bytes());
        let data = self.call(
            CallKind::Lyric,
            "/mobi.s",
            &[("f", "bodian".to_string()), ("q", q)],
            None,
            None,
        )?;
        let content = data.get("content").and_then(Value::as_str).ok_or_else(|| {
            ApiError::new(ApiErrorCode::NotFound, "bodian lyric content is missing")
        })?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(content)
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("bodian lyric decode: {e}"),
                )
            })?;
        let text = String::from_utf8_lossy(&raw);
        Ok(decode_bodian_lyrics(&text))
    }

    /// Metadata + audio for a track id of the form `online:bodian:<musicId>`.
    ///
    /// `freeSign` comes from the song detail; quality defaults to `high`.
    pub fn resolve_online_track(
        &self,
        music_id: &str,
        quality: &str,
        cache_dir: &std::path::Path,
    ) -> ApiResult<(BodianSong, std::path::PathBuf)> {
        let song = self.song_detail(music_id)?;
        let free_sign = song
            .data
            .get("freeSign")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let audio = self.audio_source(music_id, &free_sign, quality)?;
        let ext = if audio.quality == "lossless" {
            "flac"
        } else {
            "mp3"
        };
        let dest = cache_dir.join(format!("bodian-{music_id}.{ext}"));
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

fn decode_bodian_lyrics(raw: &str) -> BodianLyric {
    let factors = kuwo_factors(raw).unwrap_or(11);
    let start_factor = factors / 10;
    let duration_factor = factors % 10;
    let stripped = strip_kuwo_markers(raw);
    let main_text = strip_kuwo_word_tags(&stripped);
    let word_by_word_text =
        if contains_kuwo_word_tag(&stripped) && start_factor != 0 && duration_factor != 0 {
            Some(rewrite_kuwo_word_tags(
                &stripped,
                start_factor,
                duration_factor,
            ))
        } else {
            None
        };
    BodianLyric {
        main_text,
        word_by_word_text,
    }
}

fn kuwo_factors(content: &str) -> Option<u32> {
    let start = content.find("[kuwo:")?;
    let rest = &content[start + "[kuwo:".len()..];
    let digits: String = rest
        .chars()
        .take_while(|c| matches!(c, '0'..='7'))
        .collect();
    if digits.is_empty() {
        None
    } else {
        u32::from_str_radix(&digits, 8).ok()
    }
}

fn strip_kuwo_markers(content: &str) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("[kuwo:") {
        out.push_str(&rest[..start]);
        let after = &rest[start + "[kuwo:".len()..];
        match after.find(']') {
            Some(end) => rest = &after[end + 1..],
            None => {
                out.push_str(&rest[start..]);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

fn parse_word_tag(inner: &str) -> Option<(i64, i64)> {
    let (left, right) = inner.split_once(',')?;
    let valid = |value: &str| {
        let body = value.strip_prefix('-').unwrap_or(value);
        !body.is_empty() && body.bytes().all(|b| b.is_ascii_digit())
    };
    if !valid(left) || !valid(right) {
        return None;
    }
    Some((left.parse().ok()?, right.parse().ok()?))
}

fn contains_kuwo_word_tag(content: &str) -> bool {
    let mut rest = content;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            return false;
        };
        if parse_word_tag(&after[..close]).is_some() {
            return true;
        }
        rest = after;
    }
    false
}

fn rewrite_kuwo_word_tags_with(
    content: &str,
    mut replace: impl FnMut(i64, i64) -> String,
) -> String {
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(open) = rest.find('<') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            out.push('<');
            rest = after;
            continue;
        };
        if let Some((left, right)) = parse_word_tag(&after[..close]) {
            out.push_str(&replace(left, right));
            rest = &after[close + 1..];
        } else {
            out.push('<');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn strip_kuwo_word_tags(content: &str) -> String {
    rewrite_kuwo_word_tags_with(content, |_, _| String::new())
}

fn rewrite_kuwo_word_tags(content: &str, start_factor: u32, duration_factor: u32) -> String {
    rewrite_kuwo_word_tags_with(content, move |left, right| {
        let start = (((left + right) as f64) / (2.0 * start_factor as f64))
            .abs()
            .trunc() as i64;
        let duration = (((left - right) as f64) / (2.0 * duration_factor as f64))
            .abs()
            .trunc() as i64;
        format!("<{start},{duration}>")
    })
}

fn value_id(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(n.to_string()),
        _ => None,
    }
}

fn value_text(value: Option<&Value>) -> String {
    value
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
        .unwrap_or_default()
}

fn cover_url(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else if value.starts_with("http://") && value.contains(".kuwo.cn/") {
        Some(value.replacen("http://", "https://", 1))
    } else {
        Some(value.to_string())
    }
}

fn normalize_song(raw: &Value) -> ApiResult<BodianSong> {
    let id = raw
        .get("id")
        .and_then(value_id)
        .ok_or_else(|| ApiError::new(ApiErrorCode::ProviderNetwork, "Bodian song has no id"))?;
    let title = {
        let song_name = value_text(raw.get("songName"));
        if song_name.is_empty() {
            value_text(raw.get("name"))
        } else {
            song_name
        }
    };
    let mut artists: Vec<BodianNamedRef> = Vec::new();
    if let Some(list) = raw.get("artists").and_then(Value::as_array) {
        for a in list {
            let name = value_text(a.get("name"));
            if name.is_empty() {
                continue;
            }
            let aid = value_text(a.get("id"));
            artists.push(BodianNamedRef {
                r#ref: if aid.is_empty() { Some(false) } else { None },
                id: aid,
                name,
            });
        }
    }
    if artists.is_empty() {
        let name = value_text(raw.get("artist"));
        if !name.is_empty() {
            let aid = value_text(raw.get("artistId"));
            artists.push(BodianNamedRef {
                r#ref: if aid.is_empty() { Some(false) } else { None },
                id: aid,
                name,
            });
        }
    }
    let album_id = value_text(raw.get("albumId"));
    let album_name = value_text(raw.get("album"));
    let album = Some(BodianAlbumRef {
        r#ref: if album_id.is_empty() {
            Some(false)
        } else {
            None
        },
        id: album_id,
        name: album_name,
        cover_url: raw
            .get("albumPic")
            .and_then(Value::as_str)
            .and_then(cover_url),
    });
    let duration_ms = raw
        .get("duration")
        .and_then(Value::as_i64)
        .map(|s| s.max(0) * 1000);
    let mut data = serde_json::Map::new();
    if let Some(fs) = raw
        .get("freeSign")
        .or_else(|| raw.get("fsig"))
        .and_then(Value::as_str)
    {
        if !fs.is_empty() {
            data.insert("freeSign".into(), Value::String(fs.to_string()));
        }
    }
    if let Some(name) = raw.get("name").and_then(Value::as_str) {
        if !name.is_empty() && name != title {
            data.insert("originalName".into(), Value::String(name.to_string()));
        }
    }
    Ok(BodianSong {
        id,
        title,
        artists,
        album,
        duration_ms,
        cover_url: raw.get("pic").and_then(Value::as_str).and_then(cover_url),
        data,
    })
}

fn normalize_collection(
    raw: &Value,
    kind: &str,
    is_owned: Option<bool>,
    is_liked: Option<bool>,
) -> BodianCollection {
    let id = if kind == "album" {
        value_id(raw.get("albumId").unwrap_or(&Value::Null))
            .or_else(|| raw.get("id").and_then(value_id))
            .unwrap_or_default()
    } else {
        raw.get("id").and_then(value_id).unwrap_or_default()
    };
    let source_type = raw.get("sourceType").and_then(Value::as_i64);
    let default_source = if kind == "album" {
        6
    } else if is_owned == Some(true) {
        5
    } else {
        4
    };
    let source = source_type.unwrap_or(default_source);
    let mut data = serde_json::Map::new();
    data.insert("source".into(), Value::Number(source.into()));
    if let Some(priv_val) = raw.get("isPrivate").and_then(Value::as_i64) {
        data.insert("isPrivate".into(), Value::Number(priv_val.into()));
    }
    BodianCollection {
        id,
        kind: kind.to_string(),
        name: value_text(raw.get("name")),
        cover_url: raw.get("pic").and_then(Value::as_str).and_then(cover_url),
        description: raw
            .get("description")
            .or_else(|| raw.get("info"))
            .or_else(|| raw.get("desc"))
            .and_then(Value::as_str)
            .map(str::to_string),
        track_count: raw
            .get("musicCount")
            .or_else(|| raw.get("musicCnt"))
            .and_then(Value::as_i64),
        is_owned,
        is_liked,
        data,
    }
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
}

/// Default stable device id derived from a seed (for callers that have no
/// persisted id yet). 32 lowercase hex characters.
pub fn derive_device_id(seed: &str) -> String {
    md5_hex(seed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_query_matches_desktop_protocol() {
        let mut params = BTreeMap::new();
        params.insert("uid".to_string(), "-1".to_string());
        params.insert("token".to_string(), "".to_string());
        params.insert("timestamp".to_string(), "1700000000000".to_string());
        let sign = sign_query("/api/ucenter/login/qrCode", &params, "");
        assert_eq!(sign.len(), 32);
        assert!(sign.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn normalize_song_maps_core_fields() {
        let raw = json!({
            "id": 123456,
            "songName": "夜に駆ける",
            "name": "夜に駆ける",
            "artist": "YOASOBI",
            "artistId": 42,
            "album": "THE BOOK",
            "albumId": 77,
            "albumPic": "http://img.kuwo.cn/a.jpg",
            "duration": 260,
            "freeSign": "abc"
        });
        let song = normalize_song(&raw).expect("normalize");
        assert_eq!(song.id, "123456");
        assert_eq!(song.title, "夜に駆ける");
        assert_eq!(song.artists.len(), 1);
        assert_eq!(song.artists[0].name, "YOASOBI");
        assert_eq!(song.duration_ms, Some(260_000));
        assert!(song
            .album
            .as_ref()
            .unwrap()
            .cover_url
            .as_deref()
            .unwrap()
            .starts_with("https://"));
        assert_eq!(
            song.data.get("freeSign").and_then(Value::as_str),
            Some("abc")
        );
    }

    #[test]
    fn normalize_collection_sets_source_defaults() {
        let raw = json!({ "id": 9, "name": "我喜欢的音乐", "musicCount": 12 });
        let liked = normalize_collection(&raw, "playlist", Some(true), Some(true));
        assert_eq!(liked.data.get("source").and_then(Value::as_i64), Some(5));
        assert_eq!(liked.track_count, Some(12));
        assert_eq!(liked.is_liked, Some(true));
    }

    #[test]
    fn device_id_is_32_hex() {
        let id = derive_device_id("lyrion-device");
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn qr_url_embeds_encoded_key() {
        let content = BodianClient::qr_content_url("k+1/2");
        assert!(content.starts_with("https://bodian-oia.kuwo.cn/bodian/download.html?"));
        assert!(content.contains("id=k%2B1%2F2"));
        let image = BodianClient::login_qr_url("k+1/2");
        assert!(image.starts_with("data:image/svg+xml;base64,"));
    }

    #[test]
    fn decodes_bodian_lyrics() {
        let raw = "[kuwo:127]\n[ver:v1.0]\n[ti:晴天]\n[00:00.000]<1120,-1120>晴<2400,160>天<3680,1440> <4960,2720>-<6240,4000> <7520,5280>周<8800,6560>杰<10080,7840>伦\n";
        let lyric = decode_bodian_lyrics(raw);
        assert_eq!(
            lyric.main_text,
            "\n[ver:v1.0]\n[ti:晴天]\n[00:00.000]晴天 - 周杰伦\n"
        );
        let wbw = lyric.word_by_word_text.expect("word timing");
        assert!(wbw.contains("[00:00.000]<0,160>晴<160,160>天"));
        assert!(!wbw.contains("[kuwo:"));
    }

    #[test]
    fn bodian_lyrics_without_word_timing() {
        let lyric = decode_bodian_lyrics("[00:01.000]hello\n[00:02.000]world\n");
        assert_eq!(lyric.main_text, "[00:01.000]hello\n[00:02.000]world\n");
        assert!(lyric.word_by_word_text.is_none());
    }

    #[test]
    fn http_url_validation() {
        assert!(is_http_url("https://a.b/c"));
        assert!(is_http_url("http://a.b/c"));
        assert!(!is_http_url("ftp://a.b/c"));
        assert!(!is_http_url("javascript:alert(1)"));
    }
}
