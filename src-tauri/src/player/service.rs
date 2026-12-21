//! M2-C PlayerService: event loop, queue orchestration and engine command
//! translation.
//!
//! The PlayerService owns the in-memory queue and runs on its own event loop
//! thread (`lyrion-player-loop`). It receives commands from the Tauri layer over
//! a bounded channel, translates them into `AudioEngine` commands, and converts
//! engine events into `player:*` Tauri events. It never touches the audio
//! callback path.

use std::path::PathBuf;
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, Sender};
use lyrion_audio::{AudioEngine, AudioEngineHandle, AudioEvent, AudioSource, EngineOptions};
use lyrion_core::{
    ApiError, ApiErrorCode, ApiResult, PlaybackStateSnapshot, PlayerStateView,
    ProviderRepository, QueueSnapshot, RepeatMode, TrackAvailability,
};
use lyrion_db::Db;
use tauri::{AppHandle, Emitter};

use crate::player::queue::QueueModel;

/// Command acknowledgement timeout (mirrors the AudioEngine 5 s ack).
pub const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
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
    Shutdown,
}

/// Cloneable handle used by Tauri commands to dispatch PlayerCommands.
#[derive(Clone)]
pub struct PlayerServiceHandle {
    cmd_tx: Sender<PlayerCommand>,
}

impl PlayerServiceHandle {
    fn dispatch(&self, command: PlayerCommand) -> ApiResult<()> {
        self.cmd_tx
            .send(command)
            .map_err(|_| ApiError::internal("player service is not running"))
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
        self.dispatch(PlayerCommand::SetVolume {
            volume,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    pub fn set_muted(&self, muted: bool) -> ApiResult<PlaybackStateSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetMuted {
            muted,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    pub fn set_output_device(
        &self,
        device_id: Option<String>,
    ) -> ApiResult<PlaybackStateSnapshot> {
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
        self.dispatch(PlayerCommand::SetShuffle {
            shuffle,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }
}

/// PlayerService: owns the AudioEngine and the PlayerService event loop thread.
pub struct PlayerService {
    handle: PlayerServiceHandle,
    engine: AudioEngine,
    join: Option<JoinHandle<()>>,
}

impl PlayerService {
    /// Start the engine and the PlayerService event loop. The engine control
    /// thread and the player loop thread are distinct and isolated.
    pub fn start(app: AppHandle, db: Arc<Db>, options: EngineOptions) -> ApiResult<Self> {
        let engine = AudioEngine::start(options).map_err(|e| e.to_api_error())?;
        let engine_handle = engine.handle();
        let engine_events = engine.events();
        let (cmd_tx, cmd_rx) = bounded::<PlayerCommand>(COMMAND_CHANNEL_CAPACITY);

        let join = thread::Builder::new()
            .name("lyrion-player-loop".to_string())
            .spawn(move || {
                let mut state = PlayerLoopState {
                    engine: engine_handle,
                    engine_events,
                    cmd_rx,
                    db,
                    queue: QueueModel::empty(),
                    app,
                    request_id: 0,
                    shutdown: false,
                };
                state.run();
            })
            .map_err(|e| ApiError::internal(format!("failed to spawn player loop: {e}")))?;

        Ok(Self {
            handle: PlayerServiceHandle { cmd_tx },
            engine,
            join: Some(join),
        })
    }

    pub fn handle(&self) -> PlayerServiceHandle {
        self.handle.clone()
    }

    /// Stop the player loop, then shut down the engine. Bounded waits; the
    /// engine detaches on timeout so application exit never hangs.
    pub fn shutdown(mut self) {
        let _ = self.handle.dispatch(PlayerCommand::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
        self.engine.shutdown();
    }
}

struct PlayerLoopState {
    engine: AudioEngineHandle,
    engine_events: Receiver<AudioEvent>,
    cmd_rx: Receiver<PlayerCommand>,
    db: Arc<Db>,
    queue: QueueModel,
    app: AppHandle,
    request_id: u64,
    shutdown: bool,
}

impl PlayerLoopState {
    fn run(&mut self) {
        while !self.shutdown {
            self.drain_engine_events();
            match self.cmd_rx.recv_timeout(TICK_INTERVAL) {
                Ok(command) => self.handle_command(command),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    }

    fn next_request_id(&mut self) -> u64 {
        self.request_id = self.request_id.wrapping_add(1);
        self.request_id
    }

    fn with_request_id(&self, mut snap: PlaybackStateSnapshot, request_id: u64) -> PlaybackStateSnapshot {
        snap.request_id = request_id;
        snap
    }

    fn drain_engine_events(&mut self) {
        while let Ok(event) = self.engine_events.try_recv() {
            self.on_engine_event(event);
        }
    }

    fn on_engine_event(&mut self, event: AudioEvent) {
        match event {
            AudioEvent::StateChanged(snap) => {
                let snap = self.with_request_id(snap, self.request_id);
                let _ = self.app.emit("player:state", snap);
            }
            AudioEvent::PositionTick {
                position_ms,
                at_unix_ms,
                epoch,
            } => {
                let payload = serde_json::json!({
                    "trackId": self.queue.current_track_id(),
                    "positionMs": position_ms,
                    "durationMs": self.queue.current_duration_ms(),
                    "atUnixMs": at_unix_ms,
                    "epoch": epoch,
                    "requestId": self.request_id,
                });
                let _ = self.app.emit("player:progress", payload);
            }
            AudioEvent::TrackEnded { track_id, epoch } => {
                let payload = serde_json::json!({
                    "trackId": track_id,
                    "epoch": epoch,
                    "requestId": self.request_id,
                    "atUnixMs": now_ms(),
                });
                let _ = self.app.emit("player:track-ended", payload);
                self.auto_advance_after_ended();
            }
            AudioEvent::Error(error) => {
                let snap = self.engine.snapshot();
                let payload = serde_json::json!({
                    "code": error.code,
                    "message": error.message,
                    "retryable": error.retryable,
                    "details": null,
                    "trackId": self.queue.current_track_id(),
                    "epoch": snap.epoch,
                    "atUnixMs": now_ms(),
                });
                let _ = self.app.emit("player:error", payload);
            }
            AudioEvent::DeviceChanged { device_id, name } => {
                let snap = self.engine.snapshot();
                let payload = serde_json::json!({
                    "deviceId": device_id,
                    "name": name,
                    "epoch": snap.epoch,
                    "atUnixMs": now_ms(),
                });
                let _ = self.app.emit("player:device", payload);
            }
            AudioEvent::Underrun { count_delta } => {
                let snap = self.engine.snapshot();
                let payload = serde_json::json!({
                    "countDelta": count_delta,
                    "epoch": snap.epoch,
                    "atUnixMs": now_ms(),
                });
                let _ = self.app.emit("player:underrun", payload);
            }
        }
    }

    /// TrackEnded auto-advance: Repeat::All or a following item loads the next
    /// track; Repeat::Off at the end exposes Ended; Repeat::One replays.
    fn auto_advance_after_ended(&mut self) {
        let next = self.queue.next_index();
        match (self.queue.repeat, next) {
            (RepeatMode::One, _) => {
                // Replay current: seek to start and resume.
                if self.queue.current_index().is_some() {
                    let _ = self.engine.seek(0);
                    let _ = self.engine.play();
                }
            }
            (_, Some(index)) => {
                let _ = self.load_index(index, true);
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
                    playback: self.engine.snapshot(),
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
                let result = self.load_track(&track_id, start_ms, autoplay);
                let snap = result.map(|s| self.with_request_id(s, request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::Play(reply) => {
                let request_id = self.next_request_id();
                let result = self.engine.play().map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::Pause(reply) => {
                let request_id = self.next_request_id();
                let result = self.engine.pause().map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::Stop(reply) => {
                let request_id = self.next_request_id();
                let result = self.engine.stop().map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::Seek { position_ms, reply } => {
                let request_id = self.next_request_id();
                let result = self.engine.seek(position_ms).map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::SetVolume { volume, reply } => {
                let request_id = self.next_request_id();
                let result = self
                    .engine
                    .set_volume(volume)
                    .map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::SetMuted { muted, reply } => {
                let request_id = self.next_request_id();
                let result = self
                    .engine
                    .set_muted(muted)
                    .map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::SetOutputDevice { device_id, reply } => {
                let request_id = self.next_request_id();
                let result = self
                    .engine
                    .set_output_device(device_id)
                    .map_err(|e| e.to_api_error());
                let snap = result.map(|_| self.with_request_id(self.engine.snapshot(), request_id));
                let _ = reply.send(snap);
            }
            PlayerCommand::Next(reply) => {
                let request_id = self.next_request_id();
                let result = self.advance(true);
                let view = result.map(|_| PlayerStateView {
                    playback: self.with_request_id(self.engine.snapshot(), request_id),
                    queue: self.queue.snapshot(),
                });
                let _ = reply.send(view);
            }
            PlayerCommand::Previous(reply) => {
                let request_id = self.next_request_id();
                let result = self.advance(false);
                let view = result.map(|_| PlayerStateView {
                    playback: self.with_request_id(self.engine.snapshot(), request_id),
                    queue: self.queue.snapshot(),
                });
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
            PlayerCommand::Shutdown => {
                self.shutdown = true;
            }
        }
    }

    /// Resolve a track id to a file path via the DB, validate playability,
    /// and start the engine load. Returns the post-load snapshot on success.
    fn load_track(
        &mut self,
        track_id: &str,
        start_ms: u64,
        autoplay: bool,
    ) -> ApiResult<PlaybackStateSnapshot> {
        let detail = self
            .db
            .get_track_detail(track_id)?
            .ok_or_else(|| ApiError::not_found(format!("track not found: {track_id}")))?;
        if detail.summary.availability != TrackAvailability::Playable {
            return Err(ApiError::conflict(format!(
                "track is not playable: {track_id}"
            )));
        }
        let file_path = detail
            .file_path
            .ok_or_else(|| ApiError::not_found(format!("track has no file path: {track_id}")))?;
        let source = AudioSource::LocalFile {
            path: PathBuf::from(file_path),
        };
        self.engine
            .load(source, start_ms, autoplay, Some(track_id.to_string()))
            .map_err(|e| e.to_api_error())?;
        if let Some(index) = self.queue.find_index(track_id) {
            self.queue.set_current(index);
        }
        Ok(self.engine.snapshot())
    }

    /// Load a queue item by index (used by next/previous and auto-advance).
    fn load_index(&mut self, index: u32, autoplay: bool) -> ApiResult<()> {
        let track = self
            .queue
            .items
            .get(index as usize)
            .cloned()
            .ok_or_else(|| ApiError::not_found(format!("queue index out of range: {index}")))?;
        self.load_track(&track.id, 0, autoplay)?;
        self.queue.set_current(index);
        Ok(())
    }

    /// Advance the queue forward (next) or backward (previous) and load.
    fn advance(&mut self, forward: bool) -> ApiResult<()> {
        let index = if forward {
            self.queue.next_index()
        } else {
            self.queue.previous_index()
        }
        .ok_or_else(|| ApiError::not_found("queue empty or at boundary"))?;
        self.load_index(index, true)
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
