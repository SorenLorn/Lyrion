//! Lyrion audio output POC (M2-A).
//!
//! M2-A implements CPAL / Windows WASAPI shared-mode output verification only:
//! device/config enumeration, deterministic test tone output, stream
//! lifecycle, counters and error handling. Decoding (Symphonia), Opus, seek,
//! queue, ring buffer protocol and the formal player engine are later stages.

pub mod output;

pub use output::{
    list_output_devices, open_tone_stream, resolve_config, wait_with_error_watch, ConfigRequest,
    PocConfigRange, PocCounters, PocDeviceInfo, PocDeviceSummary, PocError, PocErrorKind,
    PocOpenTimings, PocOutput, PocStats, PocStreamConfig, PocStreamErrorKind, SampleFormatKind,
    ToneRenderer, ToneSpec,
};
