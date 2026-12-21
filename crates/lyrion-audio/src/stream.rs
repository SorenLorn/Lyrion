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
//!   preallocated SPSC ring (`HeapRb`); the old consumer is returned to the
//!   control thread through another bounded preallocated SPSC ring plus a
//!   fixed-size overflow area. The callback never drops a `Consumer` on any
//!   path: if both the retired ring and the overflow area are full, the
//!   callback keeps the old consumer and defers adopting the new one
//!   (`held_new`), outputting silence (no old PCM can mix into the new epoch)
//!   until the control thread drains retired consumers. Remaining consumers
//!   are released by the control thread, or on explicit stream teardown
//!   (`CallbackState::drop` hands them to the retired ring; the ring is then
//!   dropped on the control thread).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    BufferSize, Device, ErrorKind as CpalErrorKind, FromSample, OutputCallbackInfo, Sample,
    SampleFormat, SizedSample, Stream, StreamConfig,
};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::clock::{ema_latency_us, latency_sample_from_duration_ms, ClockModel};
use crate::error::AudioError;
use crate::ring::RingConsumer;

/// Callback processing chunk size in frames. This is a bounded-work chunking
/// strategy, not a claim about the maximum CPAL callback length.
pub const CALLBACK_CHUNK_FRAMES: usize = 1024;
/// Volume ramp duration (linear per-frame ramp to target gain).
pub const VOLUME_RAMP_MS: f32 = 10.0;
/// Pending consumers control -> callback (preallocated SPSC ring capacity).
pub(crate) const PENDING_CONSUMER_CAPACITY: usize = 32;
/// Retired consumers callback -> control (preallocated SPSC ring capacity).
/// Large enough to hold every consumer the callback can own at teardown plus
/// queued retirees (`RETIRED_OVERFLOW_CAPACITY + 2`) without dropping.
pub(crate) const RETIRED_CONSUMER_CAPACITY: usize = 128;
/// Fixed parking area in `CallbackState` used when the retired ring is full.
/// One consumer can be retired per adopted pending consumer; a callback adopts
/// at most `PENDING_CONSUMER_CAPACITY` pending consumers, so this capacity is
/// sufficient even if the retired ring starts full.
pub(crate) const RETIRED_OVERFLOW_CAPACITY: usize = PENDING_CONSUMER_CAPACITY + 2;

/// A pending consumer publication: `(epoch, consumer)`.
pub(crate) type PendingConsumer = (u64, RingConsumer);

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
/// the callback itself never resizes, allocates, frees, blocks or logs.
///
/// Ownership invariant: the callback holds every `RingConsumer` it receives
/// until it is moved either into `retired_prod` (preallocated SPSC ring,
/// drained and dropped by the control thread) or into `retired_overflow`.
/// There is no `drop` of a `RingConsumer` on any callback path.
pub(crate) struct CallbackState {
    pending_cons: HeapCons<PendingConsumer>,
    retired_prod: HeapProd<RingConsumer>,
    consumer: Option<PendingConsumer>,
    /// A consumer already popped from `pending_cons` that could not be adopted
    /// yet because the old consumer could not be retired (retired ring and
    /// overflow area both full). Capacity is one; while occupied the callback
    /// does not pop further pending consumers. Output stays silent (epoch
    /// isolation) until the control thread frees retired capacity.
    held_new: Option<PendingConsumer>,
    retired_overflow: [Option<RingConsumer>; RETIRED_OVERFLOW_CAPACITY],
    local_epoch: u64,
    gain: f32,
    scratch: Vec<f32>,
}

impl CallbackState {
    pub fn new(
        pending_cons: HeapCons<PendingConsumer>,
        retired_prod: HeapProd<RingConsumer>,
        initial_gain: f32,
    ) -> Self {
        Self {
            pending_cons,
            retired_prod,
            consumer: None,
            held_new: None,
            retired_overflow: std::array::from_fn(|_| None),
            local_epoch: 0,
            gain: if initial_gain.is_finite() {
                initial_gain.clamp(0.0, 1.0)
            } else {
                1.0
            },
            scratch: vec![0.0f32; CALLBACK_CHUNK_FRAMES * 2],
        }
    }

    fn overflow_has_free(&self) -> bool {
        self.retired_overflow.iter().any(Option::is_none)
    }

    fn park_overflow(&mut self, old: RingConsumer) -> Result<(), RingConsumer> {
        for slot in self.retired_overflow.iter_mut() {
            if slot.is_none() {
                *slot = Some(old);
                return Ok(());
            }
        }
        Err(old)
    }

    /// Hand `old` to the control thread. Non-blocking, allocation-free and
    /// drop-free: on failure the caller still owns `old` and must restore or
    /// keep it (see `adopt_pending`).
    fn try_retire(&mut self, old: RingConsumer) -> Result<(), RingConsumer> {
        match self.retired_prod.try_push(old) {
            Ok(()) => Ok(()),
            Err(old) => self.park_overflow(old),
        }
    }

    /// Move parked consumers into the retired ring as space becomes available.
    /// On a full ring the item is restored to its own slot and draining stops;
    /// no item is ever dropped here.
    fn drain_overflow(&mut self) {
        for slot in self.retired_overflow.iter_mut() {
            let Some(old) = slot.take() else {
                continue;
            };
            match self.retired_prod.try_push(old) {
                Ok(()) => {}
                Err(old) => {
                    *slot = Some(old);
                    break;
                }
            }
        }
    }

    /// Adopt pending consumers for newer epochs. Every old consumer is moved
    /// into the retired ring or the overflow area; if neither has room the old
    /// consumer is restored to `self.consumer` and the new consumer stays in
    /// `held_new` (nothing is dropped, nothing blocks, and the old epoch is
    /// never consumed once `current_epoch` advanced because the consumer epoch
    /// no longer matches).
    fn adopt_pending(&mut self, shared: &StreamShared) {
        self.drain_overflow();
        let mut adopts = 0usize;
        while adopts < PENDING_CONSUMER_CAPACITY {
            if self.held_new.is_none() {
                // Do not pop a new consumer unless an old one (if any) can be
                // parked even if the retired ring is currently full.
                if self.consumer.is_some()
                    && !self.overflow_has_free()
                    && self.retired_prod.is_full()
                {
                    break;
                }
                match self.pending_cons.try_pop() {
                    Some(item) => self.held_new = Some(item),
                    None => break,
                }
            }
            if self.held_new.is_none() {
                break;
            }
            if let Some((old_epoch, old)) = self.consumer.take() {
                if let Err(old) = self.try_retire(old) {
                    // No storage for the old consumer this callback: keep it
                    // active (output stays silent because the epoch no longer
                    // matches) and retain the new consumer for the next call.
                    self.consumer = Some((old_epoch, old));
                    break;
                }
            }
            let Some((epoch, consumer)) = self.held_new.take() else {
                break;
            };
            self.consumer = Some((epoch, consumer));
            shared.adopted_epoch.fetch_max(epoch, Ordering::Release);
            adopts += 1;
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

        // Adopt any newly published R1 consumer(s). Bounded, allocation-free,
        // drop-free; see `adopt_pending`.
        self.adopt_pending(shared);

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

impl Drop for CallbackState {
    fn drop(&mut self) {
        // Explicit teardown path only: CPAL drops the data callback closure on
        // its worker thread after the audio loop has exited (the control
        // thread joins that worker inside `Stream::drop`), and tests drop it
        // on the test thread. This is never executed inside the real-time
        // callback. Hand remaining consumers to the control thread through
        // the preallocated retired ring; the ring is drained/dropped by the
        // control thread. Capacity is sized so this succeeds after the control
        // thread has drained retired consumers before closing the stream; if
        // it is ever full, the remainder is released here on the teardown
        // thread (never in the callback).
        if let Some((_, consumer)) = self.consumer.take() {
            let _ = self.retired_prod.try_push(consumer);
        }
        if let Some((_, consumer)) = self.held_new.take() {
            let _ = self.retired_prod.try_push(consumer);
        }
        for slot in self.retired_overflow.iter_mut() {
            if let Some(consumer) = slot.take() {
                let _ = self.retired_prod.try_push(consumer);
            }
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
    fn publish_consumer(&mut self, epoch: u64, consumer: RingConsumer) -> Result<(), RingConsumer>;
    fn drain_retired(&mut self, out: &mut Vec<RingConsumer>);
    fn close(self: Box<Self>);
}

pub(crate) struct RealBackend {
    /// Dropped first on the control thread: CPAL stops the worker thread and
    /// drops the callback closure (which hands any remaining consumers to the
    /// retired ring in `CallbackState::drop`).
    _stream: Stream,
    info: OutputInfo,
    pending_prod: HeapProd<PendingConsumer>,
    /// Dropped last on the control thread, releasing any consumers queued by
    /// the callback or handed over during callback teardown.
    retired_cons: HeapCons<RingConsumer>,
}

impl Drop for RealBackend {
    fn drop(&mut self) {
        // Runs on the control thread before the fields drop. Release consumers
        // already queued by the callback so the retired ring has room for the
        // consumers handed over during `CallbackState::drop` (stream teardown).
        while let Some(consumer) = self.retired_cons.try_pop() {
            drop(consumer);
        }
    }
}

impl OutputBackend for RealBackend {
    fn info(&self) -> OutputInfo {
        self.info.clone()
    }

    fn publish_consumer(&mut self, epoch: u64, consumer: RingConsumer) -> Result<(), RingConsumer> {
        match self.pending_prod.try_push((epoch, consumer)) {
            Ok(()) => Ok(()),
            Err((_, consumer)) => Err(consumer),
        }
    }

    fn drain_retired(&mut self, out: &mut Vec<RingConsumer>) {
        while let Some(consumer) = self.retired_cons.try_pop() {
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
    pending_cons: HeapCons<PendingConsumer>,
    retired_prod: HeapProd<RingConsumer>,
    initial_gain: f32,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32> + Sample,
{
    let channels = config.channels as usize;
    let sample_rate = config.sample_rate;
    let mut state = CallbackState::new(pending_cons, retired_prod, initial_gain);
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

    let pending_ring = HeapRb::<PendingConsumer>::new(PENDING_CONSUMER_CAPACITY);
    let (pending_prod, pending_cons) = pending_ring.split();
    let retired_ring = HeapRb::<RingConsumer>::new(RETIRED_CONSUMER_CAPACITY);
    let (retired_prod, retired_cons) = retired_ring.split();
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
            pending_cons,
            retired_prod,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I16 => build_typed_stream::<i16>(
            &device,
            &config,
            &shared,
            pending_cons,
            retired_prod,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I32 => build_typed_stream::<i32>(
            &device,
            &config,
            &shared,
            pending_cons,
            retired_prod,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I24 => build_typed_stream::<cpal::I24>(
            &device,
            &config,
            &shared,
            pending_cons,
            retired_prod,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::U8 => build_typed_stream::<u8>(
            &device,
            &config,
            &shared,
            pending_cons,
            retired_prod,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::U16 => build_typed_stream::<u16>(
            &device,
            &config,
            &shared,
            pending_cons,
            retired_prod,
            initial_gain,
        )
        .map_err(open_error)?,
        SampleFormat::I8 => build_typed_stream::<i8>(
            &device,
            &config,
            &shared,
            pending_cons,
            retired_prod,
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
        pending_prod,
        retired_cons,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::create_stereo_ring;
    use cpal::{OutputStreamTimestamp, StreamInstant};
    use lyrion_core::ApiErrorCode;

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
        pending_prod: HeapProd<PendingConsumer>,
        retired_cons: HeapCons<RingConsumer>,
        rate: u32,
    }

    fn rig(rate: u32, epoch: u64, volume: f32) -> Rig {
        let ring = create_stereo_ring(rate);
        let pending_ring = HeapRb::<PendingConsumer>::new(PENDING_CONSUMER_CAPACITY);
        let (mut pending_prod, pending_cons) = pending_ring.split();
        let retired_ring = HeapRb::<RingConsumer>::new(RETIRED_CONSUMER_CAPACITY);
        let (retired_prod, retired_cons) = retired_ring.split();
        let shared = Arc::new(StreamShared::new(volume, false));
        shared.current_epoch.store(epoch, Ordering::Release);
        shared.ready_epoch.store(epoch, Ordering::Release);
        shared.output_enabled.store(1, Ordering::Release);
        assert!(pending_prod.try_push((epoch, ring.consumer)).is_ok());
        Rig {
            shared,
            state: CallbackState::new(pending_cons, retired_prod, volume),
            producer: ring.producer,
            pending_prod,
            retired_cons,
            rate,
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

    /// Create a filled ring for `epoch`, publish it through the pending ring,
    /// and keep the producer alive in `rig.producer`.
    fn publish_filled(rig: &mut Rig, epoch: u64, frames: usize, value: f32) -> bool {
        let mut ring = create_stereo_ring(rig.rate);
        if frames > 0 {
            fill(&mut ring.producer, frames, value, value);
        }
        if rig.pending_prod.try_push((epoch, ring.consumer)).is_err() {
            return false;
        }
        rig.producer = ring.producer;
        rig.shared.current_epoch.store(epoch, Ordering::Release);
        rig.shared.ready_epoch.store(epoch, Ordering::Release);
        true
    }

    fn drain_retired(rig: &mut Rig) -> Vec<RingConsumer> {
        let mut out = Vec::new();
        while let Some(consumer) = rig.retired_cons.try_pop() {
            out.push(consumer);
        }
        out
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
        assert!(r.pending_prod.try_push((2, old_ring.consumer)).is_ok());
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
        let retired = drain_retired(&mut r);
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

    #[test]
    fn retired_full_parks_in_overflow_and_drains_without_loss() {
        let mut r = rig(8_000, 1, 1.0);
        // Adopt the initial epoch-1 consumer so the pending ring starts empty.
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        let mut epoch = 1u64;
        // Four batches of PENDING_CONSUMER_CAPACITY epochs fill the retired
        // ring exactly to capacity (128 retired, current epoch 129).
        for _ in 0..4 {
            for _ in 0..PENDING_CONSUMER_CAPACITY {
                epoch += 1;
                assert!(publish_filled(&mut r, epoch, 64, 0.1));
            }
            let mut out = vec![0.0f32; 32 * 2];
            r.state
                .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        }
        assert_eq!(epoch, 129);
        assert_eq!(r.retired_cons.occupied_len(), RETIRED_CONSUMER_CAPACITY);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 129);

        // Next epoch: retired ring is full, so old epoch 129's consumer is
        // parked in the fixed overflow area and epoch 130 is adopted.
        epoch += 1;
        assert!(publish_filled(&mut r, epoch, 64, 0.2));
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 130);
        assert_eq!(r.retired_cons.occupied_len(), RETIRED_CONSUMER_CAPACITY);

        // Control drains the retired ring; the next callback flushes the
        // parked consumer into the retired ring (not dropped in callback).
        let drained = drain_retired(&mut r);
        assert_eq!(drained.len(), RETIRED_CONSUMER_CAPACITY);
        drop(drained);
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        let flushed = drain_retired(&mut r);
        assert_eq!(
            flushed.len(),
            1,
            "overflow consumer must be handed to the control thread, not dropped"
        );
        drop(flushed);
        assert_eq!(r.retired_cons.occupied_len(), 0);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 130);
    }

    #[test]
    fn overflow_full_defers_adoption_without_drop_and_isolates_epochs() {
        let mut r = rig(8_000, 1, 1.0);
        // Adopt the initial epoch-1 consumer so the pending ring starts empty.
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        let mut epoch = 1u64;
        for _ in 0..4 {
            for _ in 0..PENDING_CONSUMER_CAPACITY {
                epoch += 1;
                assert!(publish_filled(&mut r, epoch, 64, 0.1));
            }
            let mut out = vec![0.0f32; 32 * 2];
            r.state
                .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        }
        assert_eq!(epoch, 129);
        assert_eq!(r.retired_cons.occupied_len(), RETIRED_CONSUMER_CAPACITY);

        // Batch A (epochs 130..=161): retired ring full; all 32 old consumers
        // are parked in overflow (capacity 34).
        for _ in 0..PENDING_CONSUMER_CAPACITY {
            epoch += 1;
            assert!(publish_filled(&mut r, epoch, 64, 0.1));
        }
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        assert_eq!(epoch, 161);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 161);

        // Batch B (epochs 162..=193): only 2 more old consumers fit in the
        // overflow area; the callback then stops adopting, leaving the rest in
        // the pending ring (nothing dropped, nothing blocking).
        for _ in 0..PENDING_CONSUMER_CAPACITY {
            epoch += 1;
            assert!(publish_filled(&mut r, epoch, 64, 0.75));
        }
        assert_eq!(epoch, 193);
        let rendered_before = r.shared.clock.frames_rendered();
        let mut out = vec![7.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        // Consumer epoch (163) != current_epoch (193): silence, no old PCM leak.
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 163);
        assert_eq!(r.shared.clock.frames_rendered(), rendered_before);
        assert_eq!(r.retired_cons.occupied_len(), RETIRED_CONSUMER_CAPACITY);

        // A second callback while still blocked cannot progress, and still
        // does not drop or panic.
        let mut out = vec![7.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 163);

        // Control drains retired consumers (non-RT); the next callback flushes
        // the overflow and adopts all pending consumers up to epoch 193.
        let mut total_retired = drain_retired(&mut r).len();
        assert_eq!(total_retired, RETIRED_CONSUMER_CAPACITY);
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 193);
        // New epoch's PCM (0.75) is emitted; no old-epoch PCM is mixed in.
        assert!(out.iter().all(|v| (*v - 0.75).abs() < 1e-5));
        total_retired += drain_retired(&mut r).len();
        // 1 initial + 192 new consumers = 193; 1 remains active in the callback,
        // the other 192 were handed to the control thread.
        assert_eq!(total_retired, 192);
        assert_eq!(r.pending_prod.occupied_len(), 0);
    }

    #[test]
    fn pending_ring_full_rejects_publish_without_corruption() {
        let mut r = rig(8_000, 1, 1.0);
        // Adopt the initial epoch-1 consumer so the pending ring starts empty.
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        let mut epoch = 1u64;
        for _ in 0..PENDING_CONSUMER_CAPACITY {
            epoch += 1;
            assert!(publish_filled(&mut r, epoch, 64, 0.25));
        }
        assert_eq!(r.pending_prod.occupied_len(), PENDING_CONSUMER_CAPACITY);
        // Pending ring full: publish is rejected; the consumer is returned to
        // the control side (dropped on the test/control thread, not callback).
        let ring = create_stereo_ring(8_000);
        assert!(r.pending_prod.try_push((epoch + 1, ring.consumer)).is_err());
        drop(ring.producer);

        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), epoch);
        assert!(out.iter().all(|v| (*v - 0.25).abs() < 1e-5));
        assert_eq!(r.pending_prod.occupied_len(), 0);
        let retired = drain_retired(&mut r);
        assert_eq!(retired.len(), PENDING_CONSUMER_CAPACITY);
    }

    #[test]
    fn callback_state_drop_hands_remaining_consumers_to_retired_ring() {
        let mut r = rig(8_000, 1, 1.0);
        // Adopt the initial epoch-1 consumer so the pending ring starts empty.
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        let mut epoch = 1u64;
        // Fill retired ring (128) + overflow (32): batches 1..=5 leave current
        // epoch 161 and overflow holding epochs 129..=160.
        for _ in 0..5 {
            for _ in 0..PENDING_CONSUMER_CAPACITY {
                epoch += 1;
                assert!(publish_filled(&mut r, epoch, 64, 0.1));
            }
            let mut out = vec![0.0f32; 32 * 2];
            r.state
                .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        }
        // Batch 6: overflow takes 2 more (161, 162), adopts epoch 163 and
        // leaves 30 consumers in the pending ring (164..=193).
        for _ in 0..PENDING_CONSUMER_CAPACITY {
            epoch += 1;
            assert!(publish_filled(&mut r, epoch, 64, 0.1));
        }
        let mut out = vec![0.0f32; 32 * 2];
        r.state
            .callback(&mut out, &info_zero(), &r.shared, 2, 8_000);
        assert_eq!(epoch, 193);
        assert_eq!(r.shared.adopted_epoch.load(Ordering::Acquire), 163);
        assert_eq!(r.retired_cons.occupied_len(), RETIRED_CONSUMER_CAPACITY);
        assert_eq!(r.pending_prod.occupied_len(), 30);

        // Control drains retired first (as engine close_backend does), then
        // CallbackState is dropped (explicit teardown path, not callback).
        let drained = drain_retired(&mut r);
        assert_eq!(drained.len(), RETIRED_CONSUMER_CAPACITY);
        drop(drained);
        let Rig {
            shared: _,
            state,
            producer: _producer,
            pending_prod,
            retired_cons,
            rate: _,
        } = r;
        drop(state);
        // Drop handed current (163) + 34 overflow consumers to the retired ring.
        assert_eq!(retired_cons.occupied_len(), 35);
        assert_eq!(pending_prod.occupied_len(), 30);
        // Control-thread drops release the remaining consumers/rings.
        drop(retired_cons);
        drop(pending_prod);
    }
}
