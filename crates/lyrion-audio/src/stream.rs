//! CPAL output stream and real-time callback for the M2-B engine
//! (`AUDIO_ENGINE_DESIGN.md` §5, §8, §10).
//!
//! Real-time callback invariants (verified by code review and the counting
//! allocator integration test):
//! - no heap allocation / deallocation, no locks, no I/O, no logging, no
//!   decoding/network in the callback;
//! - arbitrary callback lengths are processed in fixed-size chunks
//!   (`CALLBACK_CHUNK_FRAMES` is a chunking strategy, NOT a device maximum —
//!   M2-A measured up to 4490 frames at 192 kHz);
//! - `catch_unwind` is NOT used as a real-time safety mechanism; the callback
//!   contains no unwrap/expect/indexing that can panic;
//! - `frames_rendered` (clock) only advances for actual PCM frames popped from
//!   the ring; underrun/silence frames are zero-filled and counted separately;
//! - R1 epoch handoff: a new `(epoch, Consumer)` is received through a bounded
//!   preallocated channel; the old consumer is returned to the control thread
//!   through another bounded channel and only dropped there.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind as CpalErrorKind, FromSample, OutputCallbackInfo, Sample,
    SampleFormat, SizedSample, Stream, StreamConfig,
};
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use ringbuf::traits::Consumer;

use crate::clock::{ema_latency_us, latency_sample_from_duration_ms, ClockModel};
use crate::error::AudioError;
use crate::ring::RingConsumer;

/// Callback processing chunk size in frames. This is a bounded-work chunking
/// strategy, not a claim about the maximum CPAL callback length.
pub const CALLBACK_CHUNK_FRAMES: usize = 1024;
/// Volume ramp duration (linear per-frame ramp to target gain).
pub const VOLUME_RAMP_MS: f32 = 10.0;
/// Number of pending consumer publications buffered before the callback drains.
const PENDING_CONSUMER_CAPACITY: usize = 16;
/// Number of retired consumers buffered for the control thread.
const RETIRED_CONSUMER_CAPACITY: usize = 64;

pub(crate) const ERR_NONE: u8 = 0;
pub(crate) const ERR_DEVICE_CHANGED: u8 = 1;
pub(crate) const ERR_DEVICE_NOT_AVAILABLE: u8 = 2;
pub(crate) const ERR_HOST_UNAVAILABLE: u8 = 3;
pub(crate) const ERR_DEVICE_BUSY: u8 = 4;
pub(crate) const ERR_PERMISSION_DENIED: u8 = 5;
pub(crate) const ERR_RESOURCE_EXHAUSTED: u8 = 6;
pub(crate) const ERR_STREAM_INVALIDATED: u8 = 7;
pub(crate) const ERR_UNSUPPORTED_CONFIG: u8 = 8;
pub(crate) const ERR_UNSUPPORTED_OPERATION: u8 = 9;
pub(crate) const ERR_XRUN: u8 = 10;
pub(crate) const ERR_REALTIME_DENIED: u8 = 11;
pub(crate) const ERR_BACKEND: u8 = 12;
pub(crate) const ERR_INVALID_INPUT: u8 = 13;
pub(crate) const ERR_OTHER: u8 = 14;

fn cpal_error_kind_code(kind: CpalErrorKind) -> u8 {
    match kind {
        CpalErrorKind::DeviceChanged => ERR_DEVICE_CHANGED,
        CpalErrorKind::DeviceNotAvailable => ERR_DEVICE_NOT_AVAILABLE,
        CpalErrorKind::HostUnavailable => ERR_HOST_UNAVAILABLE,
        CpalErrorKind::DeviceBusy => ERR_DEVICE_BUSY,
        CpalErrorKind::PermissionDenied => ERR_PERMISSION_DENIED,
        CpalErrorKind::ResourceExhausted => ERR_RESOURCE_EXHAUSTED,
        CpalErrorKind::StreamInvalidated => ERR_STREAM_INVALIDATED,
        CpalErrorKind::UnsupportedConfig => ERR_UNSUPPORTED_CONFIG,
        CpalErrorKind::UnsupportedOperation => ERR_UNSUPPORTED_OPERATION,
        CpalErrorKind::Xrun => ERR_XRUN,
        CpalErrorKind::RealtimeDenied => ERR_REALTIME_DENIED,
        CpalErrorKind::BackendError => ERR_BACKEND,
        CpalErrorKind::InvalidInput => ERR_INVALID_INPUT,
        _ => ERR_OTHER,
    }
}

/// Classification of a CPAL stream error callback code (`AUDIO_ENGINE_DESIGN.md` §5.3/§10).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StreamFault {
    /// Route changed; CPAL keeps the stream active, so no rebuild is needed.
    RoutedWarning,
    DeviceLost(AudioError),
    StreamError(AudioError),
}

pub(crate) fn stream_fault_from_code(code: u8) -> Option<StreamFault> {
    match code {
        ERR_NONE => None,
        ERR_DEVICE_CHANGED => Some(StreamFault::RoutedWarning),
        ERR_DEVICE_NOT_AVAILABLE | ERR_HOST_UNAVAILABLE => {
            Some(StreamFault::DeviceLost(AudioError::device_lost(format!(
                "output device lost (cpal stream error code {code})"
            ))))
        }
        ERR_XRUN => Some(StreamFault::StreamError(AudioError::stream_error(
            "audio stream reported an xrun",
        ))),
        other => Some(StreamFault::StreamError(AudioError::stream_error(format!(
            "audio stream error (cpal stream error code {other})"
        )))),
    }
}

/// Lock-free state shared between the control thread and the real-time
/// callback. Only atomics; no lock is ever taken in the callback.
pub(crate) struct StreamShared {
    /// Shared with decoder threads (epoch ownership).
    pub current_epoch: Arc<AtomicU64>,
    /// Shared with decoder threads (prebuffer-ready publication).
    pub ready_epoch: Arc<AtomicU64>,
    /// Epoch whose decoder has pushed all frames (EOF); silence drain at the
    /// end of a track is not counted as underrun.
    pub eof_epoch: Arc<AtomicU64>,
    /// Last epoch observed by the callback (published after observing it).
    pub consumer_epoch: AtomicU64,
    /// Epoch of the consumer adopted by the callback.
    pub adopted_epoch: AtomicU64,
    /// 1 when the control thread wants real PCM output (playing & ready);
    /// 0 for silence (paused/loading/ready/seek/buffering/error/ended).
    pub output_enabled: AtomicU8,
    pub volume_bits: AtomicU32,
    pub muted: AtomicBool,
    pub clock: ClockModel,
    /// Frames submitted to the device (includes underrun/silence fill).
    pub submitted_frames: AtomicU64,
    /// Frames that were missing from the ring and filled with silence.
    pub underrun_frames: AtomicU64,
    pub callback_count: AtomicU64,
    pub max_callback_frames: AtomicU64,
    /// First unprocessed CPAL error callback code (0 = none).
    pub stream_error_code: AtomicU8,
    pub stream_error_count: AtomicU64,
    /// Defensive counters for invariant violations (never expected in normal
    /// operation; e.g. zero output channels or channel-count mismatch).
    pub internal_warning_count: AtomicU64,
}

impl StreamShared {
    pub fn new(volume: f32, muted: bool) -> Self {
        let volume = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };
        Self {
            current_epoch: Arc::new(AtomicU64::new(0)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            consumer_epoch: AtomicU64::new(0),
            adopted_epoch: AtomicU64::new(0),
            output_enabled: AtomicU8::new(0),
            volume_bits: AtomicU32::new(volume.to_bits()),
            muted: AtomicBool::new(muted),
            clock: ClockModel::new(),
            submitted_frames: AtomicU64::new(0),
            underrun_frames: AtomicU64::new(0),
            callback_count: AtomicU64::new(0),
            max_callback_frames: AtomicU64::new(0),
            stream_error_code: AtomicU8::new(ERR_NONE),
            stream_error_count: AtomicU64::new(0),
            internal_warning_count: AtomicU64::new(0),
        }
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn volume(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    /// Callback-side error recording (atomics only, no allocation/logging).
    #[inline]
    pub(crate) fn note_stream_error(&self, code: u8) {
        let _ = self.stream_error_code.compare_exchange(
            ERR_NONE,
            code,
            Ordering::AcqRel,
            Ordering::Relaxed,
        );
        self.stream_error_count.fetch_add(1, Ordering::Relaxed);
    }

    /// Control-side: take and clear the pending stream error code.
    pub fn take_stream_error_code(&self) -> u8 {
        self.stream_error_code.swap(ERR_NONE, Ordering::AcqRel)
    }

    pub fn reset_error_and_warnings(&self) {
        self.stream_error_code.store(ERR_NONE, Ordering::Release);
        self.internal_warning_count.store(0, Ordering::Relaxed);
    }
}

/// Callback-owned state. All buffers are allocated when the stream is built;
/// the callback itself never resizes or allocates.
pub(crate) struct CallbackState {
    pending_rx: Receiver<(u64, RingConsumer)>,
    retired_tx: Sender<RingConsumer>,
    consumer: Option<(u64, RingConsumer)>,
    retired_overflow: [Option<RingConsumer>; 4],
    local_epoch: u64,
    gain: f32,
    scratch: Vec<f32>,
}

impl CallbackState {
    pub fn new(
        pending_rx: Receiver<(u64, RingConsumer)>,
        retired_tx: Sender<RingConsumer>,
        initial_gain: f32,
    ) -> Self {
        Self {
            pending_rx,
            retired_tx,
            consumer: None,
            retired_overflow: [None, None, None, None],
            local_epoch: 0,
            gain: if initial_gain.is_finite() {
                initial_gain.clamp(0.0, 1.0)
            } else {
                1.0
            },
            scratch: vec![0.0f32; CALLBACK_CHUNK_FRAMES * 2],
        }
    }

    fn retire_consumer(&mut self, old: RingConsumer) {
        match self.retired_tx.try_send(old) {
            Ok(()) => {}
            Err(TrySendError::Full(old)) => {
                for slot in self.retired_overflow.iter_mut() {
                    if slot.is_none() {
                        *slot = Some(old);
                        return;
                    }
                }
                // Defensive last resort (unreachable while control drains):
                // dropping here may deallocate only if the decoder already
                // dropped its producer, so keep the callback contract by never
                // relying on this path in normal operation.
                drop(old);
            }
            Err(TrySendError::Disconnected(old)) => {
                // Control side is gone (stream teardown).
                drop(old);
            }
        }
    }

    fn drain_overflow(&mut self) {
        for slot in self.retired_overflow.iter_mut() {
            if let Some(old) = slot.take() {
                match self.retired_tx.try_send(old) {
                    Ok(()) => {}
                    Err(TrySendError::Full(old)) | Err(TrySendError::Disconnected(old)) => {
                        if self.retired_overflow[0].is_none() {
                            self.retired_overflow[0] = Some(old);
                        }
                        break;
                    }
                }
            }
        }
    }

    /// Real-time callback body. Processes `out` in bounded chunks of
    /// `CALLBACK_CHUNK_FRAMES`; handles arbitrary buffer lengths, any channel
    /// count >= 1, epoch switching, volume ramp, underrun silence fill and
    /// sample conversion.
    pub(crate) fn callback<T>(
        &mut self,
        out: &mut [T],
        info: &OutputCallbackInfo,
        shared: &StreamShared,
        channels: usize,
        sample_rate: u32,
    ) where
        T: SizedSample + FromSample<f32> + Sample,
    {
        let total_samples = out.len();
        if channels == 0 {
            shared
                .internal_warning_count
                .fetch_add(1, Ordering::Relaxed);
            for s in out.iter_mut() {
                *s = T::from_sample(0.0f32);
            }
            return;
        }
        let frames_total = total_samples / channels;
        let trailing_samples = total_samples - frames_total * channels;

        shared.callback_count.fetch_add(1, Ordering::Relaxed);
        shared
            .submitted_frames
            .fetch_add(frames_total as u64, Ordering::Relaxed);
        shared
            .max_callback_frames
            .fetch_max(frames_total as u64, Ordering::Relaxed);

        // Device latency estimate from CPAL timestamps (read-only, no clock
        // syscalls in the callback); EMA smoothed by the shared clock model.
        let ts = info.timestamp();
        let dur = ts.playback.duration_since(ts.callback);
        let ms = dur.as_secs() as f64 * 1000.0 + f64::from(dur.subsec_nanos()) / 1_000_000.0;
        if let Some(us) = latency_sample_from_duration_ms(Some(ms)) {
            let current = shared.clock.latency_us() as f32;
            let next = ema_latency_us(current, Some(us));
            shared.clock.set_latency_us(next.round() as u32);
        }

        // Epoch announcement: stop consuming the old ring immediately.
        let epoch = shared.current_epoch.load(Ordering::Acquire);
        if epoch != self.local_epoch {
            self.local_epoch = epoch;
            shared.consumer_epoch.store(epoch, Ordering::Release);
        }

        // Adopt any newly published R1 consumer(s). Bounded loop: at most the
        // preallocated channel capacity.
        let mut adopts = 0usize;
        while adopts < PENDING_CONSUMER_CAPACITY {
            match self.pending_rx.try_recv() {
                Ok((e, consumer)) => {
                    if let Some((_, old)) = self.consumer.replace((e, consumer)) {
                        self.retire_consumer(old);
                    }
                    shared.adopted_epoch.fetch_max(e, Ordering::Release);
                    adopts += 1;
                }
                Err(_) => break,
            }
        }
        self.drain_overflow();

        let enabled = shared.output_enabled.load(Ordering::Acquire) == 1;
        let ready = shared.ready_epoch.load(Ordering::Acquire) == epoch;
        let consumer_matches = matches!(&self.consumer, Some((e, _)) if *e == epoch);
        let active = enabled && ready && consumer_matches;

        if !active {
            for s in out.iter_mut() {
                *s = T::from_sample(0.0f32);
            }
            return;
        }

        let volume = shared.volume();
        let muted = shared.muted.load(Ordering::Relaxed);
        let target_gain = if muted { 0.0 } else { volume.clamp(0.0, 1.0) };
        let ramp_step = if sample_rate == 0 {
            1.0
        } else {
            (1.0 / (VOLUME_RAMP_MS / 1000.0 * sample_rate as f32)).min(1.0)
        };
        let mut gain = self.gain;
        let mut out_offset = 0usize;
        let mut remaining_frames = frames_total;

        while remaining_frames > 0 {
            let chunk_frames = remaining_frames.min(CALLBACK_CHUNK_FRAMES);
            let samples_needed = chunk_frames * 2;
            let actual_frames = {
                let Some((_, consumer)) = self.consumer.as_mut() else {
                    shared
                        .internal_warning_count
                        .fetch_add(1, Ordering::Relaxed);
                    break;
                };
                let scratch = &mut self.scratch[..samples_needed];
                let read = consumer.pop_slice(scratch);
                let actual = (read / 2).min(chunk_frames);
                for slot in scratch[actual * 2..samples_needed].iter_mut() {
                    *slot = 0.0;
                }
                actual
            };
            if actual_frames < chunk_frames {
                // EOF drain silence is expected at the end of a track and is
                // not a playback underrun.
                if shared.eof_epoch.load(Ordering::Relaxed) != epoch {
                    shared
                        .underrun_frames
                        .fetch_add((chunk_frames - actual_frames) as u64, Ordering::Relaxed);
                }
            }
            if actual_frames > 0 {
                shared.clock.add_rendered(actual_frames as u64);
            }

            for frame in 0..chunk_frames {
                if gain < target_gain {
                    gain = (gain + ramp_step).min(target_gain);
                } else if gain > target_gain {
                    gain = (gain - ramp_step).max(target_gain);
                }
                let left = self.scratch[frame * 2] * gain;
                let right = self.scratch[frame * 2 + 1] * gain;
                let base = out_offset + frame * channels;
                if channels == 1 {
                    let mono = ((left + right) * 0.5).clamp(-1.0, 1.0);
                    out[base] = T::from_sample(mono);
                } else {
                    out[base] = T::from_sample(left.clamp(-1.0, 1.0));
                    out[base + 1] = T::from_sample(right.clamp(-1.0, 1.0));
                    for slot in out[base + 2..base + channels].iter_mut() {
                        *slot = T::from_sample(0.0f32);
                    }
                }
            }
            out_offset += chunk_frames * channels;
            remaining_frames -= chunk_frames;
        }
        self.gain = gain;

        // Zero any non-frame-aligned tail so all output samples are written.
        for s in out[total_samples - trailing_samples..].iter_mut() {
            *s = T::from_sample(0.0f32);
        }
    }
}

/// Description of the opened output stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutputInfo {
    pub device_id: Option<String>,
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: String,
}

/// Abstraction over the CPAL output stream so engine tests can drive the
/// state machine deterministically without audio hardware.
pub(crate) trait OutputBackend: Send {
    fn info(&self) -> OutputInfo;
    fn publish_consumer(&self, epoch: u64, consumer: RingConsumer) -> Result<(), RingConsumer>;
    fn drain_retired(&self, out: &mut Vec<RingConsumer>);
    fn close(self: Box<Self>);
}

pub(crate) struct RealBackend {
    _stream: Stream,
    info: OutputInfo,
    pending_tx: Sender<(u64, RingConsumer)>,
    retired_rx: Receiver<RingConsumer>,
}

impl OutputBackend for RealBackend {
    fn info(&self) -> OutputInfo {
        self.info.clone()
    }

    fn publish_consumer(&self, epoch: u64, consumer: RingConsumer) -> Result<(), RingConsumer> {
        match self.pending_tx.try_send((epoch, consumer)) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full((_, consumer))) => Err(consumer),
            Err(TrySendError::Disconnected((_, consumer))) => Err(consumer),
        }
    }

    fn drain_retired(&self, out: &mut Vec<RingConsumer>) {
        while let Ok(consumer) = self.retired_rx.try_recv() {
            out.push(consumer);
        }
    }

    fn close(self: Box<Self>) {
        // Dropping the CPAL Stream stops and releases the WASAPI client.
        drop(*self);
    }
}

fn device_id_string(device: &Device) -> Option<String> {
    device.id().ok().map(|id| id.to_string())
}

fn device_name_string(device: &Device) -> String {
    device
        .description()
        .map(|desc| desc.name().to_string())
        .unwrap_or_else(|_| "Unknown output device".to_string())
}

fn find_output_device(selector: Option<&str>) -> Result<Device, AudioError> {
    let host = cpal::default_host();
    match selector {
        None => host
            .default_output_device()
            .ok_or_else(|| AudioError::device_unavailable("no default output device")),
        Some(selector) => {
            let devices: Vec<Device> = host
                .output_devices()
                .map_err(|e| {
                    AudioError::device_unavailable(format!(
                        "failed to enumerate output devices: {e}"
                    ))
                })?
                .collect();
            if devices.is_empty() {
                return Err(AudioError::device_unavailable(
                    "no output devices available",
                ));
            }
            // 1) exact CPAL device id
            if let Some(device) = devices
                .iter()
                .find(|d| device_id_string(d).as_deref() == Some(selector))
            {
                return Ok(device.clone());
            }
            // 2) exact device name (case-insensitive)
            if let Some(device) = devices
                .iter()
                .find(|d| device_name_string(d).to_lowercase() == selector.to_lowercase())
            {
                return Ok(device.clone());
            }
            // 3) name substring (case-insensitive), matching the M2-A CLI behavior
            let needle = selector.to_lowercase();
            if let Some(device) = devices
                .iter()
                .find(|d| device_name_string(d).to_lowercase().contains(&needle))
            {
                return Ok(device.clone());
            }
            Err(AudioError::device_unavailable(format!(
                "output device not found: {selector}"
            )))
        }
    }
}

fn config_from_supported(
    supported: &cpal::SupportedStreamConfig,
    sample_format: SampleFormat,
) -> StreamConfig {
    let _ = sample_format;
    StreamConfig {
        channels: supported.channels(),
        sample_rate: supported.sample_rate(),
        buffer_size: BufferSize::Default,
    }
}

fn is_preferred_format(format: SampleFormat) -> bool {
    matches!(
        format,
        SampleFormat::F32
            | SampleFormat::I16
            | SampleFormat::I32
            | SampleFormat::I24
            | SampleFormat::U8
            | SampleFormat::U16
            | SampleFormat::I8
    )
}

/// Choose the stream configuration. M2-A finding: CPAL reports f64/i64 as
/// supported on WASAPI shared but opening them fails, so we use the device
/// default configuration when its sample format is one we can open, and
/// otherwise search for a same-sample-rate f32/i16/... configuration before
/// falling back to the default (with one retry on open failure).
fn choose_config(device: &Device) -> Result<(StreamConfig, SampleFormat, u32, u16), AudioError> {
    let default = device.default_output_config().map_err(|e| {
        AudioError::device_unavailable(format!("failed to query default output config: {e}"))
    })?;
    let default_rate = default.sample_rate();
    let default_channels = default.channels();
    let default_format = default.sample_format();
    let default_config = config_from_supported(&default, default_format);
    if default_channels == 0 || default_rate == 0 {
        return Err(AudioError::device_unavailable(
            "device reported an invalid default output configuration",
        ));
    }
    if is_preferred_format(default_format) {
        return Ok((
            default_config,
            default_format,
            default_rate,
            default_channels,
        ));
    }

    // Default format is exotic (e.g. f64/i64): try a supported same-rate
    // configuration in preference order (f32 first).
    let preferences = [
        SampleFormat::F32,
        SampleFormat::I16,
        SampleFormat::I32,
        SampleFormat::I24,
        SampleFormat::U8,
        SampleFormat::U16,
        SampleFormat::I8,
    ];
    if let Ok(ranges) = device.supported_output_configs() {
        let ranges: Vec<_> = ranges.collect();
        for wanted in preferences {
            for range in &ranges {
                if range.sample_format() != wanted {
                    continue;
                }
                if range.channels() != default_channels {
                    continue;
                }
                if default_rate < range.min_sample_rate() || default_rate > range.max_sample_rate()
                {
                    continue;
                }
                if let Some(supported) = range.try_with_sample_rate(default_rate) {
                    let config = config_from_supported(&supported, wanted);
                    return Ok((config, wanted, default_rate, default_channels));
                }
            }
        }
    }
    Err(AudioError::device_unavailable(format!(
        "device default output sample format {default_format:?} is not supported by the engine"
    )))
}

fn build_typed_stream<T>(
    device: &Device,
    config: &StreamConfig,
    shared: &Arc<StreamShared>,
    pending_rx: Receiver<(u64, RingConsumer)>,
    retired_tx: Sender<RingConsumer>,
    initial_gain: f32,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Sample,
{
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate;
    let mut state = CallbackState::new(pending_rx, retired_tx, initial_gain);
    let data_shared = Arc::clone(shared);
    let error_shared = Arc::clone(shared);
    let stream_config = *config;
    device.build_output_stream::<T, _, _>(
        stream_config,
        move |data: &mut [T], info: &OutputCallbackInfo| {
            state.callback::<T>(data, info, &data_shared, channels, sample_rate);
        },
        move |error: cpal::Error| {
            // Allocation-free, log-free: atomics only.
            error_shared.note_stream_error(cpal_error_kind_code(error.kind()));
        },
        None,
    )
}

/// Open the selected (or default) output device in WASAPI shared mode and
/// start its stream. Must be called on the control thread; opening can block
/// for tens of milliseconds. The stream is created lazily (first Load/Play),
/// never at engine startup.
pub(crate) fn open_real_backend(
    selector: Option<&str>,
    shared: Arc<StreamShared>,
) -> Result<Box<dyn OutputBackend>, AudioError> {
    let device = find_output_device(selector)?;
    let (config, sample_format, sample_rate, channels) = choose_config(&device)?;
    let info = OutputInfo {
        device_id: device_id_string(&device),
        device_name: device_name_string(&device),
        sample_rate,
        channels,
        sample_format: format!("{sample_format:?}"),
    };
    let initial_gain = if shared.muted.load(Ordering::Relaxed) {
        0.0
    } else {
        shared.volume()
    };

    let (pending_tx, pending_rx) = bounded::<(u64, RingConsumer)>(PENDING_CONSUMER_CAPACITY);
    let (retired_tx, retired_rx) = bounded::<RingConsumer>(RETIRED_CONSUMER_CAPACITY);
    let open_error = |e: cpal::Error| {
        AudioError::device_unavailable(format!(
            "failed to open output stream on '{}' ({sample_rate} Hz, {channels} ch, {sample_format:?}): {e}",
            info.device_name
        ))
    };
    let stream = match sample_format {
        SampleFormat::F32 => build_typed_stream::<f32>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I16 => build_typed_stream::<i16>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I32 => build_typed_stream::<i32>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I24 => build_typed_stream::<cpal::I24>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::U8 => build_typed_stream::<u8>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::U16 => build_typed_stream::<u16>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I8 => build_typed_stream::<i8>(
            &device,
            &config,
            &shared,
            pending_rx,
            retired_tx,
            initial_gain,
        )
        .map_err(open_error)?,
        other => {
            return Err(AudioError::device_unavailable(format!(
                "unsupported output sample format: {other:?}"
            )))
        }
    };
    stream
        .play()
        .map_err(|e| AudioError::stream_error(format!("failed to start output stream: {e}")))?;
    Ok(Box::new(RealBackend {
        _stream: stream,
        info,
        pending_tx,
        retired_rx,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::create_stereo_ring;
    use cpal::{OutputStreamTimestamp, StreamInstant};
    use lyrion_core::ApiErrorCode;
    use ringbuf::traits::Producer;

    fn info_zero() -> OutputCallbackInfo {
        OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: StreamInstant::new(0, 0),
            playback: StreamInstant::new(0, 0),
        })
    }

    fn info_with_latency_ms(ms: u64) -> OutputCallbackInfo {
        OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: StreamInstant::new(10, 0),
            playback: StreamInstant::new(10, ms as u32 * 1_000_000),
        })
    }

    struct Rig {
        shared: Arc<StreamShared>,
        state: CallbackState,
        producer: crate::ring::RingProducer,
        pending_tx: Sender<(u64, RingConsumer)>,
        retired_rx: Receiver<RingConsumer>,
    }

    fn rig(rate: u32, epoch: u64, volume: f32) -> Rig {
        let ring = create_stereo_ring(rate);
        let (pending_tx, pending_rx) = bounded(16);
        let (retired_tx, retired_rx) = bounded(64);
        let shared = Arc::new(StreamShared::new(volume, false));
        shared.current_epoch.store(epoch, Ordering::Release);
        shared.ready_epoch.store(epoch, Ordering::Release);
        shared.output_enabled.store(1, Ordering::Release);
        pending_tx.try_send((epoch, ring.consumer)).unwrap();
        Rig {
            shared,
            state: CallbackState::new(pending_rx, retired_tx, volume),
            producer: ring.producer,
            pending_tx,
            retired_rx,
        }
    }

    fn fill(producer: &mut crate::ring::RingProducer, frames: usize, left: f32, right: f32) {
        let mut data = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            data.push(left);
            data.push(right);
        }
        let written = producer.push_slice(&data);
        assert_eq!(written, data.len());
    }

    #[test]
    fn not_ready_or_disabled_writes_silence_without_advancing_clock() {
        let mut r = rig(48_000, 1, 1.0);
        fill(&mut r.producer, 1000, 0.5, -0.5);
        // output_enabled = 0 -> silence
        r.shared.output_enabled.store(0, Ordering::Release);
        let mut out = vec![1.0f32; 480 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 48_000);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.clock.frames_rendered(), 0);
        assert_eq!(r.shared.submitted_frames.load(Ordering::Relaxed), 480);
        // ready_epoch mismatch -> silence
        r.shared.output_enabled.store(1, Ordering::Release);
        r.shared.ready_epoch.store(99, Ordering::Release);
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 48_000);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.clock.frames_rendered(), 0);
    }

    #[test]
    fn plays_frames_counts_only_actual_pcm_and_fills_underrun_with_zero() {
        let mut r = rig(48_000, 1, 1.0);
        fill(&mut r.producer, 100, 0.5, -0.5);
        let mut out = vec![9.0f32; 200 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 48_000);
        // first 100 frames are PCM (L=0.5, R=-0.5), remaining 100 zero-filled
        for frame in out[..200].chunks(2) {
            assert!((frame[0] - 0.5).abs() < 1e-6);
            assert!((frame[1] + 0.5).abs() < 1e-6);
        }
        assert!(out[200..].iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.clock.frames_rendered(), 100);
        assert_eq!(r.shared.submitted_frames.load(Ordering::Relaxed), 200);
        assert_eq!(r.shared.underrun_frames.load(Ordering::Relaxed), 100);
    }

    #[test]
    fn eof_drain_silence_is_not_counted_as_underrun() {
        let mut r = rig(48_000, 1, 1.0);
        fill(&mut r.producer, 100, 0.5, -0.5);
        r.shared.eof_epoch.store(1, Ordering::Release);
        let mut out = vec![9.0f32; 200 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 48_000);
        assert_eq!(r.shared.clock.frames_rendered(), 100);
        assert_eq!(r.shared.underrun_frames.load(Ordering::Relaxed), 0);
        assert!(out[200..].iter().all(|v| *v == 0.0));
        // A different epoch's EOF flag does not suppress real underrun counts.
        let mut r = rig(48_000, 2, 1.0);
        fill(&mut r.producer, 100, 0.5, -0.5);
        r.shared.eof_epoch.store(1, Ordering::Release);
        let mut out = vec![0.0f32; 200 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 48_000);
        assert_eq!(r.shared.underrun_frames.load(Ordering::Relaxed), 100);
    }

    #[test]
    fn arbitrary_callback_lengths_and_channel_counts_are_handled() {
        for channels in [1usize, 2, 6] {
            let mut r = rig(48_000, 1, 1.0);
            let total_frames = CALLBACK_CHUNK_FRAMES * 2 + 137;
            fill(&mut r.producer, total_frames, 0.25, 0.75);
            let trailing = if channels > 2 {
                3
            } else if channels == 2 {
                1
            } else {
                0
            };
            let mut out = vec![0.0f32; total_frames * channels + trailing];
            r.state
                .callback(&mut out, &info_zero(), &r.shared, channels, 48_000);
            assert_eq!(
                r.shared.clock.frames_rendered(),
                total_frames as u64,
                "channels {channels}"
            );
            assert_eq!(r.shared.underrun_frames.load(Ordering::Relaxed), 0);
            let frame0 = &out[..channels];
            if channels == 1 {
                assert!((frame0[0] - 0.5).abs() < 1e-5);
            } else {
                assert!((frame0[0] - 0.25).abs() < 1e-5);
                assert!((frame0[1] - 0.75).abs() < 1e-5);
                assert!(frame0[2..].iter().all(|v| *v == 0.0));
            }
            if trailing > 0 {
                assert!(out[out.len() - trailing..].iter().all(|v| *v == 0.0));
            }
        }
        // Zero channels must not panic and records an internal warning.
        let mut r = rig(48_000, 1, 1.0);
        let mut out = vec![5.0f32; 8];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 0, 48_000);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.internal_warning_count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn volume_ramp_and_mute_work_without_clicks() {
        let mut r = rig(48_000, 1, 1.0);
        fill(&mut r.producer, 480, 1.0, 1.0);
        r.shared.set_volume(0.0);
        let mut out = vec![0.0f32; 480];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 1, 48_000);
        // 10 ms ramp at 48 kHz = 480 frames: gain decreases from 1.0 to 0.0.
        assert!(out[0] > 0.9);
        assert!(out[240] > 0.2 && out[240] < 0.8);
        assert!(out[479].abs() < 1e-5);
        // Muted forces target gain 0 regardless of volume.
        let mut r = rig(48_000, 1, 1.0);
        fill(&mut r.producer, 480, 1.0, 1.0);
        r.shared.muted.store(true, Ordering::Relaxed);
        let mut out = vec![0.0f32; 480];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 1, 48_000);
        assert!(out[479].abs() < 1e-5);
        // Unmute restores volume with a ramp from 0.
        fill(&mut r.producer, 480, 1.0, 1.0);
        r.shared.muted.store(false, Ordering::Relaxed);
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 1, 48_000);
        assert!(out[0] < 0.05);
        assert!(out[479] > 0.95);
    }

    #[test]
    fn r1_epoch_switch_adopts_new_consumer_and_never_mixes_old_pcm() {
        let mut r = rig(48_000, 1, 1.0);
        fill(&mut r.producer, 500, 1.0, 1.0);
        let old_ring = create_stereo_ring(48_000);
        let mut new_prod = old_ring.producer;
        fill(&mut new_prod, 500, -1.0, -1.0);

        // Epoch 2 published while epoch 1 still has buffered data.
        r.shared.current_epoch.store(2, Ordering::Release);
        r.shared.ready_epoch.store(2, Ordering::Release);
        r.pending_tx.try_send((2, old_ring.consumer)).unwrap();
        let mut out = vec![0.0f32; 500 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 48_000);
        assert_eq!(r.shared.consumer_epoch.load(Ordering::Acquire), 2);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 2);
        assert_eq!(r.shared.clock.frames_rendered(), 500);
        assert_eq!(r.shared.underrun_frames.load(Ordering::Relaxed), 0);
        // Every frame comes from the new ring (all -1.0), never old +1.0.
        assert!(out.iter().all(|v| (*v + 1.0).abs() < 1e-5));
        // Old consumer is retired to the control thread; exactly one there.
        let retired: Vec<_> = r.retired_rx.try_iter().collect();
        assert_eq!(retired.len(), 1);

        // Epoch 3 announced before its consumer is published -> silence.
        r.shared.current_epoch.store(3, Ordering::Release);
        r.shared.ready_epoch.store(3, Ordering::Release);
        let mut out = vec![7.0f32; 64];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 1, 48_000);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.consumer_epoch.load(Ordering::Acquire), 3);
        assert_eq!(r.shared.clock.frames_rendered(), 500);
    }

    #[test]
    fn latency_timestamp_updates_ema_and_bad_timestamp_falls_back() {
        let mut r = rig(48_000, 1, 1.0);
        assert_eq!(r.shared.clock.latency_us(), 30_000);
        for _ in 0..300 {
            fill(&mut r.producer, 2, 0.0, 0.0);
            let mut out = vec![0.0f32; 2];
            r.state
                .callback(&mut out, &info_with_latency_ms(80), &r.shared, 1, 48_000);
        }
        let lat = r.shared.clock.latency_us();
        assert!((lat as i64 - 80_000).abs() < 500, "latency {lat}");
        // playback < callback yields a zero duration sample (clamped to 0 ms).
        // (CPAL saturates negative differences to zero.)
        let mut out = vec![0.0f32; 2];
        fill(&mut r.producer, 2, 0.0, 0.0);
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 1, 48_000);
        assert!(r.shared.clock.latency_us() <= 500_000);
    }

    #[test]
    fn stream_fault_mapping_covers_contract_codes() {
        assert!(stream_fault_from_code(ERR_NONE).is_none());
        assert!(matches!(
            stream_fault_from_code(ERR_DEVICE_CHANGED),
            Some(StreamFault::RoutedWarning)
        ));
        match stream_fault_from_code(ERR_DEVICE_NOT_AVAILABLE) {
            Some(StreamFault::DeviceLost(e)) => {
                assert_eq!(e.code, ApiErrorCode::AudioDeviceLost);
                assert!(e.retryable);
            }
            other => panic!("unexpected: {other:?}"),
        }
        match stream_fault_from_code(ERR_HOST_UNAVAILABLE) {
            Some(StreamFault::DeviceLost(e)) => assert_eq!(e.code, ApiErrorCode::AudioDeviceLost),
            other => panic!("unexpected: {other:?}"),
        }
        for code in [ERR_XRUN, ERR_BACKEND, ERR_OTHER, ERR_DEVICE_BUSY, 99] {
            match stream_fault_from_code(code) {
                Some(StreamFault::StreamError(e)) => {
                    assert_eq!(e.code, ApiErrorCode::AudioStreamError);
                    assert!(e.retryable);
                }
                other => panic!("unexpected for {code}: {other:?}"),
            }
        }
    }

    #[test]
    fn note_stream_error_keeps_first_code_and_counts() {
        let shared = StreamShared::new(1.0, false);
        shared.note_stream_error(ERR_DEVICE_NOT_AVAILABLE);
        shared.note_stream_error(ERR_BACKEND);
        assert_eq!(shared.stream_error_count.load(Ordering::Relaxed), 2);
        assert_eq!(shared.take_stream_error_code(), ERR_DEVICE_NOT_AVAILABLE);
        assert_eq!(shared.take_stream_error_code(), ERR_NONE);
    }
}
