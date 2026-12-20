//! Structured audio errors for the M2-B engine core.

use lyrion_core::{ApiError, ApiErrorCode};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioError {
    pub code: ApiErrorCode,
    pub message: String,
    pub retryable: bool,
}

impl AudioError {
    pub fn new(code: ApiErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            retryable: code.default_retryable(),
        }
    }

    pub fn source_not_found(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioSourceNotFound, message)
    }

    pub fn unsupported_format(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioUnsupportedFormat, message)
    }

    pub fn decode_failed(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioDecodeFailed, message)
    }

    pub fn seek_unsupported(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioSeekUnsupported, message)
    }

    pub fn device_unavailable(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioDeviceUnavailable, message)
    }

    pub fn stream_error(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioStreamError, message)
    }

    pub fn device_lost(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioDeviceLost, message)
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::Validation, message)
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ApiErrorCode::AudioInternal, message)
    }

    pub fn cancelled() -> Self {
        Self::new(ApiErrorCode::AudioCancelled, "Audio operation cancelled")
    }

    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    pub fn to_api_error(&self) -> ApiError {
        let mut err = ApiError::new(self.code, self.message.clone());
        err.retryable = self.retryable;
        err
    }
}

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AudioError {}
