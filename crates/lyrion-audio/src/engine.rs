//! M2-B `AudioEngine` skeleton (`AUDIO_ENGINE_DESIGN.md` §3–§11).
//!
//! Structure:
//! - `AudioEngine` / `AudioEngineHandle`: public API. Commands are sent over a
//!   bounded channel to one control thread and acknowledged with a one-shot
//!   reply; events are delivered through a separate bounded channel; snapshot
//!   reads are lock-protected outside the real-time path.
//! - Control thread: owns the CPAL backend (`Stream`), playback state machine,
//!   decoder thread handles, epochs, ring publication/retirement, clock
//!   baselines, error recovery and resource release. All blocking operations
//!   (opening devices, joining decoder threads, preflight seek) happen here.
//! - One decoder thread per epoch (R1 double-ring): each epoch gets a fresh
//!   fixed-size ring and consumer published to the callback. Old epoch frames
//!   physically cannot enter the new ring; old consumers are returned to the
//!   control thread and dropped there.
//!
//! Scope: local file playback, single deck, no queue management, no HTTP,
//! no Opus (`symphonia-opus` is not a dependency; O-31 remains BLOCK-M2).

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use lyrion_core::{ApiError, ApiErrorCode, OutputDevice, PlaybackStateSnapshot, PlaybackStatus};
use tracing::{debug, warn};

use crate::decoder::{
    preflight_seek, DecodeJob, DecoderContext, DecoderEvent, DecoderHandle, JoinOutcome,
    DECODER_JOIN_TIMEOUT,
};
use crate::error::AudioError;
use crate::ring::{create_stereo_ring, prebuffer_frames, RingConsumer};
use crate::stream::{
    open_real_backend, stream_fault_from_code, OutputBackend, OutputInfo, StreamFault, StreamShared,
};

/// Default backoff before a single automatic stream recovery attempt.
pub const DEFAULT_RECOVERY_BACKOFF_MS: u64 = 400;
/// Maximum time to wait for the callback to acknowledge an epoch change
/// during seek before degrading to `paused` (R1 keeps the pending consumer
/// queued and never blocks the decoder on this ack).
pub const CALLBACK_ACK_TIMEOUT: Duration = Duration::from_millis(50);
/// Position tick interval (the Host throttles `player:progress` to 1 Hz).
pub const TICK_INTERVAL: Duration = Duration::from_millis(1_000);
/// Control loop wake-up interval when no command is pending.
const CONTROL_POLL_INTERVAL: Duration = Duration::from_millis(10);
const EVENT_CHANNEL_CAPACITY: usize = 512;
const DECODER_EVENT_CAPACITY: usize = 64;
const COMMAND_CHANNEL_CAPACITY: usize = 64;

pub(crate) type BackendFactory = Arc<
    dyn Fn(Option<&str>, Arc<StreamShared>) -> Result<Box<dyn OutputBackend>, AudioError>
        + Send
        + Sync,
>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioSource {
    LocalFile { path: PathBuf },
}

#[derive(Debug, Clone)]
pub enum AudioCommand {
    Load {
        source: AudioSource,
        start_ms: u64,
        autoplay: bool,
        gain: f32,
        track_id: Option<String>,
    },
    Play,
    Pause,
    Stop,
    Seek {
        position_ms: u64,
    },
    SetVolume {
        volume: f32,
    },
    SetMuted {
        muted: bool,
    },
    SetOutputDevice {
        device_id: Option<String>,
    },
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum AudioEvent {
    StateChanged(PlaybackStateSnapshot),
    PositionTick {
        position_ms: u64,
        at_unix_ms: i64,
        epoch: u64,
    },
    TrackEnded {
        track_id: Option<String>,
        epoch: u64,
    },
    Error(AudioError),
    DeviceChanged {
        device_id: Option<String>,
        name: String,
    },
    Underrun {
        count_delta: u32,
    },
}

#[derive(Debug, Clone)]
pub struct EngineOptions {
    /// Output device selector (CPAL device id or device name; `None` = system default).
    pub output_device_id: Option<String>,
    pub volume: f32,
    pub muted: bool,
    pub event_capacity: usize,
    /// Backoff before the single automatic stream-error recovery attempt.
    pub recovery_backoff_ms: u64,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            output_device_id: None,
            volume: 1.0,
            muted: false,
            event_capacity: EVENT_CHANNEL_CAPACITY,
            recovery_backoff_ms: DEFAULT_RECOVERY_BACKOFF_MS,
        }
    }
}

/// Diagnostics snapshot readable without sending a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDiagnostics {
    pub underrun_frames: u64,
    pub submitted_frames: u64,
    pub frames_rendered: u64,
    pub latency_us: u32,
    pub callback_count: u64,
    pub max_callback_frames: u64,
    pub stream_error_count: u64,
    pub internal_warning_count: u64,
    pub detached_decoders: u64,
    pub output_device_id: Option<String>,
    pub output_device_name: Option<String>,
    pub output_sample_rate: Option<u32>,
    pub output_channels: Option<u16>,
    pub output_sample_format: Option<String>,
}

#[derive(Debug, Default)]
pub(crate) struct SharedDiagnostics {
    output: RwLock<Option<OutputInfo>>,
    detached_decoders: AtomicU64,
}

impl SharedDiagnostics {
    fn set_output(&self, info: Option<OutputInfo>) {
        match self.output.write() {
            Ok(mut guard) => *guard = info,
            Err(poisoned) => *poisoned.into_inner() = info,
        }
    }

    fn output(&self) -> Option<OutputInfo> {
        match self.output.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }
}

struct EngineMessage {
    command: AudioCommand,
    reply: Sender<Result<(), AudioError>>,
}

/// Cloneable handle used by the Host to send commands and read snapshots.
/// Dropping all handles does not stop playback; `AudioEngine::shutdown` (or
/// dropping the engine) stops the control thread and releases resources.
#[derive(Clone)]
pub struct AudioEngineHandle {
    cmd_tx: Sender<EngineMessage>,
    snapshot: Arc<RwLock<PlaybackStateSnapshot>>,
    shared: Arc<StreamShared>,
    diagnostics: Arc<SharedDiagnostics>,
}

impl AudioEngineHandle {
    fn send(&self, command: AudioCommand) -> Result<(), AudioError> {
        let (reply_tx, reply_rx) = bounded::<Result<(), AudioError>>(1);
        self.cmd_tx
            .send(EngineMessage {
                command,
                reply: reply_tx,
            })
            .map_err(|_| AudioError::internal("audio control thread is not running"))?;
        match reply_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(AudioError::new(
                ApiErrorCode::AudioInternal,
                "audio command acknowledgement timed out",
            )),
            Err(RecvTimeoutError::Disconnected) => Err(AudioError::new(
                ApiErrorCode::AudioInternal,
                "audio control thread ended before acknowledging command",
            )),
        }
    }

    /// Load a local track. Probe/decode/prebuffer progress is reported
    /// asynchronously through events and snapshots; synchronous errors cover
    /// validation, missing source and device-open failures.
    pub fn load(
        &self,
        source: AudioSource,
        start_ms: u64,
        autoplay: bool,
        track_id: Option<String>,
    ) -> Result<(), AudioError> {
        self.send(AudioCommand::Load {
            source,
            start_ms,
            autoplay,
            gain: 1.0,
            track_id,
        })
    }

    /// Start/resume playback (`Ready`/`Paused` -> `Playing`; deferred during
    /// `Loading`/`Seeking`; ignored in `Idle`/`Stopped`/`Ended`/`Error`).
    pub fn play(&self) -> Result<(), AudioError> {
        self.send(AudioCommand::Play)
    }

    pub fn pause(&self) -> Result<(), AudioError> {
        self.send(AudioCommand::Pause)
    }

    pub fn stop(&self) -> Result<(), AudioError> {
        self.send(AudioCommand::Stop)
    }

    pub fn seek(&self, position_ms: u64) -> Result<(), AudioError> {
        self.send(AudioCommand::Seek { position_ms })
    }

    pub fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        self.send(AudioCommand::SetVolume { volume })
    }

    pub fn set_muted(&self, muted: bool) -> Result<(), AudioError> {
        self.send(AudioCommand::SetMuted { muted })
    }

    pub fn set_output_device(&self, device_id: Option<String>) -> Result<(), AudioError> {
        self.send(AudioCommand::SetOutputDevice { device_id })
    }

    /// Current playback snapshot. `position_ms` is refreshed from the clock
    /// model at call time; the rest comes from the last published state.
    pub fn snapshot(&self) -> PlaybackStateSnapshot {
        let mut snapshot = match self.snapshot.read() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        snapshot.position_ms = match snapshot.status {
            PlaybackStatus::Idle => 0,
            PlaybackStatus::Ended => snapshot
                .duration_ms
                .unwrap_or_else(|| self.shared.clock.position_ms()),
            _ => self.shared.clock.position_ms(),
        };
        snapshot.volume = f64::from(self.shared.volume());
        snapshot.muted = self.shared.muted.load(Ordering::Relaxed);
        snapshot.at_unix_ms = now_ms();
        snapshot
    }

    pub fn diagnostics(&self) -> AudioDiagnostics {
        let output = self.diagnostics.output();
        AudioDiagnostics {
            underrun_frames: self.shared.underrun_frames.load(Ordering::Relaxed),
            submitted_frames: self.shared.submitted_frames.load(Ordering::Relaxed),
            frames_rendered: self.shared.clock.frames_rendered(),
            latency_us: self.shared.clock.latency_us(),
            callback_count: self.shared.callback_count.load(Ordering::Relaxed),
            max_callback_frames: self.shared.max_callback_frames.load(Ordering::Relaxed),
            stream_error_count: self.shared.stream_error_count.load(Ordering::Relaxed),
            internal_warning_count: self.shared.internal_warning_count.load(Ordering::Relaxed),
            detached_decoders: self.diagnostics.detached_decoders.load(Ordering::Relaxed),
            output_device_id: output.as_ref().and_then(|o| o.device_id.clone()),
            output_device_name: output.as_ref().map(|o| o.device_name.clone()),
            output_sample_rate: output.as_ref().map(|o| o.sample_rate),
            output_channels: output.as_ref().map(|o| o.channels),
            output_sample_format: output.as_ref().map(|o| o.sample_format.clone()),
        }
    }
}

/// Owns the control thread and the event receiver. Dropping the engine sends
/// `Shutdown` and waits for the control thread to release all resources.
pub struct AudioEngine {
    handle: AudioEngineHandle,
    events: Receiver<AudioEvent>,
    control_done: Receiver<()>,
    control_join: Option<JoinHandle<()>>,
}

impl AudioEngine {
    /// Start the engine control thread. No audio device stream is opened at
    /// startup (`ARCHITECTURE.md` §4): the stream is opened lazily on Load.
    pub fn start(options: EngineOptions) -> Result<Self, AudioError> {
        let factory: BackendFactory = Arc::new(open_real_backend);
        Self::start_with_factory(options, factory)
    }

    pub(crate) fn start_with_factory(
        options: EngineOptions,
        factory: BackendFactory,
    ) -> Result<Self, AudioError> {
        let volume = if options.volume.is_finite() {
            options.volume.clamp(0.0, 1.0)
        } else {
            return Err(AudioError::invalid_argument(
                "volume must be a finite number",
            ));
        };
        let shared = Arc::new(StreamShared::new(volume, options.muted));
        let diagnostics = Arc::new(SharedDiagnostics::default());
        let snapshot = Arc::new(RwLock::new(initial_snapshot(volume, options.muted)));

        let (cmd_tx, cmd_rx) = bounded::<EngineMessage>(COMMAND_CHANNEL_CAPACITY);
        let (event_tx, events) = bounded::<AudioEvent>(options.event_capacity.max(16));
        let (decoder_tx, decoder_rx) = bounded::<DecoderEvent>(DECODER_EVENT_CAPACITY);
        let (done_tx, control_done) = bounded::<()>(1);

        let state = ControlState {
            shared: Arc::clone(&shared),
            snapshot: Arc::clone(&snapshot),
            diagnostics: Arc::clone(&diagnostics),
            factory,
            options: options.clone(),
            device_selector: options.output_device_id.clone(),
            event_tx,
            decoder_event_tx: decoder_tx,
            events_dropped: 0,
            status: PlaybackStatus::Idle,
            buffering: false,
            track_id: None,
            source_path: None,
            duration_ms: None,
            epoch: 0,
            revision: 0,
            error: None,
            backend: None,
            output_info: None,
            decoder: None,
            current_pushed: None,
            epoch_out_rate: 0,
            epoch_base_position_ms: 0,
            epoch_render_baseline: 0,
            target: ResumeTarget::Ready,
            last_intent: None,
            eof_epoch: None,
            awaiting_prepared_epoch: None,
            recovery_attempts: 0,
            last_underrun_count: 0,
            underrun_since: None,
            last_underrun_delta: Instant::now(),
            last_tick: None,
            seek_previous_position_ms: None,
            seek_ack_deadline: None,
        };

        let join = thread::Builder::new()
            .name("lyrion-audio-control".to_string())
            .spawn(move || {
                let mut state = state;
                state.run(cmd_rx, decoder_rx);
                let _ = done_tx.try_send(());
            })
            .map_err(|e| {
                AudioError::internal(format!("failed to spawn audio control thread: {e}"))
            })?;

        let handle = AudioEngineHandle {
            cmd_tx,
            snapshot,
            shared,
            diagnostics,
        };
        Ok(Self {
            handle,
            events,
            control_done,
            control_join: Some(join),
        })
    }

    /// Cloneable command/snapshot handle for the Host.
    pub fn handle(&self) -> AudioEngineHandle {
        self.handle.clone()
    }

    /// Event stream (`StateChanged`, `PositionTick`, `TrackEnded`, `Error`,
    /// `DeviceChanged`, `Underrun`).
    pub fn events(&self) -> Receiver<AudioEvent> {
        self.events.clone()
    }

    /// Stop playback, cancel the decoder, release the output stream/device
    /// and join the control thread (bounded wait; detaches on timeout).
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        if self.control_join.is_none() {
            return;
        }
        let _ = self.handle.send(AudioCommand::Shutdown);
        match self.control_done.recv_timeout(Duration::from_millis(1_500)) {
            Ok(()) | Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                if let Some(join) = self.control_join.take() {
                    if join.join().is_err() {
                        warn!("audio control thread panicked during shutdown");
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                // Detach rather than hang application exit.
                let _ = self.control_join.take();
                warn!("audio control thread did not exit within 1500 ms; detached");
            }
        }
    }
}

impl Drop for AudioEngine {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn initial_snapshot(volume: f32, muted: bool) -> PlaybackStateSnapshot {
    let mut snap = PlaybackStateSnapshot::idle(now_ms());
    snap.volume = f64::from(volume);
    snap.muted = muted;
    snap
}

fn write_snapshot(lock: &RwLock<PlaybackStateSnapshot>, value: PlaybackStateSnapshot) {
    match lock.write() {
        Ok(mut guard) => *guard = value,
        Err(poisoned) => *poisoned.into_inner() = value,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResumeTarget {
    Playing,
    Paused,
    Ready,
}

struct ControlState {
    shared: Arc<StreamShared>,
    snapshot: Arc<RwLock<PlaybackStateSnapshot>>,
    diagnostics: Arc<SharedDiagnostics>,
    factory: BackendFactory,
    options: EngineOptions,
    device_selector: Option<String>,

    event_tx: Sender<AudioEvent>,
    decoder_event_tx: Sender<DecoderEvent>,
    events_dropped: u64,

    status: PlaybackStatus,
    buffering: bool,
    track_id: Option<String>,
    source_path: Option<PathBuf>,
    duration_ms: Option<u64>,
    epoch: u64,
    revision: u64,
    error: Option<ApiError>,

    backend: Option<Box<dyn OutputBackend>>,
    output_info: Option<OutputInfo>,

    decoder: Option<DecoderHandle>,
    current_pushed: Option<Arc<AtomicU64>>,
    epoch_out_rate: u32,
    epoch_base_position_ms: u64,
    epoch_render_baseline: u64,
    target: ResumeTarget,
    last_intent: Option<ResumeTarget>,
    eof_epoch: Option<u64>,
    awaiting_prepared_epoch: Option<u64>,

    recovery_attempts: u8,
    last_underrun_count: u64,
    underrun_since: Option<Instant>,
    last_underrun_delta: Instant,
    last_tick: Option<Instant>,
    seek_previous_position_ms: Option<u64>,
    seek_ack_deadline: Option<Instant>,
}

impl ControlState {
    fn run(&mut self, cmd_rx: Receiver<EngineMessage>, decoder_rx: Receiver<DecoderEvent>) {
        loop {
            self.retire_consumers();
            self.poll_stream_errors();
            while let Ok(event) = decoder_rx.try_recv() {
                self.on_decoder_event(event);
            }
            self.poll_underrun();
            self.check_buffering();
            self.check_eof_drained();
            self.check_callback_ack_timeout();
            self.periodic_tick();

            match cmd_rx.recv_timeout(CONTROL_POLL_INTERVAL) {
                Ok(message) => {
                    let shutdown = matches!(message.command, AudioCommand::Shutdown);
                    let result = self.handle_command(message.command);
                    let _ = message.reply.try_send(result);
                    if shutdown {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.cleanup_shutdown();
    }

    fn cleanup_shutdown(&mut self) {
        self.stop_decoder_join();
        self.next_epoch();
        self.retire_consumers();
        self.close_backend();
        self.retire_consumers();
    }

    fn emit(&mut self, event: AudioEvent) {
        if self.event_tx.try_send(event).is_err() {
            self.events_dropped = self.events_dropped.saturating_add(1);
        }
    }

    fn current_out_rate(&self) -> u32 {
        self.output_info
            .as_ref()
            .map(|i| i.sample_rate)
            .unwrap_or(0)
    }

    fn publish_state(&mut self) {
        self.revision = self.revision.saturating_add(1);
        let position_ms = match self.status {
            PlaybackStatus::Idle => 0,
            PlaybackStatus::Ended => self
                .duration_ms
                .unwrap_or_else(|| self.shared.clock.position_ms()),
            _ => self.shared.clock.position_ms(),
        };
        let snapshot = PlaybackStateSnapshot {
            status: self.status,
            buffering: self.buffering,
            track_id: self.track_id.clone(),
            position_ms,
            at_unix_ms: now_ms(),
            duration_ms: self.duration_ms,
            epoch: self.epoch,
            request_id: 0,
            revision: self.revision,
            volume: f64::from(self.shared.volume()),
            muted: self.shared.muted.load(Ordering::Relaxed),
            output_device: self.output_info.as_ref().map(|info| OutputDevice {
                id: info.device_id.clone(),
                name: info.device_name.clone(),
            }),
            error: self.error.clone(),
        };
        write_snapshot(&self.snapshot, snapshot.clone());
        self.emit(AudioEvent::StateChanged(snapshot));
    }

    fn next_epoch(&mut self) -> u64 {
        self.epoch = self.epoch.wrapping_add(1).max(1);
        self.shared
            .current_epoch
            .store(self.epoch, Ordering::Release);
        self.shared.output_enabled.store(0, Ordering::Release);
        self.seek_ack_deadline = None;
        self.epoch
    }

    fn retire_consumers(&mut self) {
        if let Some(backend) = self.backend.as_mut() {
            let mut retired: Vec<RingConsumer> = Vec::new();
            backend.drain_retired(&mut retired);
            drop(retired);
        }
    }

    fn close_backend(&mut self) {
        self.shared.output_enabled.store(0, Ordering::Release);
        if let Some(mut backend) = self.backend.take() {
            let mut retired: Vec<RingConsumer> = Vec::new();
            backend.drain_retired(&mut retired);
            backend.close();
            drop(retired);
        }
        self.output_info = None;
        self.diagnostics.set_output(None);
    }

    fn stop_decoder_join(&mut self) {
        if let Some(mut handle) = self.decoder.take() {
            let epoch = handle.epoch;
            if handle.stop_with_timeout(DECODER_JOIN_TIMEOUT) == JoinOutcome::Detached {
                self.diagnostics
                    .detached_decoders
                    .fetch_add(1, Ordering::Relaxed);
                warn!(
                    epoch,
                    "decoder thread detached after join timeout; quarantined to its old ring"
                );
            }
        }
        self.current_pushed = None;
        self.eof_epoch = None;
        self.awaiting_prepared_epoch = None;
    }

    fn ensure_backend(
        &mut self,
        selector: Option<String>,
        allow_default_fallback: bool,
    ) -> Result<(), AudioError> {
        if self.backend.is_some() {
            return Ok(());
        }
        let requested = selector.clone();
        let opened = match (self.factory)(requested.as_deref(), Arc::clone(&self.shared)) {
            Ok(backend) => (backend, requested),
            Err(first_error) => {
                if allow_default_fallback && requested.is_some() {
                    warn!(
                        requested = ?requested,
                        error = %first_error,
                        "failed to open requested output device; falling back to system default"
                    );
                    match (self.factory)(None, Arc::clone(&self.shared)) {
                        Ok(backend) => {
                            self.device_selector = None;
                            (backend, None)
                        }
                        Err(second_error) => {
                            return Err(AudioError::device_unavailable(format!(
                                "requested device failed ({first_error}); default device also failed ({second_error})"
                            )));
                        }
                    }
                } else {
                    return Err(first_error);
                }
            }
        };
        let (backend, _effective_selector) = opened;
        let info = backend.info();
        self.shared.reset_error_and_warnings();
        self.shared.output_enabled.store(0, Ordering::Release);
        self.diagnostics.set_output(Some(info.clone()));
        self.output_info = Some(info.clone());
        self.backend = Some(backend);
        self.emit(AudioEvent::DeviceChanged {
            device_id: info.device_id.clone(),
            name: info.device_name.clone(),
        });
        Ok(())
    }

    fn publish_consumer(&mut self, epoch: u64, consumer: RingConsumer) -> Result<(), AudioError> {
        let deadline = Instant::now() + Duration::from_millis(50);
        let mut consumer = consumer;
        loop {
            let result = match self.backend.as_mut() {
                Some(backend) => backend.publish_consumer(epoch, consumer),
                None => return Err(AudioError::internal("no output backend for ring consumer")),
            };
            match result {
                Ok(()) => return Ok(()),
                Err(returned) => {
                    consumer = returned;
                    self.retire_consumers();
                    if Instant::now() >= deadline {
                        return Err(AudioError::internal(
                            "output callback did not accept new ring consumer within 50 ms",
                        ));
                    }
                    thread::sleep(Duration::from_millis(1));
                }
            }
        }
    }

    /// Advance epoch, allocate a fresh R1 ring, publish its consumer to the
    /// output callback and spawn the decoder thread for the new epoch.
    fn start_decoder_epoch(
        &mut self,
        path: PathBuf,
        start_ms: u64,
        out_rate: u32,
        target: ResumeTarget,
    ) -> Result<(), AudioError> {
        let epoch = self.next_epoch();
        let ring = create_stereo_ring(out_rate);
        self.publish_consumer(epoch, ring.consumer)?;
        let frames_pushed = Arc::new(AtomicU64::new(0));
        let ctx = DecoderContext {
            current_epoch: Arc::clone(&self.shared.current_epoch),
            ready_epoch: Arc::clone(&self.shared.ready_epoch),
            frames_pushed: Arc::clone(&frames_pushed),
            eof_epoch: Arc::clone(&self.shared.eof_epoch),
            events: self.decoder_event_tx.clone(),
        };
        let job = DecodeJob::new(epoch, path, start_ms, out_rate);
        let handle = DecoderHandle::spawn(job, ring.producer, ctx);
        self.decoder = Some(handle);
        self.current_pushed = Some(frames_pushed);
        self.epoch_out_rate = out_rate;
        self.epoch_base_position_ms = start_ms;
        self.shared
            .clock
            .reset_epoch(epoch, out_rate, self.duration_ms, start_ms);
        self.shared.clock.freeze_at(start_ms);
        self.epoch_render_baseline = self.shared.clock.frames_rendered();
        self.target = target;
        self.eof_epoch = None;
        self.awaiting_prepared_epoch = Some(epoch);
        Ok(())
    }

    fn handle_command(&mut self, command: AudioCommand) -> Result<(), AudioError> {
        match command {
            AudioCommand::Load {
                source,
                start_ms,
                autoplay,
                gain,
                track_id,
            } => self.handle_load(source, start_ms, autoplay, gain, track_id),
            AudioCommand::Play => self.handle_play(),
            AudioCommand::Pause => self.handle_pause(),
            AudioCommand::Stop => self.handle_stop(),
            AudioCommand::Seek { position_ms } => self.handle_seek(position_ms),
            AudioCommand::SetVolume { volume } => self.handle_set_volume(volume),
            AudioCommand::SetMuted { muted } => self.handle_set_muted(muted),
            AudioCommand::SetOutputDevice { device_id } => self.handle_set_output_device(device_id),
            AudioCommand::Shutdown => Ok(()),
        }
    }

    fn handle_load(
        &mut self,
        source: AudioSource,
        start_ms: u64,
        autoplay: bool,
        gain: f32,
        track_id: Option<String>,
    ) -> Result<(), AudioError> {
        let AudioSource::LocalFile { path } = source;
        if !gain.is_finite() || (gain - 1.0).abs() > 1e-6 {
            return Err(AudioError::invalid_argument(
                "gain must be 1.0 in V0.1 (ReplayGain is not applied)",
            ));
        }
        if path.as_os_str().is_empty() {
            return Err(AudioError::invalid_argument("source path is empty"));
        }
        let target = if autoplay {
            ResumeTarget::Playing
        } else {
            ResumeTarget::Ready
        };

        // New Load always cancels the previous epoch (old audio silences
        // immediately when the epoch advances).
        self.stop_decoder_join();
        self.next_epoch();
        self.seek_previous_position_ms = None;

        let file_ok = std::fs::metadata(&path)
            .map(|m| m.is_file())
            .unwrap_or(false);
        if !file_ok {
            let error = AudioError::source_not_found(format!(
                "audio source unavailable: {}",
                path.display()
            ));
            self.track_id = track_id;
            self.source_path = Some(path);
            self.duration_ms = None;
            self.buffering = false;
            self.last_intent = Some(target);
            self.shared
                .clock
                .reset_epoch(self.epoch, self.current_out_rate(), None, start_ms);
            self.enter_error(error.clone(), Some(0));
            return Err(error);
        }

        self.track_id = track_id;
        self.source_path = Some(path.clone());
        self.duration_ms = None;
        self.buffering = false;
        self.error = None;
        self.recovery_attempts = 0;
        self.last_intent = Some(target);
        self.shared
            .clock
            .reset_epoch(self.epoch, self.current_out_rate(), None, start_ms);

        if let Err(error) = self.ensure_backend(self.device_selector.clone(), false) {
            self.enter_error(error.clone(), Some(start_ms));
            return Err(error);
        }
        let out_rate = self.current_out_rate();
        if out_rate == 0 {
            let error = AudioError::device_unavailable("output stream has no sample rate");
            self.enter_error(error.clone(), Some(start_ms));
            return Err(error);
        }
        self.status = PlaybackStatus::Loading;
        if let Err(error) = self.start_decoder_epoch(path, start_ms, out_rate, target) {
            self.enter_error(error.clone(), Some(start_ms));
            return Err(error);
        }
        self.publish_state();
        Ok(())
    }

    fn handle_play(&mut self) -> Result<(), AudioError> {
        match self.status {
            PlaybackStatus::Playing => Ok(()),
            PlaybackStatus::Ready => {
                let base = self.shared.clock.position_ms();
                self.target = ResumeTarget::Playing;
                self.shared.clock.start_advancing(base);
                self.shared.output_enabled.store(1, Ordering::Release);
                self.status = PlaybackStatus::Playing;
                self.buffering = false;
                self.publish_state();
                Ok(())
            }
            PlaybackStatus::Paused => {
                let base = self.shared.clock.position_ms();
                self.target = ResumeTarget::Playing;
                let pushed = self
                    .current_pushed
                    .as_ref()
                    .map(|p| p.load(Ordering::Relaxed))
                    .unwrap_or(0);
                let rendered_in_epoch = self
                    .shared
                    .clock
                    .frames_rendered()
                    .saturating_sub(self.epoch_render_baseline);
                let buffered = pushed.saturating_sub(rendered_in_epoch);
                let threshold = prebuffer_frames(self.current_out_rate().max(1)) as u64;
                if buffered >= threshold || self.eof_epoch == Some(self.epoch) {
                    self.shared.clock.start_advancing(base);
                    self.shared.output_enabled.store(1, Ordering::Release);
                    self.status = PlaybackStatus::Playing;
                    self.buffering = false;
                } else {
                    // Externally playing while internally refilling: silence
                    // output and freeze the clock until prebuffer is reached.
                    self.shared.output_enabled.store(0, Ordering::Release);
                    self.shared.clock.freeze_at(base);
                    self.status = PlaybackStatus::Playing;
                    self.buffering = true;
                }
                self.publish_state();
                Ok(())
            }
            PlaybackStatus::Loading | PlaybackStatus::Seeking => {
                // Deferred intent until Prepared.
                self.target = ResumeTarget::Playing;
                self.last_intent = Some(ResumeTarget::Playing);
                Ok(())
            }
            other => {
                debug!(status = ?other, "play ignored in current state");
                Ok(())
            }
        }
    }

    fn handle_pause(&mut self) -> Result<(), AudioError> {
        match self.status {
            PlaybackStatus::Playing => {
                let position = self.shared.clock.position_ms();
                self.shared.clock.freeze_at(position);
                self.shared.output_enabled.store(0, Ordering::Release);
                self.status = PlaybackStatus::Paused;
                self.buffering = false;
                self.target = ResumeTarget::Paused;
                self.last_intent = Some(ResumeTarget::Paused);
                self.underrun_since = None;
                self.publish_state();
            }
            PlaybackStatus::Loading | PlaybackStatus::Seeking => {
                if self.target == ResumeTarget::Playing {
                    self.target = ResumeTarget::Paused;
                    self.last_intent = Some(ResumeTarget::Paused);
                }
            }
            _ => {
                debug!("pause ignored in current state");
            }
        }
        Ok(())
    }

    fn handle_stop(&mut self) -> Result<(), AudioError> {
        if self.track_id.is_none() && self.status == PlaybackStatus::Idle {
            return Ok(());
        }
        self.stop_decoder_join();
        self.next_epoch();
        self.shared.output_enabled.store(0, Ordering::Release);
        self.close_backend();
        self.buffering = false;
        self.error = None;
        self.underrun_since = None;
        self.seek_previous_position_ms = None;
        self.target = ResumeTarget::Paused;
        self.last_intent = None;
        let status = if self.track_id.is_some() {
            PlaybackStatus::Stopped
        } else {
            PlaybackStatus::Idle
        };
        self.status = status;
        let rate = self.epoch_out_rate;
        self.shared
            .clock
            .reset_epoch(self.epoch, rate, self.duration_ms, 0);
        self.shared.clock.freeze_at(0);
        self.publish_state();
        Ok(())
    }

    fn handle_seek(&mut self, position_ms: u64) -> Result<(), AudioError> {
        let plan = match self.status {
            PlaybackStatus::Playing => ResumeTarget::Playing,
            PlaybackStatus::Paused => ResumeTarget::Paused,
            PlaybackStatus::Ready => ResumeTarget::Ready,
            PlaybackStatus::Ended => ResumeTarget::Paused,
            // Rapid consecutive seeks: a newer seek supersedes the in-flight
            // one; keep the intent from before the first seek.
            PlaybackStatus::Seeking => self.last_intent.unwrap_or(ResumeTarget::Paused),
            other => {
                return Err(AudioError::invalid_argument(format!(
                    "seek is not allowed in state {}",
                    playback_status_str(other)
                )));
            }
        };
        let Some(path) = self.source_path.clone() else {
            return Err(AudioError::internal("no active track to seek"));
        };
        let target = match self.duration_ms {
            Some(duration) => position_ms.min(duration),
            None => position_ms,
        };
        let previous_position = if self.status == PlaybackStatus::Seeking {
            self.seek_previous_position_ms
                .unwrap_or_else(|| self.shared.clock.position_ms())
        } else {
            self.shared.clock.position_ms()
        };

        // Preflight verifies seekability without touching the current ring,
        // output or state (AUDIO_SEEK_UNSUPPORTED contract).
        if let Err(error) = preflight_seek(&path, target) {
            if error.code == ApiErrorCode::AudioSeekUnsupported {
                self.error = Some(error.to_api_error());
                self.publish_state();
                self.emit(AudioEvent::Error(error.clone()));
                return Err(error);
            }
            self.stop_decoder_join();
            self.next_epoch();
            self.last_intent = Some(plan);
            self.shared.clock.freeze_at(previous_position);
            self.enter_error(error.clone(), Some(previous_position));
            return Err(error);
        }

        let mut out_rate = self.current_out_rate();
        if out_rate == 0 {
            if let Err(error) = self.ensure_backend(self.device_selector.clone(), false) {
                self.enter_error(error.clone(), Some(previous_position));
                return Err(error);
            }
            out_rate = self.current_out_rate();
        }
        if out_rate == 0 {
            let error = AudioError::device_unavailable("output stream has no sample rate");
            self.enter_error(error.clone(), Some(previous_position));
            return Err(error);
        }

        self.stop_decoder_join();
        self.error = None;
        self.buffering = false;
        self.seek_previous_position_ms = Some(previous_position);
        self.target = plan;
        self.last_intent = Some(plan);
        self.status = PlaybackStatus::Seeking;
        if let Err(error) = self.start_decoder_epoch(path, target, out_rate, plan) {
            self.enter_error(error.clone(), Some(previous_position));
            return Err(error);
        }
        // R1 does not require the callback ack before the decoder writes to
        // its own new ring; track ack only for the 50 ms degradation watchdog.
        self.seek_ack_deadline = Some(Instant::now() + CALLBACK_ACK_TIMEOUT);
        self.publish_state();
        Ok(())
    }

    fn handle_set_volume(&mut self, volume: f32) -> Result<(), AudioError> {
        if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
            return Err(AudioError::invalid_argument(
                "volume must be a finite number in [0.0, 1.0]",
            ));
        }
        self.shared.set_volume(volume);
        self.error = None;
        self.publish_state();
        Ok(())
    }

    fn handle_set_muted(&mut self, muted: bool) -> Result<(), AudioError> {
        self.shared.set_muted(muted);
        self.error = None;
        self.publish_state();
        Ok(())
    }

    fn handle_set_output_device(&mut self, device_id: Option<String>) -> Result<(), AudioError> {
        if let Some(id) = device_id.as_ref() {
            if id.trim().is_empty() {
                return Err(AudioError::invalid_argument(
                    "device id must not be empty (use null for the system default)",
                ));
            }
        }
        self.device_selector = device_id.clone();
        if self.backend.is_none() {
            // No active output stream; preference is applied on next Load.
            return Ok(());
        }
        let Some(path) = self.source_path.clone() else {
            // Stream without a track (not expected); just reopen on new device.
            self.close_backend();
            if let Err(error) = self.ensure_backend(device_id, true) {
                self.enter_error(error.clone(), None);
                return Err(error);
            }
            self.publish_state();
            return Ok(());
        };
        let plan = match self.status {
            PlaybackStatus::Playing => ResumeTarget::Playing,
            PlaybackStatus::Paused => ResumeTarget::Paused,
            PlaybackStatus::Ready => ResumeTarget::Ready,
            PlaybackStatus::Ended => ResumeTarget::Paused,
            PlaybackStatus::Loading | PlaybackStatus::Seeking => self.target,
            PlaybackStatus::Error => self.last_intent.unwrap_or(ResumeTarget::Paused),
            PlaybackStatus::Idle | PlaybackStatus::Stopped => ResumeTarget::Paused,
        };
        let position = match self.status {
            PlaybackStatus::Ended => self.duration_ms.unwrap_or(0),
            _ => self.shared.clock.position_ms(),
        };

        // Pause/mute, cancel decoder, then drop the old CPAL stream before
        // opening the new device (all on the control thread).
        self.stop_decoder_join();
        self.next_epoch();
        self.close_backend();
        self.underrun_since = None;
        if let Err(error) = self.ensure_backend(device_id, true) {
            self.last_intent = Some(plan);
            self.shared.clock.freeze_at(position);
            self.enter_error(error.clone(), Some(position));
            return Err(error);
        }
        let out_rate = self.current_out_rate();
        if out_rate == 0 {
            let error = AudioError::device_unavailable("output stream has no sample rate");
            self.last_intent = Some(plan);
            self.enter_error(error.clone(), Some(position));
            return Err(error);
        }
        self.error = None;
        self.status = PlaybackStatus::Loading;
        self.buffering = false;
        self.last_intent = Some(plan);
        if let Err(error) = self.start_decoder_epoch(path, position, out_rate, plan) {
            self.enter_error(error.clone(), Some(position));
            return Err(error);
        }
        self.publish_state();
        Ok(())
    }

    fn enter_error(&mut self, error: AudioError, position_ms: Option<u64>) {
        if self.last_intent.is_none() {
            self.last_intent = Some(match self.status {
                PlaybackStatus::Playing => ResumeTarget::Playing,
                PlaybackStatus::Ready => ResumeTarget::Ready,
                PlaybackStatus::Loading | PlaybackStatus::Seeking => self.target,
                _ => ResumeTarget::Paused,
            });
        }
        self.shared.output_enabled.store(0, Ordering::Release);
        if let Some(position) = position_ms {
            self.shared.clock.freeze_at(position);
        } else {
            let position = self.shared.clock.position_ms();
            self.shared.clock.freeze_at(position);
        }
        self.status = PlaybackStatus::Error;
        self.buffering = false;
        self.error = Some(error.to_api_error());
        self.publish_state();
        self.emit(AudioEvent::Error(error));
    }

    fn on_decoder_event(&mut self, event: DecoderEvent) {
        match event {
            DecoderEvent::Prepared {
                epoch, duration_ms, ..
            } => self.on_prepared(epoch, duration_ms),
            DecoderEvent::Eof { epoch } => self.on_decoder_eof(epoch),
            DecoderEvent::Failed { epoch, error } => self.on_decoder_failed(epoch, error),
            DecoderEvent::Cancelled { epoch } => {
                if epoch == self.epoch {
                    debug!(epoch, "decoder reported cancellation for current epoch");
                }
            }
        }
    }

    fn on_prepared(&mut self, epoch: u64, duration_ms: Option<u64>) {
        if epoch != self.epoch || self.awaiting_prepared_epoch != Some(epoch) {
            return;
        }
        self.awaiting_prepared_epoch = None;
        if let Some(duration) = duration_ms {
            self.duration_ms = Some(duration);
            self.shared.clock.reset_epoch(
                epoch,
                self.epoch_out_rate,
                self.duration_ms,
                self.epoch_base_position_ms,
            );
        }
        self.shared.clock.freeze_at(self.epoch_base_position_ms);
        self.epoch_render_baseline = self.shared.clock.frames_rendered();
        self.recovery_attempts = 0;
        self.error = None;
        self.buffering = false;
        self.seek_previous_position_ms = None;
        self.seek_ack_deadline = None;
        self.underrun_since = None;
        match self.target {
            ResumeTarget::Playing => {
                self.status = PlaybackStatus::Playing;
                self.shared
                    .clock
                    .start_advancing(self.epoch_base_position_ms);
                self.shared.output_enabled.store(1, Ordering::Release);
            }
            ResumeTarget::Paused => {
                self.status = PlaybackStatus::Paused;
                self.shared.output_enabled.store(0, Ordering::Release);
            }
            ResumeTarget::Ready => {
                self.status = PlaybackStatus::Ready;
                self.shared.output_enabled.store(0, Ordering::Release);
            }
        }
        self.last_intent = Some(self.target);
        self.publish_state();
    }

    fn on_decoder_eof(&mut self, epoch: u64) {
        if epoch != self.epoch {
            return;
        }
        self.eof_epoch = Some(epoch);
        // The thread sends Eof as its last action and exits; join it promptly
        // so decoder resources are released at EOF.
        if let Some(mut handle) = self.decoder.take() {
            if handle.stop_with_timeout(Duration::from_millis(100)) == JoinOutcome::Detached {
                self.diagnostics
                    .detached_decoders
                    .fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    fn on_decoder_failed(&mut self, epoch: u64, error: AudioError) {
        if epoch != self.epoch {
            return;
        }
        let fallback_position = if self.status == PlaybackStatus::Seeking {
            self.seek_previous_position_ms
                .unwrap_or_else(|| self.shared.clock.position_ms())
        } else {
            self.shared.clock.position_ms()
        };
        let plan = match self.status {
            PlaybackStatus::Playing => ResumeTarget::Playing,
            PlaybackStatus::Paused => ResumeTarget::Paused,
            PlaybackStatus::Ready => ResumeTarget::Ready,
            PlaybackStatus::Loading | PlaybackStatus::Seeking => self.target,
            _ => ResumeTarget::Paused,
        };
        self.stop_decoder_join();
        self.next_epoch();
        self.last_intent = Some(plan);
        if self.status == PlaybackStatus::Seeking {
            // AUDIO_SEEK_UNSUPPORTED and other seek failures keep the
            // pre-seek position per contract.
            self.shared.clock.freeze_at(fallback_position);
        }
        self.enter_error(error, Some(fallback_position));
    }

    fn poll_stream_errors(&mut self) {
        let code = self.shared.take_stream_error_code();
        if code == 0 {
            return;
        }
        match stream_fault_from_code(code) {
            None => {}
            Some(StreamFault::RoutedWarning) => {
                warn!("output audio route changed; CPAL kept the stream active");
            }
            Some(StreamFault::DeviceLost(error)) | Some(StreamFault::StreamError(error)) => {
                self.handle_stream_fault(error);
            }
        }
    }

    fn handle_stream_fault(&mut self, error: AudioError) {
        if matches!(self.status, PlaybackStatus::Idle | PlaybackStatus::Stopped) {
            self.emit(AudioEvent::Error(error));
            return;
        }
        let plan = match self.status {
            PlaybackStatus::Playing => ResumeTarget::Playing,
            PlaybackStatus::Paused => ResumeTarget::Paused,
            PlaybackStatus::Ready => ResumeTarget::Ready,
            PlaybackStatus::Ended => ResumeTarget::Paused,
            PlaybackStatus::Loading | PlaybackStatus::Seeking => self.target,
            PlaybackStatus::Error => self.last_intent.unwrap_or(ResumeTarget::Paused),
            PlaybackStatus::Idle | PlaybackStatus::Stopped => ResumeTarget::Paused,
        };
        let position = self.shared.clock.position_ms();

        let can_retry = self.recovery_attempts < 1 && self.source_path.is_some();
        if !can_retry {
            self.stop_decoder_join();
            self.next_epoch();
            self.close_backend();
            self.shared.clock.freeze_at(position);
            self.last_intent = Some(plan);
            self.enter_error(error, Some(position));
            return;
        }

        self.recovery_attempts += 1;
        self.last_intent = Some(plan);
        self.shared.output_enabled.store(0, Ordering::Release);
        self.shared.clock.freeze_at(position);
        self.stop_decoder_join();
        self.next_epoch();
        self.close_backend();
        self.status = PlaybackStatus::Error;
        self.buffering = false;
        self.error = Some(error.to_api_error());
        self.publish_state();
        self.emit(AudioEvent::Error(error));

        let backoff = self.options.recovery_backoff_ms;
        if backoff > 0 {
            thread::sleep(Duration::from_millis(backoff));
        }
        // Re-open: selected device first, falling back to system default.
        if let Err(open_error) = self.ensure_backend(self.device_selector.clone(), true) {
            self.shared.clock.freeze_at(position);
            self.enter_error(open_error, Some(position));
            return;
        }
        let Some(path) = self.source_path.clone() else {
            self.enter_error(
                AudioError::internal("no source available for recovery"),
                Some(position),
            );
            return;
        };
        let out_rate = self.current_out_rate();
        if out_rate == 0 {
            self.enter_error(
                AudioError::device_unavailable("output stream has no sample rate"),
                Some(position),
            );
            return;
        }
        self.error = None;
        self.status = PlaybackStatus::Loading;
        self.buffering = false;
        if let Err(start_error) = self.start_decoder_epoch(path, position, out_rate, plan) {
            self.enter_error(start_error, Some(position));
            return;
        }
        self.publish_state();
    }

    fn check_callback_ack_timeout(&mut self) {
        let Some(deadline) = self.seek_ack_deadline else {
            return;
        };
        if self.status != PlaybackStatus::Seeking {
            self.seek_ack_deadline = None;
            return;
        }
        if self.shared.adopted_epoch.load(Ordering::Acquire) >= self.epoch {
            self.seek_ack_deadline = None;
            return;
        }
        if Instant::now() >= deadline {
            // Degradation (AUDIO_ENGINE_DESIGN.md §4.3 step 4): the callback
            // is not running (device paused/switched/unplugged). R1 needs no
            // ring reset, so we keep the pending consumer queued and mark the
            // logical state paused at the seek target; no decoder wait/hang.
            self.seek_ack_deadline = None;
            let target = self.epoch_base_position_ms;
            self.shared.clock.freeze_at(target);
            self.shared.output_enabled.store(0, Ordering::Release);
            self.status = PlaybackStatus::Paused;
            self.target = ResumeTarget::Paused;
            self.last_intent = Some(ResumeTarget::Paused);
            warn!(
                epoch = self.epoch,
                "output callback did not acknowledge epoch within 50 ms; degraded to paused"
            );
            self.publish_state();
        }
    }

    fn poll_underrun(&mut self) {
        let total = self.shared.underrun_frames.load(Ordering::Relaxed);
        let now = Instant::now();
        if total > self.last_underrun_count {
            let delta = total - self.last_underrun_count;
            self.last_underrun_count = total;
            if self.status == PlaybackStatus::Playing && !self.buffering {
                self.emit(AudioEvent::Underrun {
                    count_delta: delta.min(u64::from(u32::MAX)) as u32,
                });
                if self.underrun_since.is_none() {
                    self.underrun_since = Some(now);
                }
                self.last_underrun_delta = now;
                if let Some(since) = self.underrun_since {
                    if now.duration_since(since) >= Duration::from_secs(1) {
                        let position = self.shared.clock.position_ms();
                        self.shared.clock.freeze_at(position);
                        self.shared.output_enabled.store(0, Ordering::Release);
                        self.buffering = true;
                        self.underrun_since = None;
                        self.publish_state();
                    }
                }
            } else if self.status != PlaybackStatus::Playing {
                self.underrun_since = None;
            }
        } else if self.underrun_since.is_some()
            && now.duration_since(self.last_underrun_delta) > Duration::from_secs(1)
        {
            self.underrun_since = None;
        }
    }

    fn check_buffering(&mut self) {
        if self.status != PlaybackStatus::Playing || !self.buffering {
            return;
        }
        let Some(pushed_atomic) = self.current_pushed.as_ref() else {
            return;
        };
        let pushed = pushed_atomic.load(Ordering::Relaxed);
        let rendered_in_epoch = self
            .shared
            .clock
            .frames_rendered()
            .saturating_sub(self.epoch_render_baseline);
        let buffered = pushed.saturating_sub(rendered_in_epoch);
        let threshold = prebuffer_frames(self.current_out_rate().max(1)) as u64;
        if buffered >= threshold || self.eof_epoch == Some(self.epoch) {
            let base = self.shared.clock.position_ms();
            self.shared.clock.start_advancing(base);
            self.shared.output_enabled.store(1, Ordering::Release);
            self.buffering = false;
            self.underrun_since = None;
            self.publish_state();
        }
    }

    fn check_eof_drained(&mut self) {
        if self.status != PlaybackStatus::Playing || self.eof_epoch != Some(self.epoch) {
            return;
        }
        let pushed = self
            .current_pushed
            .as_ref()
            .map(|p| p.load(Ordering::Relaxed))
            .unwrap_or(0);
        let rendered_in_epoch = self
            .shared
            .clock
            .frames_rendered()
            .saturating_sub(self.epoch_render_baseline);
        if rendered_in_epoch < pushed {
            return;
        }
        let final_position = self
            .duration_ms
            .unwrap_or_else(|| self.shared.clock.position_ms());
        self.shared.output_enabled.store(0, Ordering::Release);
        self.shared.clock.freeze_at(final_position);
        self.status = PlaybackStatus::Ended;
        self.buffering = false;
        self.eof_epoch = None;
        self.current_pushed = None;
        self.underrun_since = None;
        self.seek_previous_position_ms = None;
        self.publish_state();
        self.emit(AudioEvent::TrackEnded {
            track_id: self.track_id.clone(),
            epoch: self.epoch,
        });
    }

    fn periodic_tick(&mut self) {
        if self.status != PlaybackStatus::Playing {
            self.last_tick = None;
            return;
        }
        let due = self
            .last_tick
            .map(|t| t.elapsed() >= TICK_INTERVAL)
            .unwrap_or(true);
        if due {
            self.last_tick = Some(Instant::now());
            let position_ms = self.shared.clock.position_ms();
            self.emit(AudioEvent::PositionTick {
                position_ms,
                at_unix_ms: now_ms(),
                epoch: self.epoch,
            });
        }
    }
}

fn playback_status_str(status: PlaybackStatus) -> &'static str {
    match status {
        PlaybackStatus::Idle => "idle",
        PlaybackStatus::Loading => "loading",
        PlaybackStatus::Ready => "ready",
        PlaybackStatus::Playing => "playing",
        PlaybackStatus::Paused => "paused",
        PlaybackStatus::Seeking => "seeking",
        PlaybackStatus::Ended => "ended",
        PlaybackStatus::Stopped => "stopped",
        PlaybackStatus::Error => "error",
    }
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
