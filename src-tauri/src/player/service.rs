//! M2-C PlayerService: event loop, queue orchestration and engine command
//! translation.
//!
//! The PlayerService owns the in-memory queue and runs on its own event loop
//! thread (`lyrion-player-loop`). It receives commands from the Tauri layer over
//! a bounded channel, translates them into `AudioEngine` commands, and converts
//! engine events into `player:*` Tauri events. It never touches the audio
//! callback path.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};
use lyrion_audio::{
    AudioEngine, AudioEngineHandle, AudioError, AudioEvent, AudioSource, EngineOptions,
};
use lyrion_core::{
    ApiError, ApiErrorCode, ApiResult, PlaybackStateSnapshot, PlayerStateView, ProviderRepository,
    QueueContext, QueueContextType, QueueSnapshot, RepeatMode, TrackAvailability, TrackDetail,
    TrackSummary,
};
use lyrion_db::Db;
use tauri::{AppHandle, Emitter};

use crate::player::queue::QueueModel;

/// Command acknowledgement timeout (mirrors the AudioEngine 5 s ack).
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
/// Maximum time a caller may wait to enqueue a command before the channel is
/// reported full (prevents unbounded blocking when the loop is busy).
pub const COMMAND_SEND_TIMEOUT: Duration = Duration::from_millis(500);
/// Maximum time `PlayerService::shutdown` waits for the player loop to exit.
/// Covers one in-flight engine command acknowledgement (5 s) plus loop tick
/// (200 ms) and a safety margin.
pub const PLAYER_LOOP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(6);
const COMMAND_CHANNEL_CAPACITY: usize = 64;
/// Event loop wake-up interval when no command is pending.
const TICK_INTERVAL: Duration = Duration::from_millis(200);

/// Commands dispatched from the Tauri layer to the PlayerService event loop.
pub enum PlayerCommand {
    GetState(Sender<ApiResult<PlayerStateView>>),
    GetQueue(Sender<ApiResult<QueueSnapshot>>),
    Load {
        track_id: String,
        start_ms: u64,
        autoplay: bool,
        reply: Sender<ApiResult<PlaybackStateSnapshot>>,
    },
    Play(Sender<ApiResult<PlaybackStateSnapshot>>),
    Pause(Sender<ApiResult<PlaybackStateSnapshot>>),
    Stop(Sender<ApiResult<PlaybackStateSnapshot>>),
    Seek {
        position_ms: u64,
        reply: Sender<ApiResult<PlaybackStateSnapshot>>,
    },
    SetVolume {
        volume: f32,
        reply: Sender<ApiResult<PlaybackStateSnapshot>>,
    },
    SetMuted {
        muted: bool,
        reply: Sender<ApiResult<PlaybackStateSnapshot>>,
    },
    SetOutputDevice {
        device_id: Option<String>,
        reply: Sender<ApiResult<PlaybackStateSnapshot>>,
    },
    Next(Sender<ApiResult<PlayerStateView>>),
    Previous(Sender<ApiResult<PlayerStateView>>),
    SetRepeat {
        mode: RepeatMode,
        reply: Sender<ApiResult<QueueSnapshot>>,
    },
    SetShuffle {
        shuffle: bool,
        reply: Sender<ApiResult<QueueSnapshot>>,
    },
    SetQueue {
        track_ids: Vec<String>,
        context: Option<QueueContext>,
        start_index: Option<u32>,
        autoplay: bool,
        reply: Sender<ApiResult<PlayerStateView>>,
    },
    Shutdown,
}

/// Cloneable handle used by Tauri commands to dispatch PlayerCommands.
#[derive(Clone)]
pub struct PlayerServiceHandle {
    cmd_tx: Sender<PlayerCommand>,
}

impl PlayerServiceHandle {
    fn dispatch(&self, command: PlayerCommand) -> ApiResult<()> {
        match self.cmd_tx.send_timeout(command, COMMAND_SEND_TIMEOUT) {
            Ok(()) => Ok(()),
            Err(SendTimeoutError::Timeout(_)) => Err(ApiError::new(
                ApiErrorCode::AudioInternal,
                "player command channel is full",
            )),
            Err(SendTimeoutError::Disconnected(_)) => {
                Err(ApiError::internal("player service is not running"))
            }
        }
    }

    fn await_reply<T>(reply: &Receiver<ApiResult<T>>) -> ApiResult<T> {
        match reply.recv_timeout(COMMAND_TIMEOUT) {
            Ok(result) => result,
            Err(RecvTimeoutError::Timeout) => Err(ApiError::new(
                ApiErrorCode::AudioInternal,
                "player command acknowledgement timed out",
            )),
            Err(RecvTimeoutError::Disconnected) => Err(ApiError::new(
                ApiErrorCode::AudioInternal,
                "player service ended before acknowledging command",
            )),
        }
    }

    pub fn get_state(&self) -> ApiResult<PlayerStateView> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::GetState(tx))?;
        Self::await_reply(&rx)
    }

    pub fn get_queue(&self) -> ApiResult<QueueSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::GetQueue(tx))?;
        Self::await_reply(&rx)
    }

    pub fn load(
        &self,
        track_id: &str,
        start_ms: u64,
        autoplay: bool,
    ) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Load {
            track_id: track_id.to_string(),
            start_ms,
            autoplay,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    pub fn play(&self) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Play(tx))?;
        Self::await_reply(&rx)
    }

    pub fn pause(&self) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Pause(tx))?;
        Self::await_reply(&rx)
    }

    pub fn stop(&self) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Stop(tx))?;
        Self::await_reply(&rx)
    }

    pub fn seek(&self, position_ms: u64) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Seek {
            position_ms,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    pub fn set_volume(&self, volume: f32) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetVolume { volume, reply: tx })?;
        Self::await_reply(&rx)
    }

    pub fn set_muted(&self, muted: bool) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetMuted { muted, reply: tx })?;
        Self::await_reply(&rx)
    }

    pub fn set_output_device(&self, device_id: Option<String>) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetOutputDevice {
            device_id,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    pub fn next(&self) -> ApiResult<PlayerStateView> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Next(tx))?;
        Self::await_reply(&rx)
    }

    pub fn previous(&self) -> ApiResult<PlayerStateView> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::Previous(tx))?;
        Self::await_reply(&rx)
    }

    pub fn set_repeat(&self, mode: RepeatMode) -> ApiResult<QueueSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetRepeat { mode, reply: tx })?;
        Self::await_reply(&rx)
    }

    pub fn set_shuffle(&self, shuffle: bool) -> ApiResult<QueueSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetShuffle { shuffle, reply: tx })?;
        Self::await_reply(&rx)
    }

    /// Replace the queue with the given track ids, set the current item to
    /// `start_index` (default 0), and load it with `autoplay`.
    pub fn set_queue(
        &self,
        track_ids: &[String],
        context: Option<QueueContext>,
        start_index: Option<u32>,
        autoplay: bool,
    ) -> ApiResult<PlayerStateView> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetQueue {
            track_ids: track_ids.to_vec(),
            context,
            start_index,
            autoplay,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }
}

/// Engine operations used by the PlayerService loop (implemented by
/// `AudioEngineHandle` in production and by a fake engine in tests).
pub(crate) trait EngineControl: Send + Sync {
    fn snapshot(&self) -> PlaybackStateSnapshot;
    fn load(
        &self,
        source: AudioSource,
        start_ms: u64,
        autoplay: bool,
        track_id: Option<String>,
    ) -> Result<(), AudioError>;
    fn play(&self) -> Result<(), AudioError>;
    fn pause(&self) -> Result<(), AudioError>;
    fn stop(&self) -> Result<(), AudioError>;
    fn seek(&self, position_ms: u64) -> Result<(), AudioError>;
    fn set_volume(&self, volume: f32) -> Result<(), AudioError>;
    fn set_muted(&self, muted: bool) -> Result<(), AudioError>;
    fn set_output_device(&self, device_id: Option<String>) -> Result<(), AudioError>;
}

impl EngineControl for AudioEngineHandle {
    fn snapshot(&self) -> PlaybackStateSnapshot {
        AudioEngineHandle::snapshot(self)
    }

    fn load(
        &self,
        source: AudioSource,
        start_ms: u64,
        autoplay: bool,
        track_id: Option<String>,
    ) -> Result<(), AudioError> {
        AudioEngineHandle::load(self, source, start_ms, autoplay, track_id)
    }

    fn play(&self) -> Result<(), AudioError> {
        AudioEngineHandle::play(self)
    }

    fn pause(&self) -> Result<(), AudioError> {
        AudioEngineHandle::pause(self)
    }

    fn stop(&self) -> Result<(), AudioError> {
        AudioEngineHandle::stop(self)
    }

    fn seek(&self, position_ms: u64) -> Result<(), AudioError> {
        AudioEngineHandle::seek(self, position_ms)
    }

    fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
        AudioEngineHandle::set_volume(self, volume)
    }

    fn set_muted(&self, muted: bool) -> Result<(), AudioError> {
        AudioEngineHandle::set_muted(self, muted)
    }

    fn set_output_device(&self, device_id: Option<String>) -> Result<(), AudioError> {
        AudioEngineHandle::set_output_device(self, device_id)
    }
}

/// Sink for `player:*` Tauri events (Tauri emitter in production, recorder in
/// tests).
pub(crate) trait EventSink: Send + Sync {
    fn emit(&self, event: &str, payload: serde_json::Value);
}

struct TauriEventSink {
    app: AppHandle,
}

impl EventSink for TauriEventSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        let _ = self.app.emit(event, payload);
    }
}

/// PlayerService: owns the AudioEngine and the PlayerService event loop thread.
pub struct PlayerService {
    handle: PlayerServiceHandle,
    engine: Option<AudioEngine>,
    join: Option<JoinHandle<()>>,
    loop_done: Receiver<()>,
    shutdown_flag: Arc<AtomicBool>,
}

impl PlayerService {
    /// Start the engine and the PlayerService event loop. The engine control
    /// thread and the player loop thread are distinct and isolated.
    pub fn start(app: AppHandle, db: Arc<Db>, options: EngineOptions) -> ApiResult<Self> {
        let engine = AudioEngine::start(options).map_err(|e| e.to_api_error())?;
        let engine_handle = engine.handle();
        let engine_events = engine.events();
        let sink: Arc<dyn EventSink> = Arc::new(TauriEventSink { app });
        Self::start_inner(
            Arc::new(engine_handle),
            engine_events,
            Some(engine),
            db,
            sink,
        )
    }

    fn start_inner(
        engine_control: Arc<dyn EngineControl>,
        engine_events: Receiver<AudioEvent>,
        engine: Option<AudioEngine>,
        db: Arc<Db>,
        sink: Arc<dyn EventSink>,
    ) -> ApiResult<Self> {
        let (cmd_tx, cmd_rx) = bounded::<PlayerCommand>(COMMAND_CHANNEL_CAPACITY);
        let (done_tx, loop_done) = bounded::<()>(1);
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let flag_clone = Arc::clone(&shutdown_flag);

        let join = thread::Builder::new()
            .name("lyrion-player-loop".to_string())
            .spawn(move || {
                let mut state = PlayerLoopState {
                    engine: engine_control,
                    engine_events,
                    cmd_rx,
                    db,
                    queue: QueueModel::empty(),
                    sink,
                    request_id: 0,
                    epoch_owners: HashMap::new(),
                    shutdown: false,
                    shutdown_flag: flag_clone,
                };
                state.run();
                let _ = done_tx.try_send(());
            })
            .map_err(|e| ApiError::internal(format!("failed to spawn player loop: {e}")))?;

        Ok(Self {
            handle: PlayerServiceHandle { cmd_tx },
            engine,
            join: Some(join),
            loop_done,
            shutdown_flag,
        })
    }

    pub fn handle(&self) -> PlayerServiceHandle {
        self.handle.clone()
    }

    /// Stop the player loop, then shut down the engine.
    ///
    /// Bounded waits:
    /// - the shared `shutdown_flag` is set first and a non-blocking `Shutdown`
    ///   nudge is tried (never blocks even when the command channel is full);
    /// - the loop completion signal is awaited for at most
    ///   `PLAYER_LOOP_SHUTDOWN_TIMEOUT` (6 s, covering one in-flight engine
    ///   command ack of up to 5 s plus a loop tick); on timeout the loop is
    ///   detached with a warning rather than waiting forever;
    /// - `AudioEngine::shutdown` then performs the engine's own bounded
    ///   shutdown (its command ack timeout up to 5 s + 1.5 s control-thread
    ///   join timeout, detaching only on timeout).
    pub fn shutdown(mut self) {
        self.shutdown_flag.store(true, Ordering::Release);
        let _ = self.handle.cmd_tx.try_send(PlayerCommand::Shutdown);

        let loop_finished = match self.loop_done.recv_timeout(PLAYER_LOOP_SHUTDOWN_TIMEOUT) {
            Ok(()) | Err(RecvTimeoutError::Disconnected) => true,
            Err(RecvTimeoutError::Timeout) => false,
        };
        if loop_finished {
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
        } else {
            tracing::warn!(
                timeout_ms = PLAYER_LOOP_SHUTDOWN_TIMEOUT.as_millis() as u64,
                "player loop did not exit within timeout; detaching"
            );
            // Explicit, bounded fallback; the shutdown flag is already set so
            // the loop exits as soon as its current engine call returns.
            let _ = self.join.take();
        }

        if let Some(engine) = self.engine.take() {
            engine.shutdown();
        }
    }
}

struct PlayerLoopState {
    engine: Arc<dyn EngineControl>,
    engine_events: Receiver<AudioEvent>,
    cmd_rx: Receiver<PlayerCommand>,
    db: Arc<Db>,
    queue: QueueModel,
    sink: Arc<dyn EventSink>,
    request_id: u64,
    /// Maps an engine epoch to the PlayerService request id that created or
    /// last drove that epoch. Used to attribute asynchronous engine events
    /// (decoder prepared/failed, EOF, EOS, device/underrun) without ever
    /// stamping them with an unrelated later request id.
    epoch_owners: HashMap<u64, u64>,
    shutdown: bool,
    shutdown_flag: Arc<AtomicBool>,
}

impl PlayerLoopState {
    fn run(&mut self) {
        while !self.shutdown && !self.shutdown_flag.load(Ordering::Acquire) {
            self.drain_engine_events(None);
            match self.cmd_rx.recv_timeout(TICK_INTERVAL) {
                Ok(command) => {
                    // Drain anything that arrived while we were idle so it is
                    // attributed by its own epoch, never by this new command.
                    self.drain_engine_events(None);
                    self.handle_command(command);
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn next_request_id(&mut self) -> u64 {
        self.request_id = self.request_id.wrapping_add(1);
        self.request_id
    }

    fn with_request_id(
        &self,
        mut snap: PlaybackStateSnapshot,
        request_id: u64,
    ) -> PlaybackStateSnapshot {
        snap.request_id = request_id;
        snap
    }

    fn request_for_epoch(&self, epoch: u64) -> u64 {
        self.epoch_owners.get(&epoch).copied().unwrap_or(0)
    }

    fn emit_json(&self, event: &str, payload: serde_json::Value) {
        self.sink.emit(event, payload);
    }

    fn emit_state(&self, snapshot: &PlaybackStateSnapshot) {
        let payload = serde_json::to_value(snapshot).unwrap_or(serde_json::Value::Null);
        self.sink.emit("player:state", payload);
    }

    /// Drain engine events. When `attributed` is `Some(request_id)`, the events
    /// were produced synchronously by that engine command; otherwise each event
    /// is attributed through its epoch owner.
    fn drain_engine_events(&mut self, attributed: Option<u64>) {
        while let Ok(event) = self.engine_events.try_recv() {
            self.on_engine_event(event, attributed);
        }
    }

    fn on_engine_event(&mut self, event: AudioEvent, attributed: Option<u64>) {
        match event {
            AudioEvent::StateChanged(snap) => {
                let rid = attributed.unwrap_or_else(|| self.request_for_epoch(snap.epoch));
                let snap = self.with_request_id(snap, rid);
                self.emit_state(&snap);
            }
            AudioEvent::PositionTick {
                position_ms,
                at_unix_ms,
                epoch,
            } => {
                let rid = attributed.unwrap_or_else(|| self.request_for_epoch(epoch));
                let payload = serde_json::json!({
                    "trackId": self.queue.current_track_id(),
                    "positionMs": position_ms,
                    "durationMs": self.queue.current_duration_ms(),
                    "atUnixMs": at_unix_ms,
                    "epoch": epoch,
                    "requestId": rid,
                });
                self.emit_json("player:progress", payload);
            }
            AudioEvent::TrackEnded { track_id, epoch } => {
                let rid = attributed.unwrap_or_else(|| self.request_for_epoch(epoch));
                let payload = serde_json::json!({
                    "trackId": track_id,
                    "epoch": epoch,
                    "requestId": rid,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:track-ended", payload);
                self.auto_advance_after_ended();
            }
            AudioEvent::Error(error) => {
                let snap = self.engine.snapshot();
                let rid = attributed.unwrap_or_else(|| self.request_for_epoch(snap.epoch));
                let payload = serde_json::json!({
                    "code": error.code,
                    "message": error.message,
                    "retryable": error.retryable,
                    "details": null,
                    "trackId": self.queue.current_track_id(),
                    "epoch": snap.epoch,
                    "requestId": rid,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:error", payload);
            }
            AudioEvent::DeviceChanged { device_id, name } => {
                let snap = self.engine.snapshot();
                let rid = attributed.unwrap_or_else(|| self.request_for_epoch(snap.epoch));
                let payload = serde_json::json!({
                    "deviceId": device_id,
                    "name": name,
                    "epoch": snap.epoch,
                    "requestId": rid,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:device", payload);
            }
            AudioEvent::Underrun { count_delta } => {
                let snap = self.engine.snapshot();
                let rid = attributed.unwrap_or_else(|| self.request_for_epoch(snap.epoch));
                let payload = serde_json::json!({
                    "countDelta": count_delta,
                    "epoch": snap.epoch,
                    "requestId": rid,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:underrun", payload);
            }
        }
    }

    /// Attribute a synchronous engine command's result and drain the engine
    /// events it produced under `request_id`.
    fn complete_engine_command(
        &mut self,
        request_id: u64,
        result: ApiResult<()>,
    ) -> ApiResult<PlaybackStateSnapshot> {
        let snapshot = self.engine.snapshot();
        self.epoch_owners.insert(snapshot.epoch, request_id);
        self.drain_engine_events(Some(request_id));
        result.map(|()| self.with_request_id(snapshot, request_id))
    }

    /// TrackEnded auto-advance: Repeat::All or a following item loads the next
    /// track; Repeat::Off at the end exposes Ended; Repeat::One replays.
    fn auto_advance_after_ended(&mut self) {
        let repeat = self.queue.repeat;
        let next = self.queue.next_index();
        match (repeat, next) {
            (RepeatMode::One, _) => {
                // Replay current: seek to start and resume.
                if self.queue.current_index().is_some() {
                    let request_id = self.next_request_id();
                    self.drain_engine_events(None);
                    let _ = self.engine.seek(0);
                    let _ = self.engine.play();
                    let _ = self.complete_engine_command(request_id, Ok(()));
                }
            }
            (_, Some(index)) => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let _ = self.command_load_index(index, request_id);
            }
            (_, None) => {
                // Repeat::Off at end: engine already exposed Ended; do nothing.
            }
        }
    }

    fn handle_command(&mut self, command: PlayerCommand) {
        match command {
            PlayerCommand::GetState(reply) => {
                let view = PlayerStateView {
                    playback: self.with_request_id(self.engine.snapshot(), self.request_id),
                    queue: self.queue.snapshot(),
                };
                let _ = reply.send(Ok(view));
            }
            PlayerCommand::GetQueue(reply) => {
                let _ = reply.send(Ok(self.queue.snapshot()));
            }
            PlayerCommand::Load {
                track_id,
                start_ms,
                autoplay,
                reply,
            } => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let resolved = self.resolve_track(&track_id);
                let snap = match resolved {
                    Err(error) => {
                        self.drain_engine_events(None);
                        Err(error)
                    }
                    Ok((summary, file_path)) => {
                        self.apply_queue_for_load(&track_id, summary);
                        let result = self
                            .engine
                            .load(
                                AudioSource::LocalFile { path: file_path },
                                start_ms,
                                autoplay,
                                Some(track_id),
                            )
                            .map_err(|e| e.to_api_error());
                        self.complete_engine_command(request_id, result)
                    }
                };
                let _ = reply.send(snap);
            }
            PlayerCommand::Play(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let result = self.engine.play().map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Pause(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let result = self.engine.pause().map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Stop(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let result = self.engine.stop().map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Seek { position_ms, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let result = self.engine.seek(position_ms).map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::SetVolume { volume, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let previous = self.engine.snapshot().volume as f32;
                let applied = self.engine.set_volume(volume).map_err(|e| e.to_api_error());
                let result = match applied {
                    Err(error) => Err(error),
                    Ok(()) => match self.persist_audio_settings(Some(f64::from(volume)), None) {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            // Keep Rust engine state equal to the persisted
                            // setting on persistence failure.
                            let _ = self.engine.set_volume(previous);
                            Err(error)
                        }
                    },
                };
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::SetMuted { muted, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let previous = self.engine.snapshot().muted;
                let applied = self.engine.set_muted(muted).map_err(|e| e.to_api_error());
                let result = match applied {
                    Err(error) => Err(error),
                    Ok(()) => match self.persist_audio_settings(None, Some(muted)) {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            let _ = self.engine.set_muted(previous);
                            Err(error)
                        }
                    },
                };
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::SetOutputDevice { device_id, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let result = self
                    .engine
                    .set_output_device(device_id)
                    .map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Next(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let view = match self.queue.next_index() {
                    Some(index) => self.command_load_index(index, request_id),
                    None => Err(ApiError::not_found("queue empty or at boundary")),
                };
                let _ = reply.send(view);
            }
            PlayerCommand::Previous(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events(None);
                let view = match self.queue.previous_index() {
                    Some(index) => self.command_load_index(index, request_id),
                    None => Err(ApiError::not_found("queue empty or at boundary")),
                };
                let _ = reply.send(view);
            }
            PlayerCommand::SetRepeat { mode, reply } => {
                self.queue.set_repeat(mode);
                let _ = reply.send(Ok(self.queue.snapshot()));
            }
            PlayerCommand::SetShuffle { shuffle, reply } => {
                self.queue.set_shuffle(shuffle);
                let _ = reply.send(Ok(self.queue.snapshot()));
            }
            PlayerCommand::SetQueue {
                track_ids,
                context,
                start_index,
                autoplay,
                reply,
            } => {
                self.drain_engine_events(None);
                let view = self.handle_set_queue(track_ids, context, start_index, autoplay);
                let _ = reply.send(view);
            }
            PlayerCommand::Shutdown => {
                self.shutdown = true;
            }
        }
    }

    fn handle_set_queue(
        &mut self,
        track_ids: Vec<String>,
        context: Option<QueueContext>,
        start_index: Option<u32>,
        autoplay: bool,
    ) -> ApiResult<PlayerStateView> {
        if track_ids.is_empty() {
            return Err(ApiError::validation("trackIds must not be empty"));
        }
        let start = start_index.unwrap_or(0) as usize;
        if start >= track_ids.len() {
            return Err(ApiError::validation("startIndex is out of range"));
        }

        // Resolve everything before mutating the queue so validation failures
        // leave the existing queue and playback untouched.
        let mut summaries = Vec::with_capacity(track_ids.len());
        let mut paths = Vec::with_capacity(track_ids.len());
        for track_id in &track_ids {
            match self.resolve_track(track_id) {
                Ok((summary, path)) => {
                    summaries.push(summary);
                    paths.push(path);
                }
                Err(error) => {
                    self.drain_engine_events(None);
                    return Err(error);
                }
            }
        }

        let request_id = self.next_request_id();
        self.queue.set_items(summaries, context);
        self.queue.set_current(start as u32);
        let track_id = track_ids[start].clone();
        let file_path = paths[start].clone();
        let result = self
            .engine
            .load(
                AudioSource::LocalFile { path: file_path },
                0,
                autoplay,
                Some(track_id),
            )
            .map_err(|e| e.to_api_error());
        let snap = self.complete_engine_command(request_id, result);
        snap.map(|playback| PlayerStateView {
            playback,
            queue: self.queue.snapshot(),
        })
    }

    /// Resolve a track id to its summary and file path via the DB, validating
    /// that it exists and is playable.
    fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)> {
        let detail = self
            .db
            .get_track_detail(track_id)?
            .ok_or_else(|| ApiError::not_found(format!("track not found: {track_id}")))?;
        let TrackDetail {
            summary, file_path, ..
        } = detail;
        if summary.availability != TrackAvailability::Playable {
            return Err(ApiError::conflict(format!(
                "track is not playable: {track_id}"
            )));
        }
        let file_path = file_path
            .ok_or_else(|| ApiError::not_found(format!("track has no file path: {track_id}")))?;
        Ok((summary, PathBuf::from(file_path)))
    }

    /// Update the queue for a `player_load`: if the track is in the current
    /// queue, move the current index to it; otherwise replace the queue with a
    /// single-item queue (context `single`) so the queue snapshot always
    /// reflects the currently playing track.
    fn apply_queue_for_load(&mut self, track_id: &str, summary: TrackSummary) {
        if let Some(index) = self.queue.find_index(track_id) {
            self.queue.set_current(index);
        } else {
            self.queue.set_items(
                vec![summary],
                Some(QueueContext {
                    context_type: QueueContextType::Single,
                    id: None,
                }),
            );
            self.queue.set_current(0);
        }
    }

    /// Load a queue item by index (used by next/previous and auto-advance).
    fn command_load_index(&mut self, index: u32, request_id: u64) -> ApiResult<PlayerStateView> {
        let track_id = self
            .queue
            .items
            .get(index as usize)
            .map(|track| track.id.clone())
            .ok_or_else(|| ApiError::not_found(format!("queue index out of range: {index}")))?;
        let (_, file_path) = match self.resolve_track(&track_id) {
            Ok(value) => value,
            Err(error) => {
                self.drain_engine_events(None);
                return Err(error);
            }
        };
        self.queue.set_current(index);
        let result = self
            .engine
            .load(
                AudioSource::LocalFile { path: file_path },
                0,
                true,
                Some(track_id),
            )
            .map_err(|e| e.to_api_error());
        let snap = self.complete_engine_command(request_id, result);
        snap.map(|playback| PlayerStateView {
            playback,
            queue: self.queue.snapshot(),
        })
    }

    fn persist_audio_settings(&self, volume: Option<f64>, muted: Option<bool>) -> ApiResult<()> {
        let mut settings = self.db.load_settings()?;
        if let Some(value) = volume {
            settings.audio.volume = value;
        }
        if let Some(value) = muted {
            settings.audio.muted = value;
        }
        self.db.save_settings(&settings, now_ms())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyrion_core::{
        OutputDevice, PlaybackStatus, RootScanOutcome, ScanRootStatus, ScanTrackAction,
        ScannedTrack, TrackAvailability,
    };
    use std::sync::atomic::AtomicU64;
    use std::sync::{Condvar, Mutex};
    use std::time::Instant;

    // ---------- test doubles ----------

    #[derive(Default)]
    struct RecordingSink {
        events: Mutex<Vec<(String, serde_json::Value)>>,
    }

    impl EventSink for RecordingSink {
        fn emit(&self, event: &str, payload: serde_json::Value) {
            self.events
                .lock()
                .unwrap()
                .push((event.to_string(), payload));
        }
    }

    impl RecordingSink {
        fn snapshot(&self) -> Vec<(String, serde_json::Value)> {
            self.events.lock().unwrap().clone()
        }

        fn events_named(&self, name: &str) -> Vec<serde_json::Value> {
            self.snapshot()
                .into_iter()
                .filter(|(event, _)| event == name)
                .map(|(_, payload)| payload)
                .collect()
        }
    }

    #[derive(Default)]
    struct PlayGate {
        entered: AtomicBool,
        proceed: Mutex<bool>,
        cv: Condvar,
    }

    impl PlayGate {
        fn wait(&self) {
            self.entered.store(true, Ordering::Release);
            let mut guard = self.proceed.lock().unwrap();
            while !*guard {
                let (next, _) = self.cv.wait_timeout(guard, Duration::from_secs(5)).unwrap();
                guard = next;
                if !*guard {
                    // Safety timeout so a failed test cannot hang the suite.
                    break;
                }
            }
        }

        fn release(&self) {
            *self.proceed.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }

    struct FakeEngine {
        state: Mutex<PlaybackStateSnapshot>,
        events: Sender<AudioEvent>,
        play_gate: Option<Arc<PlayGate>>,
        load_count: AtomicU64,
    }

    impl FakeEngine {
        fn new(events: Sender<AudioEvent>, play_gate: Option<Arc<PlayGate>>) -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(PlaybackStateSnapshot::idle(0)),
                events,
                play_gate,
                load_count: AtomicU64::new(0),
            })
        }

        fn mutate<F: FnOnce(&mut PlaybackStateSnapshot)>(&self, apply: F) -> PlaybackStateSnapshot {
            let mut guard = self.state.lock().unwrap();
            apply(&mut guard);
            guard.revision = guard.revision.wrapping_add(1);
            let snapshot = guard.clone();
            drop(guard);
            let _ = self.events.send(AudioEvent::StateChanged(snapshot.clone()));
            snapshot
        }

        fn push_event(&self, event: AudioEvent) {
            let _ = self.events.send(event);
        }
    }

    impl EngineControl for FakeEngine {
        fn snapshot(&self) -> PlaybackStateSnapshot {
            self.state.lock().unwrap().clone()
        }

        fn load(
            &self,
            _source: AudioSource,
            start_ms: u64,
            autoplay: bool,
            track_id: Option<String>,
        ) -> Result<(), AudioError> {
            self.load_count.fetch_add(1, Ordering::Relaxed);
            self.mutate(|snap| {
                snap.epoch += 1;
                snap.track_id = track_id;
                snap.position_ms = start_ms;
                snap.duration_ms = Some(1000);
                snap.status = if autoplay {
                    PlaybackStatus::Playing
                } else {
                    PlaybackStatus::Ready
                };
                snap.buffering = false;
                snap.error = None;
            });
            Ok(())
        }

        fn play(&self) -> Result<(), AudioError> {
            if let Some(gate) = &self.play_gate {
                gate.wait();
            }
            self.mutate(|snap| {
                snap.status = PlaybackStatus::Playing;
            });
            Ok(())
        }

        fn pause(&self) -> Result<(), AudioError> {
            self.mutate(|snap| {
                snap.status = PlaybackStatus::Paused;
            });
            Ok(())
        }

        fn stop(&self) -> Result<(), AudioError> {
            self.mutate(|snap| {
                snap.status = PlaybackStatus::Stopped;
                snap.position_ms = 0;
            });
            Ok(())
        }

        fn seek(&self, position_ms: u64) -> Result<(), AudioError> {
            self.mutate(|snap| {
                snap.epoch += 1;
                snap.position_ms = position_ms;
            });
            Ok(())
        }

        fn set_volume(&self, volume: f32) -> Result<(), AudioError> {
            if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
                return Err(AudioError::invalid_argument(
                    "volume must be a finite number in [0.0, 1.0]",
                ));
            }
            self.mutate(|snap| {
                snap.volume = f64::from(volume);
            });
            Ok(())
        }

        fn set_muted(&self, muted: bool) -> Result<(), AudioError> {
            self.mutate(|snap| {
                snap.muted = muted;
            });
            Ok(())
        }

        fn set_output_device(&self, device_id: Option<String>) -> Result<(), AudioError> {
            self.mutate(|snap| {
                snap.output_device = device_id.map(|id| OutputDevice {
                    id: Some(id),
                    name: "Test Device".into(),
                });
            });
            Ok(())
        }
    }

    struct TestRig {
        service: Option<PlayerService>,
        handle: PlayerServiceHandle,
        engine: Arc<FakeEngine>,
        sink: Arc<RecordingSink>,
        db: Arc<Db>,
    }

    impl TestRig {
        fn shutdown(mut self) {
            if let Some(service) = self.service.take() {
                service.shutdown();
            }
        }
    }

    fn scanned_track(id: &str) -> ScannedTrack {
        let path = format!("C:/lyrion-test/{id}.wav");
        ScannedTrack {
            id: id.to_string(),
            external_id: lyrion_core::path_key(&path),
            action: ScanTrackAction::Added,
            title: id.to_string(),
            sort_title: id.to_string(),
            artist_display: "Artist".into(),
            artists: vec!["Artist".into()],
            album_title: Some("Album".into()),
            album_artist: Some("Artist".into()),
            track_no: Some(1),
            disc_no: Some(1),
            duration_ms: Some(1000),
            year: Some(2026),
            genre: None,
            format: Some("wav".into()),
            sample_rate: Some(8000),
            bit_depth: Some(16),
            channels: Some(1),
            bitrate_kbps: Some(128),
            file_size_bytes: 100,
            file_mtime_ms: Some(1),
            file_path: path,
            file_fingerprint: Some(format!("fp-{id}")),
            availability: TrackAvailability::Playable,
            availability_reason: None,
        }
    }

    fn test_db_with_tracks(ids: &[&str]) -> Arc<Db> {
        let db = Db::open_in_memory().unwrap();
        let root_path = std::env::temp_dir().join("lyrion-player-service-test-root");
        let root = db.add_root(&root_path.to_string_lossy(), 100).unwrap();
        let tracks = ids.iter().map(|id| scanned_track(id)).collect::<Vec<_>>();
        let outcome = RootScanOutcome {
            root_id: root.id.clone(),
            status: ScanRootStatus::Completed,
            discovered: ids.len() as u64,
            processed: ids.len() as u64,
            added: ids.len() as u64,
            updated: 0,
            moved: 0,
            missing_marked: 0,
            skipped: 0,
            errors: 0,
            error_message: None,
            tracks,
            missing_track_ids: vec![],
        };
        db.apply_root_scan_outcome(&outcome, Some("scan-test"), 200)
            .unwrap();
        Arc::new(db)
    }

    fn start_rig_with_db(
        db: Arc<Db>,
        play_gate: Option<Arc<PlayGate>>,
    ) -> (
        PlayerService,
        PlayerServiceHandle,
        Arc<FakeEngine>,
        Arc<RecordingSink>,
    ) {
        let (events_tx, events_rx) = bounded::<AudioEvent>(256);
        let engine = FakeEngine::new(events_tx, play_gate);
        let sink = Arc::new(RecordingSink::default());
        let engine_ctrl: Arc<dyn EngineControl> = engine.clone();
        let sink_ctrl: Arc<dyn EventSink> = sink.clone();
        let service =
            PlayerService::start_inner(engine_ctrl, events_rx, None, db, sink_ctrl).unwrap();
        let handle = service.handle();
        (service, handle, engine, sink)
    }

    fn start_rig(ids: &[&str]) -> TestRig {
        let db = test_db_with_tracks(ids);
        let (service, handle, engine, sink) = start_rig_with_db(db.clone(), None);
        TestRig {
            service: Some(service),
            handle,
            engine,
            sink,
            db,
        }
    }

    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|id| id.to_string()).collect()
    }

    fn wait_until<F: Fn() -> bool>(predicate: F, timeout: Duration) -> bool {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if predicate() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        predicate()
    }

    // ---------- tests ----------

    #[test]
    fn queue_set_queue_next_previous_and_repeat_modes() {
        let rig = start_rig(&["a", "b", "c"]);
        let view = rig
            .handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();
        assert_eq!(view.playback.track_id.as_deref(), Some("a"));
        assert_eq!(view.queue.items.len(), 3);
        assert_eq!(view.queue.current_index, Some(0));

        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("b"));
        assert_eq!(next.queue.current_index, Some(1));

        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("c"));
        assert_eq!(next.queue.current_index, Some(2));

        // Repeat::Off stops at the end; queue/playback stay on "c".
        assert!(rig.handle.next().is_err());
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("c"));
        assert_eq!(state.queue.current_index, Some(2));

        let prev = rig.handle.previous().unwrap();
        assert_eq!(prev.playback.track_id.as_deref(), Some("b"));
        assert_eq!(prev.queue.current_index, Some(1));

        // Repeat::All wraps around at both boundaries.
        rig.handle.set_repeat(RepeatMode::All).unwrap();
        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("c"));
        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("a"));
        assert_eq!(next.queue.current_index, Some(0));
        let prev = rig.handle.previous().unwrap();
        assert_eq!(prev.playback.track_id.as_deref(), Some("c"));
        assert_eq!(prev.queue.current_index, Some(2));

        // Repeat::One stays on the current item.
        rig.handle.set_repeat(RepeatMode::One).unwrap();
        let same = rig.handle.next().unwrap();
        assert_eq!(same.playback.track_id.as_deref(), Some("c"));
        assert_eq!(same.queue.current_index, Some(2));
        let same = rig.handle.previous().unwrap();
        assert_eq!(same.playback.track_id.as_deref(), Some("c"));

        // Queue snapshot always matches the currently playing track.
        let state = rig.handle.get_state().unwrap();
        let current_item = state.queue.items[state.queue.current_index.unwrap() as usize].clone();
        assert_eq!(Some(current_item.id), state.playback.track_id);

        rig.shutdown();
    }

    #[test]
    fn player_load_outside_queue_replaces_with_single_item_queue() {
        let rig = start_rig(&["a", "b", "c", "d"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();

        // In-queue load moves current index but preserves the queue.
        let loaded = rig.handle.load("b", 0, true).unwrap();
        assert_eq!(loaded.track_id.as_deref(), Some("b"));
        let queue = rig.handle.get_queue().unwrap();
        assert_eq!(queue.items.len(), 3);
        assert_eq!(queue.current_index, Some(1));

        // Out-of-queue load replaces the queue with a singleton ("single").
        let loaded = rig.handle.load("d", 0, true).unwrap();
        assert_eq!(loaded.track_id.as_deref(), Some("d"));
        let queue = rig.handle.get_queue().unwrap();
        assert_eq!(queue.items.len(), 1);
        assert_eq!(queue.items[0].id, "d");
        assert_eq!(queue.current_index, Some(0));
        assert_eq!(
            queue.context.as_ref().map(|c| c.context_type),
            Some(QueueContextType::Single)
        );

        rig.shutdown();
    }

    #[test]
    fn set_queue_validation_failure_leaves_queue_untouched() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        let before = rig.handle.get_queue().unwrap();

        let err = rig
            .handle
            .set_queue(&ids(&["missing"]), None, Some(0), true)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);

        let err = rig
            .handle
            .set_queue(&ids(&["a"]), None, Some(3), true)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);

        let after = rig.handle.get_queue().unwrap();
        assert_eq!(after.items, before.items);
        assert_eq!(after.current_index, before.current_index);
        assert_eq!(after.revision, before.revision);

        rig.shutdown();
    }

    #[test]
    fn rapid_load_events_are_attributed_to_their_own_request_and_epoch() {
        let rig = start_rig(&["a", "b", "c"]);
        let first = rig
            .handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        assert_eq!(first.playback.request_id, 1);
        assert_eq!(first.playback.epoch, 1);

        let second = rig.handle.load("b", 0, true).unwrap();
        assert_eq!(second.request_id, 2);
        assert_eq!(second.epoch, 2);

        let states = rig.sink.events_named("player:state");
        let first_state = states
            .iter()
            .find(|p| p["epoch"] == 1)
            .expect("epoch 1 state event");
        assert_eq!(first_state["requestId"], 1);
        assert_eq!(first_state["trackId"], "a");
        let second_state = states
            .iter()
            .find(|p| p["epoch"] == 2)
            .expect("epoch 2 state event");
        assert_eq!(second_state["requestId"], 2);
        assert_eq!(second_state["trackId"], "b");

        // Delayed events from old epoch 1 must keep requestId 1, never the
        // latest request id (2).
        let mut stale = PlaybackStateSnapshot::idle(1);
        stale.epoch = 1;
        stale.revision = 99;
        stale.track_id = Some("a".into());
        stale.status = PlaybackStatus::Playing;
        rig.engine.push_event(AudioEvent::StateChanged(stale));
        rig.engine.push_event(AudioEvent::PositionTick {
            position_ms: 111,
            at_unix_ms: 5,
            epoch: 1,
        });
        rig.engine.push_event(AudioEvent::PositionTick {
            position_ms: 222,
            at_unix_ms: 6,
            epoch: 2,
        });
        // Wake the loop and drain queued engine events deterministically.
        rig.handle.get_state().unwrap();

        let states = rig.sink.events_named("player:state");
        let stale_state = states
            .iter()
            .find(|p| p["epoch"] == 1 && p["revision"] == 99)
            .expect("stale state event emitted");
        assert_eq!(
            stale_state["requestId"], 1,
            "stale state must not be relabeled"
        );

        let progress = rig.sink.events_named("player:progress");
        let stale_tick = progress
            .iter()
            .find(|p| p["epoch"] == 1 && p["positionMs"] == 111)
            .expect("stale tick emitted");
        assert_eq!(stale_tick["requestId"], 1);
        let current_tick = progress
            .iter()
            .find(|p| p["epoch"] == 2 && p["positionMs"] == 222)
            .expect("current tick emitted");
        assert_eq!(current_tick["requestId"], 2);

        rig.shutdown();
    }

    #[test]
    fn rapid_seeks_correlate_requests_and_epochs() {
        let rig = start_rig(&["a"]);
        let loaded = rig
            .handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        assert_eq!(loaded.playback.request_id, 1);
        assert_eq!(loaded.playback.epoch, 1);

        let seek1 = rig.handle.seek(100).unwrap();
        assert_eq!(seek1.request_id, 2);
        assert_eq!(seek1.epoch, 2);
        assert_eq!(seek1.position_ms, 100);

        let seek2 = rig.handle.seek(250).unwrap();
        assert_eq!(seek2.request_id, 3);
        assert_eq!(seek2.epoch, 3);
        assert_eq!(seek2.position_ms, 250);

        let states = rig.sink.events_named("player:state");
        let find = |epoch: u64| -> u64 {
            states
                .iter()
                .find(|p| p["epoch"] == epoch)
                .map(|p| p["requestId"].as_u64().unwrap())
                .unwrap_or_else(|| panic!("missing state event for epoch {epoch}"))
        };
        assert_eq!(find(1), 1);
        assert_eq!(find(2), 2);
        assert_eq!(find(3), 3);

        // Late events from epoch 2 stay attributed to request 2.
        rig.engine.push_event(AudioEvent::PositionTick {
            position_ms: 150,
            at_unix_ms: 7,
            epoch: 2,
        });
        rig.engine.push_event(AudioEvent::PositionTick {
            position_ms: 300,
            at_unix_ms: 8,
            epoch: 3,
        });
        rig.handle.get_queue().unwrap();
        let progress = rig.sink.events_named("player:progress");
        let old_tick = progress
            .iter()
            .find(|p| p["positionMs"] == 150)
            .expect("old tick emitted");
        assert_eq!(old_tick["requestId"], 2);
        let new_tick = progress
            .iter()
            .find(|p| p["positionMs"] == 300)
            .expect("new tick emitted");
        assert_eq!(new_tick["requestId"], 3);

        rig.shutdown();
    }

    #[test]
    fn play_pause_events_use_each_commands_request_id() {
        let rig = start_rig(&["a"]);
        let loaded = rig
            .handle
            .set_queue(&ids(&["a"]), None, Some(0), false)
            .unwrap();
        assert_eq!(loaded.playback.status, PlaybackStatus::Ready);
        assert_eq!(loaded.playback.request_id, 1);

        let played = rig.handle.play().unwrap();
        assert_eq!(played.status, PlaybackStatus::Playing);
        assert_eq!(played.request_id, 2);

        let paused = rig.handle.pause().unwrap();
        assert_eq!(paused.status, PlaybackStatus::Paused);
        assert_eq!(paused.request_id, 3);

        let states = rig.sink.events_named("player:state");
        let statuses_and_rids = states
            .iter()
            .filter(|p| p["epoch"] == 1)
            .map(|p| {
                (
                    p["status"].as_str().unwrap().to_string(),
                    p["requestId"].as_u64().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert!(statuses_and_rids.contains(&("ready".to_string(), 1)));
        assert!(statuses_and_rids.contains(&("playing".to_string(), 2)));
        assert!(statuses_and_rids.contains(&("paused".to_string(), 3)));

        rig.shutdown();
    }

    #[test]
    fn volume_and_mute_persist_to_settings_and_invalid_volume_is_rejected() {
        let rig = start_rig(&["a"]);
        let updated = rig.handle.set_volume(0.42).unwrap();
        assert!((updated.volume - 0.42).abs() < 1e-6);
        let settings = rig.db.load_settings().unwrap();
        assert!((settings.audio.volume - 0.42).abs() < 1e-6);

        let updated = rig.handle.set_muted(true).unwrap();
        assert!(updated.muted);
        let settings = rig.db.load_settings().unwrap();
        assert!(settings.audio.muted);

        // Invalid volume is rejected without changing engine or persisted state.
        let err = rig.handle.set_volume(-1.0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert!((rig.handle.get_state().unwrap().playback.volume - 0.42).abs() < 1e-6);
        assert!((rig.db.load_settings().unwrap().audio.volume - 0.42).abs() < 1e-6);

        rig.shutdown();
    }

    #[test]
    fn volume_persistence_failure_reverts_engine_state() {
        let dir = std::env::temp_dir().join(format!(
            "lyrion-player-ro-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("lyrion.db");
        {
            let db = Db::open_write(&db_path, None).unwrap();
            db.load_settings().unwrap();
        }
        let readonly = Db::open_read_only(&db_path).unwrap();
        let (service, handle, _engine, _sink) = start_rig_with_db(Arc::new(readonly), None);

        let initial = handle.get_state().unwrap().playback.volume;
        let err = handle.set_volume(0.5).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::DbError);
        let after = handle.get_state().unwrap().playback.volume;
        assert!((after - initial).abs() < 1e-6, "engine volume reverted");

        service.shutdown();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn normal_shutdown_returns_promptly_and_stops_accepting_commands() {
        let rig = start_rig(&["a"]);
        let handle = rig.handle.clone();
        let service = rig.service.unwrap();
        let started = Instant::now();
        service.shutdown();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(2),
            "normal shutdown took {elapsed:?}"
        );
        let after = handle.get_queue();
        assert!(after.is_err(), "loop must be gone after shutdown");
    }

    #[test]
    fn shutdown_does_not_hang_when_command_channel_is_full() {
        let gate = Arc::new(PlayGate::default());
        let db = test_db_with_tracks(&["a"]);
        let (service, handle, _engine, _sink) = start_rig_with_db(db.clone(), Some(gate.clone()));

        // Occupy the loop inside an engine call (fake play waits on the gate).
        let play_handle = handle.clone();
        let play_thread = thread::spawn(move || play_handle.play());
        assert!(
            wait_until(
                || gate.entered.load(Ordering::Acquire),
                Duration::from_secs(2)
            ),
            "fake engine play was not entered"
        );

        // Fill the command channel to capacity while the loop is busy.
        let mut filled = 0usize;
        loop {
            let (tx, _rx) = bounded(1);
            match service.handle.cmd_tx.try_send(PlayerCommand::GetQueue(tx)) {
                Ok(()) => filled += 1,
                Err(_) => break,
            }
        }
        assert_eq!(filled, COMMAND_CHANNEL_CAPACITY, "channel must be full");

        // A regular dispatch fails fast instead of blocking forever.
        let started = Instant::now();
        let busy = handle.get_queue();
        assert!(busy.is_err(), "full channel must report an error");
        assert!(
            started.elapsed() < COMMAND_SEND_TIMEOUT + Duration::from_millis(500),
            "dispatch blocked too long: {:?}",
            started.elapsed()
        );

        // Shutdown with a full command channel must still return promptly once
        // the in-flight engine call returns.
        let (done_tx, done_rx) = bounded::<()>(1);
        let shutdown_thread = thread::spawn(move || {
            service.shutdown();
            let _ = done_tx.send(());
        });
        thread::sleep(Duration::from_millis(100));
        gate.release();

        let finished = done_rx.recv_timeout(Duration::from_secs(2)).is_ok();
        assert!(finished, "shutdown hung with a full command channel");
        shutdown_thread.join().unwrap();
        let _ = play_thread.join();
    }

    #[test]
    fn track_ended_auto_advances_through_real_queue_with_fresh_request_id() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();

        rig.engine.push_event(AudioEvent::TrackEnded {
            track_id: Some("a".into()),
            epoch: 1,
        });
        // Wake loop/drain; auto-advance loads "b" synchronously.
        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|view| view.playback.track_id.as_deref() == Some("b"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "auto-advance did not load next queue item"
        );

        let ended = rig.sink.events_named("player:track-ended");
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0]["trackId"], "a");
        assert_eq!(ended[0]["requestId"], 1);

        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(state.queue.current_index, Some(1));

        rig.shutdown();
    }
}
