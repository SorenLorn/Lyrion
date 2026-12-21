//! Lyrion audio crate.
//!
//! - `output`: M2-A CPAL / WASAPI shared-mode output POC (kept as validation
//!   tooling; not the formal engine).
//! - `error`, `ring`, `pcm`, `clock`, `resampler`, `decoder`, `stream`: M2-B
//!   `AudioEngine` building blocks.

pub mod clock;
pub mod decoder;
pub mod engine;
pub mod error;
pub mod output;
pub mod pcm;
pub mod resampler;
pub mod ring;

pub(crate) mod stream;

#[cfg(test)]
pub(crate) mod test_support;

#[doc(hidden)]
pub mod testing;

pub use engine::{
    AudioCommand, AudioDiagnostics, AudioEngine, AudioEngineHandle, AudioEvent, AudioEventKind,
    AudioEventMeta, AudioSource, EngineOptions, AUDIO_CONTROL_SHUTDOWN_TIMEOUT,
    COMMAND_ACK_TIMEOUT, COMMAND_SEND_TIMEOUT, EVENT_CRITICAL_SEND_TIMEOUT,
};
pub use error::AudioError;

pub use output::{
    list_output_devices, open_tone_stream, resolve_config, wait_with_error_watch, ConfigRequest,
    PocConfigRange, PocCounters, PocDeviceInfo, PocDeviceSummary, PocError, PocErrorKind,
    PocOpenTimings, PocOutput, PocStats, PocStreamConfig, PocStreamErrorKind, SampleFormatKind,
    ToneRenderer, ToneSpec,
};
