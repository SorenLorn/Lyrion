//! M2-A Windows audio output POC (CPAL / WASAPI shared mode).
//!
//! Scope is strictly output-only:
//! - enumerate output devices and supported configurations;
//! - open a stream with a requested or default configuration (or an explicit
//!   error when unsupported);
//! - render a deterministic test tone with bounded, allocation-free callback
//!   work (tone generation + sample conversion; no I/O, locks, logging or
//!   decoding in the callback);
//! - stop/pause/drop the stream and report counters/timings.
//!
//! This is NOT the final `AudioEngine`: there is no decoder, queue, seek/epoch
//! protocol, ring buffer or rubato resampling in M2-A. No Symphonia or Opus
//! code is involved.

use std::f64::consts::TAU;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind as CpalErrorKind, FromSample, Sample, SampleFormat, SizedSample,
    Stream, StreamConfig, SupportedBufferSize, I24, U24,
};
use lyrion_core::ApiErrorCode;

/// Sample formats the POC can explicitly fill (DSD is rejected).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormatKind {
    I8,
    I16,
    I24,
    I32,
    I64,
    U8,
    U16,
    U24,
    U32,
    U64,
    F32,
    F64,
}

impl SampleFormatKind {
    pub fn from_cpal(format: SampleFormat) -> Option<Self> {
        match format {
            SampleFormat::I8 => Some(Self::I8),
            SampleFormat::I16 => Some(Self::I16),
            SampleFormat::I24 => Some(Self::I24),
            SampleFormat::I32 => Some(Self::I32),
            SampleFormat::I64 => Some(Self::I64),
            SampleFormat::U8 => Some(Self::U8),
            SampleFormat::U16 => Some(Self::U16),
            SampleFormat::U24 => Some(Self::U24),
            SampleFormat::U32 => Some(Self::U32),
            SampleFormat::U64 => Some(Self::U64),
            SampleFormat::F32 => Some(Self::F32),
            SampleFormat::F64 => Some(Self::F64),
            _ => None,
        }
    }

    pub fn to_cpal(self) -> SampleFormat {
        match self {
            Self::I8 => SampleFormat::I8,
            Self::I16 => SampleFormat::I16,
            Self::I24 => SampleFormat::I24,
            Self::I32 => SampleFormat::I32,
            Self::I64 => SampleFormat::I64,
            Self::U8 => SampleFormat::U8,
            Self::U16 => SampleFormat::U16,
            Self::U24 => SampleFormat::U24,
            Self::U32 => SampleFormat::U32,
            Self::U64 => SampleFormat::U64,
            Self::F32 => SampleFormat::F32,
            Self::F64 => SampleFormat::F64,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::I8 => "i8",
            Self::I16 => "i16",
            Self::I24 => "i24",
            Self::I32 => "i32",
            Self::I64 => "i64",
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U24 => "u24",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "i8" => Some(Self::I8),
            "i16" => Some(Self::I16),
            "i24" => Some(Self::I24),
            "i32" => Some(Self::I32),
            "i64" => Some(Self::I64),
            "u8" => Some(Self::U8),
            "u16" => Some(Self::U16),
            "u24" => Some(Self::U24),
            "u32" => Some(Self::U32),
            "u64" => Some(Self::U64),
            "f32" => Some(Self::F32),
            "f64" => Some(Self::F64),
            _ => None,
        }
    }
}

impl std::fmt::Display for SampleFormatKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Error categories for the M2-A POC. The mapping to Lyrion API codes is
/// tentative and recorded in the POC report for the formal engine decision.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PocErrorKind {
    InvalidArgument,
    NoOutputDevice,
    DeviceNotFound,
    DeviceUnavailable,
    UnsupportedConfig,
    UnsupportedSampleFormat,
    OpenFailed,
    PlayFailed,
    PauseFailed,
    StreamError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PocError {
    kind: PocErrorKind,
    message: String,
}

impl PocError {
    pub fn new(kind: PocErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn invalid_argument(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::InvalidArgument, message)
    }

    pub fn no_output_device(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::NoOutputDevice, message)
    }

    pub fn device_not_found(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::DeviceNotFound, message)
    }

    pub fn device_unavailable(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::DeviceUnavailable, message)
    }

    pub fn unsupported_config(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::UnsupportedConfig, message)
    }

    pub fn unsupported_sample_format(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::UnsupportedSampleFormat, message)
    }

    pub fn open_failed(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::OpenFailed, message)
    }

    pub fn play_failed(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::PlayFailed, message)
    }

    pub fn pause_failed(message: impl Into<String>) -> Self {
        Self::new(PocErrorKind::PauseFailed, message)
    }

    pub fn stream_error(kind: PocStreamErrorKind) -> Self {
        Self::new(
            PocErrorKind::StreamError,
            format!("audio stream error: {kind:?}"),
        )
    }

    pub fn kind(&self) -> PocErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// Tentative API error mapping for the formal engine (see report).
    pub fn api_code(&self) -> ApiErrorCode {
        match self.kind {
            PocErrorKind::InvalidArgument => ApiErrorCode::Validation,
            PocErrorKind::NoOutputDevice
            | PocErrorKind::DeviceNotFound
            | PocErrorKind::DeviceUnavailable
            | PocErrorKind::UnsupportedConfig
            | PocErrorKind::UnsupportedSampleFormat
            | PocErrorKind::OpenFailed => ApiErrorCode::AudioDeviceUnavailable,
            PocErrorKind::PlayFailed | PocErrorKind::PauseFailed | PocErrorKind::StreamError => {
                ApiErrorCode::AudioStreamError
            }
        }
    }
}

impl std::fmt::Display for PocError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for PocError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PocStreamErrorKind {
    DeviceChanged,
    DeviceNotAvailable,
    HostUnavailable,
    RealtimeDenied,
    UnsupportedConfig,
    UnsupportedOperation,
    Xrun,
    Other,
}

impl From<CpalErrorKind> for PocStreamErrorKind {
    fn from(kind: CpalErrorKind) -> Self {
        match kind {
            CpalErrorKind::DeviceChanged => Self::DeviceChanged,
            CpalErrorKind::DeviceNotAvailable => Self::DeviceNotAvailable,
            CpalErrorKind::HostUnavailable => Self::HostUnavailable,
            CpalErrorKind::RealtimeDenied => Self::RealtimeDenied,
            CpalErrorKind::UnsupportedConfig => Self::UnsupportedConfig,
            CpalErrorKind::UnsupportedOperation => Self::UnsupportedOperation,
            CpalErrorKind::Xrun => Self::Xrun,
            _ => Self::Other,
        }
    }
}

impl PocStreamErrorKind {
    fn code(self) -> u8 {
        match self {
            Self::DeviceChanged => 1,
            Self::DeviceNotAvailable => 2,
            Self::HostUnavailable => 3,
            Self::RealtimeDenied => 4,
            Self::UnsupportedConfig => 5,
            Self::UnsupportedOperation => 6,
            Self::Xrun => 7,
            Self::Other => 255,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::DeviceChanged),
            2 => Some(Self::DeviceNotAvailable),
            3 => Some(Self::HostUnavailable),
            4 => Some(Self::RealtimeDenied),
            5 => Some(Self::UnsupportedConfig),
            6 => Some(Self::UnsupportedOperation),
            7 => Some(Self::Xrun),
            255 => Some(Self::Other),
            _ => None,
        }
    }
}

/// Lock-free counters updated only by the audio callback (and error callback).
#[derive(Debug, Default)]
pub struct PocCounters {
    callbacks: AtomicU64,
    frames_submitted: AtomicU64,
    max_callback_frames: AtomicU64,
    stream_errors: AtomicU64,
    internal_errors: AtomicU64,
    last_stream_error: AtomicU8,
}

impl PocCounters {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> PocStats {
        PocStats {
            callbacks: self.callbacks.load(Ordering::Relaxed),
            frames_submitted: self.frames_submitted.load(Ordering::Relaxed),
            max_callback_frames: self.max_callback_frames.load(Ordering::Relaxed),
            stream_errors: self.stream_errors.load(Ordering::Relaxed),
            internal_errors: self.internal_errors.load(Ordering::Relaxed),
            last_stream_error: PocStreamErrorKind::from_code(
                self.last_stream_error.load(Ordering::Relaxed),
            ),
        }
    }

    /// Record a stream error (called by CPAL's error callback; also unit-testable
    /// without real hardware). Atomic only: no allocation/logging in callback.
    pub fn note_stream_error(&self, kind: PocStreamErrorKind) {
        self.stream_errors.fetch_add(1, Ordering::Relaxed);
        self.last_stream_error.store(kind.code(), Ordering::Relaxed);
    }

    pub fn is_faulted(&self) -> bool {
        self.stream_errors.load(Ordering::Relaxed) > 0
            || self.internal_errors.load(Ordering::Relaxed) > 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PocStats {
    pub callbacks: u64,
    pub frames_submitted: u64,
    pub max_callback_frames: u64,
    pub stream_errors: u64,
    pub internal_errors: u64,
    pub last_stream_error: Option<PocStreamErrorKind>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToneSpec {
    pub frequency_hz: f64,
    /// Linear amplitude in (0.0, 1.0]; default POC uses a quiet 0.15.
    pub amplitude: f32,
}

impl Default for ToneSpec {
    fn default() -> Self {
        Self {
            frequency_hz: 440.0,
            amplitude: 0.15,
        }
    }
}

impl ToneSpec {
    pub fn new(frequency_hz: f64, amplitude: f32) -> Result<Self, PocError> {
        if !frequency_hz.is_finite() || frequency_hz <= 0.0 {
            return Err(PocError::invalid_argument(
                "tone frequency must be finite and > 0 Hz",
            ));
        }
        if !amplitude.is_finite() || amplitude <= 0.0 || amplitude > 1.0 {
            return Err(PocError::invalid_argument(
                "tone amplitude must be finite and in (0.0, 1.0]",
            ));
        }
        Ok(Self {
            frequency_hz,
            amplitude,
        })
    }

    pub fn validate_for_rate(&self, sample_rate: u32) -> Result<(), PocError> {
        if sample_rate == 0 {
            return Err(PocError::invalid_argument("sample rate must be > 0"));
        }
        if self.frequency_hz > f64::from(sample_rate) / 2.0 {
            return Err(PocError::invalid_argument(format!(
                "tone frequency {} Hz exceeds Nyquist limit for {} Hz output",
                self.frequency_hz, sample_rate
            )));
        }
        Ok(())
    }
}

/// Deterministic tone renderer used inside the real-time callback. Its `render`
/// method performs only arithmetic, sine, sample conversion and atomic counter
/// updates: no heap allocation, locking, I/O, logging, decoding or panics.
pub struct ToneRenderer {
    phase: f64,
    phase_step: f64,
    amplitude: f32,
    channels: usize,
}

impl ToneRenderer {
    pub fn new(spec: &ToneSpec, sample_rate: u32, channels: usize) -> Self {
        let step = if sample_rate == 0 {
            0.0
        } else {
            TAU * spec.frequency_hz / f64::from(sample_rate)
        };
        Self {
            phase: 0.0,
            phase_step: step,
            amplitude: spec.amplitude,
            channels,
        }
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Fill an entire CPAL output buffer. Handles arbitrary buffer lengths
    /// (never assumes a fixed maximum callback size) and guards bad channel
    /// counts without panicking.
    pub fn render<T>(&mut self, out: &mut [T], counters: &PocCounters)
    where
        T: SizedSample + FromSample<f32> + Sample,
    {
        if self.channels == 0 {
            counters.internal_errors.fetch_add(1, Ordering::Relaxed);
            return;
        }
        let frames = (out.len() / self.channels) as u64;
        counters.callbacks.fetch_add(1, Ordering::Relaxed);
        counters
            .frames_submitted
            .fetch_add(frames, Ordering::Relaxed);
        counters
            .max_callback_frames
            .fetch_max(frames, Ordering::Relaxed);

        // Local copy keeps the hot loop free of atomic loads.
        let step = self.phase_step;
        let amplitude = f64::from(self.amplitude);
        let mut phase = self.phase;
        for frame in out.chunks_mut(self.channels) {
            let value = (phase.sin() * amplitude) as f32;
            phase += step;
            if phase >= TAU {
                phase -= TAU;
            }
            let sample = T::from_sample(value);
            for slot in frame {
                *slot = sample;
            }
        }
        self.phase = phase;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PocStreamConfig {
    pub sample_format: SampleFormatKind,
    pub channels: u16,
    pub sample_rate: u32,
}

impl std::fmt::Display for PocStreamConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} Hz, {} ch, {}",
            self.sample_rate, self.channels, self.sample_format
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PocConfigRange {
    pub sample_format: SampleFormatKind,
    pub channels: u16,
    pub sample_rate_min: u32,
    pub sample_rate_max: u32,
    pub buffer_size: String,
}

impl std::fmt::Display for PocConfigRange {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} ch, {}..={} Hz, {}, buffer={}",
            self.channels,
            self.sample_rate_min,
            self.sample_rate_max,
            self.sample_format,
            self.buffer_size
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PocDeviceInfo {
    pub index: usize,
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub default_config: Option<PocStreamConfig>,
    pub supported_configs: Vec<PocConfigRange>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PocDeviceSummary {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigRequest {
    pub sample_rate: Option<u32>,
    pub channels: Option<u16>,
    pub sample_format: Option<SampleFormatKind>,
}

impl ConfigRequest {
    pub fn is_empty(&self) -> bool {
        self.sample_rate.is_none() && self.channels.is_none() && self.sample_format.is_none()
    }
}

fn buffer_size_label(size: &SupportedBufferSize) -> String {
    match size {
        SupportedBufferSize::Range { min, max } => format!("range({min}..={max})"),
        SupportedBufferSize::Unknown => "unknown".to_string(),
    }
}

fn device_id_string(device: &Device) -> String {
    match device.id() {
        Ok(id) => id.to_string(),
        Err(_) => "unknown".to_string(),
    }
}

fn device_name_string(device: &Device) -> String {
    device
        .description()
        .map(|description| description.name().to_string())
        .unwrap_or_else(|_| device.to_string())
}

fn config_from_supported(
    supported: &cpal::SupportedStreamConfig,
) -> Result<PocStreamConfig, PocError> {
    let sample_format =
        SampleFormatKind::from_cpal(supported.sample_format()).ok_or_else(|| {
            PocError::unsupported_sample_format(format!(
                "unsupported sample format: {:?}",
                supported.sample_format()
            ))
        })?;
    Ok(PocStreamConfig {
        sample_format,
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
    })
}

fn supported_ranges(device: &Device) -> Vec<PocConfigRange> {
    let Ok(ranges) = device.supported_output_configs() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for range in ranges {
        let Some(sample_format) = SampleFormatKind::from_cpal(range.sample_format()) else {
            continue; // DSD / unsupported formats are intentionally not listed.
        };
        out.push(PocConfigRange {
            sample_format,
            channels: range.channels(),
            sample_rate_min: range.min_sample_rate(),
            sample_rate_max: range.max_sample_rate(),
            buffer_size: buffer_size_label(range.buffer_size()),
        });
    }
    out
}

fn build_device_info(device: &Device, index: usize, is_default: bool) -> PocDeviceInfo {
    let default_config = device
        .default_output_config()
        .ok()
        .and_then(|cfg| config_from_supported(&cfg).ok());
    PocDeviceInfo {
        index,
        id: device_id_string(device),
        name: device_name_string(device),
        is_default,
        default_config,
        supported_configs: supported_ranges(device),
    }
}

/// Enumerate output devices with default + supported configurations.
pub fn list_output_devices() -> Result<Vec<PocDeviceInfo>, PocError> {
    let host = cpal::default_host();
    let default_id = host
        .default_output_device()
        .and_then(|device| device.id().ok())
        .map(|id| id.to_string());
    let devices = host.output_devices().map_err(|e| {
        PocError::device_unavailable(format!("output device enumeration failed: {e}"))
    })?;
    let mut result = Vec::new();
    for (index, device) in devices.enumerate() {
        let id = device_id_string(&device);
        let is_default = default_id.as_deref() == Some(id.as_str());
        result.push(build_device_info(&device, index, is_default));
    }
    Ok(result)
}

/// Pure configuration-resolution logic (unit-testable without audio hardware).
///
/// - `default` = device default config (or `None` if no output device exists).
/// - `ranges` = supported output config ranges reported by the device.
/// - `request` = optional explicit rate/channels/sample format overrides.
pub fn resolve_config(
    default: Option<&PocStreamConfig>,
    ranges: &[PocConfigRange],
    request: &ConfigRequest,
) -> Result<PocStreamConfig, PocError> {
    if let Some(rate) = request.sample_rate {
        if rate == 0 {
            return Err(PocError::invalid_argument("sample rate must be > 0"));
        }
    }
    if let Some(ch) = request.channels {
        if ch == 0 {
            return Err(PocError::invalid_argument("channels must be > 0"));
        }
    }

    let target = match (default, request.is_empty()) {
        (Some(default_cfg), true) => return Ok(default_cfg.clone()),
        (Some(default_cfg), false) => PocStreamConfig {
            sample_format: request.sample_format.unwrap_or(default_cfg.sample_format),
            channels: request.channels.unwrap_or(default_cfg.channels),
            sample_rate: request.sample_rate.unwrap_or(default_cfg.sample_rate),
        },
        (None, true) => {
            return Err(PocError::no_output_device(
                "no default output device available",
            ))
        }
        (None, false) => {
            let Some(sample_format) = request.sample_format else {
                return Err(PocError::no_output_device(
                    "no default output device available to infer sample format",
                ));
            };
            let Some(channels) = request.channels else {
                return Err(PocError::no_output_device(
                    "no default output device available to infer channel count",
                ));
            };
            let Some(sample_rate) = request.sample_rate else {
                return Err(PocError::no_output_device(
                    "no default output device available to infer sample rate",
                ));
            };
            PocStreamConfig {
                sample_format,
                channels,
                sample_rate,
            }
        }
    };

    if default == Some(&target) {
        return Ok(target);
    }

    let supported = ranges.iter().any(|range| {
        range.sample_format == target.sample_format
            && range.channels == target.channels
            && range.sample_rate_min <= target.sample_rate
            && target.sample_rate <= range.sample_rate_max
    });
    if supported {
        Ok(target)
    } else {
        Err(PocError::unsupported_config(format!(
            "requested output config is not supported by the device: {target}"
        )))
    }
}

fn find_output_device(
    selector: Option<&str>,
) -> Result<(Device, PocDeviceSummary, bool), PocError> {
    let host = cpal::default_host();
    if let Some(selector) = selector {
        let needle = selector.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return Err(PocError::invalid_argument(
                "device selector must not be empty",
            ));
        }
        let default_id = host
            .default_output_device()
            .and_then(|d| d.id().ok())
            .map(|id| id.to_string());
        let devices = host.output_devices().map_err(|e| {
            PocError::device_unavailable(format!("output device enumeration failed: {e}"))
        })?;
        for device in devices {
            let id = device_id_string(&device);
            let name = device_name_string(&device);
            if id.to_ascii_lowercase() == needle
                || name.to_ascii_lowercase() == needle
                || name.to_ascii_lowercase().contains(&needle)
            {
                let is_default = default_id.as_deref() == Some(id.as_str());
                return Ok((device, PocDeviceSummary { id, name }, is_default));
            }
        }
        return Err(PocError::device_not_found(format!(
            "no output device matches selector '{selector}'"
        )));
    }

    let device = host
        .default_output_device()
        .ok_or_else(|| PocError::no_output_device("no default output device available"))?;
    let id = device_id_string(&device);
    let name = device_name_string(&device);
    Ok((device, PocDeviceSummary { id, name }, true))
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PocOpenTimings {
    pub device_select_ms: f64,
    pub config_ms: f64,
    pub build_ms: f64,
    pub play_ms: f64,
    pub total_ms: f64,
}

/// Opened output stream and its POC state. Dropping this value stops/drops the
/// CPAL stream and releases the device.
pub struct PocOutput {
    stream: Stream,
    counters: Arc<PocCounters>,
    config: PocStreamConfig,
    timings: PocOpenTimings,
    device: PocDeviceSummary,
    is_default_device: bool,
}

impl PocOutput {
    pub fn play(&self) -> Result<(), PocError> {
        self.stream
            .play()
            .map_err(|e| PocError::play_failed(format!("stream.play failed: {e}")))
    }

    pub fn pause(&self) -> Result<(), PocError> {
        self.stream
            .pause()
            .map_err(|e| PocError::pause_failed(format!("stream.pause failed: {e}")))
    }

    pub fn stats(&self) -> PocStats {
        self.counters.snapshot()
    }

    pub fn stream_error(&self) -> Option<PocStreamErrorKind> {
        self.counters.snapshot().last_stream_error
    }

    pub fn config(&self) -> &PocStreamConfig {
        &self.config
    }

    pub fn timings(&self) -> PocOpenTimings {
        self.timings
    }

    pub fn device(&self) -> &PocDeviceSummary {
        &self.device
    }

    pub fn is_default_device(&self) -> bool {
        self.is_default_device
    }

    /// Consume the output handle, dropping the CPAL stream to release the device.
    pub fn stop(self) {
        drop(self);
    }
}

fn select_cpal_config(
    device: &Device,
    request: &ConfigRequest,
) -> Result<(cpal::SupportedStreamConfig, PocStreamConfig, bool), PocError> {
    if let Some(rate) = request.sample_rate {
        if rate == 0 {
            return Err(PocError::invalid_argument("sample rate must be > 0"));
        }
    }
    if let Some(ch) = request.channels {
        if ch == 0 {
            return Err(PocError::invalid_argument("channels must be > 0"));
        }
    }

    let default_supported = device
        .default_output_config()
        .map_err(|e| PocError::device_unavailable(format!("default_output_config failed: {e}")))?;
    let default_poc = config_from_supported(&default_supported)?;

    if request.is_empty() {
        return Ok((default_supported, default_poc, true));
    }

    let target = PocStreamConfig {
        sample_format: request.sample_format.unwrap_or(default_poc.sample_format),
        channels: request.channels.unwrap_or(default_poc.channels),
        sample_rate: request.sample_rate.unwrap_or(default_poc.sample_rate),
    };
    if target == default_poc {
        return Ok((default_supported, default_poc, true));
    }

    let ranges = device.supported_output_configs().map_err(|e| {
        PocError::device_unavailable(format!("supported_output_configs failed: {e}"))
    })?;
    let target_cpal_format = target.sample_format.to_cpal();
    for range in ranges {
        if range.channels() == target.channels
            && range.sample_format() == target_cpal_format
            && range.min_sample_rate() <= target.sample_rate
            && target.sample_rate <= range.max_sample_rate()
        {
            if let Some(supported) = range.try_with_sample_rate(target.sample_rate) {
                return Ok((supported, target, false));
            }
        }
    }
    Err(PocError::unsupported_config(format!(
        "requested output config is not supported by the device: {target}"
    )))
}

fn stream_config_from(supported: &cpal::SupportedStreamConfig) -> StreamConfig {
    StreamConfig {
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
        buffer_size: BufferSize::Default,
    }
}

fn build_typed_stream<T>(
    device: &Device,
    config: &StreamConfig,
    tone: &ToneSpec,
    counters: Arc<PocCounters>,
) -> Result<Stream, PocError>
where
    T: SizedSample + FromSample<f32> + Sample,
{
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate;
    let mut renderer = ToneRenderer::new(tone, sample_rate, channels);
    let data_counters = Arc::clone(&counters);
    let error_counters = counters;

    // Real-time callback: no allocation, locks, I/O, logging or panics.
    let data_fn = move |data: &mut [T], _info: &cpal::OutputCallbackInfo| {
        renderer.render(data, &data_counters);
    };
    // CPAL error callback also stays allocation-free/log-free: atomics only.
    let err_fn = move |error: cpal::Error| {
        error_counters.note_stream_error(PocStreamErrorKind::from(error.kind()));
    };

    device
        .build_output_stream(*config, data_fn, err_fn, None)
        .map_err(|e| PocError::open_failed(format!("build_output_stream failed: {e}")))
}

/// Open and start a test-tone output stream using the default/selected device.
///
/// `selector`: `None` = system default output device; `Some` matches a CPAL
/// device ID or a device name substring (case-insensitive).
pub fn open_tone_stream(
    selector: Option<&str>,
    request: &ConfigRequest,
    tone: &ToneSpec,
) -> Result<PocOutput, PocError> {
    let total_start = Instant::now();

    let select_start = Instant::now();
    let (device, summary, is_default_device) = find_output_device(selector)?;
    let device_select_ms = select_start.elapsed().as_secs_f64() * 1000.0;

    let config_start = Instant::now();
    let (supported, poc_config, _used_default) = select_cpal_config(&device, request)?;
    let config_ms = config_start.elapsed().as_secs_f64() * 1000.0;

    if poc_config.channels == 0 {
        return Err(PocError::invalid_argument("output channels must be > 0"));
    }
    tone.validate_for_rate(poc_config.sample_rate)?;
    let stream_config = stream_config_from(&supported);

    let counters = Arc::new(PocCounters::new());
    let build_start = Instant::now();
    let stream = match poc_config.sample_format {
        SampleFormatKind::I8 => {
            build_typed_stream::<i8>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::I16 => {
            build_typed_stream::<i16>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::I24 => {
            build_typed_stream::<I24>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::I32 => {
            build_typed_stream::<i32>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::I64 => {
            build_typed_stream::<i64>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::U8 => {
            build_typed_stream::<u8>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::U16 => {
            build_typed_stream::<u16>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::U24 => {
            build_typed_stream::<U24>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::U32 => {
            build_typed_stream::<u32>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::U64 => {
            build_typed_stream::<u64>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::F32 => {
            build_typed_stream::<f32>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
        SampleFormatKind::F64 => {
            build_typed_stream::<f64>(&device, &stream_config, tone, Arc::clone(&counters))?
        }
    };
    let build_ms = build_start.elapsed().as_secs_f64() * 1000.0;

    let play_start = Instant::now();
    stream
        .play()
        .map_err(|e| PocError::play_failed(format!("stream.play failed: {e}")))?;
    let play_ms = play_start.elapsed().as_secs_f64() * 1000.0;
    let total_ms = total_start.elapsed().as_secs_f64() * 1000.0;

    Ok(PocOutput {
        stream,
        counters,
        config: poc_config,
        timings: PocOpenTimings {
            device_select_ms,
            config_ms,
            build_ms,
            play_ms,
            total_ms,
        },
        device: summary,
        is_default_device,
    })
}

/// Sleep in small slices until `duration` elapses or a stream/internal error
/// is recorded. Does not touch the stream from another thread.
pub fn wait_with_error_watch(output: &PocOutput, duration: Duration) -> PocStats {
    let start = Instant::now();
    loop {
        let stats = output.stats();
        if stats.stream_errors > 0 || stats.internal_errors > 0 {
            return stats;
        }
        let elapsed = start.elapsed();
        if elapsed >= duration {
            return stats;
        }
        let remaining = duration - elapsed;
        std::thread::sleep(remaining.min(Duration::from_millis(5)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default_cfg() -> PocStreamConfig {
        PocStreamConfig {
            sample_format: SampleFormatKind::F32,
            channels: 2,
            sample_rate: 48_000,
        }
    }

    fn ranges() -> Vec<PocConfigRange> {
        vec![
            PocConfigRange {
                sample_format: SampleFormatKind::F32,
                channels: 2,
                sample_rate_min: 44_100,
                sample_rate_max: 48_000,
                buffer_size: "unknown".into(),
            },
            PocConfigRange {
                sample_format: SampleFormatKind::F32,
                channels: 2,
                sample_rate_min: 96_000,
                sample_rate_max: 96_000,
                buffer_size: "unknown".into(),
            },
            PocConfigRange {
                sample_format: SampleFormatKind::I16,
                channels: 1,
                sample_rate_min: 44_100,
                sample_rate_max: 48_000,
                buffer_size: "unknown".into(),
            },
        ]
    }

    #[test]
    fn resolve_default_and_requested_configs() {
        let default = default_cfg();
        assert_eq!(
            resolve_config(Some(&default), &ranges(), &ConfigRequest::default()).unwrap(),
            default
        );
        let req = ConfigRequest {
            sample_rate: Some(96_000),
            ..Default::default()
        };
        assert_eq!(
            resolve_config(Some(&default), &ranges(), &req).unwrap(),
            PocStreamConfig {
                sample_format: SampleFormatKind::F32,
                channels: 2,
                sample_rate: 96_000
            }
        );
        let req = ConfigRequest {
            sample_format: Some(SampleFormatKind::I16),
            channels: Some(1),
            sample_rate: Some(44_100),
        };
        assert_eq!(
            resolve_config(Some(&default), &ranges(), &req).unwrap(),
            PocStreamConfig {
                sample_format: SampleFormatKind::I16,
                channels: 1,
                sample_rate: 44_100
            }
        );
    }

    #[test]
    fn no_device_and_unsupported_configs_return_structured_errors() {
        let err = resolve_config(None, &ranges(), &ConfigRequest::default()).unwrap_err();
        assert_eq!(err.kind(), PocErrorKind::NoOutputDevice);
        assert_eq!(err.api_code(), ApiErrorCode::AudioDeviceUnavailable);

        let default = default_cfg();
        let req = ConfigRequest {
            sample_rate: Some(12_345),
            ..Default::default()
        };
        let err = resolve_config(Some(&default), &ranges(), &req).unwrap_err();
        assert_eq!(err.kind(), PocErrorKind::UnsupportedConfig);
        assert_eq!(err.api_code(), ApiErrorCode::AudioDeviceUnavailable);

        let req = ConfigRequest {
            sample_format: Some(SampleFormatKind::U8),
            ..Default::default()
        };
        let err = resolve_config(Some(&default), &ranges(), &req).unwrap_err();
        assert_eq!(err.kind(), PocErrorKind::UnsupportedConfig);
    }

    #[test]
    fn invalid_arguments_are_rejected() {
        assert_eq!(
            resolve_config(
                Some(&default_cfg()),
                &ranges(),
                &ConfigRequest {
                    sample_rate: Some(0),
                    ..Default::default()
                }
            )
            .unwrap_err()
            .kind(),
            PocErrorKind::InvalidArgument
        );
        assert_eq!(
            resolve_config(
                Some(&default_cfg()),
                &ranges(),
                &ConfigRequest {
                    channels: Some(0),
                    ..Default::default()
                }
            )
            .unwrap_err()
            .kind(),
            PocErrorKind::InvalidArgument
        );
        assert!(ToneSpec::new(0.0, 0.1).is_err());
        assert!(ToneSpec::new(440.0, 0.0).is_err());
        assert!(ToneSpec::new(440.0, 1.1).is_err());
        assert!(ToneSpec::new(f64::NAN, 0.1).is_err());
        assert!(ToneSpec::default().validate_for_rate(0).is_err());
        assert!(ToneSpec::new(30_000.0, 0.1)
            .unwrap()
            .validate_for_rate(48_000)
            .is_err());
    }

    #[test]
    fn sample_format_roundtrip_and_unsupported_dsd() {
        for kind in [
            SampleFormatKind::I8,
            SampleFormatKind::I16,
            SampleFormatKind::I24,
            SampleFormatKind::I32,
            SampleFormatKind::I64,
            SampleFormatKind::U8,
            SampleFormatKind::U16,
            SampleFormatKind::U24,
            SampleFormatKind::U32,
            SampleFormatKind::U64,
            SampleFormatKind::F32,
            SampleFormatKind::F64,
        ] {
            assert_eq!(SampleFormatKind::from_cpal(kind.to_cpal()), Some(kind));
            assert_eq!(SampleFormatKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(SampleFormatKind::from_cpal(SampleFormat::DsdU8), None);
        assert_eq!(SampleFormatKind::parse("dsd"), None);
    }

    #[test]
    fn stream_error_state_tracking_reports_faults() {
        let counters = PocCounters::new();
        assert!(!counters.is_faulted());
        assert!(counters.snapshot().last_stream_error.is_none());
        counters.note_stream_error(PocStreamErrorKind::DeviceNotAvailable);
        let stats = counters.snapshot();
        assert_eq!(stats.stream_errors, 1);
        assert_eq!(
            stats.last_stream_error,
            Some(PocStreamErrorKind::DeviceNotAvailable)
        );
        assert!(counters.is_faulted());
        let err = PocError::stream_error(PocStreamErrorKind::DeviceNotAvailable);
        assert_eq!(err.kind(), PocErrorKind::StreamError);
        assert_eq!(err.api_code(), ApiErrorCode::AudioStreamError);
        assert_eq!(
            PocError::open_failed("x").api_code(),
            ApiErrorCode::AudioDeviceUnavailable
        );
        assert_eq!(
            PocError::play_failed("x").api_code(),
            ApiErrorCode::AudioStreamError
        );
    }

    #[test]
    fn renderer_handles_arbitrary_lengths_and_bad_channels_without_panicking() {
        let spec = ToneSpec::default();
        let counters = PocCounters::new();
        let mut renderer = ToneRenderer::new(&spec, 48_000, 2);
        let mut odd = vec![0i16; 10_001];
        renderer.render(&mut odd, &counters);
        let stats = counters.snapshot();
        assert_eq!(stats.callbacks, 1);
        assert_eq!(stats.frames_submitted, 5_000);
        assert_eq!(stats.max_callback_frames, 5_000);
        assert_eq!(stats.internal_errors, 0);
        assert!(odd.iter().any(|&v| v != 0));

        // Very large buffer (far beyond typical callbacks): whole slice handled.
        let mut huge = vec![0u16; 200_000 * 6];
        renderer.render(&mut huge, &counters);
        let stats = counters.snapshot();
        assert_eq!(stats.max_callback_frames, 600_000);
        assert_eq!(stats.internal_errors, 0);

        // Empty buffer and zero channels do not panic.
        let mut empty: [f32; 0] = [];
        renderer.render(&mut empty, &counters);
        let mut bad = ToneRenderer::new(&spec, 48_000, 0);
        let mut buf = vec![0f32; 16];
        let before = counters.snapshot().internal_errors;
        bad.render(&mut buf, &counters);
        assert_eq!(counters.snapshot().internal_errors, before + 1);
    }

    #[test]
    fn pause_and_stop_errors_map_to_stream_error() {
        assert_eq!(
            PocError::pause_failed("x").kind(),
            PocErrorKind::PauseFailed
        );
        assert_eq!(
            PocError::pause_failed("x").api_code(),
            ApiErrorCode::AudioStreamError
        );
        assert_eq!(
            PocError::device_not_found("x").api_code(),
            ApiErrorCode::AudioDeviceUnavailable
        );
        assert_eq!(
            PocError::invalid_argument("x").api_code(),
            ApiErrorCode::Validation
        );
    }
}
