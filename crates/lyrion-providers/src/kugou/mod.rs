//! KuGou (酷狗) online provider.
//!
//! Ported from the KuGouMusicApi reference protocol (`module/` + `util/` of
//! KuGouMusicApi v1.6.0). Rust is the single authority for the protocol:
//! signing (web/android/register MD5 salts), device identity (`mid` derived
//! from a stable GUID), QR login, account playlists, playlist tracks, search
//! and audio-URL resolution all live here behind the same `ApiResult` error
//! model as the Bodian provider.
//!
//! Session cookies (`token`, `userid`, `dfid`, `KUGOU_API_MID`, `vip_token`,
//! `KUGOU_API_GUID`) persist in the OS keyring, mirroring the reference
//! bridge's session handling.

use std::collections::BTreeMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aes::cipher::{block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use lyrion_core::{ApiError, ApiErrorCode, ApiResult};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use rsa::traits::RandomizedEncryptor as _;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

const WEB_SALT: &str = "NVPh5oo715z5DIWAeQlhMDsWXXQV4hwt";
const ANDROID_SALT: &str = "OIlwieks28dk2k092lksi2UIkp";
const SKEY_SALT: &str = "57ae12eb6890223e355ccfcb74edf70d";
/// RSA public key used by `register_dev` (standard app, from the reference).
const RSA_PUBLIC_KEY: &str =
    "MIGfMA0GCSqGSIb3DQEBAQUAA4GNADCBiQKBgQDIAG7QOELSYoIJvTFJhMpe1s/gbjDJX51HBNnEl5HXqTW6lQ7LC8jr9fWZTwusknp+sVGzwd40MwP6U5yDE27M/X1+UR4tvOGOqp94TJtQ1EPnWGWXngpeIW5GxoQGao1rmYWAu6oi1z9XkChrsUdC6DJE5E221wf/4WLFxwAtRQIDAQAB";

const APPID: u64 = 1005;
const SRCAPPID: u64 = 2919;
const CLIENTVER: u64 = 20489;
const LOGIN_APPID: u64 = 1001; // app-side login QR (`params.type === 'web'` uses 1014)
const USER_AGENT: &str = "Android15-1070-11083-46-0-DiscoveryDRADProtocol-wifi";
const KG_THASH: &str = "5d816a0";
const KG_RF: &str = "B9EDA08A64250DEFFBCADDEE00F8F25F";
const GATEWAY: &str = "https://gateway.kugou.com";
const LOGIN_BASE: &str = "https://login-user.kugou.com";
const QR_URL_TEMPLATE: &str = "https://h5.kugou.com/apps/loginQRCode/html/index.html?qrcode=";
const QR_TTL_SECS: u64 = 300;
const MAX_RESPONSE_BYTES: usize = 16 * 1024 * 1024;

fn md5_hex(text: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(text.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(32);
    for byte in digest.iter() {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Web signature: MD5(salt + sorted "key=value" pairs + salt).
fn signature_web_params(params: &BTreeMap<String, String>) -> String {
    let params_string: String = params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("");
    md5_hex(&format!("{WEB_SALT}{params_string}{WEB_SALT}"))
}

/// Android signature: MD5(salt + sorted "key=value" pairs + body + salt).
/// Object values must already be serialized as JSON strings by the caller.
fn signature_android_params(params: &BTreeMap<String, String>, body: &str) -> String {
    let params_string: String = params
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("");
    md5_hex(&format!(
        "{ANDROID_SALT}{params_string}{body}{ANDROID_SALT}"
    ))
}

/// Device registration signature: MD5("1014" + sorted values + "1014").
#[cfg(test)]
fn signature_register_params(params: &BTreeMap<String, String>) -> String {
    let values: String = params.values().cloned().collect::<Vec<_>>().join("");
    md5_hex(&format!("1014{values}1014"))
}

/// Request key signature: MD5(hash + salt + appid + mid + userid).
fn sign_key(hash: &str, mid: &str, userid: &str) -> String {
    md5_hex(&format!("{hash}{SKEY_SALT}{APPID}{mid}{userid}"))
}

/// Device MID: decimal representation of the MD5 hex digest interpreted as a
/// hex number (`calculateMid` in the reference).
fn calculate_mid(guid: &str) -> String {
    let digest = md5_hex(guid);
    let mut value = BigUint::from(0u32);
    let radix = BigUint::from(16u32);
    for (i, ch) in digest.chars().enumerate() {
        let digit = ch.to_digit(16).unwrap_or(0);
        let power = radix.pow((digest.len() - 1 - i) as u32);
        value += BigUint::from(digit) * power;
    }
    value.to_string()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn random_string_upper(len: usize) -> String {
    // Deterministic-ish entropy source; uniqueness matters more than secrecy.
    let mut seed = md5_hex(&format!(
        "kugou-rand-{}-{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        std::process::id()
    ));
    const POOL: &[u8] = b"1234567890ABCDEFGHIJKLMNOPQRSTUVWXYZ";
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let bytes = seed.as_bytes();
        let idx = (bytes[0] as usize * 7 + bytes[1] as usize * 3) % POOL.len();
        out.push(POOL[idx] as char);
        // Rehash a byte to advance the pseudo-random stream.
        let first = seed.remove(0) as usize;
        seed = md5_hex(&format!("{seed}{first}"));
    }
    out
}

/// PKCS7-padded AES-128-CBC encryption (raw ciphertext bytes).
fn aes_encrypt(plaintext: &[u8], key: &str, iv: &str) -> Vec<u8> {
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

fn aes_decrypt(ciphertext: &[u8], key: &str, iv: &str) -> ApiResult<Vec<u8>> {
    let key_bytes: [u8; 16] = key
        .as_bytes()
        .try_into()
        .map_err(|_| ApiError::internal("aes key must be 16 bytes"))?;
    let iv_bytes: [u8; 16] = iv
        .as_bytes()
        .try_into()
        .map_err(|_| ApiError::internal("aes iv must be 16 bytes"))?;
    let mut buf = ciphertext.to_vec();
    let pt = Aes128CbcDec::new(&key_bytes.into(), &iv_bytes.into())
        .decrypt_padded::<Pkcs7>(&mut buf)
        .map_err(|e| ApiError::new(ApiErrorCode::ProviderNetwork, format!("aes decrypt: {e}")))?;
    Ok(pt.to_vec())
}

/// PKCS7-padded AES-128-CBC encryption -> base64.
fn aes_encrypt_base64(plaintext: &[u8], key: &str, iv: &str) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(aes_encrypt(plaintext, key, iv))
}

/// PKCS7-padded AES-128-CBC decryption from base64 -> UTF-8 text.
#[cfg(test)]
fn aes_decrypt_base64(ciphertext_b64: &[u8], key: &str, iv: &str) -> ApiResult<String> {
    use base64::Engine as _;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(ciphertext_b64)
        .map_err(|e| ApiError::new(ApiErrorCode::ProviderNetwork, format!("aes b64: {e}")))?;
    let pt = aes_decrypt(&raw, key, iv)?;
    String::from_utf8(pt)
        .map_err(|e| ApiError::new(ApiErrorCode::ProviderNetwork, format!("utf8: {e}")))
}

/// RSAES-PKCS1-v1_5 encrypt with the register_dev public key; returns hex.
fn rsa_encrypt_pkcs1(plaintext: &[u8]) -> ApiResult<String> {
    use base64::Engine as _;
    use rsa::pkcs8::DecodePublicKey;
    let der = base64::engine::general_purpose::STANDARD
        .decode(RSA_PUBLIC_KEY)
        .map_err(|e| ApiError::internal(format!("rsa key decode: {e}")))?;
    let key = rsa::RsaPublicKey::from_public_key_der(&der)
        .map_err(|e| ApiError::internal(format!("rsa key parse: {e}")))?;
    let enc_key = rsa::pkcs1v15::EncryptingKey::new(key);
    let mut rng = rsa::rand_core::OsRng;
    let encrypted = enc_key
        .encrypt_with_rng(&mut rng, plaintext)
        .map_err(|e| ApiError::internal(format!("rsa encrypt: {e}")))?;
    let mut out = String::with_capacity(encrypted.len() * 2);
    for byte in encrypted.iter() {
        out.push_str(&format!("{byte:02x}"));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// DTOs (mirror the Bodian shapes so the frontend adapter layer stays uniform)
// ---------------------------------------------------------------------------

/// Result of `login_qr_check`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouLoginState {
    /// `waiting` | `scanned` | `confirmed` | `expired`
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Account snapshot persisted in the OS keyring.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouSession {
    pub userid: String,
    pub nickname: String,
    #[serde(default)]
    pub avatar_url: String,
    pub token: String,
    /// Device fingerprint id from `register_dev`.
    pub dfid: String,
    /// Device GUID used to derive `mid`.
    pub guid: String,
}

/// Public user DTO.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouUser {
    pub id: String,
    pub nickname: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avatar_url: Option<String>,
}

/// Source song DTO (mirrors `FoliumSourceSong`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouSong {
    /// `album_audio_id` (the canonical media id used in track ids).
    pub id: String,
    /// Song file hash needed for audio URL resolution.
    pub hash: String,
    pub title: String,
    pub artists: Vec<KugouNamedRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album: Option<KugouAlbumRef>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub data: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouNamedRef {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouAlbumRef {
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouCollection {
    pub id: String,
    /// `playlist` (KuGou only exposes playlists at the account level).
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
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub data: serde_json::Map<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouPage<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<i64>,
    pub has_more: bool,
    pub next_offset: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouAudioSource {
    pub url: String,
    pub quality: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preview: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KugouLyric {
    /// `krc` (word-timed, encrypted payload decoded) or `lrc` (plain lines).
    pub format: String,
    pub text: String,
}

#[derive(Debug, Clone)]
struct QrSession {
    key: String,
    expires_at: std::time::Instant,
}

/// Rust-side KuGou client.
///
/// Holds device identity (`guid` + derived `mid`) and pending QR sessions; the
/// account session (cookies) lives in the OS keyring.
pub struct KugouClient {
    guid: String,
    mid: String,
    http: reqwest::blocking::Client,
    qr_sessions: Vec<QrSession>,
    session: Option<KugouSession>,
}

impl KugouClient {
    /// Create a client. `guid` is the persisted device identity (UUID-ish
    /// string); `mid` is derived from it deterministically.
    pub fn new(guid: String) -> ApiResult<Self> {
        let cleaned: String = guid
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
            .collect();
        if cleaned.len() < 8 {
            return Err(ApiError::validation(
                "kugou guid must be at least 8 characters",
            ));
        }
        let http = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .map_err(|e| {
                ApiError::new(ApiErrorCode::ProviderNetwork, format!("http client: {e}"))
            })?;
        Ok(Self {
            mid: calculate_mid(&cleaned),
            guid: cleaned,
            http,
            qr_sessions: Vec::new(),
            session: None,
        })
    }

    fn keyring_entry() -> ApiResult<keyring::Entry> {
        keyring::Entry::new("com.sorenlorn.lyrion.kugou", "session").map_err(|e| {
            ApiError::new(
                ApiErrorCode::KeyringUnavailable,
                format!("keyring entry unavailable: {e}"),
            )
        })
    }

    fn load_persisted_session(&self) -> Option<KugouSession> {
        let entry = Self::keyring_entry().ok()?;
        let raw = entry.get_password().ok()?;
        serde_json::from_str(&raw).ok()
    }

    fn persist_session(&self, session: &KugouSession) -> ApiResult<()> {
        let entry = Self::keyring_entry()?;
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
        if let Ok(entry) = Self::keyring_entry() {
            let _ = entry.delete_credential();
        }
    }

    fn current_session(&self) -> Option<KugouSession> {
        self.session
            .clone()
            .or_else(|| self.load_persisted_session())
    }

    fn require_session(&self) -> ApiResult<KugouSession> {
        self.current_session().ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderAuthFailed,
                "KuGou sign-in is required",
            )
        })
    }

    /// Merge the default protocol params (dfid/mid/uuid/appid/clientver/
    /// clienttime/token/userid) with the call's own params.
    fn default_params(&self, session: Option<&KugouSession>) -> BTreeMap<String, String> {
        let mut params = BTreeMap::new();
        params.insert(
            "dfid".into(),
            self.dfid_of(session).unwrap_or_else(|| "-".into()),
        );
        params.insert("mid".into(), self.mid.clone());
        params.insert("uuid".into(), "-".into());
        params.insert("appid".into(), APPID.to_string());
        params.insert("clientver".into(), CLIENTVER.to_string());
        params.insert("clienttime".into(), now_secs().to_string());
        if let Some(s) = session {
            if !s.token.is_empty() {
                params.insert("token".into(), s.token.clone());
            }
            if !s.userid.is_empty() && s.userid != "0" {
                params.insert("userid".into(), s.userid.clone());
            }
        }
        params
    }

    fn dfid_of(&self, session: Option<&KugouSession>) -> Option<String> {
        session.map(|s| s.dfid.clone()).filter(|d| !d.is_empty())
    }

    fn base_headers(&self, session: Option<&KugouSession>) -> Vec<(&'static str, String)> {
        let mut headers = vec![
            ("User-Agent", USER_AGENT.to_string()),
            ("kg-rc", "1".to_string()),
            ("kg-thash", KG_THASH.to_string()),
            ("kg-rec", "1".to_string()),
            ("kg-rf", KG_RF.to_string()),
            ("mid", self.mid.clone()),
            ("clienttime", now_secs().to_string()),
        ];
        if let Some(dfid) = self.dfid_of(session) {
            headers.push(("dfid", dfid));
        }
        headers
    }

    /// Send one signed protocol call. `base` selects the gateway origin,
    /// `router` is the optional `x-router` override, `body` is the JSON body
    /// for POST calls (its JSON text participates in the android signature).
    #[allow(clippy::too_many_arguments)]
    fn call(
        &self,
        base: &str,
        path: &str,
        router: Option<&str>,
        extra_params: &[(String, String)],
        body: Option<&Value>,
        session: Option<&KugouSession>,
        encrypt: Encrypt,
    ) -> ApiResult<(Value, Vec<(String, String)>)> {
        if !path.starts_with('/') || path.contains("..") {
            return Err(ApiError::validation("invalid kugou path"));
        }
        let mut params = self.default_params(session);
        for (k, v) in extra_params {
            params.insert(k.clone(), v.clone());
        }
        let body_text = match body {
            Some(v) => serde_json::to_string(v)
                .map_err(|e| ApiError::validation(format!("body encode: {e}")))?,
            None => String::new(),
        };
        match encrypt {
            Encrypt::Web => {
                params.insert("signature".into(), signature_web_params(&params));
            }
            Encrypt::Android => {
                params.insert(
                    "signature".into(),
                    signature_android_params(&params, &body_text),
                );
            }
        }
        let mut url = format!("{base}{path}");
        let qs = params
            .iter()
            .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
            .collect::<Vec<_>>()
            .join("&");
        url.push('?');
        url.push_str(&qs);

        let mut request = self.http.get(&url);
        for (k, v) in self.base_headers(session) {
            request = request.header(k, v);
        }
        if let Some(r) = router {
            request = request.header("x-router", r);
        }
        if let Some(s) = session {
            request = request.header(
                "Cookie",
                format!(
                    "token={}; userid={}; dfid={}; KUGOU_API_MID={}; KUGOU_API_GUID={}",
                    s.token, s.userid, s.dfid, self.mid, self.guid
                ),
            );
        }
        if !body_text.is_empty() {
            request = request
                .header("Content-Type", "application/json")
                .body(body_text);
        }
        let response = request.send().map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("kugou request: {e}"))
        })?;
        let status = response.status();
        let set_cookies: Vec<String> = response
            .headers()
            .get_all("set-cookie")
            .iter()
            .filter_map(|v| v.to_str().ok().map(str::to_string))
            .collect();
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou HTTP {}", status.as_u16()),
            ));
        }
        let text = response.text().map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("kugou body: {e}"))
        })?;
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "kugou response exceeded size limit",
            ));
        }
        let root: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("kugou json: {e}"))
        })?;
        let mut cookies = Vec::new();
        for raw in set_cookies {
            // Strip attribute parts (Domain/path/expires/HttpOnly), keep k=v.
            let first = raw.split(';').next().unwrap_or("").trim();
            if let Some((k, v)) = first.split_once('=') {
                if !k.is_empty() {
                    cookies.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
        }
        Ok((root, cookies))
    }

    /// Device registration (`register_dev`): obtains the `dfid` fingerprint.
    /// Uses the AES+RSA envelope from the reference; failures degrade to an
    /// anonymous `-` dfid (most catalog endpoints still work).
    pub fn register_dev(&self) -> ApiResult<String> {
        let session = self.current_session();
        let data_map = json!({
            "availableRamSize": 4983533568i64,
            "availableRomSize": 48114719i64,
            "availableSDSize": 48114717i64,
            "basebandVer": "",
            "batteryLevel": 100,
            "batteryStatus": 3,
            "brand": "Redmi",
            "buildSerial": "unknown",
            "device": "marble",
            "imei": self.guid,
            "imsi": "",
            "manufacturer": "Xiaomi",
            "uuid": self.guid,
            "accelerometer": false,
            "accelerometerValue": "",
            "gravity": false,
            "gravityValue": "",
            "gyroscope": false,
            "gyroscopeValue": "",
            "light": false,
            "lightValue": "",
            "magnetic": false,
            "magneticValue": "",
            "orientation": false,
            "orientationValue": "",
            "pressure": false,
            "pressureValue": "",
            "step_counter": false,
            "step_counterValue": "",
            "temperature": false,
            "temperatureValue": "",
        });
        let plaintext = serde_json::to_string(&data_map)
            .map_err(|e| ApiError::validation(format!("register body: {e}")))?;
        // playlistAesEncrypt: key = md5(random)[0..16], iv = md5(random)[16..32].
        let random = random_string_upper(6).to_lowercase();
        let md5_random = md5_hex(&random);
        let (aes_key, aes_iv) = (md5_random[..16].to_string(), md5_random[16..32].to_string());
        let body_b64 = aes_encrypt_base64(plaintext.as_bytes(), &aes_key, &aes_iv);
        let envelope = json!({
            "aes": random,
            "uid": session.as_ref().map(|s| s.userid.clone()).unwrap_or_else(|| "0".into()),
            "token": session.as_ref().map(|s| s.token.clone()).unwrap_or_default(),
        });
        let envelope_text = serde_json::to_string(&envelope)
            .map_err(|e| ApiError::validation(format!("register envelope: {e}")))?;
        let p = rsa_encrypt_pkcs1(envelope_text.as_bytes())?;
        let mut params = self.default_params(session.as_ref());
        params.insert("part".into(), "1".into());
        params.insert("platid".into(), "1".into());
        params.insert("p".into(), p);
        params.insert(
            "signature".into(),
            signature_android_params(&params, &body_b64),
        );
        let url = format!(
            "https://userservice.kugou.com/risk/v2/r_register_dev?{}",
            qs(&params)
        );
        let mut request = self.http.post(&url).header("User-Agent", USER_AGENT);
        for (k, v) in self.base_headers(session.as_ref()) {
            request = request.header(k, v);
        }
        if let Some(ref s) = session {
            request = request.header(
                "Cookie",
                format!(
                    "token={}; userid={}; dfid={}; KUGOU_API_MID={}; KUGOU_API_GUID={}",
                    s.token, s.userid, s.dfid, self.mid, self.guid
                ),
            );
        }
        let response = request.body(body_b64).send().map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("register_dev: {e}"))
        })?;
        let bytes = response.bytes().map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("register body: {e}"))
        })?;
        let raw = aes_decrypt(&bytes, &aes_key, &aes_iv)?;
        let text = String::from_utf8(raw)
            .map_err(|e| ApiError::new(ApiErrorCode::ProviderNetwork, format!("utf8: {e}")))?;
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let dfid = body
            .pointer("/data/dfid")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        dfid.ok_or_else(|| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "kugou register_dev returned no dfid",
            )
        })
    }

    // ---------------- auth ----------------

    /// Start a QR login: returns the QR key.
    pub fn login_qr_key(&mut self) -> ApiResult<String> {
        self.qr_sessions
            .retain(|s| s.expires_at > std::time::Instant::now());
        if self.qr_sessions.len() >= 5 {
            return Err(ApiError::new(
                ApiErrorCode::ProviderRateLimited,
                "too many pending kugou logins",
            ));
        }
        let params = vec![
            ("appid".to_string(), LOGIN_APPID.to_string()),
            ("type".to_string(), "1".to_string()),
            ("plat".to_string(), "4".to_string()),
            (
                "qrcode_txt".to_string(),
                format!("https://h5.kugou.com/apps/loginQRCode/html/index.html?appid={APPID}&"),
            ),
            ("srcappid".to_string(), SRCAPPID.to_string()),
        ];
        let (root, _) = self.call(
            LOGIN_BASE,
            "/v2/qrcode",
            None,
            &params,
            None,
            None,
            Encrypt::Web,
        )?;
        let key = root
            .pointer("/data/qrcode")
            .or_else(|| root.pointer("/data/key"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| ApiError::new(ApiErrorCode::ProviderNetwork, "kugou QR key is missing"))?
            .to_string();
        self.qr_sessions.push(QrSession {
            key: key.clone(),
            expires_at: std::time::Instant::now() + Duration::from_secs(QR_TTL_SECS),
        });
        Ok(key)
    }

    /// The QR content URL encoded in the QR image (what the phone scans).
    fn qr_content_url(key: &str) -> String {
        format!("{QR_URL_TEMPLATE}{}", urlencode(key))
    }

    /// Build the scannable QR image data URL for `key`.
    pub fn login_qr_url(key: &str) -> String {
        let content = Self::qr_content_url(key);
        crate::qr::qr_svg_data_url(&content).unwrap_or(content)
    }

    fn current_qr(&mut self, key: &str) -> Option<QrSession> {
        let now = std::time::Instant::now();
        self.qr_sessions.retain(|s| s.expires_at > now);
        self.qr_sessions.iter().find(|s| s.key == key).cloned()
    }

    /// Poll the QR login state. On `confirmed`, the returned cookies
    /// (`token`, `userid`) are persisted to the keyring.
    pub fn login_qr_check(&mut self, key: &str) -> ApiResult<KugouLoginState> {
        let Some(_qr) = self.current_qr(key) else {
            return Ok(KugouLoginState {
                state: "expired".into(),
                message: None,
            });
        };
        let params = vec![
            ("plat".to_string(), "4".to_string()),
            ("appid".to_string(), APPID.to_string()),
            ("srcappid".to_string(), SRCAPPID.to_string()),
            ("qrcode".to_string(), key.to_string()),
        ];
        let (root, cookies) = self.call(
            LOGIN_BASE,
            "/v2/get_userinfo_qrcode",
            None,
            &params,
            None,
            None,
            Encrypt::Web,
        )?;
        let status = root
            .pointer("/data/status")
            .and_then(Value::as_i64)
            .unwrap_or(-1);
        match status {
            // 0 expired, 1 waiting scan, 2 pending confirm, 4 authorized.
            0 => {
                self.qr_sessions.retain(|s| s.key != key);
                Ok(KugouLoginState {
                    state: "expired".into(),
                    message: None,
                })
            }
            1 => Ok(KugouLoginState {
                state: "waiting".into(),
                message: None,
            }),
            2 => Ok(KugouLoginState {
                state: "scanned".into(),
                message: None,
            }),
            4 => {
                let token = root
                    .pointer("/data/token")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let userid = root
                    .pointer("/data/userid")
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    })
                    .unwrap_or_default();
                if token.is_empty() || userid.is_empty() {
                    return Err(ApiError::new(
                        ApiErrorCode::ProviderNetwork,
                        "kugou login identity missing",
                    ));
                }
                // Merge any supplementary cookies (nickname/avatar if present).
                let mut nickname = String::new();
                let mut avatar_url = String::new();
                if let Some(n) = root.pointer("/data/nickname").and_then(Value::as_str) {
                    nickname = n.to_string();
                }
                if let Some(a) = root
                    .pointer("/data/avatar")
                    .or_else(|| root.pointer("/data/headimg"))
                    .and_then(Value::as_str)
                {
                    avatar_url = a.to_string();
                }
                for (k, v) in &cookies {
                    match k.as_str() {
                        "nickname" if nickname.is_empty() => nickname = v.clone(),
                        "avatar" | "headimg" if avatar_url.is_empty() => avatar_url = v.clone(),
                        _ => {}
                    }
                }
                let dfid = self.register_dev().unwrap_or_default();
                let session = KugouSession {
                    userid,
                    nickname,
                    avatar_url,
                    token,
                    dfid,
                    guid: self.guid.clone(),
                };
                self.session = Some(session.clone());
                self.qr_sessions.clear();
                // Best-effort persistence; a missing keyring must not lose this run's login.
                let _ = self.persist_session(&session);
                Ok(KugouLoginState {
                    state: "confirmed".into(),
                    message: None,
                })
            }
            _ => Ok(KugouLoginState {
                state: "waiting".into(),
                message: None,
            }),
        }
    }

    /// Cancel a pending QR login.
    pub fn login_qr_cancel(&mut self, key: &str) {
        self.qr_sessions.retain(|s| s.key != key);
    }

    /// Current logged-in user, or `None`.
    pub fn login_status(&self) -> Option<KugouUser> {
        self.current_session().map(|s| KugouUser {
            id: s.userid,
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
        self.delete_persisted_session();
    }

    // ---------------- library / catalog ----------------

    /// Account playlists (owned + collected).
    pub fn user_playlists(&self, limit: i64, offset: i64) -> ApiResult<KugouPage<KugouCollection>> {
        let session = self.require_session()?;
        let page = offset / limit + 1;
        let body = json!({
            "userid": session.userid,
            "token": session.token,
            "total_ver": 979,
            "type": 2,
            "page": page,
            "pagesize": limit,
        });
        let extra = vec![
            ("plat".to_string(), "1".to_string()),
            ("userid".to_string(), session.userid.clone()),
            ("token".to_string(), session.token.clone()),
        ];
        let (root, _) = self.call(
            GATEWAY,
            "/v7/get_all_list",
            Some("cloudlist.service.kugou.com"),
            &extra,
            Some(&body),
            Some(&session),
            Encrypt::Android,
        )?;
        let lists = root
            .pointer("/data/lists")
            .or_else(|| root.pointer("/data/info"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = root
            .pointer("/data/count")
            .or_else(|| root.pointer("/data/total"))
            .and_then(Value::as_i64);
        let items: Vec<KugouCollection> = lists.iter().filter_map(normalize_collection).collect();
        let raw_len = lists.len() as i64;
        let page_end = page * limit;
        let has_more = raw_len > 0
            && if let Some(t) = total {
                page_end < t
            } else {
                raw_len == limit
            };
        Ok(KugouPage {
            items,
            total,
            has_more,
            next_offset: if has_more { page_end } else { offset + raw_len },
        })
    }

    /// Playlist tracks by global collection id.
    pub fn playlist_tracks(
        &self,
        id: &str,
        limit: i64,
        offset: i64,
    ) -> ApiResult<KugouPage<KugouSong>> {
        let session = self.current_session();
        let page = offset / limit + 1;
        let extra = vec![
            ("area_code".to_string(), "1".to_string()),
            ("begin_idx".to_string(), ((page - 1) * limit).to_string()),
            ("plat".to_string(), "1".to_string()),
            ("type".to_string(), "1".to_string()),
            ("mode".to_string(), "1".to_string()),
            ("personal_switch".to_string(), "1".to_string()),
            (
                "extend_fields".to_string(),
                "abtags,hot_cmt,popularization".to_string(),
            ),
            ("pagesize".to_string(), limit.to_string()),
            ("global_collection_id".to_string(), id.to_string()),
        ];
        let (root, _) = self.call(
            GATEWAY,
            "/pubsongs/v2/get_other_list_file_nofilt",
            None,
            &extra,
            None,
            session.as_ref(),
            Encrypt::Android,
        )?;
        let raw = root
            .pointer("/data/list")
            .or_else(|| root.pointer("/data/musics"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = root
            .pointer("/data/total")
            .or_else(|| root.pointer("/data/count"))
            .and_then(Value::as_i64);
        let items: Vec<KugouSong> = raw.iter().filter_map(|r| normalize_song(r).ok()).collect();
        let raw_len = raw.len() as i64;
        let page_end = page * limit;
        let has_more = raw_len > 0
            && if let Some(t) = total {
                page_end < t
            } else {
                raw_len == limit
            };
        Ok(KugouPage {
            items,
            total,
            has_more,
            next_offset: if has_more { page_end } else { offset + raw_len },
        })
    }

    /// Search songs by keyword.
    pub fn search(&self, query: &str, limit: i64, offset: i64) -> ApiResult<KugouPage<KugouSong>> {
        let session = self.current_session();
        let page = offset / limit + 1;
        let extra = vec![
            ("albumhide".to_string(), "0".to_string()),
            ("iscorrection".to_string(), "1".to_string()),
            ("keyword".to_string(), query.to_string()),
            ("nocollect".to_string(), "0".to_string()),
            ("page".to_string(), page.to_string()),
            ("pagesize".to_string(), limit.to_string()),
            ("platform".to_string(), "AndroidFilter".to_string()),
        ];
        let (root, _) = self.call(
            GATEWAY,
            "/v3/search/song",
            Some("complexsearch.kugou.com"),
            &extra,
            None,
            session.as_ref(),
            Encrypt::Android,
        )?;
        let raw = root
            .pointer("/data/lists")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let total = root.pointer("/data/total").and_then(Value::as_i64);
        let items: Vec<KugouSong> = raw.iter().filter_map(|r| normalize_song(r).ok()).collect();
        let raw_len = raw.len() as i64;
        let page_end = page * limit;
        let has_more = raw_len > 0
            && if let Some(t) = total {
                page_end < t
            } else {
                raw_len == limit
            };
        Ok(KugouPage {
            items,
            total,
            has_more,
            next_offset: if has_more { page_end } else { offset + raw_len },
        })
    }

    /// Song detail by `album_audio_id` (searches the catalog as the reference
    /// does not expose a single-song endpoint without a hash).
    pub fn song_detail(&self, id: &str) -> ApiResult<KugouSong> {
        let session = self.current_session();
        let extra = vec![
            ("albumhide".to_string(), "0".to_string()),
            ("iscorrection".to_string(), "1".to_string()),
            ("keyword".to_string(), format!("album_audio_id:{id}")),
            ("nocollect".to_string(), "0".to_string()),
            ("page".to_string(), "1".to_string()),
            ("pagesize".to_string(), "5".to_string()),
            ("platform".to_string(), "AndroidFilter".to_string()),
        ];
        let (root, _) = self.call(
            GATEWAY,
            "/v3/search/song",
            Some("complexsearch.kugou.com"),
            &extra,
            None,
            session.as_ref(),
            Encrypt::Android,
        )?;
        let lists = root
            .pointer("/data/lists")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let raw = lists
            .iter()
            .find(|r| {
                r.get("album_audio_id")
                    .map(|v| *v == id || v.as_i64().map(|n| n.to_string()) == Some(id.to_string()))
                    .unwrap_or(false)
                    || r.get("audio_id").and_then(Value::as_str) == Some(id)
            })
            .or_else(|| lists.first())
            .ok_or_else(|| ApiError::new(ApiErrorCode::ProviderNetwork, "kugou song not found"))?;
        normalize_song(raw)
    }

    /// Resolve the playable audio URL for a song (hash + album_audio_id).
    pub fn audio_source(
        &self,
        hash: &str,
        album_audio_id: &str,
        quality: &str,
    ) -> ApiResult<KugouAudioSource> {
        let session = self.current_session();
        let quality = match quality {
            "lossless" | "hires" => "flac",
            "standard" => "128",
            _ => "320",
        };
        let mut params = self.default_params(session.as_ref());
        params.insert("dfid".into(), random_string_upper(24));
        params.insert("album_id".into(), "0".into());
        params.insert("area_code".into(), "1".into());
        params.insert("hash".into(), hash.to_lowercase());
        params.insert("ssa_flag".into(), "is_fromtrack".into());
        params.insert("version".into(), "11430".into());
        params.insert("page_id".into(), "151369488".into());
        params.insert("quality".into(), quality.to_string());
        params.insert(
            "album_audio_id".into(),
            album_audio_id.parse::<u64>().unwrap_or(0).to_string(),
        );
        params.insert("behavior".into(), "play".into());
        params.insert("pid".into(), "2".into());
        params.insert("cmd".into(), "26".into());
        params.insert("pidversion".into(), "3001".into());
        params.insert("IsFreePart".into(), "0".into());
        params.insert("ppage_id".into(), "463467626,350369493,788954147".into());
        params.insert("cdnBackup".into(), "1".into());
        params.insert("module".into(), String::new());
        params.insert("clientver".into(), "11430".into());
        let userid = session
            .as_ref()
            .map(|s| s.userid.clone())
            .unwrap_or_else(|| "0".into());
        params.insert("key".into(), sign_key(&params["hash"], &self.mid, &userid));
        params.insert("signature".into(), signature_android_params(&params, ""));
        let url = format!("{GATEWAY}/v5/url?{}", qs(&params));
        let mut request = self.http.get(&url);
        for (k, v) in self.base_headers(session.as_ref()) {
            request = request.header(k, v);
        }
        request = request.header("x-router", "trackercdn.kugou.com");
        if let Some(ref s) = session {
            request = request.header(
                "Cookie",
                format!(
                    "token={}; userid={}; dfid={}; KUGOU_API_MID={}; KUGOU_API_GUID={}",
                    s.token, s.userid, s.dfid, self.mid, self.guid
                ),
            );
        }
        let response = request.send().map_err(|e| {
            ApiError::new(ApiErrorCode::ProviderNetwork, format!("kugou audio: {e}"))
        })?;
        if !response.status().is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou audio HTTP {}", response.status().as_u16()),
            ));
        }
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou audio body: {e}"),
            )
        })?;
        let root: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou audio json: {e}"),
            )
        })?;
        let status = root.get("status").and_then(Value::as_i64).unwrap_or(0);
        if status != 1 {
            let message = root
                .get("err_code")
                .map(|v| v.to_string())
                .unwrap_or_default();
            return Err(ApiError::new(
                if session.as_ref().is_some() {
                    ApiErrorCode::ProviderUnsupported
                } else {
                    ApiErrorCode::ProviderAuthFailed
                },
                if message.is_empty() {
                    "kugou audio unavailable".into()
                } else {
                    format!("kugou audio unavailable ({message})")
                },
            ));
        }
        let url = root
            .pointer("/data/0/url")
            .or_else(|| root.pointer("/data/url"))
            .and_then(Value::as_str)
            .filter(|s| is_http_url(s))
            .ok_or_else(|| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    "kugou returned an invalid audio URL",
                )
            })?;
        Ok(KugouAudioSource {
            url: url.to_string(),
            quality: quality.to_string(),
            preview: None,
        })
    }

    /// Fetch lyrics by file hash (`search_lyric` + `lyric` in KuGouMusicApi).
    /// `keyword` should be the song title (or `artist - title`); the
    /// upstream `/v1/search` endpoint answers 404 for an empty keyword.
    pub fn lyric(
        &self,
        hash: &str,
        album_audio_id: &str,
        duration_ms: i64,
        keyword: &str,
    ) -> ApiResult<KugouLyric> {
        let hash = hash.trim().to_ascii_uppercase();
        if hash.is_empty() || !hash.chars().all(|c| c.is_ascii_alphanumeric()) {
            return Err(ApiError::validation("kugou lyric hash is invalid"));
        }
        let mut search_params = BTreeMap::new();
        let album_id = album_audio_id.trim();
        search_params.insert(
            "album_audio_id".to_string(),
            if album_id.is_empty() {
                "0".to_string()
            } else {
                album_id.to_string()
            },
        );
        search_params.insert("appid".to_string(), APPID.to_string());
        search_params.insert("clientver".to_string(), CLIENTVER.to_string());
        search_params.insert("duration".to_string(), duration_ms.max(0).to_string());
        search_params.insert("hash".to_string(), hash);
        search_params.insert("keyword".to_string(), keyword.trim().to_string());
        search_params.insert("lrctxt".to_string(), "1".to_string());
        search_params.insert("man".to_string(), "no".to_string());
        let search_signature = signature_android_params(&search_params, "");
        search_params.insert("signature".to_string(), search_signature);
        let search_url = format!("https://lyrics.kugou.com/v1/search?{}", qs(&search_params));
        let response = self
            .http
            .get(&search_url)
            .header("User-Agent", USER_AGENT)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("kugou lyric search: {e}"),
                )
            })?;
        let status = response.status();
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou lyric search body: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou lyric search HTTP {}", status.as_u16()),
            ));
        }
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "kugou lyric search exceeded size limit",
            ));
        }
        let search_json: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou lyric search json: {e}"),
            )
        })?;
        let candidate = search_json
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .ok_or_else(|| ApiError::new(ApiErrorCode::NotFound, "kugou lyric not found"))?;
        let candidate_id = value_text(candidate.get("id"));
        let access_key = value_text(candidate.get("accesskey"));
        if candidate_id.is_empty() || access_key.is_empty() {
            return Err(ApiError::new(
                ApiErrorCode::NotFound,
                "kugou lyric candidate is incomplete",
            ));
        }
        let mut download_params = BTreeMap::new();
        download_params.insert("ver".to_string(), "1".to_string());
        download_params.insert("client".to_string(), "android".to_string());
        download_params.insert("id".to_string(), candidate_id);
        download_params.insert("accesskey".to_string(), access_key);
        download_params.insert("fmt".to_string(), "krc".to_string());
        download_params.insert("charset".to_string(), "utf8".to_string());
        let download_signature = signature_android_params(&download_params, "");
        download_params.insert("signature".to_string(), download_signature);
        let download_url = format!("https://lyrics.kugou.com/download?{}", qs(&download_params));
        let response = self
            .http
            .get(&download_url)
            .header("User-Agent", USER_AGENT)
            .send()
            .map_err(|e| {
                ApiError::new(
                    ApiErrorCode::ProviderNetwork,
                    format!("kugou lyric download: {e}"),
                )
            })?;
        let status = response.status();
        let text = response.text().map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou lyric download body: {e}"),
            )
        })?;
        if !status.is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou lyric download HTTP {}", status.as_u16()),
            ));
        }
        if text.len() > MAX_RESPONSE_BYTES {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "kugou lyric download exceeded size limit",
            ));
        }
        let download_json: Value = serde_json::from_str(&text).map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou lyric download json: {e}"),
            )
        })?;
        let content = value_text(download_json.get("content"));
        if content.is_empty() {
            return Err(ApiError::new(
                ApiErrorCode::NotFound,
                "kugou lyric content is missing",
            ));
        }
        let content_type = download_json
            .get("contenttype")
            .and_then(value_i64)
            .unwrap_or(0);
        if content_type == 0 {
            let text = decode_krc(&content)?;
            if text.trim().is_empty() {
                return Err(ApiError::new(
                    ApiErrorCode::NotFound,
                    "kugou krc lyric is empty",
                ));
            }
            Ok(KugouLyric {
                format: "krc".to_string(),
                text,
            })
        } else {
            use base64::Engine as _;
            let raw = base64::engine::general_purpose::STANDARD
                .decode(&content)
                .map_err(|e| {
                    ApiError::new(
                        ApiErrorCode::ProviderNetwork,
                        format!("kugou lrc base64: {e}"),
                    )
                })?;
            let text = String::from_utf8_lossy(&raw).into_owned();
            if text.trim().is_empty() {
                return Err(ApiError::new(
                    ApiErrorCode::NotFound,
                    "kugou lrc lyric is empty",
                ));
            }
            Ok(KugouLyric {
                format: "lrc".to_string(),
                text,
            })
        }
    }

    /// Download an audio URL to `dest` (atomic write via a temporary file).
    /// Refuses non-http(s) URLs and caps the download at 512 MiB.
    pub fn download_audio(&self, url: &str, dest: &std::path::Path) -> ApiResult<u64> {
        if !is_http_url(url) {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                "kugou returned a non-http audio URL",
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
                    format!("kugou audio download: {e}"),
                )
            })?;
        if !response.status().is_success() {
            return Err(ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou audio HTTP {}", response.status().as_u16()),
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
                    "kugou audio download exceeded size limit",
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

    /// Metadata + audio for a track id of the form `online:kugou:<id>`.
    /// The media id encodes `albumAudioId|hash`; quality defaults to `320`.
    pub fn resolve_online_track(
        &self,
        media_id: &str,
        quality: &str,
        cache_dir: &std::path::Path,
    ) -> ApiResult<(KugouSong, std::path::PathBuf)> {
        let (album_audio_id, hash) = split_media_id(media_id)?;
        let song = self.song_detail(&album_audio_id)?;
        let hash = if hash.is_empty() {
            song.hash.clone()
        } else {
            hash
        };
        let audio = self.audio_source(&hash, &album_audio_id, quality)?;
        let ext = if audio.quality == "flac" {
            "flac"
        } else {
            "mp3"
        };
        let dest = cache_dir.join(format!("kugou-{album_audio_id}.{ext}"));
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encrypt {
    Web,
    Android,
}

fn qs(params: &BTreeMap<String, String>) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", urlencode(k), urlencode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Media id format: `<albumAudioId>|<hash>` (hash may be empty).
pub fn split_media_id(media_id: &str) -> ApiResult<(String, String)> {
    let (id, hash) = media_id.split_once('|').unwrap_or((media_id, ""));
    if id.is_empty() {
        return Err(ApiError::validation(
            "kugou media id is missing the song id",
        ));
    }
    Ok((id.to_string(), hash.to_string()))
}

/// Combine the media id parts for a track id `online:kugou:<mediaId>`.
pub fn join_media_id(album_audio_id: &str, hash: &str) -> String {
    format!("{album_audio_id}|{hash}")
}

const KRC_XOR_KEY: [u8; 16] = [
    64, 71, 97, 119, 94, 50, 116, 71, 81, 54, 49, 45, 206, 210, 110, 105,
];

fn decode_krc(content_b64: &str) -> ApiResult<String> {
    use base64::Engine as _;
    use std::io::Read as _;
    let raw = base64::engine::general_purpose::STANDARD
        .decode(content_b64)
        .map_err(|e| {
            ApiError::new(
                ApiErrorCode::ProviderNetwork,
                format!("kugou krc base64: {e}"),
            )
        })?;
    if raw.len() <= 4 {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            "kugou krc payload is empty",
        ));
    }
    let mut bytes = raw[4..].to_vec();
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte ^= KRC_XOR_KEY[index % KRC_XOR_KEY.len()];
    }
    let mut decoder = flate2::read::ZlibDecoder::new(&bytes[..]);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).map_err(|e| {
        ApiError::new(
            ApiErrorCode::ProviderNetwork,
            format!("kugou krc inflate: {e}"),
        )
    })?;
    String::from_utf8(out).map_err(|e| {
        ApiError::new(
            ApiErrorCode::ProviderNetwork,
            format!("kugou krc utf8: {e}"),
        )
    })
}

fn is_http_url(value: &str) -> bool {
    value.starts_with("http://") || value.starts_with("https://")
}

fn urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{:02X}", byte)),
        }
    }
    out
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

/// Integer coercion that also accepts numeric strings (KuGou mixes both).
fn value_i64(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|f| f as i64),
        _ => None,
    }
}

fn value_id(value: &Value) -> Option<String> {
    match value {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) if n.is_i64() || n.is_u64() => Some(n.to_string()),
        _ => None,
    }
}

fn normalize_song(raw: &Value) -> ApiResult<KugouSong> {
    let album_audio_id = value_text(raw.get("album_audio_id"));
    let id = if album_audio_id.is_empty() {
        value_text(raw.get("audio_id"))
    } else {
        album_audio_id
    };
    if id.is_empty() {
        return Err(ApiError::new(
            ApiErrorCode::ProviderNetwork,
            "KuGou song has no album_audio_id",
        ));
    }
    let hash = value_text(raw.get("hash"));
    let title = {
        let from_ori = value_text(raw.get("ori_song_name"));
        if from_ori.is_empty() {
            value_text(raw.get("songname"))
        } else {
            from_ori
        }
    };
    let mut artists: Vec<KugouNamedRef> = Vec::new();
    if let Some(list) = raw.get("singers").and_then(Value::as_array) {
        for a in list {
            let name = value_text(a.get("name"));
            if name.is_empty() {
                continue;
            }
            let aid = value_text(a.get("id"));
            artists.push(KugouNamedRef { id: aid, name });
        }
    }
    if artists.is_empty() {
        let name = value_text(raw.get("author_name"));
        if !name.is_empty() {
            artists.push(KugouNamedRef {
                id: String::new(),
                name,
            });
        }
    }
    let album_id = value_text(raw.get("album_id"));
    let album_name = value_text(raw.get("albumname"));
    let cover_url = raw
        .get("cover")
        .or_else(|| raw.get("album_sizable_cover"))
        .or_else(|| raw.get("sizable_cover"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(|s| s.replace("{size}", "480"))
        .filter(|s| is_http_url(s) || s.starts_with("//"));
    // KuGou returns durations in milliseconds; a small value (<10s) is almost
    // always seconds from a legacy endpoint, so scale it up (same heuristic as
    // Folia's upstream KuGou provider).
    let duration_ms = raw
        .get("duration")
        .and_then(value_i64)
        .or_else(|| raw.get("timelength").and_then(value_i64))
        .map(|v| {
            let v = v.max(0);
            if v > 0 && v < 10_000 {
                v * 1000
            } else {
                v
            }
        });
    let mut data = serde_json::Map::new();
    data.insert("hash".into(), Value::String(hash.clone()));
    Ok(KugouSong {
        id,
        hash,
        title,
        artists,
        album: Some(KugouAlbumRef {
            id: album_id,
            name: album_name,
            cover_url: cover_url.clone(),
        }),
        duration_ms,
        cover_url,
        data,
    })
}

fn normalize_collection(raw: &Value) -> Option<KugouCollection> {
    let id = raw
        .get("global_collection_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| raw.get("id").and_then(value_id))?;
    let name = value_text(raw.get("name"));
    if name.is_empty() {
        return None;
    }
    let is_owned = raw
        .get("collect_type")
        .and_then(Value::as_i64)
        .map(|t| t == 1);
    Some(KugouCollection {
        id,
        kind: "playlist".to_string(),
        name,
        cover_url: raw
            .get("imgurl")
            .or_else(|| raw.get("img_url"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        description: None,
        track_count: raw
            .get("song_count")
            .or_else(|| raw.get("music_count"))
            .and_then(Value::as_i64),
        is_owned,
        data: serde_json::Map::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_signature_matches_reference() {
        let mut params = BTreeMap::new();
        params.insert("appid".to_string(), "1001".to_string());
        params.insert("plat".to_string(), "4".to_string());
        let sign = signature_web_params(&params);
        assert_eq!(sign.len(), 32);
        assert!(sign.chars().all(|c| c.is_ascii_hexdigit()));
        // Deterministic.
        assert_eq!(sign, signature_web_params(&params));
    }

    #[test]
    fn web_signature_matches_known_vector() {
        // Reference example: signatureWebParams({a: "1", b: "2"}) ==
        // md5("NVPh...a=1b=2NVPh...").
        let mut params = BTreeMap::new();
        params.insert("a".to_string(), "1".to_string());
        params.insert("b".to_string(), "2".to_string());
        let expected = md5_hex(&format!("{WEB_SALT}a=1b=2{WEB_SALT}"));
        assert_eq!(signature_web_params(&params), expected);
    }

    #[test]
    fn android_signature_includes_body() {
        let mut params = BTreeMap::new();
        params.insert("userid".to_string(), "42".to_string());
        let with_body = signature_android_params(&params, "{\"page\":1}");
        let without_body = signature_android_params(&params, "");
        assert_ne!(with_body, without_body);
        let expected = md5_hex(&format!(
            "{ANDROID_SALT}userid=42{{\"page\":1}}{ANDROID_SALT}"
        ));
        assert_eq!(with_body, expected);
    }

    #[test]
    fn register_signature_uses_values_only() {
        let mut params = BTreeMap::new();
        params.insert("zz".to_string(), "b".to_string());
        params.insert("aa".to_string(), "a".to_string());
        // Sorted values only: "a" + "b".
        assert_eq!(signature_register_params(&params), md5_hex("1014ab1014"));
    }

    #[test]
    fn calculate_mid_is_decimal_md5() {
        let mid = calculate_mid("550e8400-e29b-41d4-a716-446655440000");
        assert!(mid.chars().all(|c| c.is_ascii_digit()));
        assert!(mid.len() > 30);
        // Deterministic.
        assert_eq!(mid, calculate_mid("550e8400-e29b-41d4-a716-446655440000"));
    }

    #[test]
    fn sign_key_uses_standard_salt() {
        let key = sign_key("abc", "123", "456");
        assert_eq!(key, md5_hex(&format!("abc{SKEY_SALT}{APPID}123456")));
    }

    #[test]
    fn media_id_roundtrip() {
        let joined = join_media_id("123", "abc-hash");
        let (id, hash) = split_media_id(&joined).unwrap();
        assert_eq!(id, "123");
        assert_eq!(hash, "abc-hash");
        let (id2, hash2) = split_media_id("456").unwrap();
        assert_eq!(id2, "456");
        assert!(hash2.is_empty());
        assert!(split_media_id("").is_err());
    }

    #[test]
    fn normalize_song_maps_core_fields() {
        let raw = json!({
            "album_audio_id": 7778899,
            "hash": "HASH001",
            "ori_song_name": "光年之外",
            "singers": [{"id": 9, "name": "G.E.M."}],
            "album_id": 321,
            "albumname": "光年之外",
            "cover": "http://imge.kugou.com/stdmusic/{size}/abc.jpg",
            "duration": 240000
        });
        let song = normalize_song(&raw).expect("normalize");
        assert_eq!(song.id, "7778899");
        assert_eq!(song.hash, "HASH001");
        assert_eq!(song.title, "光年之外");
        assert_eq!(song.artists[0].name, "G.E.M.");
        assert_eq!(song.duration_ms, Some(240000));
        assert!(song.cover_url.as_deref().unwrap().contains("480"));
        assert_eq!(
            song.data.get("hash").and_then(Value::as_str),
            Some("HASH001")
        );
    }

    #[test]
    fn normalize_song_scales_second_durations_and_reads_string_timelength() {
        let seconds = json!({
            "album_audio_id": "1001",
            "hash": "H2",
            "songname": "Short",
            "duration": 210
        });
        let song = normalize_song(&seconds).expect("normalize seconds");
        assert_eq!(song.duration_ms, Some(210_000));

        let millis = json!({
            "album_audio_id": "1002",
            "hash": "H3",
            "songname": "Long",
            "timelength": "245000"
        });
        let song = normalize_song(&millis).expect("normalize millis string");
        assert_eq!(song.duration_ms, Some(245_000));
    }

    #[test]
    fn normalize_collection_prefers_global_id() {
        let raw = json!({
            "global_collection_id": "coll_123",
            "name": "我喜欢",
            "song_count": 42,
            "imgurl": "https://img.kugou.com/a.jpg"
        });
        let c = normalize_collection(&raw).expect("collection");
        assert_eq!(c.id, "coll_123");
        assert_eq!(c.track_count, Some(42));
        assert_eq!(c.cover_url.as_deref(), Some("https://img.kugou.com/a.jpg"));
    }

    #[test]
    fn qr_url_embeds_encoded_key() {
        let content = KugouClient::qr_content_url("k+1/2");
        assert!(
            content.starts_with("https://h5.kugou.com/apps/loginQRCode/html/index.html?qrcode=")
        );
        assert!(content.contains("k%2B1%2F2"));
        let image = KugouClient::login_qr_url("k+1/2");
        assert!(image.starts_with("data:image/svg+xml;base64,"));
    }

    #[test]
    fn decodes_kugou_krc_payload() {
        use base64::Engine as _;
        use std::io::Write as _;
        let plain = "[ti:测试]\n[1000,500]hello\n";
        let mut encoder =
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(plain.as_bytes()).unwrap();
        let compressed = encoder.finish().unwrap();
        let mut payload = b"krc1".to_vec();
        payload.extend_from_slice(&compressed);
        for (index, byte) in payload[4..].iter_mut().enumerate() {
            *byte ^= KRC_XOR_KEY[index % KRC_XOR_KEY.len()];
        }
        let encoded = base64::engine::general_purpose::STANDARD.encode(&payload);
        assert_eq!(decode_krc(&encoded).unwrap(), plain);
    }

    #[test]
    fn http_url_validation() {
        assert!(is_http_url("https://a.b/c"));
        assert!(is_http_url("http://a.b/c"));
        assert!(!is_http_url("ftp://a.b/c"));
        assert!(!is_http_url("javascript:alert(1)"));
    }

    #[test]
    fn aes_roundtrip() {
        let key = "0123456789abcdef";
        let iv = "abcdef9876543210";
        let encrypted = aes_encrypt("你好 kugou".as_bytes(), key, iv);
        let raw = aes_decrypt(&encrypted, key, iv).unwrap();
        assert_eq!(String::from_utf8(raw).unwrap(), "你好 kugou");
        let b64 = aes_encrypt_base64(b"hello", key, iv);
        assert_eq!(
            aes_decrypt_base64(b64.as_bytes(), key, iv).unwrap(),
            "hello"
        );
    }

    #[test]
    fn client_rejects_short_guid() {
        assert!(KugouClient::new("short".into()).is_err());
        assert!(KugouClient::new("abcdefgh-1234-5678".into()).is_ok());
    }
}
