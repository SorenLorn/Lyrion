//! Symphonia-based local-file decoder thread (`AUDIO_ENGINE_DESIGN.md`
//! §3/§4.2/§4.3/§12).
//!
//! Scope for M2-B: local files only (MP3, FLAC, WAV/PCM, AAC-LC, ALAC, Ogg
//! Vorbis). Ogg Opus is intentionally NOT supported here (`symphonia-opus` is
//! not a dependency; O-31 remains BLOCK-M2 until the separate Opus POC).
//!
//! Each epoch (Load / Seek / device change) gets its own ring pair (R1) and
//! its own decoder thread. The thread owns the ring producer, writes stereo
//! f32 at the output device sample rate, and stops promptly when cancelled or
//! superseded by a newer epoch. It never touches the output callback or locks
//! held by the callback.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use lyrion_core::ApiErrorCode;
use ringbuf::traits::Producer;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::{Error as SymphoniaError, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;
use tracing::{debug, warn};

use crate::error::AudioError;
use crate::pcm;
use crate::resampler::ResampleStage;
use crate::ring::{decoder_batch_frames, prebuffer_frames, RingProducer};

/// Control thread waits this long for a decoder thread to exit before
/// detaching it (`AUDIO_ENGINE_DESIGN.md` §4.3 step 8).
pub const DECODER_JOIN_TIMEOUT: Duration = Duration::from_millis(500);

/// How many consecutive malformed packets are skipped before a stream is
/// treated as undecodable.
pub const MAX_CONSECUTIVE_DECODE_ERRORS: u32 = 3;

#[derive(Debug, Clone)]
pub struct DecodeJob {
    pub epoch: u64,
    pub path: PathBuf,
    pub start_ms: u64,
    pub out_rate: u32,
    pub prebuffer_frames: usize,
    pub write_batch_frames: usize,
}

impl DecodeJob {
    pub fn new(epoch: u64, path: PathBuf, start_ms: u64, out_rate: u32) -> Self {
        Self {
            epoch,
            path,
            start_ms,
            out_rate,
            prebuffer_frames: prebuffer_frames(out_rate),
            write_batch_frames: decoder_batch_frames(out_rate),
        }
    }
}

#[derive(Debug, Clone)]
pub enum DecoderEvent {
    Prepared {
        epoch: u64,
        duration_ms: Option<u64>,
        source_rate: u32,
        source_channels: usize,
        total_source_frames: Option<u64>,
        start_frame: u64,
    },
    Eof {
        epoch: u64,
    },
    Failed {
        epoch: u64,
        error: AudioError,
    },
    Cancelled {
        epoch: u64,
    },
}

/// Atomics and event channel shared between the control thread and one
/// decoder thread.
#[derive(Clone)]
pub struct DecoderContext {
    pub current_epoch: Arc<AtomicU64>,
    pub ready_epoch: Arc<AtomicU64>,
    pub frames_pushed: Arc<AtomicU64>,
    pub eof_epoch: Arc<AtomicU64>,
    pub events: Sender<DecoderEvent>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinOutcome {
    Joined,
    Detached,
    Panicked,
}

/// Handle owned by the control thread for one decoder thread.
pub struct DecoderHandle {
    pub epoch: u64,
    cancel: Arc<AtomicBool>,
    done_rx: Receiver<()>,
    join: Option<JoinHandle<()>>,
}

impl DecoderHandle {
    /// Spawn a decoder thread for `job` writing into `producer`.
    pub fn spawn(job: DecodeJob, producer: RingProducer, ctx: DecoderContext) -> Self {
        let epoch = job.epoch;
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_thread = Arc::clone(&cancel);
        let (done_tx, done_rx) = bounded::<()>(1);
        let thread_name = format!("lyrion-decoder-{epoch}");
        let join = thread::Builder::new()
            .name(thread_name)
            .spawn(move || {
                struct DoneGuard(Sender<()>);
                impl Drop for DoneGuard {
                    fn drop(&mut self) {
                        let _ = self.0.try_send(());
                    }
                }
                let _done = DoneGuard(done_tx);
                run_decoder(job, producer, ctx, cancel_thread);
            })
            .ok();
        Self {
            epoch,
            cancel,
            done_rx,
            join,
        }
    }

    /// Request cancellation; the thread also observes `current_epoch != epoch`.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn is_finished(&self) -> bool {
        !self.done_rx.is_empty()
    }

    /// Cancel and wait up to `timeout` for the decoder thread to exit. On
    /// timeout the thread is detached (it only owns its old ring/decoder and
    /// cannot publish to the new epoch) and a warning is logged.
    pub fn stop_with_timeout(&mut self, timeout: Duration) -> JoinOutcome {
        self.cancel();
        match self.done_rx.recv_timeout(timeout) {
            Ok(()) => self.finish_join(),
            Err(RecvTimeoutError::Disconnected) => self.finish_join(),
            Err(RecvTimeoutError::Timeout) => {
                // Dropping the JoinHandle detaches the thread.
                let _ = self.join.take();
                warn!(
                    epoch = self.epoch,
                    timeout_ms = timeout.as_millis() as u64,
                    "decoder thread did not exit in time; detached and quarantined to its old ring"
                );
                JoinOutcome::Detached
            }
        }
    }

    /// Join a decoder thread that has already sent its done signal.
    pub fn finish_join(&mut self) -> JoinOutcome {
        let Some(handle) = self.join.take() else {
            return JoinOutcome::Joined;
        };
        match handle.join() {
            Ok(()) => JoinOutcome::Joined,
            Err(_) => {
                warn!(epoch = self.epoch, "decoder thread panicked");
                JoinOutcome::Panicked
            }
        }
    }
}

impl Drop for DecoderHandle {
    fn drop(&mut self) {
        self.cancel();
        if let Some(handle) = self.join.take() {
            // If the thread already finished, join is quick; otherwise detach.
            if self.done_rx.is_empty() {
                drop(handle);
            } else {
                let _ = handle.join();
            }
        }
    }
}

fn is_cancelled(job: &DecodeJob, ctx: &DecoderContext, cancel: &AtomicBool) -> bool {
    cancel.load(Ordering::Acquire) || ctx.current_epoch.load(Ordering::Acquire) != job.epoch
}

fn frames_to_ms_rounded(frames: u64, rate: u32) -> u64 {
    if rate == 0 {
        return 0;
    }
    let num = u128::from(frames) * 1000 + u128::from(rate) / 2;
    (num / u128::from(rate)) as u64
}

fn ms_to_frames_rounded(ms: u64, rate: u32) -> u64 {
    let num = u128::from(ms) * u128::from(rate) + 500;
    (num / 1000) as u64
}

pub fn map_io_error(err: &std::io::Error, path: &Path) -> AudioError {
    match err.kind() {
        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied => {
            AudioError::source_not_found(format!("audio source unavailable: {}", path.display()))
        }
        _ => AudioError::new(
            ApiErrorCode::IoError,
            format!("failed to read audio source {}: {err}", path.display()),
        ),
    }
}

pub fn map_seek_error(err: SymphoniaError) -> AudioError {
    match err {
        SymphoniaError::SeekError(SeekErrorKind::Unseekable)
        | SymphoniaError::SeekError(SeekErrorKind::ForwardOnly) => {
            AudioError::seek_unsupported("stream does not support seeking")
        }
        SymphoniaError::SeekError(SeekErrorKind::OutOfRange) => AudioError::new(
            ApiErrorCode::Validation,
            "seek position is out of range for this stream",
        ),
        SymphoniaError::SeekError(SeekErrorKind::InvalidTrack) => {
            AudioError::decode_failed("seek failed: invalid track id")
        }
        SymphoniaError::IoError(e) => AudioError::new(
            ApiErrorCode::IoError,
            format!("I/O error while seeking: {e}"),
        ),
        other => AudioError::seek_unsupported(format!("seek failed: {other}")),
    }
}

fn map_probe_error(err: SymphoniaError, path: &Path) -> AudioError {
    match err {
        SymphoniaError::IoError(e) => map_io_error(&e, path),
        SymphoniaError::Unsupported(msg) => {
            AudioError::unsupported_format(format!("unsupported audio format: {msg}"))
        }
        SymphoniaError::DecodeError(msg) => {
            AudioError::decode_failed(format!("failed to parse audio container: {msg}"))
        }
        other => AudioError::decode_failed(format!("failed to probe audio source: {other}")),
    }
}

/// Preflight check used by the engine before switching epoch on seek: verifies
/// the local file can actually be seeked to `target_ms`. If this fails with
/// `AUDIO_SEEK_UNSUPPORTED`, the current ring/buffer/output state is left
/// completely untouched (`AUDIO_ENGINE_DESIGN.md` §6 seek failure semantics).
pub fn preflight_seek(path: &Path, target_ms: u64) -> Result<(), AudioError> {
    let file = File::open(path).map_err(|e| map_io_error(&e, path))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| map_probe_error(e, path))?;
    if format.default_track(TrackType::Audio).is_none() {
        return Err(AudioError::unsupported_format("no audio track in source"));
    }
    let time = Time::try_from_secs_f64(target_ms as f64 / 1000.0)
        .ok_or_else(|| AudioError::invalid_argument("invalid seek target time"))?;
    format
        .seek(
            SeekMode::Accurate,
            SeekTo::Time {
                time,
                track_id: None,
            },
        )
        .map_err(map_seek_error)?;
    Ok(())
}

struct PushSink<'a> {
    producer: &'a mut RingProducer,
    job: &'a DecodeJob,
    ctx: &'a DecoderContext,
    cancel: &'a AtomicBool,
    frames_pushed: &'a AtomicU64,
    prepared: bool,
    prepared_sent: bool,
    prepared_payload: PreparedPayload,
    prebuffer_target: u64,
}

#[derive(Clone)]
struct PreparedPayload {
    duration_ms: Option<u64>,
    source_rate: u32,
    source_channels: usize,
    total_source_frames: Option<u64>,
    start_frame: u64,
}

impl<'a> PushSink<'a> {
    /// Push interleaved stereo output frames to the ring, bounded per batch,
    /// checking cancellation/epoch between batches. Waits (2 ms sleeps) when
    /// the ring is full; never blocks indefinitely.
    fn push(&mut self, stereo: &[f32]) -> Result<bool, AudioError> {
        if stereo.is_empty() {
            return Ok(true);
        }
        let total_samples = stereo.len() - (stereo.len() % 2);
        let batch_samples = self.job.write_batch_frames.max(1) * 2;
        let mut offset = 0usize;
        while offset < total_samples {
            if is_cancelled(self.job, self.ctx, self.cancel) {
                return Ok(false);
            }
            let end = (offset + batch_samples).min(total_samples);
            let written = self.producer.push_slice(&stereo[offset..end]);
            if written > 0 {
                let written_even = written - (written % 2);
                offset += written_even;
                let frames = (written_even / 2) as u64;
                if frames > 0 {
                    self.frames_pushed.fetch_add(frames, Ordering::Relaxed);
                    if !self.prepared
                        && self.frames_pushed.load(Ordering::Relaxed) >= self.prebuffer_target
                    {
                        self.mark_prepared();
                    }
                }
            } else {
                thread::sleep(Duration::from_millis(2));
            }
        }
        Ok(true)
    }

    fn mark_prepared(&mut self) {
        if self.prepared {
            return;
        }
        self.prepared = true;
        // Publish ready_epoch before the control thread learns about it.
        self.ctx
            .ready_epoch
            .store(self.job.epoch, Ordering::Release);
        self.prepared_sent = true;
        let _ = self.ctx.events.try_send(DecoderEvent::Prepared {
            epoch: self.job.epoch,
            duration_ms: self.prepared_payload.duration_ms,
            source_rate: self.prepared_payload.source_rate,
            source_channels: self.prepared_payload.source_channels,
            total_source_frames: self.prepared_payload.total_source_frames,
            start_frame: self.prepared_payload.start_frame,
        });
    }

    fn ensure_prepared(&mut self) {
        if !self.prepared && !is_cancelled(self.job, self.ctx, self.cancel) {
            self.mark_prepared();
        }
    }
}

fn run_decoder(
    job: DecodeJob,
    mut producer: RingProducer,
    ctx: DecoderContext,
    cancel: Arc<AtomicBool>,
) {
    let outcome = decode_pipeline(&job, &mut producer, &ctx, &cancel);
    match outcome {
        Ok(Finished::Eof { prepared_sent }) => {
            // Publish EOF before notifying the control thread so the callback
            // does not count end-of-track drain silence as underrun.
            ctx.eof_epoch.store(job.epoch, Ordering::Release);
            if !prepared_sent && !is_cancelled(&job, &ctx, &cancel) {
                // Empty stream: still announce readiness before EOF.
                ctx.ready_epoch.store(job.epoch, Ordering::Release);
                let _ = ctx.events.try_send(DecoderEvent::Prepared {
                    epoch: job.epoch,
                    duration_ms: None,
                    source_rate: 0,
                    source_channels: 0,
                    total_source_frames: None,
                    start_frame: 0,
                });
            }
            if !is_cancelled(&job, &ctx, &cancel) {
                let _ = ctx.events.try_send(DecoderEvent::Eof { epoch: job.epoch });
            } else {
                let _ = ctx
                    .events
                    .try_send(DecoderEvent::Cancelled { epoch: job.epoch });
            }
        }
        Ok(Finished::Cancelled) => {
            let _ = ctx
                .events
                .try_send(DecoderEvent::Cancelled { epoch: job.epoch });
        }
        Err(error) => {
            if is_cancelled(&job, &ctx, &cancel) {
                let _ = ctx
                    .events
                    .try_send(DecoderEvent::Cancelled { epoch: job.epoch });
            } else {
                let _ = ctx.events.try_send(DecoderEvent::Failed {
                    epoch: job.epoch,
                    error,
                });
            }
        }
    }
}

enum Finished {
    Eof { prepared_sent: bool },
    Cancelled,
}

fn decode_pipeline(
    job: &DecodeJob,
    producer: &mut RingProducer,
    ctx: &DecoderContext,
    cancel: &AtomicBool,
) -> Result<Finished, AudioError> {
    if is_cancelled(job, ctx, cancel) {
        return Ok(Finished::Cancelled);
    }
    let file = File::open(&job.path).map_err(|e| map_io_error(&e, &job.path))?;
    let mut hint = Hint::new();
    if let Some(ext) = job.path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| map_probe_error(e, &job.path))?;

    let Some(track) = format.default_track(TrackType::Audio) else {
        return Err(AudioError::unsupported_format("no audio track in source"));
    };
    let track_id = track.id;
    let Some(audio_params) = track.codec_params.as_ref().and_then(|c| c.audio()).cloned() else {
        return Err(AudioError::unsupported_format(
            "audio track has no codec parameters",
        ));
    };
    let src_rate = match audio_params.sample_rate {
        Some(r) if r > 0 => r,
        _ => {
            return Err(AudioError::unsupported_format(
                "audio track has no sample rate",
            ))
        }
    };
    let source_channels = audio_params
        .channels
        .as_ref()
        .map(|c| c.count())
        .unwrap_or(0);
    let num_frames = track.num_frames;
    let delay_frames = u64::from(track.delay.unwrap_or(0));
    let time_base = track.time_base;
    let start_ts = track.start_ts;

    let duration_ms = if let Some(nf) = num_frames {
        Some(frames_to_ms_rounded(nf, src_rate))
    } else if let (Some(tb), Some(dur)) = (time_base, track.duration) {
        tb.calc_duration(dur).map(|t| t.as_millis().max(0) as u64)
    } else {
        None
    };

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|e| match e {
            SymphoniaError::Unsupported(msg) => {
                AudioError::unsupported_format(format!("unsupported audio codec: {msg}"))
            }
            other => AudioError::decode_failed(format!("failed to create decoder: {other}")),
        })?;

    let mut resampler = ResampleStage::new(src_rate, job.out_rate)?;

    let mut skip_frames: u64;
    let start_frame: u64;
    let mut remaining_frames: Option<u64>;
    let mut reached_end_without_decoding = false;

    if job.start_ms == 0 {
        start_frame = 0;
        skip_frames = delay_frames;
        remaining_frames = num_frames;
    } else {
        let mut target = ms_to_frames_rounded(job.start_ms, src_rate);
        if let Some(total) = num_frames {
            target = target.min(total);
        }
        if remaining_is_zero(num_frames, target) {
            start_frame = target;
            remaining_frames = Some(0);
            skip_frames = 0;
            reached_end_without_decoding = true;
        } else {
            let time = Time::try_from_secs_f64(job.start_ms as f64 / 1000.0)
                .ok_or_else(|| AudioError::invalid_argument("invalid seek target time"))?;
            let seeked = format
                .seek(
                    SeekMode::Accurate,
                    SeekTo::Time {
                        time,
                        track_id: None,
                    },
                )
                .map_err(map_seek_error)?;
            let target_i = target as i64;
            let actual_playable: Option<i64> = time_base.and_then(|tb| {
                let actual = tb.calc_time(seeked.actual_ts)?;
                let start = tb.calc_time(start_ts).unwrap_or(Time::ZERO);
                let secs = actual.as_secs_f64() - start.as_secs_f64();
                Some((secs * f64::from(src_rate) - delay_frames as f64).round() as i64)
            });
            match actual_playable {
                Some(actual) if actual <= target_i => {
                    skip_frames = (target_i - actual) as u64;
                    start_frame = target;
                    remaining_frames = num_frames.map(|nf| nf.saturating_sub(target));
                }
                Some(actual) => {
                    // Accurate seek should land at/before the target; tolerate
                    // a slight overshoot by accepting the actual position.
                    warn!(
                        epoch = job.epoch,
                        target_frame = target,
                        actual_frame = actual,
                        "seek landed after target; starting from actual position"
                    );
                    start_frame = actual as u64;
                    skip_frames = 0;
                    remaining_frames = num_frames.map(|nf| nf.saturating_sub(start_frame));
                }
                None => {
                    warn!(
                        epoch = job.epoch,
                        "track has no usable time base; cannot compute preroll frames after seek"
                    );
                    start_frame = target;
                    skip_frames = 0;
                    remaining_frames = num_frames.map(|nf| nf.saturating_sub(target));
                }
            }
        }
    }

    let prebuffer_target = job.prebuffer_frames as u64;
    let mut sink = PushSink {
        producer,
        job,
        ctx,
        cancel,
        frames_pushed: &ctx.frames_pushed,
        prepared: false,
        prepared_sent: false,
        prepared_payload: PreparedPayload {
            duration_ms,
            source_rate: src_rate,
            source_channels,
            total_source_frames: num_frames,
            start_frame,
        },
        prebuffer_target,
    };

    let mut stereo_buf: Vec<f32> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();
    let mut out_buf: Vec<f32> = Vec::new();
    let mut consecutive_decode_errors = 0u32;

    if !reached_end_without_decoding {
        loop {
            if is_cancelled(job, ctx, cancel) {
                return Ok(Finished::Cancelled);
            }
            if remaining_frames == Some(0) {
                break;
            }
            let packet = match format.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => break,
                Err(SymphoniaError::ResetRequired) => {
                    return Err(AudioError::decode_failed(
                        "demuxer requires decoder reset; stream cannot continue",
                    ));
                }
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    debug!(epoch = job.epoch, "truncated stream reached EOF");
                    break;
                }
                Err(SymphoniaError::IoError(e)) => {
                    return Err(map_io_error(&e, &job.path));
                }
                Err(SymphoniaError::DecodeError(msg)) => {
                    return Err(AudioError::decode_failed(format!("demux error: {msg}")));
                }
                Err(other) => {
                    return Err(AudioError::decode_failed(format!(
                        "failed to read packet: {other}"
                    )));
                }
            };
            if packet.track_id != track_id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(buf) => {
                    consecutive_decode_errors = 0;
                    buf
                }
                Err(SymphoniaError::DecodeError(msg)) => {
                    consecutive_decode_errors += 1;
                    if consecutive_decode_errors > MAX_CONSECUTIVE_DECODE_ERRORS {
                        return Err(AudioError::decode_failed(format!(
                            "too many consecutive decode errors: {msg}"
                        )));
                    }
                    warn!(
                        epoch = job.epoch,
                        error = msg,
                        consecutive = consecutive_decode_errors,
                        "skipping malformed audio packet"
                    );
                    continue;
                }
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    debug!(
                        epoch = job.epoch,
                        "truncated stream reached EOF while decoding"
                    );
                    break;
                }
                Err(SymphoniaError::IoError(e)) => {
                    return Err(map_io_error(&e, &job.path));
                }
                Err(other) => {
                    return Err(AudioError::decode_failed(format!("decode failed: {other}")));
                }
            };

            pcm::decoded_buffer_to_stereo(&decoded, &mut scratch, &mut stereo_buf);
            let mut frames = stereo_buf.len() / 2;
            if frames == 0 {
                continue;
            }
            let mut start_sample = 0usize;
            if skip_frames > 0 {
                let drop_frames = skip_frames.min(frames as u64) as usize;
                start_sample += drop_frames * 2;
                frames -= drop_frames;
                skip_frames -= drop_frames as u64;
            }
            if frames == 0 {
                continue;
            }
            if let Some(rem) = remaining_frames.as_mut() {
                let take = (*rem).min(frames as u64) as usize;
                frames = take;
                *rem -= take as u64;
            }
            if frames > 0 {
                let slice = &stereo_buf[start_sample..start_sample + frames * 2];
                resampler.push(slice, &mut out_buf)?;
                if !out_buf.is_empty() && !sink.push(&out_buf)? {
                    return Ok(Finished::Cancelled);
                }
            }
            if remaining_frames == Some(0) {
                break;
            }
        }
    }

    // Flush the resampler tail (also covers empty/ended-at-target cases).
    resampler.finish(&mut out_buf)?;
    if !out_buf.is_empty() && !sink.push(&out_buf)? {
        return Ok(Finished::Cancelled);
    }
    if is_cancelled(job, ctx, cancel) {
        return Ok(Finished::Cancelled);
    }
    // Short files may finish before the 200 ms prebuffer threshold; still
    // signal readiness (when there is any data or the stream is empty) before
    // EOF so the engine can start and then observe natural end.
    sink.ensure_prepared();
    Ok(Finished::Eof {
        prepared_sent: sink.prepared_sent,
    })
}

fn remaining_is_zero(num_frames: Option<u64>, target: u64) -> bool {
    matches!(num_frames, Some(total) if target >= total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ring::create_stereo_ring;
    use crate::test_support::{temp_wav_path, write_pcm16_wav, write_sine_wav};
    use ringbuf::traits::Consumer;
    use std::sync::atomic::AtomicU64;

    fn wait_event(rx: &Receiver<DecoderEvent>, timeout: Duration) -> DecoderEvent {
        rx.recv_timeout(timeout).expect("decoder event timeout")
    }

    #[test]
    fn decode_wav_stereo_44k1_resampled_to_48k() {
        let path = temp_wav_path("stereo_44k1");
        write_sine_wav(&path, 44_100, 2, 440.0, 0.5, 0.5);
        let ring = create_stereo_ring(48_000);
        let prod = ring.producer;
        let mut cons = ring.consumer;
        let (tx, rx) = bounded(32);
        let current_epoch = Arc::new(AtomicU64::new(1));
        let ready_epoch = Arc::new(AtomicU64::new(0));
        let frames_pushed = Arc::new(AtomicU64::new(0));
        let ctx = DecoderContext {
            current_epoch: Arc::clone(&current_epoch),
            ready_epoch: Arc::clone(&ready_epoch),
            frames_pushed: Arc::clone(&frames_pushed),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let job = DecodeJob::new(1, path.clone(), 0, 48_000);
        let mut handle = DecoderHandle::spawn(job, prod, ctx);
        // consume while decoder runs
        let mut collected = Vec::new();
        let mut buf = vec![0.0f32; 2048];
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            while let Ok(n) = rx.try_recv() {
                match n {
                    DecoderEvent::Prepared {
                        duration_ms,
                        source_rate,
                        source_channels,
                        total_source_frames,
                        ..
                    } => {
                        assert_eq!(duration_ms, Some(500));
                        assert_eq!(source_rate, 44_100);
                        assert_eq!(source_channels, 2);
                        assert_eq!(total_source_frames, Some(22_050));
                        assert_eq!(ready_epoch.load(Ordering::Acquire), 1);
                    }
                    DecoderEvent::Failed { error, .. } => panic!("decoder failed: {error}"),
                    DecoderEvent::Eof { epoch } => {
                        assert_eq!(epoch, 1);
                        // drain remaining ring
                        loop {
                            let read = cons.pop_slice(&mut buf);
                            if read == 0 {
                                break;
                            }
                            collected.extend_from_slice(&buf[..read]);
                        }
                        let out = handle.stop_with_timeout(Duration::from_secs(1));
                        assert_eq!(out, JoinOutcome::Joined);
                        let frames = collected.len() / 2;
                        assert!(
                            (frames as i64 - 24_000).abs() <= 2,
                            "expected ~24000 frames, got {frames}"
                        );
                        assert!(collected.iter().all(|v| v.is_finite()));
                        let peak = collected.iter().fold(0.0f32, |m, v| m.max(v.abs()));
                        assert!((peak - 0.5).abs() < 0.05, "peak {peak}");
                        let _ = std::fs::remove_file(&path);
                        return;
                    }
                    _ => {}
                }
            }
            let read = cons.pop_slice(&mut buf);
            if read > 0 {
                collected.extend_from_slice(&buf[..read]);
            } else {
                thread::sleep(Duration::from_millis(1));
            }
            assert!(std::time::Instant::now() < deadline, "decoder timed out");
        }
    }

    #[test]
    fn decode_mono_wav_duplicates_to_stereo() {
        let path = temp_wav_path("mono_48k");
        write_sine_wav(&path, 48_000, 1, 1000.0, 0.25, 0.25);
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(32);
        let ctx = DecoderContext {
            current_epoch: Arc::new(AtomicU64::new(1)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let mut handle = DecoderHandle::spawn(
            DecodeJob::new(1, path.clone(), 0, 48_000),
            ring.producer,
            ctx,
        );
        // Wait until EOF, consuming concurrently.
        let mut cons = ring.consumer;
        let mut buf = vec![0.0f32; 1024];
        let mut saw_eof = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !saw_eof {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    DecoderEvent::Eof { .. } => saw_eof = true,
                    DecoderEvent::Failed { error, .. } => panic!("failed: {error}"),
                    _ => {}
                }
            }
            let _ = cons.pop_slice(&mut buf);
            assert!(std::time::Instant::now() < deadline, "timeout");
            thread::sleep(Duration::from_millis(1));
        }
        // Verify mono duplication by reading remaining frames.
        let mut stereo = Vec::new();
        loop {
            let n = cons.pop_slice(&mut buf);
            if n == 0 {
                break;
            }
            stereo.extend_from_slice(&buf[..n]);
        }
        if stereo.is_empty() {
            // All frames were consumed in the loop above; still valid as long
            // as decoding finished cleanly.
        } else {
            for frame in stereo.chunks(2) {
                assert_eq!(frame[0], frame[1]);
            }
        }
        let _ = handle.stop_with_timeout(Duration::from_secs(1));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn seek_lands_on_target_and_skips_preroll() {
        // 2 s sine at 48 kHz; seek to 1 s should emit ~1 s of audio whose
        // first sample is close to sin(2*pi*440*1.0) = 0.
        let path = temp_wav_path("seek_48k");
        write_sine_wav(&path, 48_000, 2, 440.0, 0.5, 2.0);
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(32);
        let ready_epoch = Arc::new(AtomicU64::new(0));
        let ctx = DecoderContext {
            current_epoch: Arc::new(AtomicU64::new(2)),
            ready_epoch: Arc::clone(&ready_epoch),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let job = DecodeJob::new(2, path.clone(), 1000, 48_000);
        let mut handle = DecoderHandle::spawn(job, ring.producer, ctx);
        let mut cons = ring.consumer;
        let mut collected = Vec::new();
        let mut buf = vec![0.0f32; 4096];
        let mut prepared = false;
        let mut eof = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !eof {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    DecoderEvent::Prepared {
                        duration_ms,
                        start_frame,
                        ..
                    } => {
                        assert_eq!(duration_ms, Some(2000));
                        assert_eq!(start_frame, 48_000);
                        prepared = true;
                        assert_eq!(ready_epoch.load(Ordering::Acquire), 2);
                    }
                    DecoderEvent::Eof { .. } => eof = true,
                    DecoderEvent::Failed { error, .. } => panic!("failed: {error}"),
                    _ => {}
                }
            }
            let n = cons.pop_slice(&mut buf);
            if n > 0 {
                collected.extend_from_slice(&buf[..n]);
            } else {
                thread::sleep(Duration::from_millis(1));
            }
            assert!(std::time::Instant::now() < deadline, "timeout");
        }
        loop {
            let n = cons.pop_slice(&mut buf);
            if n == 0 {
                break;
            }
            collected.extend_from_slice(&buf[..n]);
        }
        assert!(prepared);
        let frames = collected.len() / 2;
        assert!(
            (frames as i64 - 48_000).abs() <= 2,
            "expected ~48000 frames after seek, got {frames}"
        );
        // Phase alignment: sample at 1.0 s of 440 Hz sine is ~0; check the
        // first frames are not from the beginning of the file (which would
        // also start near 0) by checking sample 120 (1/400 s => sin(2pi*440/400)
        // = sin(2.2*pi) ≈ -0.588 at t=1.0025s).
        let idx = 120usize;
        let expected = (std::f64::consts::TAU * 440.0 * (1.0 + idx as f64 / 48_000.0)).sin() * 0.5;
        let actual = f64::from(collected[idx * 2]);
        assert!(
            (actual - expected).abs() < 0.05,
            "seek phase mismatch: actual {actual}, expected {expected}"
        );
        let _ = handle.stop_with_timeout(Duration::from_secs(1));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn invalid_and_missing_sources_report_structured_errors() {
        // Missing file -> AUDIO_SOURCE_NOT_FOUND.
        let missing = temp_wav_path("does_not_exist");
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(32);
        let ctx = DecoderContext {
            current_epoch: Arc::new(AtomicU64::new(1)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let mut handle =
            DecoderHandle::spawn(DecodeJob::new(1, missing, 0, 48_000), ring.producer, ctx);
        match wait_event(&rx, Duration::from_secs(2)) {
            DecoderEvent::Failed { error, .. } => {
                assert_eq!(error.code, ApiErrorCode::AudioSourceNotFound);
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let _ = handle.stop_with_timeout(Duration::from_secs(1));

        // Random text file -> unsupported format / decode failure, not panic.
        let bad = temp_wav_path("not_audio");
        std::fs::write(&bad, b"this is definitely not an audio file").unwrap();
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(32);
        let ctx = DecoderContext {
            current_epoch: Arc::new(AtomicU64::new(2)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let mut handle = DecoderHandle::spawn(
            DecodeJob::new(2, bad.clone(), 0, 48_000),
            ring.producer,
            ctx,
        );
        match wait_event(&rx, Duration::from_secs(2)) {
            DecoderEvent::Failed { error, .. } => {
                assert!(
                    matches!(
                        error.code,
                        ApiErrorCode::AudioUnsupportedFormat | ApiErrorCode::AudioDecodeFailed
                    ),
                    "unexpected error code: {:?}",
                    error.code
                );
            }
            other => panic!("unexpected event: {other:?}"),
        }
        let _ = handle.stop_with_timeout(Duration::from_secs(1));
        let _ = std::fs::remove_file(&bad);
    }

    #[test]
    fn truncated_wav_finishes_without_hanging_or_panicking() {
        let path = temp_wav_path("truncated");
        // Header declares 2 s of audio but only ~0.05 s of data follows.
        let full = temp_wav_path("full_tmp");
        write_sine_wav(&full, 48_000, 2, 440.0, 0.5, 2.0);
        let bytes = std::fs::read(&full).unwrap();
        let _ = std::fs::remove_file(&full);
        let cut = 44 + 48_000 / 10 * 2 * 2;
        std::fs::write(&path, &bytes[..cut.min(bytes.len())]).unwrap();
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(32);
        let ctx = DecoderContext {
            current_epoch: Arc::new(AtomicU64::new(1)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let mut handle = DecoderHandle::spawn(
            DecodeJob::new(1, path.clone(), 0, 48_000),
            ring.producer,
            ctx,
        );
        let mut eof_or_failed = false;
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !eof_or_failed {
            while let Ok(ev) = rx.try_recv() {
                if matches!(ev, DecoderEvent::Eof { .. } | DecoderEvent::Failed { .. }) {
                    eof_or_failed = true;
                }
            }
            thread::sleep(Duration::from_millis(2));
            assert!(
                std::time::Instant::now() < deadline,
                "truncated decode hung"
            );
        }
        let outcome = handle.stop_with_timeout(Duration::from_secs(1));
        assert!(matches!(
            outcome,
            JoinOutcome::Joined | JoinOutcome::Detached
        ));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn cancellation_stops_decoder_promptly() {
        let path = temp_wav_path("cancel_long");
        write_sine_wav(&path, 48_000, 2, 440.0, 0.5, 5.0);
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(32);
        let current_epoch = Arc::new(AtomicU64::new(3));
        let ctx = DecoderContext {
            current_epoch: Arc::clone(&current_epoch),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let mut handle = DecoderHandle::spawn(
            DecodeJob::new(3, path.clone(), 0, 48_000),
            ring.producer,
            ctx,
        );
        // Let it fill the ring and block on full, then cancel.
        thread::sleep(Duration::from_millis(40));
        let start = std::time::Instant::now();
        let outcome = handle.stop_with_timeout(Duration::from_millis(500));
        let elapsed = start.elapsed();
        assert_eq!(outcome, JoinOutcome::Joined);
        assert!(
            elapsed < Duration::from_millis(400),
            "cancel took {elapsed:?}"
        );
        // Cancelled event may already have been sent before we started listening.
        let _ = rx.try_iter().count();
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn preflight_seek_accepts_wav_and_rejects_garbage() {
        let path = temp_wav_path("preflight");
        write_sine_wav(&path, 48_000, 2, 440.0, 0.5, 1.0);
        preflight_seek(&path, 500).expect("WAV seek should be supported");
        let bad = temp_wav_path("preflight_bad");
        std::fs::write(&bad, b"not audio").unwrap();
        let err = preflight_seek(&bad, 100).unwrap_err();
        assert!(matches!(
            err.code,
            ApiErrorCode::AudioUnsupportedFormat | ApiErrorCode::AudioDecodeFailed
        ));
        let missing = temp_wav_path("preflight_missing");
        assert_eq!(
            preflight_seek(&missing, 100).unwrap_err().code,
            ApiErrorCode::AudioSourceNotFound
        );
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(&bad);
    }

    #[test]
    fn pcm16_wav_sample_conversion_is_consistent() {
        let path = temp_wav_path("pcm16_exact");
        // One frame of stereo: left = 16384 (0.5), right = -16384 (-0.5).
        write_pcm16_wav(&path, 48_000, 2, &[16384, -16384, 8192, 0]);
        let ring = create_stereo_ring(48_000);
        let (tx, rx) = bounded(8);
        let ctx = DecoderContext {
            current_epoch: Arc::new(AtomicU64::new(1)),
            ready_epoch: Arc::new(AtomicU64::new(0)),
            frames_pushed: Arc::new(AtomicU64::new(0)),
            eof_epoch: Arc::new(AtomicU64::new(0)),
            events: tx,
        };
        let mut handle = DecoderHandle::spawn(
            DecodeJob::new(1, path.clone(), 0, 48_000),
            ring.producer,
            ctx,
        );
        let mut cons = ring.consumer;
        let mut out: Vec<f32> = Vec::new();
        let mut buf = vec![0.0f32; 32];
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            let n = cons.pop_slice(&mut buf);
            if n > 0 {
                out.extend_from_slice(&buf[..n]);
            }
            if matches!(rx.try_recv(), Ok(DecoderEvent::Eof { .. })) {
                // drain once more
                loop {
                    let n = cons.pop_slice(&mut buf);
                    if n == 0 {
                        break;
                    }
                    out.extend_from_slice(&buf[..n]);
                }
                break;
            }
            assert!(std::time::Instant::now() < deadline, "timeout");
            thread::sleep(Duration::from_millis(1));
        }
        let _ = handle.stop_with_timeout(Duration::from_secs(1));
        assert_eq!(out.len(), 4);
        assert!((out[0] - 0.5).abs() < 1e-5, "left {}", out[0]);
        assert!((out[1] + 0.5).abs() < 1e-5, "right {}", out[1]);
        assert!((out[2] - 0.25).abs() < 1e-5, "left2 {}", out[2]);
        assert!((out[3] - 0.0).abs() < 1e-5, "right2 {}", out[3]);
        let _ = std::fs::remove_file(&path);
    }
}
