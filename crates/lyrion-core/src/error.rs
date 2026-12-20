//! Structured error types shared by all Lyrion crates (contract §3).

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Stable API error codes from `TAURI_API_CONTRACT.md` §3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ApiErrorCode {
    Validation,
    NotFound,
    Conflict,
    DbError,
    IoError,
    KeyringUnavailable,
    ScanInProgress,
    ScanCancelled,
    ProviderNotConfigured,
    ProviderAuthFailed,
    ProviderNetwork,
    ProviderTimeout,
    ProviderUnsupported,
    ProviderRateLimited,
    ProviderPreviewOnly,
    ProviderRedirectBlocked,
    AudioSourceNotFound,
    AudioUnsupportedFormat,
    AudioDecodeFailed,
    AudioSeekUnsupported,
    AudioDeviceUnavailable,
    AudioDeviceLost,
    AudioStreamError,
    AudioUnderrun,
    AudioNetwork,
    AudioHttpError,
    AudioCancelled,
    AudioInternal,
    Cancelled,
    Internal,
}

impl ApiErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Validation => "VALIDATION",
            Self::NotFound => "NOT_FOUND",
            Self::Conflict => "CONFLICT",
            Self::DbError => "DB_ERROR",
            Self::IoError => "IO_ERROR",
            Self::KeyringUnavailable => "KEYRING_UNAVAILABLE",
            Self::ScanInProgress => "SCAN_IN_PROGRESS",
            Self::ScanCancelled => "SCAN_CANCELLED",
            Self::ProviderNotConfigured => "PROVIDER_NOT_CONFIGURED",
            Self::ProviderAuthFailed => "PROVIDER_AUTH_FAILED",
            Self::ProviderNetwork => "PROVIDER_NETWORK",
            Self::ProviderTimeout => "PROVIDER_TIMEOUT",
            Self::ProviderUnsupported => "PROVIDER_UNSUPPORTED",
            Self::ProviderRateLimited => "PROVIDER_RATE_LIMITED",
            Self::ProviderPreviewOnly => "PROVIDER_PREVIEW_ONLY",
            Self::ProviderRedirectBlocked => "PROVIDER_REDIRECT_BLOCKED",
            Self::AudioSourceNotFound => "AUDIO_SOURCE_NOT_FOUND",
            Self::AudioUnsupportedFormat => "AUDIO_UNSUPPORTED_FORMAT",
            Self::AudioDecodeFailed => "AUDIO_DECODE_FAILED",
            Self::AudioSeekUnsupported => "AUDIO_SEEK_UNSUPPORTED",
            Self::AudioDeviceUnavailable => "AUDIO_DEVICE_UNAVAILABLE",
            Self::AudioDeviceLost => "AUDIO_DEVICE_LOST",
            Self::AudioStreamError => "AUDIO_STREAM_ERROR",
            Self::AudioUnderrun => "AUDIO_UNDERRUN",
            Self::AudioNetwork => "AUDIO_NETWORK",
            Self::AudioHttpError => "AUDIO_HTTP_ERROR",
            Self::AudioCancelled => "AUDIO_CANCELLED",
            Self::AudioInternal => "AUDIO_INTERNAL",
            Self::Cancelled => "CANCELLED",
            Self::Internal => "INTERNAL",
        }
    }

    /// Whether retrying the same operation can be safe. This is a hint only;
    /// callers never auto-retry IPC commands (contract §3).
    pub const fn default_retryable(self) -> bool {
        matches!(
            self,
            Self::IoError
                | Self::ProviderNetwork
                | Self::ProviderTimeout
                | Self::ProviderRateLimited
                | Self::AudioDeviceUnavailable
                | Self::AudioDeviceLost
                | Self::AudioStreamError
                | Self::AudioUnderrun
                | Self::AudioNetwork
        )
    }
}

impl std::fmt::Display for ApiErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Serializable error returned by every Tauri command (contract §2/§3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiError {
    pub code: ApiErrorCode,
    pub message: String,
    pub retryable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Map<String, Value>>,
}

impl ApiError {
    pub fn new(code: ApiErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.default_retryable(),
            details: None,
        }
    }

    pub fn with_details(mut self, details: Map<String, Value>) -> Self {
        self.details = Some(details);
        self
    }

    pub fn validation(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::Validation, message)
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::NotFound, message)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::Conflict, message)
    }

    pub fn db_error(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::DbError, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::Internal, message)
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

pub type ApiResult<T> = Result<T, ApiError>;
