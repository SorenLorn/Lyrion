//! M2-C PlayerService: event loop, queue orchestration and engine command
//! translation.
//!
//! The PlayerService owns the in-memory queue and runs on its own event loop
//! thread (`lyrion-player-loop`). It receives commands from the Tauri layer over
//! a bounded channel, translates them into `AudioEngine` commands, and converts
//! engine events into `player:*` Tauri events. It never touches the audio
//! callback path.

use std::collections::{HashSet, VecDeque};
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError, SendTimeoutError, Sender};
use lyrion_audio::{
    AudioCommand, AudioDiagnostics, AudioEngine, AudioEngineHandle, AudioError, AudioEvent,
    AudioEventKind, AudioSource, EngineOptions,
};
use lyrion_core::{
    ApiError, ApiErrorCode, ApiResult, PlaybackStateSnapshot, PlaybackStatus, PlayerStateView,
    ProviderRepository, QueueContext, QueueContextType, QueueItemId, QueueSnapshot, RepeatMode,
    TrackAvailability, TrackDetail, TrackSummary,
};
use lyrion_db::Db;
use tauri::{AppHandle, Emitter};

use crate::player::online::OnlineResolver;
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

/// Loop exit signal sent by the player loop thread once its business state is
/// released. Mirrors the audio control thread's `LoopExit`.
#[derive(Debug, Clone, PartialEq, Eq)]
enum PlayerLoopExit {
    Done,
    Panicked(String),
}

/// Identity of one finished playback generation. `epoch` distinguishes each
/// Load/Seek/auto-replay playback generation; `track_id` prevents cross-track
/// confusion within the same epoch.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct EndedKey {
    epoch: u64,
    track_id: Option<String>,
}

/// Bounded FIFO of recently processed end-of-track keys (dedup for the
/// TrackEnded compensation path). See `docs/M2C3_DESIGN.md` §4.2.6.
const RECENT_ENDED_CAPACITY: usize = 64;

struct RecentEndedSet {
    order: VecDeque<EndedKey>,
    set: HashSet<EndedKey>,
}

impl RecentEndedSet {
    /// Returns true if this key was not processed before (new ending).
    fn mark_if_new(&mut self, key: EndedKey) -> bool {
        if self.set.contains(&key) {
            return false;
        }
        if self.order.len() == RECENT_ENDED_CAPACITY {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        self.order.push_back(key.clone());
        self.set.insert(key);
        true
    }
}

/// Signature of one error occurrence. `revision` is the revision at which the
/// error was first published (engine `error_revision` / Error event meta).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ErrorSig {
    epoch: u64,
    revision: u64,
    code: ApiErrorCode,
    message: String,
}

/// Bounded FIFO of recently announced error signatures (dedup for engine
/// Error events and snapshot error compensation). See §4.3.3.
const RECENT_ERROR_CAPACITY: usize = 128;

struct RecentErrorSet {
    order: VecDeque<ErrorSig>,
    set: HashSet<ErrorSig>,
}

impl RecentErrorSet {
    /// Returns true if this signature was not announced before (new error).
    fn mark_if_new(&mut self, sig: ErrorSig) -> bool {
        if self.set.contains(&sig) {
            return false;
        }
        if self.order.len() == RECENT_ERROR_CAPACITY {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        self.order.push_back(sig.clone());
        self.set.insert(sig);
        true
    }
}

/// Signature of a synchronous command failure that did not produce a snapshot
/// error (pure validation/resolution failures). Dedup is per request id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CommandErrorKey {
    request_id: u64,
    code: ApiErrorCode,
    message: String,
}

/// Bounded FIFO of recently synthesized command errors.
const RECENT_COMMAND_ERROR_CAPACITY: usize = 64;

struct RecentCommandErrorSet {
    order: VecDeque<CommandErrorKey>,
    set: HashSet<CommandErrorKey>,
}

impl RecentCommandErrorSet {
    /// Returns true if this command error was not announced before.
    fn mark_if_new(&mut self, key: CommandErrorKey) -> bool {
        if self.set.contains(&key) {
            return false;
        }
        if self.order.len() == RECENT_COMMAND_ERROR_CAPACITY {
            if let Some(old) = self.order.pop_front() {
                self.set.remove(&old);
            }
        }
        self.order.push_back(key.clone());
        self.set.insert(key);
        true
    }
}

/// Commands dispatched from the Tauri layer to the PlayerService event loop.
pub enum PlayerCommand {
    GetState(Sender<ApiResult<PlayerStateView>>),
    GetQueue(Sender<ApiResult<QueueSnapshot>>),
    GetDiagnostics(Sender<ApiResult<AudioDiagnostics>>),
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
    RemoveQueueItem {
        queue_item_id: QueueItemId,
        expected_revision: u64,
        reply: Sender<ApiResult<QueueSnapshot>>,
    },
    MoveQueueItem {
        queue_item_id: QueueItemId,
        to_index: u32,
        expected_revision: u64,
        reply: Sender<ApiResult<QueueSnapshot>>,
    },
    #[cfg(test)]
    SetShuffleOrderForTest {
        order: Vec<u32>,
        reply: Sender<ApiResult<QueueSnapshot>>,
    },
    Shutdown,
}

/// Validate the raw queue-item id supplied at the command boundary and map
/// invalid input to the project's `ApiError` (never a raw deserialization
/// error).
fn parse_queue_item_id(raw: &str) -> ApiResult<QueueItemId> {
    if raw.trim().is_empty() {
        return Err(ApiError::validation("queueItemId must not be empty"));
    }
    Ok(QueueItemId::new(raw))
}

/// Validate a signed `toIndex` from the command boundary into a queue index.
fn parse_to_index(raw: i64) -> ApiResult<u32> {
    if raw < 0 {
        return Err(ApiError::validation("queue index is out of range"));
    }
    u32::try_from(raw).map_err(|_| ApiError::validation("queue index is out of range"))
}

/// Validate a signed `expectedRevision` from the command boundary into the
/// queue's `u64` revision space.
fn parse_expected_revision(raw: i64) -> ApiResult<u64> {
    if raw < 0 {
        return Err(ApiError::validation("expectedRevision must be >= 0"));
    }
    Ok(raw as u64)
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

    /// Read-only engine diagnostics (underrun/stream-error counters).
    pub fn diagnostics(&self) -> ApiResult<AudioDiagnostics> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::GetDiagnostics(tx))?;
        Self::await_reply(&rx)
    }

    /// Internal D1 remove command: rejects the current entry in every playback
    /// state and validates `expected_revision` inside the PlayerService loop.
    pub(crate) fn remove_queue_item(
        &self,
        queue_item_id: &str,
        expected_revision: i64,
    ) -> ApiResult<QueueSnapshot> {
        let queue_item_id = parse_queue_item_id(queue_item_id)?;
        let expected_revision = parse_expected_revision(expected_revision)?;
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::RemoveQueueItem {
            queue_item_id,
            expected_revision,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    /// Internal move command: validates `expected_revision` and the target
    /// entry inside the PlayerService loop; never touches the AudioEngine.
    pub(crate) fn move_queue_item(
        &self,
        queue_item_id: &str,
        to_index: i64,
        expected_revision: i64,
    ) -> ApiResult<QueueSnapshot> {
        let queue_item_id = parse_queue_item_id(queue_item_id)?;
        let to_index = parse_to_index(to_index)?;
        let expected_revision = parse_expected_revision(expected_revision)?;
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::MoveQueueItem {
            queue_item_id,
            to_index,
            expected_revision,
            reply: tx,
        })?;
        Self::await_reply(&rx)
    }

    /// Deterministic shuffle order injection for service-level tests.
    #[cfg(test)]
    pub(crate) fn set_shuffle_order_for_test(&self, order: Vec<u32>) -> ApiResult<QueueSnapshot> {
        let (tx, rx) = bounded(1);
        self.dispatch(PlayerCommand::SetShuffleOrderForTest { order, reply: tx })?;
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
        request_id: Option<u64>,
    ) -> Result<(), AudioError>;
    fn play(&self, request_id: Option<u64>) -> Result<(), AudioError>;
    fn pause(&self, request_id: Option<u64>) -> Result<(), AudioError>;
    fn stop(&self, request_id: Option<u64>) -> Result<(), AudioError>;
    fn seek(&self, position_ms: u64, request_id: Option<u64>) -> Result<(), AudioError>;
    fn set_volume(&self, volume: f32, request_id: Option<u64>) -> Result<(), AudioError>;
    fn set_muted(&self, muted: bool, request_id: Option<u64>) -> Result<(), AudioError>;
    fn set_output_device(
        &self,
        device_id: Option<String>,
        request_id: Option<u64>,
    ) -> Result<(), AudioError>;
    /// Read-only engine diagnostics (underrun/stream-error counters etc.).
    fn diagnostics(&self) -> AudioDiagnostics;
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
        request_id: Option<u64>,
    ) -> Result<(), AudioError> {
        self.send_command(
            AudioCommand::Load {
                source,
                start_ms,
                autoplay,
                gain: 1.0,
                track_id,
            },
            request_id,
        )
    }

    fn play(&self, request_id: Option<u64>) -> Result<(), AudioError> {
        self.send_command(AudioCommand::Play, request_id)
    }

    fn pause(&self, request_id: Option<u64>) -> Result<(), AudioError> {
        self.send_command(AudioCommand::Pause, request_id)
    }

    fn stop(&self, request_id: Option<u64>) -> Result<(), AudioError> {
        self.send_command(AudioCommand::Stop, request_id)
    }

    fn seek(&self, position_ms: u64, request_id: Option<u64>) -> Result<(), AudioError> {
        self.send_command(AudioCommand::Seek { position_ms }, request_id)
    }

    fn set_volume(&self, volume: f32, request_id: Option<u64>) -> Result<(), AudioError> {
        self.send_command(AudioCommand::SetVolume { volume }, request_id)
    }

    fn set_muted(&self, muted: bool, request_id: Option<u64>) -> Result<(), AudioError> {
        self.send_command(AudioCommand::SetMuted { muted }, request_id)
    }

    fn set_output_device(
        &self,
        device_id: Option<String>,
        request_id: Option<u64>,
    ) -> Result<(), AudioError> {
        self.send_command(AudioCommand::SetOutputDevice { device_id }, request_id)
    }

    fn diagnostics(&self) -> AudioDiagnostics {
        AudioEngineHandle::diagnostics(self)
    }
}

/// Sink for `player:*` Tauri events (Tauri emitter in production, recorder in
/// tests).
pub(crate) trait EventSink: Send + Sync {
    fn emit(&self, event: &str, payload: serde_json::Value);

    /// Release the underlying emit capability. The player loop calls this during
    /// shutdown before waiting for the loop to exit so residual emits become
    /// no-ops instead of holding Tauri handles.
    fn close(&self) {}
}

struct TauriEventSink {
    app: std::sync::Mutex<Option<AppHandle>>,
}

impl EventSink for TauriEventSink {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        if let Ok(Some(app)) = self.app.lock().map(|guard| guard.clone()) {
            let _ = app.emit(event, payload);
        }
    }

    fn close(&self) {
        if let Ok(mut guard) = self.app.lock() {
            let _ = guard.take();
        }
    }
}

/// PlayerService: owns the AudioEngine and the PlayerService event loop thread.
pub struct PlayerService {
    handle: PlayerServiceHandle,
    engine: Option<AudioEngine>,
    join: Option<JoinHandle<()>>,
    loop_done: Receiver<PlayerLoopExit>,
    shutdown_flag: Arc<AtomicBool>,
    sink: Arc<dyn EventSink>,
}

impl PlayerService {
    /// Start the engine and the PlayerService event loop. The engine control
    /// thread and the player loop thread are distinct and isolated.
    pub fn start(
        app: AppHandle,
        db: Arc<Db>,
        options: EngineOptions,
        online: Option<Arc<dyn OnlineResolver>>,
    ) -> ApiResult<Self> {
        let engine = AudioEngine::start(options).map_err(|e| e.to_api_error())?;
        let engine_handle = engine.handle();
        let engine_events = engine.events();
        let sink: Arc<dyn EventSink> = Arc::new(TauriEventSink {
            app: std::sync::Mutex::new(Some(app)),
        });
        Self::start_inner(
            Arc::new(engine_handle),
            engine_events,
            Some(engine),
            db,
            sink,
            online,
        )
    }

    fn start_inner(
        engine_control: Arc<dyn EngineControl>,
        engine_events: Receiver<AudioEvent>,
        engine: Option<AudioEngine>,
        db: Arc<Db>,
        sink: Arc<dyn EventSink>,
        online: Option<Arc<dyn OnlineResolver>>,
    ) -> ApiResult<Self> {
        let (cmd_tx, cmd_rx) = bounded::<PlayerCommand>(COMMAND_CHANNEL_CAPACITY);
        let (done_tx, loop_done) = bounded::<PlayerLoopExit>(1);
        let shutdown_flag = Arc::new(AtomicBool::new(false));
        let flag_clone = Arc::clone(&shutdown_flag);
        let sink_clone = Arc::clone(&sink);

        let join = thread::Builder::new()
            .name("lyrion-player-loop".to_string())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(AssertUnwindSafe(move || {
                    let mut state = PlayerLoopState {
                        engine: engine_control,
                        engine_events,
                        cmd_rx,
                        db,
                        online,
                        queue: QueueModel::empty(),
                        sink,
                        request_id: 0,
                        shutdown: false,
                        shutdown_flag: flag_clone,
                        recent_ended: RecentEndedSet {
                            order: VecDeque::new(),
                            set: HashSet::new(),
                        },
                        recent_errors: RecentErrorSet {
                            order: VecDeque::new(),
                            set: HashSet::new(),
                        },
                        recent_command_errors: RecentCommandErrorSet {
                            order: VecDeque::new(),
                            set: HashSet::new(),
                        },
                        last_forwarded_state: None,
                    };
                    state.run();
                    // Release all business state before signalling done so the
                    // waiter never observes a live loop.
                    drop(state);
                }));
                let exit = match outcome {
                    Ok(()) => PlayerLoopExit::Done,
                    Err(payload) => {
                        let msg = panic_message(payload);
                        tracing::error!(panic = %msg, "player loop thread panicked");
                        PlayerLoopExit::Panicked(msg)
                    }
                };
                let _ = done_tx.try_send(exit);
            })
            .map_err(|e| ApiError::internal(format!("failed to spawn player loop: {e}")))?;

        Ok(Self {
            handle: PlayerServiceHandle { cmd_tx },
            engine,
            join: Some(join),
            loop_done,
            shutdown_flag,
            sink: sink_clone,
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
    /// - the sink is closed immediately so residual emits become no-ops and
    ///   the Tauri handle is released on both the normal and the detach path;
    /// - the loop completion signal (`PlayerLoopExit`) is awaited for at most
    ///   `PLAYER_LOOP_SHUTDOWN_TIMEOUT` (6 s, covering one in-flight engine
    ///   command ack of up to 5 s plus a loop tick); on timeout the loop is
    ///   detached with a warning rather than waiting forever;
    /// - the JoinHandle is **always dropped, never joined**: `Done` means the
    ///   loop's business state is already released, and `Panicked` was logged
    ///   in the thread; a timeout detaches without joining.
    /// - `AudioEngine::shutdown` then performs the engine's own bounded
    ///   shutdown (its command ack timeout up to 5 s + 2 s control-thread
    ///   done wait, detaching only on timeout).
    pub fn shutdown(mut self) {
        self.shutdown_flag.store(true, Ordering::Release);
        let _ = self.handle.cmd_tx.try_send(PlayerCommand::Shutdown);
        self.sink.close();

        match self.loop_done.recv_timeout(PLAYER_LOOP_SHUTDOWN_TIMEOUT) {
            Ok(PlayerLoopExit::Done) => {}
            Ok(PlayerLoopExit::Panicked(msg)) => {
                tracing::error!(panic = %msg, "player loop panicked during shutdown");
            }
            Err(RecvTimeoutError::Timeout) => {
                tracing::warn!(
                    timeout_ms = PLAYER_LOOP_SHUTDOWN_TIMEOUT.as_millis() as u64,
                    "player loop did not exit within timeout; detaching"
                );
            }
            Err(RecvTimeoutError::Disconnected) => {
                tracing::warn!("player loop done channel disconnected");
            }
        }
        // Unified JoinHandle policy: drop, never join (see
        // `docs/M2C3_DESIGN.md` §4.4.2).
        let _ = self.join.take();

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
    online: Option<Arc<dyn OnlineResolver>>,
    queue: QueueModel,
    sink: Arc<dyn EventSink>,
    request_id: u64,
    shutdown: bool,
    shutdown_flag: Arc<AtomicBool>,
    recent_ended: RecentEndedSet,
    recent_errors: RecentErrorSet,
    recent_command_errors: RecentCommandErrorSet,
    last_forwarded_state: Option<(u64, u64)>,
}

impl PlayerLoopState {
    fn run(&mut self) {
        while !self.shutdown && !self.shutdown_flag.load(Ordering::Acquire) {
            self.drain_engine_events();
            self.reconcile_snapshot();
            match self.cmd_rx.recv_timeout(TICK_INTERVAL) {
                Ok(command) => {
                    // Drain anything that arrived while we were idle so it is
                    // attributed by its own epoch, never by this new command.
                    self.drain_engine_events();
                    self.reconcile_snapshot();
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

    fn emit_json(&self, event: &str, payload: serde_json::Value) {
        self.sink.emit(event, payload);
    }

    /// Forward a state snapshot, deduplicating by (epoch, revision): only
    /// snapshots newer than the last forwarded one are announced. Both the
    /// engine `StateChanged` path and snapshot compensation use this, so the
    /// same state version is never announced twice.
    fn forward_state(&mut self, snapshot: &PlaybackStateSnapshot) {
        let fresh = match self.last_forwarded_state {
            Some((epoch, revision)) => (snapshot.epoch, snapshot.revision) > (epoch, revision),
            None => true,
        };
        if !fresh {
            return;
        }
        self.last_forwarded_state = Some((snapshot.epoch, snapshot.revision));
        let payload = serde_json::to_value(snapshot).unwrap_or(serde_json::Value::Null);
        self.sink.emit("player:state", payload);
    }

    /// Drain engine events.
    fn drain_engine_events(&mut self) {
        while let Ok(event) = self.engine_events.try_recv() {
            self.on_engine_event(event);
        }
    }

    fn on_engine_event(&mut self, event: AudioEvent) {
        let AudioEvent { meta, kind } = event;
        match kind {
            AudioEventKind::StateChanged(snap) => self.forward_state(&snap),
            AudioEventKind::PositionTick {
                position_ms,
                at_unix_ms,
                track_id,
                duration_ms,
            } => {
                let payload = serde_json::json!({
                    "trackId": track_id,
                    "positionMs": position_ms,
                    "durationMs": duration_ms,
                    "atUnixMs": at_unix_ms,
                    "epoch": meta.epoch,
                    "revision": meta.revision,
                    "requestId": meta.request_id,
                });
                self.emit_json("player:progress", payload);
            }
            AudioEventKind::TrackEnded { track_id } => {
                self.handle_track_ended(meta.epoch, meta.revision, meta.request_id, track_id);
            }
            AudioEventKind::Error { error, track_id } => {
                let sig = ErrorSig {
                    epoch: meta.epoch,
                    revision: meta.revision,
                    code: error.code,
                    message: error.message.clone(),
                };
                if !self.recent_errors.mark_if_new(sig) {
                    return;
                }
                let payload = serde_json::json!({
                    "code": error.code,
                    "message": error.message,
                    "retryable": error.retryable,
                    "details": null,
                    "trackId": track_id,
                    "epoch": meta.epoch,
                    "revision": meta.revision,
                    "requestId": meta.request_id,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:error", payload);
            }
            AudioEventKind::DeviceChanged { device_id, name } => {
                let payload = serde_json::json!({
                    "deviceId": device_id,
                    "name": name,
                    "epoch": meta.epoch,
                    "revision": meta.revision,
                    "requestId": meta.request_id,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:device", payload);
            }
            AudioEventKind::Underrun { count_delta } => {
                let payload = serde_json::json!({
                    "countDelta": count_delta,
                    "epoch": meta.epoch,
                    "revision": meta.revision,
                    "requestId": meta.request_id,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:underrun", payload);
            }
        }
    }

    /// Drain engine events produced while (or after) a synchronous command,
    /// then return the engine snapshot. The engine owns event provenance.
    ///
    /// On a command failure, synthesize exactly one `player:error` (the engine
    /// no longer emits an Error event for synchronous failures). The error
    /// signature prefers the snapshot's `error_revision` when the engine
    /// recorded the failure; `trackId` always comes from the engine snapshot,
    /// never the queue. See `docs/M2C3_DESIGN.md` §4.2.7/§4.3.3.
    fn complete_engine_command(
        &mut self,
        request_id: u64,
        result: ApiResult<()>,
    ) -> ApiResult<PlaybackStateSnapshot> {
        self.drain_engine_events();
        if let Err(error) = &result {
            self.emit_command_error(request_id, error.clone());
        }
        result.map(|()| self.engine.snapshot())
    }

    /// Unified TrackEnded handling shared by the engine event path and the
    /// snapshot compensation path. Guards against stale epochs and
    /// deduplicates by `(epoch, track_id)`; at most one `player:track-ended`
    /// and one queue advance per key. See `docs/M2C3_DESIGN.md` §4.2.6.
    fn handle_track_ended(
        &mut self,
        epoch: u64,
        revision: u64,
        request_id: Option<u64>,
        track_id: Option<String>,
    ) {
        let snapshot_epoch = self.engine.snapshot().epoch;
        if epoch < snapshot_epoch {
            // Stale epoch: the engine already advanced past this generation;
            // never re-advance the queue from a late/duplicate event.
            return;
        }
        let key = EndedKey {
            epoch,
            track_id: track_id.clone(),
        };
        if !self.recent_ended.mark_if_new(key) {
            return;
        }
        let payload = serde_json::json!({
            "trackId": track_id,
            "epoch": epoch,
            "revision": revision,
            "requestId": request_id,
            "atUnixMs": now_ms(),
        });
        self.emit_json("player:track-ended", payload);
        self.apply_ended_queue_action(epoch);
    }

    /// Authoritative snapshot compensation: reads `engine.snapshot()` each
    /// loop round and covers state versions, error occurrences and end-of-track
    /// that may not have been announced because critical events were lost or
    /// timed out. See `docs/M2C3_DESIGN.md` §4.2.5/§4.2.6/§4.3.3.
    fn reconcile_snapshot(&mut self) {
        let snapshot = self.engine.snapshot();

        // State compensation: announce any state version newer than the last
        // forwarded one (the engine's snapshot is the authority).
        self.forward_state(&snapshot);

        // Error compensation: if the engine recorded an error that was not
        // announced (event lost/timed out), synthesize one player:error.
        if let Some(error) = &snapshot.error {
            let revision = snapshot.error_revision.unwrap_or(snapshot.revision);
            let sig = ErrorSig {
                epoch: snapshot.epoch,
                revision,
                code: error.code,
                message: error.message.clone(),
            };
            if self.recent_errors.mark_if_new(sig) {
                let payload = serde_json::json!({
                    "code": error.code,
                    "message": error.message,
                    "retryable": error.retryable,
                    "details": null,
                    "trackId": snapshot.track_id,
                    "epoch": snapshot.epoch,
                    "revision": revision,
                    "requestId": snapshot.request_id,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:error", payload);
            }
        }

        // TrackEnded compensation: the snapshot is the authoritative ending
        // source; cover endings whose critical event was lost or timed out.
        if snapshot.status == PlaybackStatus::Ended {
            let key = EndedKey {
                epoch: snapshot.epoch,
                track_id: snapshot.track_id.clone(),
            };
            if self.recent_ended.mark_if_new(key) {
                let payload = serde_json::json!({
                    "trackId": snapshot.track_id,
                    "epoch": snapshot.epoch,
                    "revision": snapshot.revision,
                    "requestId": snapshot.request_id,
                    "atUnixMs": now_ms(),
                });
                self.emit_json("player:track-ended", payload);
                self.apply_ended_queue_action(snapshot.epoch);
            }
        }
    }

    /// Queue action after a track ended: Repeat::One replays the current track,
    /// Repeat::All or a following item loads the next item, Repeat::Off at the
    /// end keeps Ended. See `docs/M2C3_DESIGN.md` §4.2.6 matrix.
    fn apply_ended_queue_action(&mut self, _epoch: u64) {
        let repeat = self.queue.repeat;
        let next = self.queue.next_index();
        match (repeat, next) {
            (RepeatMode::One, _) => {
                // Replay current: seek to start and resume.
                if self.queue.current_index().is_none() {
                    tracing::warn!("repeat one has no current queue item; staying ended");
                    return;
                }
                let request_id = self.next_request_id();
                self.handle_repeat_one_replay(request_id);
            }
            (_, Some(index)) => {
                let request_id = self.next_request_id();
                let _ = self.command_load_index(index, request_id);
            }
            (_, None) => {
                // Repeat::Off at end: engine already exposed Ended; do nothing.
            }
        }
    }

    /// Repeat::One replay: seek to the start and resume with a single shared
    /// request id. On failure exactly one `player:error` is synthesized and no
    /// success is reported; the state remains the engine's authority.
    /// See `docs/M2C3_DESIGN.md` §4.3.2.
    fn handle_repeat_one_replay(&mut self, request_id: u64) {
        let seek_result = self
            .engine
            .seek(0, Some(request_id))
            .map_err(|e| e.to_api_error());
        if let Err(error) = seek_result {
            self.emit_command_error(request_id, error);
            return;
        }
        let play_result = self
            .engine
            .play(Some(request_id))
            .map_err(|e| e.to_api_error());
        if let Err(error) = play_result {
            self.emit_command_error(request_id, error);
            return;
        }
        let _ = self.complete_engine_command(request_id, Ok(()));
    }

    /// Synthesize exactly one `player:error` for a synchronous command
    /// failure. Uses the snapshot error signature when the engine recorded
    /// the error (shared with snapshot compensation); otherwise a per-request
    /// command-error key. `trackId` comes from the engine snapshot, never
    /// from the queue. See `docs/M2C3_DESIGN.md` §4.2.7/§4.3.3.
    fn emit_command_error(&mut self, request_id: u64, error: ApiError) {
        let snapshot = self.engine.snapshot();
        // Only reuse the snapshot error signature when the snapshot error was
        // produced by this command. A pure command failure (e.g. invalid
        // volume) does not write snapshot.error, so a stale error left by an
        // earlier command must not lend its epoch/error_revision or dedup
        // signature to this request.
        let snapshot_error_is_this_command =
            snapshot.error.as_ref().is_some_and(|snapshot_error| {
                snapshot_error.code == error.code
                    && snapshot_error.message == error.message
                    && snapshot.request_id == Some(request_id)
            });
        if snapshot_error_is_this_command {
            let revision = snapshot.error_revision.unwrap_or(snapshot.revision);
            let sig = ErrorSig {
                epoch: snapshot.epoch,
                revision,
                code: error.code,
                message: error.message.clone(),
            };
            if !self.recent_errors.mark_if_new(sig) {
                return;
            }
            let payload = serde_json::json!({
                "code": error.code,
                "message": error.message,
                "retryable": error.retryable,
                "details": null,
                "trackId": snapshot.track_id,
                "epoch": snapshot.epoch,
                "revision": revision,
                "requestId": Some(request_id),
                "atUnixMs": now_ms(),
            });
            self.emit_json("player:error", payload);
            return;
        }
        let key = CommandErrorKey {
            request_id,
            code: error.code,
            message: error.message.clone(),
        };
        if !self.recent_command_errors.mark_if_new(key) {
            return;
        }
        let payload = serde_json::json!({
            "code": error.code,
            "message": error.message,
            "retryable": error.retryable,
            "details": null,
            "trackId": snapshot.track_id,
            "epoch": snapshot.epoch,
            "revision": snapshot.revision,
            "requestId": Some(request_id),
            "atUnixMs": now_ms(),
        });
        self.emit_json("player:error", payload);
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
            PlayerCommand::GetDiagnostics(reply) => {
                let _ = reply.send(Ok(self.engine.diagnostics()));
            }
            PlayerCommand::Load {
                track_id,
                start_ms,
                autoplay,
                reply,
            } => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let resolved = self.resolve_track(&track_id);
                let snap = match resolved {
                    Err(error) => {
                        self.drain_engine_events();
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
                                Some(request_id),
                            )
                            .map_err(|e| e.to_api_error());
                        self.complete_engine_command(request_id, result)
                    }
                };
                let _ = reply.send(snap);
            }
            PlayerCommand::Play(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let result = self
                    .engine
                    .play(Some(request_id))
                    .map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Pause(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let result = self
                    .engine
                    .pause(Some(request_id))
                    .map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Stop(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let result = self
                    .engine
                    .stop(Some(request_id))
                    .map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Seek { position_ms, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let result = self
                    .engine
                    .seek(position_ms, Some(request_id))
                    .map_err(|e| e.to_api_error());
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::SetVolume { volume, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let previous = self.engine.snapshot().volume as f32;
                let applied = self
                    .engine
                    .set_volume(volume, Some(request_id))
                    .map_err(|e| e.to_api_error());
                let result = match applied {
                    Err(error) => Err(error),
                    Ok(()) => {
                        match self.persist_audio_settings(Some(f64::from(volume)), None, None) {
                            Ok(()) => Ok(()),
                            Err(error) => {
                                // Keep Rust engine state equal to the persisted
                                // setting on persistence failure.
                                let _ = self.engine.set_volume(previous, Some(request_id));
                                Err(error)
                            }
                        }
                    }
                };
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::SetMuted { muted, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let previous = self.engine.snapshot().muted;
                let applied = self
                    .engine
                    .set_muted(muted, Some(request_id))
                    .map_err(|e| e.to_api_error());
                let result = match applied {
                    Err(error) => Err(error),
                    Ok(()) => match self.persist_audio_settings(None, Some(muted), None) {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            let _ = self.engine.set_muted(previous, Some(request_id));
                            Err(error)
                        }
                    },
                };
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::SetOutputDevice { device_id, reply } => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let previous = self.engine.snapshot().output_device.and_then(|d| d.id);
                let applied = self
                    .engine
                    .set_output_device(device_id.clone(), Some(request_id))
                    .map_err(|e| e.to_api_error());
                let result = match applied {
                    Err(error) => Err(error),
                    Ok(()) => match self.persist_audio_settings(None, None, Some(device_id)) {
                        Ok(()) => Ok(()),
                        Err(error) => {
                            // Keep the engine device equal to the persisted
                            // setting on persistence failure.
                            let _ = self.engine.set_output_device(previous, Some(request_id));
                            Err(error)
                        }
                    },
                };
                let snap = self.complete_engine_command(request_id, result);
                let _ = reply.send(snap);
            }
            PlayerCommand::Next(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
                let view = match self.queue.next_index() {
                    Some(index) => self.command_load_index(index, request_id),
                    None => Err(ApiError::not_found("queue empty or at boundary")),
                };
                let _ = reply.send(view);
            }
            PlayerCommand::Previous(reply) => {
                let request_id = self.next_request_id();
                self.drain_engine_events();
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
                self.drain_engine_events();
                let view = self.handle_set_queue(track_ids, context, start_index, autoplay);
                let _ = reply.send(view);
            }
            PlayerCommand::RemoveQueueItem {
                queue_item_id,
                expected_revision,
                reply,
            } => {
                // D1: the QueueModel rejects the current entry in every
                // playback state. Queue edits never touch EngineControl,
                // request ids or `player:*` events.
                let result = self
                    .queue
                    .remove_queue_item(&queue_item_id, expected_revision);
                let _ = reply.send(result);
            }
            PlayerCommand::MoveQueueItem {
                queue_item_id,
                to_index,
                expected_revision,
                reply,
            } => {
                // Ordinary queue move: QueueModel only. Never calls
                // engine.load/stop, next_request_id or complete_engine_command.
                let result =
                    self.queue
                        .move_queue_item(&queue_item_id, to_index, expected_revision);
                let _ = reply.send(result);
            }
            #[cfg(test)]
            PlayerCommand::SetShuffleOrderForTest { order, reply } => {
                let result = self.queue.set_order_for_test(order);
                let _ = reply.send(result);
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
        // leave the existing queue and playback untouched. Online tracks only
        // fetch metadata here; the audio file is resolved for the start track
        // below (not for every queued item).
        let mut summaries = Vec::with_capacity(track_ids.len());
        for track_id in &track_ids {
            match self.resolve_summary(track_id) {
                Ok(summary) => summaries.push(summary),
                Err(error) => {
                    self.drain_engine_events();
                    return Err(error);
                }
            }
        }
        let file_path = match self.resolve_track(&track_ids[start]) {
            Ok((_, path)) => path,
            Err(error) => {
                self.drain_engine_events();
                return Err(error);
            }
        };

        let request_id = self.next_request_id();
        self.queue.set_items(summaries, context);
        self.queue.set_current(start as u32);
        let track_id = track_ids[start].clone();
        let result = self
            .engine
            .load(
                AudioSource::LocalFile { path: file_path },
                0,
                autoplay,
                Some(track_id),
                Some(request_id),
            )
            .map_err(|e| e.to_api_error());
        let snap = self.complete_engine_command(request_id, result);
        snap.map(|playback| PlayerStateView {
            playback,
            queue: self.queue.snapshot(),
        })
    }

    /// Resolve a track id to its summary and file path via the DB, validating
    /// that it exists and is playable. Online tracks (`online:<provider>:<id>`)
    /// resolve through the optional `OnlineResolver` (metadata + cached audio).
    fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)> {
        if let Some(online) = &self.online {
            if online.handles(track_id) {
                return online.resolve_track(track_id);
            }
        }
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

    /// Resolve a track id to its summary without requiring the audio file
    /// (used by `set_queue` to build the queue snapshot; online tracks avoid a
    /// download here and only fetch metadata).
    fn resolve_summary(&self, track_id: &str) -> ApiResult<TrackSummary> {
        if let Some(online) = &self.online {
            if online.handles(track_id) {
                return online.resolve_summary(track_id);
            }
        }
        self.resolve_track(track_id).map(|(summary, _)| summary)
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
                self.drain_engine_events();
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
                Some(request_id),
            )
            .map_err(|e| e.to_api_error());
        let snap = self.complete_engine_command(request_id, result);
        snap.map(|playback| PlayerStateView {
            playback,
            queue: self.queue.snapshot(),
        })
    }

    fn persist_audio_settings(
        &self,
        volume: Option<f64>,
        muted: Option<bool>,
        output_device: Option<Option<String>>,
    ) -> ApiResult<()> {
        let mut settings = self.db.load_settings()?;
        if let Some(value) = volume {
            settings.audio.volume = value;
        }
        if let Some(value) = muted {
            settings.audio.muted = value;
        }
        if let Some(device_id) = output_device {
            settings.audio.output_device_id = device_id;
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

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyrion_audio::AudioEventMeta;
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
                let (next, timeout) = self.cv.wait_timeout(guard, Duration::from_secs(5)).unwrap();
                guard = next;
                // Only an actual timeout may break the wait; a non-timeout
                // wakeup (e.g. a spurious condvar wakeup) keeps waiting.
                if *guard || timeout.timed_out() {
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
        /// When set, the next `load` fails (used to exercise the auto-advance
        /// failure path deterministically). Cleared after one failed load.
        fail_next_load: AtomicBool,
        /// One-shot failure injections for Repeat::One replay paths.
        fail_next_seek: AtomicBool,
        fail_next_play: AtomicBool,
        seek_count: AtomicU64,
        play_count: AtomicU64,
        /// Counts every mutating EngineControl call (load/play/pause/stop/
        /// seek/volume/mute/output-device). Queue edits must not change it.
        mutation_count: AtomicU64,
    }

    impl FakeEngine {
        fn new(events: Sender<AudioEvent>, play_gate: Option<Arc<PlayGate>>) -> Arc<Self> {
            Arc::new(Self {
                state: Mutex::new(PlaybackStateSnapshot::idle(0)),
                events,
                play_gate,
                load_count: AtomicU64::new(0),
                fail_next_load: AtomicBool::new(false),
                fail_next_seek: AtomicBool::new(false),
                fail_next_play: AtomicBool::new(false),
                seek_count: AtomicU64::new(0),
                play_count: AtomicU64::new(0),
                mutation_count: AtomicU64::new(0),
            })
        }

        fn set_fail_next_load(&self, fail: bool) {
            self.fail_next_load.store(fail, Ordering::Relaxed);
        }

        fn set_fail_next_seek(&self, fail: bool) {
            self.fail_next_seek.store(fail, Ordering::Relaxed);
        }

        fn set_fail_next_play(&self, fail: bool) {
            self.fail_next_play.store(fail, Ordering::Relaxed);
        }

        /// Mutate the authoritative snapshot without emitting an engine event
        /// and without clearing `error_revision`. Used to simulate snapshot
        /// error state whose critical Error event was lost, or an error clear.
        fn mutate_silent<F: FnOnce(&mut PlaybackStateSnapshot)>(&self, apply: F) {
            let mut guard = self.state.lock().unwrap();
            apply(&mut guard);
        }

        /// Record an error the way the real engine's `set_error` +
        /// `publish_state` does: bump revision, pin `error_revision` to it,
        /// optionally update status, and emit only a `StateChanged` event
        /// (never a critical `Error` event).
        fn record_snapshot_error(
            &self,
            request_id: Option<u64>,
            error: ApiError,
            status: Option<PlaybackStatus>,
        ) -> PlaybackStateSnapshot {
            let mut guard = self.state.lock().unwrap();
            guard.revision = guard.revision.wrapping_add(1);
            guard.error_revision = Some(guard.revision);
            guard.error = Some(error);
            guard.request_id = request_id;
            if let Some(status) = status {
                guard.status = status;
            }
            let snapshot = guard.clone();
            drop(guard);
            let meta = AudioEventMeta {
                epoch: snapshot.epoch,
                revision: snapshot.revision,
                request_id: snapshot.request_id,
            };
            let _ = self.events.send(AudioEvent {
                meta,
                kind: AudioEventKind::StateChanged(snapshot.clone()),
            });
            snapshot
        }

        fn mutate<F: FnOnce(&mut PlaybackStateSnapshot)>(
            &self,
            request_id: Option<u64>,
            apply: F,
        ) -> PlaybackStateSnapshot {
            let mut guard = self.state.lock().unwrap();
            apply(&mut guard);
            guard.revision = guard.revision.wrapping_add(1);
            guard.request_id = request_id;
            guard.error_revision = None;
            let snapshot = guard.clone();
            drop(guard);
            let meta = AudioEventMeta {
                epoch: snapshot.epoch,
                revision: snapshot.revision,
                request_id: snapshot.request_id,
            };
            let _ = self.events.send(AudioEvent {
                meta,
                kind: AudioEventKind::StateChanged(snapshot.clone()),
            });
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
            request_id: Option<u64>,
        ) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            self.load_count.fetch_add(1, Ordering::Relaxed);
            if self.fail_next_load.swap(false, Ordering::Relaxed) {
                return Err(AudioError::internal("injected auto-advance load failure"));
            }
            self.mutate(request_id, |snap| {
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

        fn play(&self, request_id: Option<u64>) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            if let Some(gate) = &self.play_gate {
                gate.wait();
            }
            self.play_count.fetch_add(1, Ordering::Relaxed);
            if self.fail_next_play.swap(false, Ordering::Relaxed) {
                let error = AudioError::stream_error("injected repeat-one play failure");
                let _ = self.record_snapshot_error(
                    request_id,
                    error.to_api_error(),
                    Some(PlaybackStatus::Error),
                );
                return Err(error);
            }
            self.mutate(request_id, |snap| {
                snap.status = PlaybackStatus::Playing;
            });
            Ok(())
        }

        fn pause(&self, request_id: Option<u64>) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            self.mutate(request_id, |snap| {
                snap.status = PlaybackStatus::Paused;
            });
            Ok(())
        }

        fn stop(&self, request_id: Option<u64>) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            self.mutate(request_id, |snap| {
                snap.status = PlaybackStatus::Stopped;
                snap.position_ms = 0;
            });
            Ok(())
        }

        fn seek(&self, position_ms: u64, request_id: Option<u64>) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            self.seek_count.fetch_add(1, Ordering::Relaxed);
            if self.fail_next_seek.swap(false, Ordering::Relaxed) {
                let error = AudioError::seek_unsupported("injected seek failure");
                let _ = self.record_snapshot_error(request_id, error.to_api_error(), None);
                return Err(error);
            }
            self.mutate(request_id, |snap| {
                snap.epoch += 1;
                snap.position_ms = position_ms;
                snap.status = PlaybackStatus::Seeking;
            });
            Ok(())
        }

        fn set_volume(&self, volume: f32, request_id: Option<u64>) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            if !volume.is_finite() || !(0.0..=1.0).contains(&volume) {
                return Err(AudioError::invalid_argument(
                    "volume must be a finite number in [0.0, 1.0]",
                ));
            }
            self.mutate(request_id, |snap| {
                snap.volume = f64::from(volume);
            });
            Ok(())
        }

        fn set_muted(&self, muted: bool, request_id: Option<u64>) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            self.mutate(request_id, |snap| {
                snap.muted = muted;
            });
            Ok(())
        }

        fn set_output_device(
            &self,
            device_id: Option<String>,
            request_id: Option<u64>,
        ) -> Result<(), AudioError> {
            self.mutation_count.fetch_add(1, Ordering::Relaxed);
            self.mutate(request_id, |snap| {
                snap.output_device = device_id.map(|id| OutputDevice {
                    id: Some(id),
                    name: "Test Device".into(),
                });
            });
            Ok(())
        }

        fn diagnostics(&self) -> AudioDiagnostics {
            AudioDiagnostics::default()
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
            PlayerService::start_inner(engine_ctrl, events_rx, None, db, sink_ctrl, None).unwrap();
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
        assert_eq!(first.playback.request_id, Some(1));
        assert_eq!(first.playback.epoch, 1);

        let second = rig.handle.load("b", 0, true).unwrap();
        assert_eq!(second.request_id, Some(2));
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
        stale.request_id = Some(1);
        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: 1,
                revision: 99,
                request_id: Some(1),
            },
            kind: AudioEventKind::StateChanged(stale),
        });
        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: 1,
                revision: 99,
                request_id: None,
            },
            kind: AudioEventKind::PositionTick {
                position_ms: 111,
                at_unix_ms: 5,
                track_id: Some("a".into()),
                duration_ms: Some(1000),
            },
        });
        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: 2,
                revision: 99,
                request_id: None,
            },
            kind: AudioEventKind::PositionTick {
                position_ms: 222,
                at_unix_ms: 6,
                track_id: Some("b".into()),
                duration_ms: Some(1000),
            },
        });
        // Wake the loop and drain queued engine events deterministically.
        rig.handle.get_state().unwrap();

        let states = rig.sink.events_named("player:state");
        // State dedup: a stale state from epoch 1 (older than the current
        // authoritative epoch 2) is never forwarded, so it cannot be relabeled
        // with a later command's request id.
        assert!(
            states
                .iter()
                .all(|p| !(p["epoch"] == 1 && p["revision"] == 99)),
            "stale epoch state must be deduped, not forwarded"
        );

        let progress = rig.sink.events_named("player:progress");
        // Late ticks keep their own provenance and are never relabeled with a
        // later command's request id (PositionTick request_id stays null).
        let stale_tick = progress
            .iter()
            .find(|p| p["epoch"] == 1 && p["positionMs"] == 111)
            .expect("stale tick emitted");
        assert_eq!(stale_tick["requestId"], serde_json::Value::Null);
        let current_tick = progress
            .iter()
            .find(|p| p["epoch"] == 2 && p["positionMs"] == 222)
            .expect("current tick emitted");
        assert_eq!(current_tick["requestId"], serde_json::Value::Null);

        rig.shutdown();
    }

    #[test]
    fn rapid_seeks_correlate_requests_and_epochs() {
        let rig = start_rig(&["a"]);
        let loaded = rig
            .handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        assert_eq!(loaded.playback.request_id, Some(1));
        assert_eq!(loaded.playback.epoch, 1);

        let seek1 = rig.handle.seek(100).unwrap();
        assert_eq!(seek1.request_id, Some(2));
        assert_eq!(seek1.epoch, 2);
        assert_eq!(seek1.position_ms, 100);

        let seek2 = rig.handle.seek(250).unwrap();
        assert_eq!(seek2.request_id, Some(3));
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
        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: 2,
                revision: 99,
                request_id: None,
            },
            kind: AudioEventKind::PositionTick {
                position_ms: 150,
                at_unix_ms: 7,
                track_id: Some("a".into()),
                duration_ms: Some(1000),
            },
        });
        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: 3,
                revision: 99,
                request_id: None,
            },
            kind: AudioEventKind::PositionTick {
                position_ms: 300,
                at_unix_ms: 8,
                track_id: Some("a".into()),
                duration_ms: Some(1000),
            },
        });
        rig.handle.get_queue().unwrap();
        let progress = rig.sink.events_named("player:progress");
        let old_tick = progress
            .iter()
            .find(|p| p["positionMs"] == 150)
            .expect("old tick emitted");
        assert_eq!(old_tick["requestId"], serde_json::Value::Null);
        assert_eq!(old_tick["epoch"], 2);
        let new_tick = progress
            .iter()
            .find(|p| p["positionMs"] == 300)
            .expect("new tick emitted");
        assert_eq!(new_tick["requestId"], serde_json::Value::Null);
        assert_eq!(new_tick["epoch"], 3);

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
        assert_eq!(loaded.playback.request_id, Some(1));

        let played = rig.handle.play().unwrap();
        assert_eq!(played.status, PlaybackStatus::Playing);
        assert_eq!(played.request_id, Some(2));

        let paused = rig.handle.pause().unwrap();
        assert_eq!(paused.status, PlaybackStatus::Paused);
        assert_eq!(paused.request_id, Some(3));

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
    fn output_device_persistence_failure_reverts_engine_state() {
        let dir = std::env::temp_dir().join(format!(
            "lyrion-player-ro-device-{}-{}",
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

        let initial_device = handle
            .get_state()
            .unwrap()
            .playback
            .output_device
            .and_then(|d| d.id);
        let err = handle
            .set_output_device(Some("device-1".to_string()))
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::DbError);
        let after_device = handle
            .get_state()
            .unwrap()
            .playback
            .output_device
            .and_then(|d| d.id);
        assert_eq!(after_device, initial_device, "engine device reverted");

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

        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: 1,
                revision: 1,
                request_id: Some(1),
            },
            kind: AudioEventKind::TrackEnded {
                track_id: Some("a".into()),
            },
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

    // ---------- P1-1: TrackEnded deterministic compensation & idempotency ----------
    // Covers docs/M2C3_DESIGN.md §4.2.6 and docs/M2C3_SECOND_REVIEW.md P1-1.
    // All tests are deterministic: engine events/snapshots are injected before
    // waking the loop via a synchronous command (get_state), which drains
    // events and runs reconcile_snapshot in a fixed order.

    /// Construct a TrackEnded engine event with explicit provenance.
    fn track_ended(
        epoch: u64,
        revision: u64,
        request_id: Option<u64>,
        track_id: &str,
    ) -> AudioEvent {
        AudioEvent {
            meta: AudioEventMeta {
                epoch,
                revision,
                request_id,
            },
            kind: AudioEventKind::TrackEnded {
                track_id: Some(track_id.to_string()),
            },
        }
    }

    /// Mark the authoritative engine snapshot as Ended (keeps current epoch/track).
    fn mark_engine_ended(engine: &FakeEngine) {
        engine.mutate(Some(1), |snap| {
            snap.status = PlaybackStatus::Ended;
        });
    }

    #[test]
    fn track_ended_normal_delivery_advances_exactly_once() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|v| v.playback.track_id.as_deref() == Some("b"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "auto-advance did not load the next item"
        );

        let ended = rig.sink.events_named("player:track-ended");
        assert_eq!(ended.len(), 1, "exactly one track-ended");
        assert_eq!(ended[0]["trackId"], "a");
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "initial load + exactly one advance"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(state.queue.current_index, Some(1));

        rig.shutdown();
    }

    #[test]
    fn track_ended_event_lost_compensated_from_ended_snapshot() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();

        // Critical TrackEnded event is lost; the authoritative snapshot is
        // Ended. Compensation must discover it and advance.
        mark_engine_ended(&rig.engine);

        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|v| v.playback.track_id.as_deref() == Some("b"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "snapshot compensation did not advance"
        );

        let ended = rig.sink.events_named("player:track-ended");
        assert_eq!(ended.len(), 1, "synthesized exactly one track-ended");
        assert_eq!(ended[0]["trackId"], "a");
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));

        rig.shutdown();
    }

    #[test]
    fn snapshot_ended_before_late_track_ended_event_no_double_advance() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();

        // Snapshot is authoritative Ended first; compensation advances to "b"
        // (epoch 2) and marks the ended key.
        mark_engine_ended(&rig.engine);
        assert!(wait_until(
            || rig
                .handle
                .get_state()
                .map(|v| v.playback.track_id.as_deref() == Some("b"))
                .unwrap_or(false),
            Duration::from_secs(2)
        ));
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);

        // Late TrackEnded event for the already-processed epoch-1 ending.
        rig.engine.push_event(track_ended(1, 50, Some(1), "a"));
        rig.handle.get_state().unwrap();

        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "late event must not re-announce"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "late event must not re-advance"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));

        rig.shutdown();
    }

    #[test]
    fn track_ended_event_before_snapshot_no_double_advance() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        // Event is queued first; the authoritative snapshot also becomes Ended.
        // The event path marks the key before reconcile runs, so the snapshot
        // compensation must not process the same ending twice.
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
        mark_engine_ended(&rig.engine);
        rig.handle.get_state().unwrap();

        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "event and snapshot must not both announce"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            1,
            "single-item queue must not advance"
        );

        rig.shutdown();
    }

    #[test]
    fn duplicate_track_ended_event_processed_once() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();

        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(wait_until(
            || rig
                .handle
                .get_state()
                .map(|v| v.playback.track_id.as_deref() == Some("b"))
                .unwrap_or(false),
            Duration::from_secs(2)
        ));
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "duplicate must be deduped"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "duplicate must not re-advance"
        );

        rig.shutdown();
    }

    #[test]
    fn stale_epoch_track_ended_does_not_advance_current() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();

        // User advances to "b" (epoch 2).
        rig.handle.next().unwrap();
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);

        // Late TrackEnded for the old epoch-1 "a" generation.
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
        rig.handle.get_state().unwrap();

        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            0,
            "stale epoch must be ignored"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "stale epoch must not advance"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(state.queue.current_index, Some(1));

        rig.shutdown();
    }

    #[test]
    fn recent_ended_set_capacity_eviction_behavior() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        // Fill the bounded RecentEndedSet (capacity 64) with 64 distinct keys.
        // Single-item queue + Repeat::Off: no advance, only key marking.
        for i in 0..64u64 {
            rig.engine
                .push_event(track_ended(1, i + 1, Some(1), &format!("k{i}")));
        }
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:track-ended").len(), 64);

        // Duplicate of the most recent key is still in the set: deduped.
        rig.engine.push_event(track_ended(1, 65, Some(1), "k63"));
        rig.handle.get_state().unwrap();
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            64,
            "in-set duplicate must be deduped"
        );

        // A new distinct key evicts the oldest (k0) via FIFO.
        rig.engine.push_event(track_ended(1, 66, Some(1), "k64"));
        rig.handle.get_state().unwrap();
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            65,
            "new key must be announced after eviction"
        );

        // k0 was evicted, so a duplicate of it is treated as new again.
        rig.engine.push_event(track_ended(1, 67, Some(1), "k0"));
        rig.handle.get_state().unwrap();
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            66,
            "evicted key is reprocessed as new"
        );

        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            1,
            "no advances throughout"
        );

        rig.shutdown();
    }

    #[test]
    fn repeat_one_track_ended_replays_current_track() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        rig.handle.set_repeat(RepeatMode::One).unwrap();

        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|v| v.playback.epoch == 2)
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "repeat-one replay did not seek+play"
        );

        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);
        let state = rig.handle.get_state().unwrap();
        assert_eq!(
            state.playback.track_id.as_deref(),
            Some("a"),
            "repeat-one replays the same track"
        );
        assert_eq!(state.playback.epoch, 2, "replay advanced epoch via seek");
        assert_eq!(state.playback.status, PlaybackStatus::Playing);
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            1,
            "repeat-one must not load a new track"
        );

        rig.shutdown();
    }

    #[test]
    fn repeat_all_track_ended_wraps_at_queue_end() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        rig.handle.set_repeat(RepeatMode::All).unwrap();

        // Advance to "b" (last item, index 1, epoch 2).
        rig.handle.next().unwrap();
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);

        // TrackEnded on "b" wraps to the first item "a".
        rig.engine.push_event(track_ended(2, 1, Some(2), "b"));
        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|v| v.playback.track_id.as_deref() == Some("a"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "repeat-all did not wrap to the first item"
        );

        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            3,
            "wrap loaded the first item"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
        assert_eq!(state.queue.current_index, Some(0));

        rig.shutdown();
    }

    #[test]
    fn shuffle_track_ended_advances_in_shuffled_order() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();
        rig.handle.set_shuffle(true).unwrap();
        // Repeat::All guarantees the shuffled next is always a different item,
        // so the advance is deterministic regardless of the random permutation.
        rig.handle.set_repeat(RepeatMode::All).unwrap();

        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|v| v.playback.track_id.as_deref() != Some("a"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "shuffle did not advance"
        );

        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "exactly one auto-advance"
        );

        let state = rig.handle.get_state().unwrap();
        let next_id = state.playback.track_id.clone().unwrap();
        assert_ne!(next_id.as_str(), "a", "advanced to a different track");
        let q = rig.handle.get_queue().unwrap();
        assert!(q.items.iter().any(|t| t.id == next_id));
        assert!(state.queue.current_index.is_some());
        assert_eq!(
            q.items[state.queue.current_index.unwrap() as usize].id,
            next_id
        );

        rig.shutdown();
    }

    #[test]
    fn track_ended_with_empty_queue_is_safe() {
        let rig = start_rig(&["a"]);
        // No set_queue: the in-memory queue is empty (current_index None).
        rig.engine.push_event(track_ended(0, 0, None, "a"));
        rig.handle.get_state().unwrap();

        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "ending is announced even with an empty queue"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            0,
            "empty queue must not advance"
        );
        let q = rig.handle.get_queue().unwrap();
        assert!(q.items.is_empty());
        assert_eq!(q.current_index, None);

        rig.shutdown();
    }

    #[test]
    fn auto_advance_failure_marks_ended_and_reports_error_without_retry() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 1);

        // Inject a load failure for the auto-advance of "b".
        rig.engine.set_fail_next_load(true);
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(
            wait_until(
                || rig.sink.events_named("player:error").len() == 1,
                Duration::from_secs(2)
            ),
            "auto-advance failure did not report an error"
        );
        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "one advance attempt"
        );

        // The ended key is marked; reconcile must not retry the advance.
        rig.handle.get_state().unwrap();
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "no retry storm"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "no second advance attempt"
        );

        rig.shutdown();
    }

    #[test]
    fn user_load_before_track_ended_preserves_user_intent() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();

        // User loads "b" directly, advancing the epoch before any ending is
        // processed.
        rig.handle.load("b", 0, true).unwrap();
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);

        // The old epoch-1 ending for "a" arrives late.
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
        rig.handle.get_state().unwrap();

        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            0,
            "stale ending must not be announced"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "no auto-advance over user intent"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(state.queue.current_index, Some(1));

        rig.shutdown();
    }

    // ---------- P1-2: Error dedup/compensation & Repeat::One failure paths ----------
    // Covers docs/M2C3_DESIGN.md §4.3.3/§4.3.4, §8.1.4 and docs/M2C3_SECOND_REVIEW.md P1-2.
    // Deterministic: events/snapshots are injected before a synchronous command
    // (get_state) wakes the loop, which drains events then reconciles the snapshot.

    fn error_event(
        epoch: u64,
        revision: u64,
        request_id: Option<u64>,
        track_id: Option<&str>,
        code: ApiErrorCode,
        message: &str,
    ) -> AudioEvent {
        AudioEvent {
            meta: AudioEventMeta {
                epoch,
                revision,
                request_id,
            },
            kind: AudioEventKind::Error {
                error: AudioError::new(code, message),
                track_id: track_id.map(str::to_string),
            },
        }
    }

    /// Simulate a snapshot error whose critical Error event was lost (no event).
    fn set_snapshot_error(
        engine: &FakeEngine,
        code: ApiErrorCode,
        message: &str,
        error_revision: u64,
        status: PlaybackStatus,
    ) {
        engine.mutate_silent(|snap| {
            snap.error = Some(ApiError::new(code, message));
            snap.error_revision = Some(error_revision);
            snap.status = status;
        });
    }

    /// Simulate the engine clearing its error.
    fn clear_snapshot_error(engine: &FakeEngine) {
        engine.mutate_silent(|snap| {
            snap.error = None;
            snap.error_revision = None;
            snap.status = PlaybackStatus::Playing;
        });
    }

    #[test]
    fn error_event_normal_delivery_emits_single_player_error() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        rig.engine.push_event(error_event(
            1,
            11,
            Some(1),
            Some("a"),
            ApiErrorCode::AudioDecodeFailed,
            "decode failed",
        ));
        rig.handle.get_state().unwrap();

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "exactly one player:error");
        assert_eq!(errors[0]["code"], "AUDIO_DECODE_FAILED");
        assert_eq!(errors[0]["message"], "decode failed");
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 1);
        assert_eq!(errors[0]["revision"], 11);
        assert_eq!(errors[0]["requestId"], 1);

        // Another reconcile round must not re-announce the same event.
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 1);

        rig.shutdown();
    }

    #[test]
    fn error_event_lost_compensated_from_snapshot_error() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        set_snapshot_error(
            &rig.engine,
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
            7,
            PlaybackStatus::Error,
        );

        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "compensated exactly one player:error");
        assert_eq!(errors[0]["code"], "AUDIO_DECODE_FAILED");
        assert_eq!(errors[0]["message"], "decode boom");
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 1);
        assert_eq!(errors[0]["revision"], 7);
        assert_eq!(errors[0]["requestId"], 1);

        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 1);
        rig.shutdown();
    }

    #[test]
    fn snapshot_error_before_late_error_event_no_duplicate() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        set_snapshot_error(
            &rig.engine,
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
            7,
            PlaybackStatus::Error,
        );
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 1);

        // The late Error event matches the compensated ErrorSig and is deduped.
        rig.engine.push_event(error_event(
            1,
            7,
            Some(1),
            Some("a"),
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
        ));
        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "late event must not duplicate");
        assert_eq!(errors[0]["revision"], 7);

        rig.shutdown();
    }

    #[test]
    fn error_event_before_snapshot_error_no_duplicate() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        rig.engine.push_event(error_event(
            1,
            7,
            Some(1),
            Some("a"),
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
        ));
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 1);

        // Snapshot later carries the same error at the same error_revision.
        set_snapshot_error(
            &rig.engine,
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
            7,
            PlaybackStatus::Error,
        );
        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "snapshot compensation must not duplicate");
        assert_eq!(errors[0]["revision"], 7);

        rig.shutdown();
    }

    #[test]
    fn duplicate_error_event_same_signature_emitted_once() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        for _ in 0..2 {
            rig.engine.push_event(error_event(
                1,
                7,
                Some(1),
                Some("a"),
                ApiErrorCode::AudioDecodeFailed,
                "decode boom",
            ));
        }
        rig.handle.get_state().unwrap();

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "duplicate ErrorSig must be deduped");
        assert_eq!(errors[0]["revision"], 7);
        assert_eq!(errors[0]["trackId"], "a");

        rig.shutdown();
    }

    #[test]
    fn errors_across_epochs_are_not_merged() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        rig.handle.next().unwrap();

        rig.engine.push_event(error_event(
            1,
            7,
            Some(1),
            Some("a"),
            ApiErrorCode::AudioDecodeFailed,
            "same message",
        ));
        rig.engine.push_event(error_event(
            2,
            7,
            Some(2),
            Some("b"),
            ApiErrorCode::AudioDecodeFailed,
            "same message",
        ));
        rig.handle.get_state().unwrap();

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 2, "epoch is part of ErrorSig");
        assert_eq!(errors[0]["epoch"], 1);
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["requestId"], 1);
        assert_eq!(errors[1]["epoch"], 2);
        assert_eq!(errors[1]["trackId"], "b");
        assert_eq!(errors[1]["requestId"], 2);

        rig.shutdown();
    }

    #[test]
    fn late_old_epoch_error_keeps_origin_track_id_and_does_not_pollute_current() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        rig.handle.next().unwrap();
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);

        // A's decode failure arrives after the user moved to B (epoch 2).
        rig.engine.push_event(error_event(
            1,
            42,
            Some(1),
            Some("a"),
            ApiErrorCode::AudioDecodeFailed,
            "a decode failed",
        ));
        rig.handle.get_state().unwrap();

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0]["trackId"], "a", "origin track preserved");
        assert_eq!(errors[0]["epoch"], 1);
        assert_eq!(errors[0]["revision"], 42);
        assert_eq!(errors[0]["requestId"], 1);

        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(state.playback.epoch, 2);
        assert_eq!(state.queue.current_index, Some(1));
        assert!(state.playback.error.is_none());

        rig.shutdown();
    }

    #[test]
    fn cleared_error_allows_new_error_at_new_revision_without_suppression() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        set_snapshot_error(
            &rig.engine,
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
            10,
            PlaybackStatus::Error,
        );
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 1);

        // Error clears; no event is produced.
        clear_snapshot_error(&rig.engine);
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 1);

        // Same code/message recurs at a new error_revision.
        set_snapshot_error(
            &rig.engine,
            ApiErrorCode::AudioDecodeFailed,
            "decode boom",
            15,
            PlaybackStatus::Error,
        );
        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 2, "new error_revision must not be suppressed");
        assert_eq!(errors[1]["revision"], 15);
        assert_eq!(errors[1]["epoch"], 1);
        assert_eq!(errors[1]["trackId"], "a");
        assert_eq!(errors[1]["code"], "AUDIO_DECODE_FAILED");

        // An unrelated snapshot revision bump carrying the same error_revision
        // must not re-announce the error.
        rig.engine.mutate_silent(|snap| {
            snap.revision += 1;
        });
        rig.handle.get_state().unwrap();
        assert_eq!(rig.sink.events_named("player:error").len(), 2);

        rig.shutdown();
    }

    #[test]
    fn sync_validation_command_failure_reports_one_error_per_request() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        let err = rig.handle.set_volume(-1.0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert!(rig.engine.snapshot().error.is_none());

        // Extra reconcile round must not duplicate the command error.
        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "exactly one player:error per request");
        assert_eq!(errors[0]["code"], "VALIDATION");
        assert_eq!(errors[0]["requestId"], 2);
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 1);

        // A different request id is allowed to announce the same failure.
        let err = rig.handle.set_volume(-2.0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 2);
        assert_eq!(errors[1]["requestId"], 3);
        assert_eq!(errors[1]["code"], "VALIDATION");
        assert_eq!(errors[1]["trackId"], "a");
        assert!((rig.engine.snapshot().volume - 1.0).abs() < 1e-6);

        rig.shutdown();
    }

    #[test]
    fn sync_engine_command_failure_shares_dedup_with_snapshot_compensation() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        rig.engine.set_fail_next_seek(true);
        let err = rig.handle.seek(0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::AudioSeekUnsupported);
        let snap = rig.engine.snapshot();
        assert_eq!(
            snap.status,
            PlaybackStatus::Playing,
            "seek failure keeps status"
        );
        let error_revision = snap.error_revision.expect("engine recorded error_revision");

        // Reconcile observes the same snapshot error; shared ErrorSig dedups it.
        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "command failure and compensation dedup");
        assert_eq!(errors[0]["code"], "AUDIO_SEEK_UNSUPPORTED");
        assert_eq!(errors[0]["message"], "injected seek failure");
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 1);
        assert_eq!(errors[0]["requestId"], 2);
        assert_eq!(errors[0]["revision"], serde_json::json!(error_revision));

        rig.shutdown();
    }

    #[test]
    fn sync_command_failure_attribution_by_error_type() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();

        // 1) Pure validation failure (no snapshot error) -> command error key.
        let err = rig.handle.set_volume(-1.0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);

        // 2) Engine rejection recorded in snapshot.error -> shared ErrorSig.
        rig.engine.set_fail_next_seek(true);
        let err = rig.handle.seek(0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::AudioSeekUnsupported);
        let error_revision = rig
            .engine
            .snapshot()
            .error_revision
            .expect("seek failure recorded error_revision");
        clear_snapshot_error(&rig.engine);

        // 3) Engine internal failure on load. The queue was already moved to
        // "b", but trackId must come from the engine snapshot ("a"), never
        // from the queue.
        rig.engine.set_fail_next_load(true);
        let err = rig.handle.load("b", 0, true).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::AudioInternal);
        let queue = rig.handle.get_queue().unwrap();
        assert_eq!(queue.current_index, Some(1));
        assert_eq!(queue.items[1].id, "b");
        assert_eq!(rig.engine.snapshot().track_id.as_deref(), Some("a"));

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 3, "one error per failed command");

        assert_eq!(errors[0]["code"], "VALIDATION");
        assert_eq!(errors[0]["requestId"], 2);
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 1);

        assert_eq!(errors[1]["code"], "AUDIO_SEEK_UNSUPPORTED");
        assert_eq!(errors[1]["requestId"], 3);
        assert_eq!(errors[1]["trackId"], "a");
        assert_eq!(errors[1]["epoch"], 1);
        assert_eq!(errors[1]["revision"], serde_json::json!(error_revision));

        assert_eq!(errors[2]["code"], "AUDIO_INTERNAL");
        assert_eq!(errors[2]["requestId"], 4);
        assert_eq!(
            errors[2]["trackId"], "a",
            "trackId from engine snapshot, not queue"
        );
        assert_eq!(errors[2]["epoch"], 1);

        rig.shutdown();
    }

    #[test]
    fn resolve_track_failure_returns_err_without_player_error_event() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        // Current implementation follows the narrow reading of design §4.2.8:
        // resolution/validation failures return Err only and do not synthesize
        // player:error. This locks current behavior and records the P2-3
        // contract ambiguity (see docs/M2C3_P1_2_TEST_REPORT.md).
        let err = rig.handle.load("missing", 0, true).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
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

        rig.handle.get_state().unwrap();
        assert_eq!(
            rig.sink.events_named("player:error").len(),
            0,
            "resolve/validation failures currently emit no player:error"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
        assert_eq!(state.queue.current_index, Some(0));
        assert_eq!(state.queue.items.len(), 1);

        rig.shutdown();
    }

    #[test]
    fn repeat_one_seek_failure_reports_error_and_stays_ended() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        rig.handle.set_repeat(RepeatMode::One).unwrap();
        mark_engine_ended(&rig.engine);
        rig.engine.set_fail_next_seek(true);
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(
            wait_until(
                || rig.sink.events_named("player:error").len() == 1,
                Duration::from_secs(2)
            ),
            "repeat-one seek failure did not report an error"
        );

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "exactly one player:error");
        assert_eq!(errors[0]["code"], "AUDIO_SEEK_UNSUPPORTED");
        assert_eq!(errors[0]["message"], "injected seek failure");
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 1);
        assert_eq!(errors[0]["requestId"], 2, "replay request id");
        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);

        assert_eq!(rig.engine.seek_count.load(Ordering::Relaxed), 1);
        assert_eq!(
            rig.engine.play_count.load(Ordering::Relaxed),
            0,
            "no play after seek failure"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            1,
            "repeat-one must not load"
        );

        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.status, PlaybackStatus::Ended);
        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
        assert_eq!(state.playback.epoch, 1);
        assert_eq!(state.queue.current_index, Some(0));
        assert_eq!(state.queue.items.len(), 1);
        let snap = rig.engine.snapshot();
        assert_eq!(
            errors[0]["revision"],
            serde_json::json!(snap.error_revision.expect("seek error revision"))
        );

        rig.shutdown();
    }

    #[test]
    fn repeat_one_play_failure_reports_error_and_exposes_error_state() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        rig.handle.set_repeat(RepeatMode::One).unwrap();
        mark_engine_ended(&rig.engine);
        rig.engine.set_fail_next_play(true);
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(
            wait_until(
                || rig.sink.events_named("player:error").len() == 1,
                Duration::from_secs(2)
            ),
            "repeat-one play failure did not report an error"
        );

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1, "exactly one player:error");
        assert_eq!(errors[0]["code"], "AUDIO_STREAM_ERROR");
        assert_eq!(errors[0]["message"], "injected repeat-one play failure");
        assert_eq!(errors[0]["trackId"], "a");
        assert_eq!(errors[0]["epoch"], 2, "seek advanced the playback epoch");
        assert_eq!(
            errors[0]["requestId"], 2,
            "seek and play share one replay request id"
        );
        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);

        assert_eq!(rig.engine.seek_count.load(Ordering::Relaxed), 1);
        assert_eq!(rig.engine.play_count.load(Ordering::Relaxed), 1);
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 1);

        let state = rig.handle.get_state().unwrap();
        let snap = rig.engine.snapshot();
        assert_eq!(state.playback, snap, "snapshot is authoritative");
        assert_eq!(state.playback.status, PlaybackStatus::Error);
        assert_eq!(state.playback.track_id.as_deref(), Some("a"));
        assert_eq!(state.playback.epoch, 2);
        assert_eq!(state.queue.current_index, Some(0));
        assert_eq!(state.queue.items.len(), 1);
        assert_eq!(
            errors[0]["revision"],
            serde_json::json!(snap.error_revision.expect("play error revision"))
        );

        rig.shutdown();
    }

    #[test]
    fn repeat_one_failure_does_not_retry_reannounce_or_advance_queue() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        rig.handle.set_repeat(RepeatMode::One).unwrap();
        mark_engine_ended(&rig.engine);
        rig.engine.set_fail_next_seek(true);
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));

        assert!(wait_until(
            || rig.sink.events_named("player:error").len() == 1,
            Duration::from_secs(2)
        ));

        // Several extra loop rounds must not retry the replay, re-announce the
        // error/track-ended, or advance the queue.
        for _ in 0..5 {
            let state = rig.handle.get_state().unwrap();
            assert_eq!(state.queue.current_index, Some(0));
            assert_eq!(state.playback.track_id.as_deref(), Some("a"));
        }

        assert_eq!(
            rig.engine.seek_count.load(Ordering::Relaxed),
            1,
            "no seek retry"
        );
        assert_eq!(
            rig.engine.play_count.load(Ordering::Relaxed),
            0,
            "no play retry"
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            1,
            "no queue advance"
        );
        assert_eq!(
            rig.sink.events_named("player:error").len(),
            1,
            "no error storm"
        );
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "no re-announce"
        );
        let q = rig.handle.get_queue().unwrap();
        assert_eq!(q.items.len(), 2);
        assert_eq!(q.current_index, Some(0));

        rig.shutdown();
    }

    /// P1-07 repro: a stale `snapshot.error` left by an earlier command must not
    /// make a later pure command failure reuse the old `error_revision` or be
    /// suppressed by the earlier error's signature across request ids.
    #[test]
    fn pure_command_failure_after_stale_snapshot_error_is_not_suppressed() {
        let rig = start_rig(&["a"]);
        rig.handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();

        // 1) First command failure: seek fails with AUDIO_SEEK_UNSUPPORTED and
        //    the engine records it in snapshot.error (request id 2).
        rig.engine.set_fail_next_seek(true);
        let err = rig.handle.seek(0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::AudioSeekUnsupported);
        let after_seek = rig.engine.snapshot();
        assert_eq!(
            after_seek.error.as_ref().map(|e| e.code),
            Some(ApiErrorCode::AudioSeekUnsupported)
        );
        assert_eq!(after_seek.request_id, Some(2));
        let stale_error_revision = after_seek
            .error_revision
            .expect("seek failure recorded error_revision");

        // An unrelated state publish carries the unchanged error and keeps the
        // original error_revision (real engine publish_state semantics).
        rig.engine.mutate_silent(|snap| {
            snap.revision += 1;
        });
        let snapshot_revision = rig.engine.snapshot().revision;
        assert!(snapshot_revision > stale_error_revision);

        let errors = rig.sink.events_named("player:error");
        assert_eq!(errors.len(), 1);
        assert_eq!(errors[0]["requestId"], 2);
        assert_eq!(errors[0]["code"], "AUDIO_SEEK_UNSUPPORTED");
        assert_eq!(
            errors[0]["revision"],
            serde_json::json!(stale_error_revision)
        );

        // 2) Second command failure (request id 3): invalid volume is rejected
        //    by the engine without writing snapshot.error. The stale seek error
        //    is still present and must not be treated as this command's error.
        let err = rig.handle.set_volume(1.5).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert!(
            rig.engine.snapshot().error.is_some(),
            "stale snapshot.error is intentionally left uncleared"
        );

        // 3) Third command failure (request id 4): same code/message as the
        //    second failure. It must be announced with its own request id and
        //    must not be suppressed by the previous command error signature.
        let err = rig.handle.set_volume(-0.1).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);

        let errors = rig.sink.events_named("player:error");
        assert_eq!(
            errors.len(),
            3,
            "each failed request must announce exactly one player:error"
        );

        for (index, expected_rid) in [(1usize, 3u64), (2usize, 4u64)] {
            assert_eq!(errors[index]["requestId"], expected_rid);
            assert_eq!(errors[index]["code"], "VALIDATION");
            assert_eq!(
                errors[index]["epoch"], 1,
                "new command error carries the current snapshot epoch"
            );
            assert_eq!(
                errors[index]["trackId"], "a",
                "new command error uses the current snapshot track"
            );
            assert_eq!(
                errors[index]["revision"],
                serde_json::json!(snapshot_revision),
                "pure command failure must not reuse the stale error_revision"
            );
        }

        // The stale snapshot error remains deduped against its own earlier
        // announcement; reconcile must not announce it again.
        rig.handle.get_state().unwrap();
        let errors = rig.sink.events_named("player:error");
        assert_eq!(
            errors.len(),
            3,
            "stale snapshot error must not be re-announced by reconcile"
        );
        assert_eq!(
            rig.engine.snapshot().error.map(|e| e.code),
            Some(ApiErrorCode::AudioSeekUnsupported)
        );

        rig.shutdown();
    }

    // ---------- F5-1: internal queue edit operations ----------

    fn assert_queue_item_ids_aligned(queue: &QueueSnapshot) {
        assert_eq!(
            queue.item_ids.len(),
            queue.items.len(),
            "item_ids must align one-to-one with items"
        );
        let unique: HashSet<&QueueItemId> = queue.item_ids.iter().collect();
        assert_eq!(
            unique.len(),
            queue.item_ids.len(),
            "QueueItemIds must be unique within a snapshot"
        );
        for item_id in &queue.item_ids {
            assert!(
                !item_id.as_str().trim().is_empty(),
                "QueueItemId must not be empty"
            );
        }
        if let Some(index) = queue.current_index {
            assert!((index as usize) < queue.items.len());
        }
    }

    fn set_engine_state(
        rig: &TestRig,
        status: PlaybackStatus,
        buffering: bool,
        track_id: Option<&str>,
        position_ms: u64,
    ) {
        rig.engine.mutate_silent(|snap| {
            snap.status = status;
            snap.buffering = buffering;
            snap.track_id = track_id.map(str::to_string);
            snap.position_ms = position_ms;
        });
    }

    #[test]
    fn queue_edit_move_current_preserves_playback_and_does_not_touch_engine() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(1), true)
            .unwrap();

        let before_queue = rig.handle.get_queue().unwrap();
        let before_playback = rig.engine.snapshot();
        let before_events = rig.sink.snapshot();
        let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);
        let before_loads = rig.engine.load_count.load(Ordering::Relaxed);
        let current_id = before_queue.item_ids[1].clone();

        let view = rig
            .handle
            .move_queue_item(current_id.as_str(), 2, before_queue.revision as i64)
            .unwrap();
        assert_eq!(view.current_index, Some(2));
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c", "b"]
        );
        assert_eq!(view.item_ids[2], current_id);
        assert_eq!(view.revision, before_queue.revision + 1);

        let state = rig.handle.get_state().unwrap();
        assert_eq!(
            state.playback, before_playback,
            "epoch/position/status/request id must stay unchanged"
        );
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(rig.engine.snapshot(), before_playback);
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            before_mutations,
            "moving the current item must not touch EngineControl"
        );
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), before_loads);
        assert_eq!(
            rig.sink.snapshot(),
            before_events,
            "queue move must not emit playback events"
        );

        rig.shutdown();
    }

    #[test]
    fn queue_edit_remove_non_current_preserves_playback_and_does_not_touch_engine() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();

        let before_queue = rig.handle.get_queue().unwrap();
        let before_playback = rig.engine.snapshot();
        let before_events = rig.sink.snapshot();
        let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);
        let remove_id = before_queue.item_ids[1].clone(); // b, not current

        let view = rig
            .handle
            .remove_queue_item(remove_id.as_str(), before_queue.revision as i64)
            .unwrap();
        assert_eq!(
            view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "c"]
        );
        assert_eq!(view.current_index, Some(0));
        assert_eq!(
            view.item_ids,
            vec![
                before_queue.item_ids[0].clone(),
                before_queue.item_ids[2].clone()
            ]
        );
        assert_eq!(view.revision, before_queue.revision + 1);

        assert_eq!(rig.engine.snapshot(), before_playback);
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            before_mutations
        );
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            1,
            "only the initial set_queue load"
        );
        assert_eq!(rig.sink.snapshot(), before_events);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_remove_current_is_rejected_in_every_playback_state() {
        let rig = start_rig(&["a"]);
        let states = [
            ("Playing", PlaybackStatus::Playing, false),
            ("Buffering", PlaybackStatus::Playing, true),
            ("Paused", PlaybackStatus::Paused, false),
            ("Stopped", PlaybackStatus::Stopped, false),
            ("Ended", PlaybackStatus::Ended, false),
            ("Ready", PlaybackStatus::Ready, false),
            ("Loading", PlaybackStatus::Loading, false),
            ("Seeking", PlaybackStatus::Seeking, false),
            ("Idle", PlaybackStatus::Idle, false),
            ("Error", PlaybackStatus::Error, false),
        ];

        for (label, status, buffering) in states {
            // Single-item queue: even when Ended, reconcile does not advance.
            rig.handle
                .set_queue(&ids(&["a"]), None, Some(0), true)
                .unwrap();
            set_engine_state(&rig, status, buffering, Some("a"), 500);
            // Let reconcile observe the injected state before taking baselines
            // (an Ended snapshot legitimately marks its own ended key first).
            rig.handle.get_state().unwrap();

            let before_queue = rig.handle.get_queue().unwrap();
            let before_playback = rig.engine.snapshot();
            let before_events = rig.sink.snapshot();
            let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);
            let current_id = before_queue.item_ids[0].clone();

            let err = rig
                .handle
                .remove_queue_item(current_id.as_str(), before_queue.revision as i64)
                .expect_err(label);
            assert_eq!(err.code, ApiErrorCode::Conflict, "{label}");
            assert_eq!(
                err.message, "cannot remove the currently playing queue item",
                "{label}"
            );

            let after_queue = rig.handle.get_queue().unwrap();
            assert_eq!(after_queue, before_queue, "{label}: queue unchanged");
            assert_eq!(
                rig.engine.snapshot(),
                before_playback,
                "{label}: playback unchanged"
            );
            assert_eq!(
                rig.engine.mutation_count.load(Ordering::Relaxed),
                before_mutations,
                "{label}: no engine command"
            );
            assert_eq!(
                rig.sink.snapshot(),
                before_events,
                "{label}: no new playback event"
            );
        }

        rig.shutdown();
    }

    #[test]
    fn queue_edit_remove_non_current_is_allowed_in_playing_paused_stopped_ended_buffering() {
        let rig = start_rig(&["a", "b"]);
        let states = [
            ("Playing", PlaybackStatus::Playing, false),
            ("Buffering", PlaybackStatus::Playing, true),
            ("Paused", PlaybackStatus::Paused, false),
            ("Stopped", PlaybackStatus::Stopped, false),
            ("Ended", PlaybackStatus::Ended, false),
        ];

        for (label, status, buffering) in states {
            // Current "a" is last in the queue so Ended does not auto-advance.
            rig.handle
                .set_queue(&ids(&["b", "a"]), None, Some(1), true)
                .unwrap();
            set_engine_state(&rig, status, buffering, Some("a"), 700);
            rig.handle.get_state().unwrap();

            let before_queue = rig.handle.get_queue().unwrap();
            let before_playback = rig.engine.snapshot();
            let before_events = rig.sink.snapshot();
            let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);
            let current_id = before_queue.item_ids[1].clone();
            let remove_id = before_queue.item_ids[0].clone(); // "b", non-current

            let view = rig
                .handle
                .remove_queue_item(remove_id.as_str(), before_queue.revision as i64)
                .unwrap();
            assert_eq!(
                view.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
                vec!["a"],
                "{label}"
            );
            assert_eq!(view.current_index, Some(0), "{label}");
            assert_eq!(view.item_ids, vec![current_id], "{label}");
            assert_eq!(view.revision, before_queue.revision + 1, "{label}");

            assert_eq!(
                rig.engine.snapshot(),
                before_playback,
                "{label}: playback unchanged"
            );
            assert_eq!(
                rig.engine.mutation_count.load(Ordering::Relaxed),
                before_mutations,
                "{label}: no engine command"
            );
            assert_eq!(
                rig.sink.snapshot(),
                before_events,
                "{label}: no new playback event"
            );
            assert_eq!(
                rig.handle.get_state().unwrap().playback,
                before_playback,
                "{label}: public state unchanged"
            );
        }

        rig.shutdown();
    }

    #[test]
    fn queue_edit_expected_revision_and_boundary_validation() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();
        let initial = rig.handle.get_queue().unwrap();
        let initial_rev = initial.revision as i64;
        let id_b = initial.item_ids[1].clone();

        // Valid move bumps revision exactly once.
        let moved = rig
            .handle
            .move_queue_item(id_b.as_str(), 2, initial_rev)
            .unwrap();
        assert_eq!(moved.revision, initial.revision + 1);
        let current_rev = moved.revision as i64;
        let before = rig.handle.get_queue().unwrap();
        let before_playback = rig.engine.snapshot();
        let before_events = rig.sink.snapshot();
        let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);

        // from == to is a successful no-op with no revision change.
        let noop = rig
            .handle
            .move_queue_item(id_b.as_str(), 2, current_rev)
            .unwrap();
        assert_eq!(noop, before);
        assert_eq!(noop.revision, before.revision);

        // Stale expectedRevision -> Conflict, checked before target/bounds.
        let err = rig
            .handle
            .remove_queue_item(id_b.as_str(), initial_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(err.message, "queue revision mismatch");

        let err = rig
            .handle
            .move_queue_item(id_b.as_str(), 99, initial_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(err.message, "queue revision mismatch");

        // Invalid command-boundary values map to ApiError::Validation.
        let err = rig.handle.remove_queue_item(id_b.as_str(), -1).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "expectedRevision must be >= 0");

        let err = rig
            .handle
            .remove_queue_item("   ", current_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queueItemId must not be empty");

        let err = rig
            .handle
            .move_queue_item(id_b.as_str(), -1, current_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queue index is out of range");

        let too_large = i64::from(u32::MAX) + 1;
        let err = rig
            .handle
            .move_queue_item(id_b.as_str(), too_large, current_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queue index is out of range");

        // QueueModel-level target/bounds checks.
        let err = rig
            .handle
            .move_queue_item(id_b.as_str(), 3, current_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queue index is out of range");

        let err = rig
            .handle
            .remove_queue_item("qi-does-not-exist", current_rev)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(err.message, "queue item not found");

        // None of the failures moved the queue or touched the engine.
        let after = rig.handle.get_queue().unwrap();
        assert_eq!(after, before);
        assert_eq!(rig.engine.snapshot(), before_playback);
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            before_mutations
        );
        assert_eq!(rig.sink.snapshot(), before_events);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_duplicate_track_ids_use_queue_item_ids() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "a", "b"]), None, Some(0), true)
            .unwrap();
        let queue = rig.handle.get_queue().unwrap();
        assert_eq!(
            queue.items[0].id, queue.items[1].id,
            "two entries share the same track id"
        );
        assert_ne!(
            queue.item_ids[0], queue.item_ids[1],
            "duplicate tracks get distinct QueueItemIds"
        );
        let id_first_a = queue.item_ids[0].clone();
        let id_second_a = queue.item_ids[1].clone();
        let rev = queue.revision as i64;
        let before_playback = rig.engine.snapshot();
        let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);

        // Move the second "a" (not the current entry) by its QueueItemId.
        let moved = rig
            .handle
            .move_queue_item(id_second_a.as_str(), 2, rev)
            .unwrap();
        assert_eq!(
            moved
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b", "a"]
        );
        assert_eq!(
            moved.item_ids,
            vec![
                id_first_a.clone(),
                queue.item_ids[2].clone(),
                id_second_a.clone()
            ]
        );
        assert_eq!(moved.current_index, Some(0));
        assert_eq!(moved.item_ids[0], id_first_a);

        // Current is still the first "a": deleting it is rejected by D1.
        let rev2 = moved.revision as i64;
        let err = rig
            .handle
            .remove_queue_item(id_first_a.as_str(), rev2)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(
            err.message,
            "cannot remove the currently playing queue item"
        );

        // The second "a" is non-current (at index 2) and removable.
        let removed = rig
            .handle
            .remove_queue_item(id_second_a.as_str(), rev2)
            .unwrap();
        assert_eq!(
            removed
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "b"]
        );
        assert_eq!(removed.current_index, Some(0));
        assert_eq!(
            removed.item_ids,
            vec![id_first_a, queue.item_ids[2].clone()]
        );

        assert_eq!(rig.engine.snapshot(), before_playback);
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            before_mutations
        );
        rig.shutdown();
    }

    #[test]
    fn queue_edit_position_tick_does_not_bump_queue_revision() {
        let rig = start_rig(&["a", "b"]);
        rig.handle
            .set_queue(&ids(&["a", "b"]), None, Some(0), true)
            .unwrap();
        let before_queue = rig.handle.get_queue().unwrap();
        let playback = rig.engine.snapshot();

        rig.engine.push_event(AudioEvent {
            meta: AudioEventMeta {
                epoch: playback.epoch,
                revision: playback.revision,
                request_id: playback.request_id,
            },
            kind: AudioEventKind::PositionTick {
                position_ms: 250,
                at_unix_ms: 12_345,
                track_id: Some("a".into()),
                duration_ms: Some(1000),
            },
        });
        let state = rig.handle.get_state().unwrap();
        assert_eq!(
            state.queue.revision, before_queue.revision,
            "pure position update must not bump queue revision"
        );
        assert_eq!(
            rig.handle.get_queue().unwrap().revision,
            before_queue.revision
        );
        assert_eq!(
            rig.sink.events_named("player:progress").len(),
            1,
            "position tick still reached the progress channel"
        );
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            1,
            "only the initial set_queue load mutated the engine"
        );

        rig.shutdown();
    }

    #[test]
    fn queue_edit_track_ended_drains_before_edit_and_stale_revision_conflicts() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();
        let before = rig.handle.get_queue().unwrap();
        let current_a = before.item_ids[0].clone();

        // TrackEnded is queued before the edit command. `run()` drains engine
        // events (auto-advance to "b", revision +1) before handling the edit,
        // so the user's old expectedRevision conflicts instead of double-
        // advancing or deleting the wrong entry.
        rig.engine.push_event(track_ended(1, 1, Some(1), "a"));
        let err = rig
            .handle
            .remove_queue_item(current_a.as_str(), before.revision as i64)
            .unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Conflict);
        assert_eq!(err.message, "queue revision mismatch");

        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("b"));
        assert_eq!(state.queue.current_index, Some(1));
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "exactly initial load + one auto-advance"
        );
        assert_eq!(
            rig.sink.events_named("player:track-ended").len(),
            1,
            "ended announced exactly once"
        );
        let after = rig.handle.get_queue().unwrap();
        assert_eq!(after.items.len(), 3);
        assert_eq!(after.item_ids, before.item_ids);
        assert_eq!(after.current_index, Some(1));
        assert_eq!(
            after.revision,
            before.revision + 1,
            "only the auto-advance bumped the queue revision"
        );

        rig.shutdown();
    }

    #[test]
    fn queue_edit_track_ended_after_move_follows_edited_order() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(0), true)
            .unwrap();
        let before = rig.handle.get_queue().unwrap();
        let id_b = before.item_ids[1].clone();
        let moved = rig
            .handle
            .move_queue_item(id_b.as_str(), 2, before.revision as i64)
            .unwrap();
        assert_eq!(moved.current_index, Some(0));
        assert_eq!(
            moved
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "c", "b"]
        );
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 1);
        let mut playback = rig.engine.snapshot();

        rig.engine.push_event(track_ended(
            playback.epoch,
            playback.revision,
            playback.request_id,
            "a",
        ));
        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|state| state.playback.track_id.as_deref() == Some("c"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "TrackEnded must advance to the item that now follows the current one"
        );
        playback = rig.engine.snapshot();
        assert_eq!(playback.track_id.as_deref(), Some("c"));
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.queue.current_index, Some(1));
        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_repeat_modes_and_shuffle_flags_survive_edits() {
        let rig = start_rig(&["a", "b", "c"]);
        rig.handle
            .set_queue(&ids(&["a", "b", "c"]), None, Some(1), true)
            .unwrap(); // current b
        rig.handle.set_repeat(RepeatMode::One).unwrap();
        rig.handle.set_shuffle(true).unwrap();
        let before = rig.handle.get_queue().unwrap();
        assert_eq!(before.repeat, RepeatMode::One);
        assert!(before.shuffle);
        let current_id = before.item_ids[1].clone(); // b
        let id_a = before.item_ids[0].clone();
        let id_c = before.item_ids[2].clone();
        let before_playback = rig.engine.snapshot();
        let before_events = rig.sink.snapshot();
        let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);

        // Shuffle-on move of a non-current item: no engine side effects.
        let moved = rig
            .handle
            .move_queue_item(id_c.as_str(), 0, before.revision as i64)
            .unwrap();
        assert_eq!(moved.repeat, RepeatMode::One);
        assert!(moved.shuffle);
        assert_eq!(moved.items[moved.current_index.unwrap() as usize].id, "b");
        assert_eq!(moved.item_ids[2], current_id); // b moved from 1 to 2
        assert_eq!(rig.engine.snapshot(), before_playback);
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            before_mutations
        );
        assert_eq!(rig.sink.snapshot(), before_events);

        // Remove a non-current item after the shuffle move.
        let rev2 = moved.revision as i64;
        let removed = rig.handle.remove_queue_item(id_a.as_str(), rev2).unwrap();
        assert_eq!(removed.repeat, RepeatMode::One);
        assert!(removed.shuffle);
        assert_eq!(
            removed
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["c", "b"]
        );
        assert_eq!(removed.current_index, Some(1));
        assert_eq!(removed.item_ids, vec![id_c, current_id.clone()]);
        assert_eq!(rig.engine.snapshot(), before_playback);

        // RepeatOne still means "next/previous stay on the current entry".
        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("b"));
        assert_eq!(next.queue.current_index, Some(1));
        assert_eq!(next.queue.repeat, RepeatMode::One);
        assert!(next.queue.shuffle);
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            2,
            "initial set_queue load + RepeatOne next() load of the same item"
        );

        rig.shutdown();
    }

    #[test]
    fn queue_snapshots_always_include_aligned_item_ids() {
        let rig = start_rig(&["a", "b"]);
        let view = rig
            .handle
            .set_queue(&ids(&["a", "a", "b"]), None, Some(0), true)
            .unwrap();
        assert_queue_item_ids_aligned(&view.queue);
        assert_eq!(view.queue.items.len(), 3);
        assert_eq!(view.queue.item_ids.len(), 3);
        assert_eq!(view.queue.items[0].id, view.queue.items[1].id);
        assert_ne!(view.queue.item_ids[0], view.queue.item_ids[1]);
        let initial_ids = view.queue.item_ids.clone();

        let queue = rig.handle.get_queue().unwrap();
        assert_queue_item_ids_aligned(&queue);
        assert_eq!(queue.item_ids, initial_ids);

        let state = rig.handle.get_state().unwrap();
        assert_queue_item_ids_aligned(&state.queue);
        assert_eq!(state.queue.item_ids, initial_ids);

        let repeat = rig.handle.set_repeat(RepeatMode::All).unwrap();
        assert_queue_item_ids_aligned(&repeat);
        assert_eq!(repeat.item_ids, initial_ids);

        let shuffle = rig.handle.set_shuffle(true).unwrap();
        assert_queue_item_ids_aligned(&shuffle);
        assert_eq!(shuffle.item_ids, initial_ids);

        let next = rig.handle.next().unwrap();
        assert_queue_item_ids_aligned(&next.queue);
        assert_eq!(next.queue.item_ids, initial_ids);

        let previous = rig.handle.previous().unwrap();
        assert_queue_item_ids_aligned(&previous.queue);
        assert_eq!(previous.queue.item_ids, initial_ids);

        rig.handle.load("a", 0, true).unwrap();
        let after_load = rig.handle.get_state().unwrap();
        assert_queue_item_ids_aligned(&after_load.queue);
        assert_eq!(after_load.queue.item_ids, initial_ids);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_shuffle_remove_then_next_follows_shuffled_order() {
        let rig = start_rig(&["a", "b", "c", "d", "e"]);
        let view = rig
            .handle
            .set_queue(&ids(&["a", "b", "c", "d", "e"]), None, Some(0), true)
            .unwrap();
        assert_queue_item_ids_aligned(&view.queue);
        rig.handle.set_shuffle(true).unwrap();
        let ordered = rig
            .handle
            .set_shuffle_order_for_test(vec![0, 3, 1, 4, 2])
            .unwrap();
        assert_queue_item_ids_aligned(&ordered);
        let id_b = ordered.item_ids[1].clone();
        let before_loads = rig.engine.load_count.load(Ordering::Relaxed);

        let removed = rig
            .handle
            .remove_queue_item(id_b.as_str(), ordered.revision as i64)
            .unwrap();
        assert_queue_item_ids_aligned(&removed);
        assert_eq!(
            removed
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "c", "d", "e"]
        );
        assert_eq!(removed.current_index, Some(0));

        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("d"));
        assert_eq!(next.queue.current_index, Some(2));
        assert_eq!(
            rig.engine.load_count.load(Ordering::Relaxed),
            before_loads + 1
        );
        assert_queue_item_ids_aligned(&next.queue);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_shuffle_move_then_next_loads_selected_next() {
        let rig = start_rig(&["a", "b", "c", "d", "e"]);
        let view = rig
            .handle
            .set_queue(&ids(&["a", "b", "c", "d", "e"]), None, Some(0), true)
            .unwrap();
        let id_e = view.queue.item_ids[4].clone();
        rig.handle.set_shuffle(true).unwrap();
        let ordered = rig
            .handle
            .set_shuffle_order_for_test(vec![0, 3, 1, 4, 2])
            .unwrap();
        assert_queue_item_ids_aligned(&ordered);
        let moved = rig
            .handle
            .move_queue_item(id_e.as_str(), 1, ordered.revision as i64)
            .unwrap();
        assert_queue_item_ids_aligned(&moved);
        assert_eq!(
            moved
                .items
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["a", "e", "b", "c", "d"]
        );
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 1);

        let next = rig.handle.next().unwrap();
        assert_eq!(next.playback.track_id.as_deref(), Some("e"));
        assert_eq!(next.queue.current_index, Some(1));
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);
        assert_queue_item_ids_aligned(&next.queue);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_shuffle_move_then_track_ended_loads_selected_next() {
        let rig = start_rig(&["a", "b", "c", "d", "e"]);
        let view = rig
            .handle
            .set_queue(&ids(&["a", "b", "c", "d", "e"]), None, Some(0), true)
            .unwrap();
        let id_e = view.queue.item_ids[4].clone();
        rig.handle.set_shuffle(true).unwrap();
        let ordered = rig
            .handle
            .set_shuffle_order_for_test(vec![0, 3, 1, 4, 2])
            .unwrap();
        rig.handle
            .move_queue_item(id_e.as_str(), 1, ordered.revision as i64)
            .unwrap();

        let playback = rig.engine.snapshot();
        rig.engine.push_event(track_ended(
            playback.epoch,
            playback.revision,
            playback.request_id,
            "a",
        ));
        assert!(
            wait_until(
                || rig
                    .handle
                    .get_state()
                    .map(|state| state.playback.track_id.as_deref() == Some("e"))
                    .unwrap_or(false),
                Duration::from_secs(2)
            ),
            "shuffle-moved next item must play when the current track ends"
        );
        let state = rig.handle.get_state().unwrap();
        assert_eq!(state.playback.track_id.as_deref(), Some("e"));
        assert_eq!(state.queue.current_index, Some(1));
        assert_queue_item_ids_aligned(&state.queue);
        assert_eq!(rig.engine.load_count.load(Ordering::Relaxed), 2);
        assert_eq!(rig.sink.events_named("player:track-ended").len(), 1);

        rig.shutdown();
    }

    #[test]
    fn queue_edit_empty_and_single_item_boundaries() {
        let rig = start_rig(&[]);
        let empty = rig.handle.get_queue().unwrap();
        assert_queue_item_ids_aligned(&empty);
        assert!(empty.items.is_empty());
        assert_eq!(empty.revision, 0);

        let err = rig.handle.move_queue_item("qi-1", 0, 0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(err.message, "queue item not found");
        let err = rig.handle.remove_queue_item("qi-1", 0).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::NotFound);
        assert_eq!(err.message, "queue item not found");
        assert_eq!(rig.handle.get_queue().unwrap(), empty);
        rig.shutdown();

        let rig = start_rig(&["a"]);
        let view = rig
            .handle
            .set_queue(&ids(&["a"]), None, Some(0), true)
            .unwrap();
        let id = view.queue.item_ids[0].clone();
        let rev = view.queue.revision as i64;
        let before_playback = rig.engine.snapshot();
        let before_events = rig.sink.snapshot();
        let before_mutations = rig.engine.mutation_count.load(Ordering::Relaxed);

        let noop = rig.handle.move_queue_item(id.as_str(), 0, rev).unwrap();
        assert_eq!(noop, view.queue);
        assert_eq!(rig.handle.get_queue().unwrap(), view.queue);

        let err = rig.handle.move_queue_item(id.as_str(), 1, rev).unwrap_err();
        assert_eq!(err.code, ApiErrorCode::Validation);
        assert_eq!(err.message, "queue index is out of range");
        assert_eq!(rig.engine.snapshot(), before_playback);
        assert_eq!(
            rig.engine.mutation_count.load(Ordering::Relaxed),
            before_mutations
        );
        assert_eq!(rig.sink.snapshot(), before_events);

        rig.shutdown();
    }

    struct FakeOnlineResolver;

    impl OnlineResolver for FakeOnlineResolver {
        fn handles(&self, track_id: &str) -> bool {
            track_id.starts_with("online:test:")
        }
        fn resolve_summary(&self, track_id: &str) -> ApiResult<TrackSummary> {
            Ok(TrackSummary {
                id: track_id.to_string(),
                provider_id: Some("test".into()),
                title: "Online Song".into(),
                artist_display: "Online Artist".into(),
                artists: vec!["Online Artist".into()],
                album_id: None,
                album_title: None,
                track_no: None,
                disc_no: None,
                duration_ms: Some(1000),
                year: None,
                format: Some("mp3".into()),
                cover_key: None,
                availability: TrackAvailability::Playable,
                availability_reason: None,
                is_local: false,
            })
        }
        fn resolve_track(&self, track_id: &str) -> ApiResult<(TrackSummary, PathBuf)> {
            Ok((
                self.resolve_summary(track_id)?,
                PathBuf::from("C:/cache/online.mp3"),
            ))
        }
    }

    #[test]
    fn online_track_ids_resolve_through_online_resolver() {
        let db = test_db_with_tracks(&["a"]);
        let (events_tx, events_rx) = bounded::<AudioEvent>(256);
        let engine = FakeEngine::new(events_tx, None);
        let sink = Arc::new(RecordingSink::default());
        let engine_ctrl: Arc<dyn EngineControl> = engine.clone();
        let sink_ctrl: Arc<dyn EventSink> = sink.clone();
        let service = PlayerService::start_inner(
            engine_ctrl,
            events_rx,
            None,
            db,
            sink_ctrl,
            Some(Arc::new(FakeOnlineResolver)),
        )
        .unwrap();
        let handle = service.handle();

        let view = handle
            .set_queue(&["online:test:42".to_string()], None, Some(0), false)
            .unwrap();
        assert_eq!(view.queue.items.len(), 1);
        assert_eq!(view.queue.items[0].id, "online:test:42");
        assert!(!view.queue.items[0].is_local);
        assert_eq!(view.playback.track_id.as_deref(), Some("online:test:42"));

        // Mixed local + online queue keeps both kinds of ids.
        let view = handle
            .set_queue(
                &["a".to_string(), "online:test:43".to_string()],
                None,
                Some(1),
                false,
            )
            .unwrap();
        assert_eq!(view.queue.items.len(), 2);
        assert_eq!(view.playback.track_id.as_deref(), Some("online:test:43"));

        let loaded = handle.load("online:test:44", 0, false).unwrap();
        assert_eq!(loaded.track_id.as_deref(), Some("online:test:44"));

        service.shutdown();
    }
}
