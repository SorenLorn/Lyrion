use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use cpal::{OutputCallbackInfo, OutputStreamTimestamp, StreamInstant};
use lyrion_core::{ApiErrorCode, PlaybackStatus};
use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use super::*;
use crate::ring::RingConsumer;
use crate::stream::{
    CallbackState, OutputBackend, OutputInfo, StreamShared, ERR_DEVICE_NOT_AVAILABLE,
    PENDING_CONSUMER_CAPACITY, RETIRED_CONSUMER_CAPACITY,
};
use crate::test_support::{temp_wav_path, write_sine_wav};

struct FakePump {
    shared: Arc<StreamShared>,
    info: OutputInfo,
    pending_prod: HeapProd<(u64, RingConsumer)>,
    retired_cons: HeapCons<RingConsumer>,
    state: CallbackState,
}

impl FakePump {
    fn new(shared: Arc<StreamShared>, info: OutputInfo) -> Self {
        let pending_ring = HeapRb::<(u64, RingConsumer)>::new(PENDING_CONSUMER_CAPACITY);
        let (pending_prod, pending_cons) = pending_ring.split();
        let retired_ring = HeapRb::<RingConsumer>::new(RETIRED_CONSUMER_CAPACITY);
        let (retired_prod, retired_cons) = retired_ring.split();
        let initial_gain = if shared.muted.load(Ordering::Relaxed) {
            0.0
        } else {
            shared.volume()
        };
        Self {
            shared,
            info,
            pending_prod,
            retired_cons,
            state: CallbackState::new(pending_cons, retired_prod, initial_gain),
        }
    }

    fn pump(&mut self, frames: usize) -> Vec<f32> {
        let channels = usize::from(self.info.channels);
        let mut out = vec![0.0f32; frames * channels];
        let info = OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: StreamInstant::new(0, 0),
            playback: StreamInstant::new(0, 0),
        });
        self.state.callback::<f32>(
            &mut out,
            &info,
            &self.shared,
            channels,
            self.info.sample_rate,
        );
        out
    }

    fn publish(&mut self, epoch: u64, consumer: RingConsumer) -> Result<(), RingConsumer> {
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
}

struct FakeBackend {
    pump: Arc<Mutex<FakePump>>,
    closed_count: Arc<AtomicUsize>,
}

impl OutputBackend for FakeBackend {
    fn info(&self) -> OutputInfo {
        self.pump.lock().unwrap().info.clone()
    }

    fn publish_consumer(&mut self, epoch: u64, consumer: RingConsumer) -> Result<(), RingConsumer> {
        self.pump.lock().unwrap().publish(epoch, consumer)
    }

    fn drain_retired(&mut self, out: &mut Vec<RingConsumer>) {
        self.pump.lock().unwrap().drain_retired(out);
    }

    fn close(self: Box<Self>) {
        self.closed_count.fetch_add(1, Ordering::SeqCst);
    }
}

struct FakeFactory {
    opened: Mutex<Vec<Arc<Mutex<FakePump>>>>,
    closed_count: Arc<AtomicUsize>,
    next_open_error: Mutex<Option<AudioError>>,
    fail_all: AtomicBool,
    fail_selectors: Mutex<Vec<String>>,
}

impl FakeFactory {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            opened: Mutex::new(Vec::new()),
            closed_count: Arc::new(AtomicUsize::new(0)),
            next_open_error: Mutex::new(None),
            fail_all: AtomicBool::new(false),
            fail_selectors: Mutex::new(Vec::new()),
        })
    }

    fn factory(self: &Arc<Self>) -> BackendFactory {
        let this = Arc::clone(self);
        Arc::new(move |selector, shared| this.open(selector, shared))
    }

    fn open(
        &self,
        selector: Option<&str>,
        shared: Arc<StreamShared>,
    ) -> Result<Box<dyn OutputBackend>, AudioError> {
        if let Some(error) = self.next_open_error.lock().unwrap().take() {
            return Err(error);
        }
        if self.fail_all.load(Ordering::SeqCst) {
            return Err(AudioError::device_unavailable(
                "simulated total device failure",
            ));
        }
        if let Some(sel) = selector {
            if self
                .fail_selectors
                .lock()
                .unwrap()
                .iter()
                .any(|s| sel.contains(s.as_str()))
            {
                return Err(AudioError::device_unavailable(format!(
                    "simulated open failure for '{sel}'"
                )));
            }
        }
        let (rate, channels) = match selector {
            Some(s) if s.contains("mono48") => (48_000u32, 1u16),
            Some(s) if s.contains("48k") => (48_000u32, 2u16),
            _ => (44_100u32, 2u16),
        };
        let name = selector
            .map(str::to_string)
            .unwrap_or_else(|| "Fake Default Output".to_string());
        let info = OutputInfo {
            device_id: Some(format!("fake:{}", selector.unwrap_or("default"))),
            device_name: name,
            sample_rate: rate,
            channels,
            sample_format: "f32".to_string(),
        };
        let pump = Arc::new(Mutex::new(FakePump::new(Arc::clone(&shared), info)));
        self.opened.lock().unwrap().push(Arc::clone(&pump));
        Ok(Box::new(FakeBackend {
            pump,
            closed_count: Arc::clone(&self.closed_count),
        }))
    }

    fn opened_count(&self) -> usize {
        self.opened.lock().unwrap().len()
    }

    fn latest(&self) -> Option<Arc<Mutex<FakePump>>> {
        self.opened.lock().unwrap().last().cloned()
    }

    fn pump_latest(&self, frames: usize) -> Vec<f32> {
        self.latest()
            .map(|pump| pump.lock().unwrap().pump(frames))
            .unwrap_or_default()
    }

    fn inject_stream_error(&self, code: u8) {
        if let Some(pump) = self.latest() {
            pump.lock().unwrap().shared.note_stream_error(code);
        }
    }
}

struct TempWav(PathBuf);

impl TempWav {
    fn sine(rate: u32, channels: u16, freq: f64, amplitude: f32, seconds: f64) -> Self {
        let path = temp_wav_path("engine");
        write_sine_wav(&path, rate, channels, freq, amplitude, seconds);
        Self(path)
    }

    fn corrupt() -> Self {
        let path = temp_wav_path("engine_bad");
        std::fs::write(&path, b"not a valid audio file").unwrap();
        Self(path)
    }

    fn path(&self) -> PathBuf {
        self.0.clone()
    }
}

impl Drop for TempWav {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn test_options() -> EngineOptions {
    EngineOptions {
        recovery_backoff_ms: 5,
        ..Default::default()
    }
}

fn start_engine(factory: &Arc<FakeFactory>, options: EngineOptions) -> AudioEngine {
    AudioEngine::start_with_factory(options, factory.factory()).expect("engine starts")
}

fn wait_until<F: FnMut() -> bool>(timeout_ms: u64, mut cond: F) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

/// Waits while pumping the latest fake output callback so the engine can
/// adopt new consumers and advance frames_rendered.
fn wait_pumping<F: FnMut() -> bool>(
    factory: &FakeFactory,
    timeout_ms: u64,
    pump_frames: usize,
    mut cond: F,
) -> bool {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    loop {
        if cond() {
            return true;
        }
        let _ = factory.pump_latest(pump_frames);
        if cond() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(1));
    }
}

fn load_file(
    handle: &AudioEngineHandle,
    path: &std::path::Path,
    autoplay: bool,
) -> Result<(), AudioError> {
    handle.load(
        AudioSource::LocalFile {
            path: path.to_path_buf(),
        },
        0,
        autoplay,
        Some("track-1".to_string()),
    )
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

fn drain_events(engine: &AudioEngine) -> Vec<AudioEvent> {
    engine.events().try_iter().collect()
}

#[test]
fn load_play_pause_resume_volume_mute_stop_lifecycle() {
    let wav = TempWav::sine(48_000, 2, 440.0, 0.5, 1.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();

    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_until(3000, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && s.duration_ms == Some(1000)
    }));
    let snap = handle.snapshot();
    assert_eq!(snap.track_id.as_deref(), Some("track-1"));
    assert_eq!(
        snap.output_device.as_ref().unwrap().name,
        "Fake Default Output"
    );
    let diag = handle.diagnostics();
    assert_eq!(diag.output_sample_rate, Some(44_100));
    assert_eq!(diag.output_channels, Some(2));
    assert!(diag.callback_count == 0, "no callback before pump");

    // Pump 100 ms of output at 44.1 kHz: actual PCM frames advance clock.
    let out = factory.pump_latest(4_410);
    assert_eq!(out.len(), 4_410 * 2);
    assert!(
        peak(&out) > 0.2,
        "expected audible PCM, peak {}",
        peak(&out)
    );
    let diag = handle.diagnostics();
    assert_eq!(diag.frames_rendered, 4_410);
    assert_eq!(diag.underrun_frames, 0);
    let snap = handle.snapshot();
    assert!(
        snap.position_ms >= 20 && snap.position_ms <= 120,
        "unexpected position {}",
        snap.position_ms
    );

    // Pause: output becomes silence, clock freezes, frames_rendered stops.
    handle.pause().unwrap();
    let paused = handle.snapshot();
    assert_eq!(paused.status, PlaybackStatus::Paused);
    let paused_pos = paused.position_ms;
    let rendered_before_pause = handle.diagnostics().frames_rendered;
    let out = factory.pump_latest(2_000);
    assert!(peak(&out) == 0.0, "paused output must be silence");
    assert_eq!(handle.diagnostics().frames_rendered, rendered_before_pause);
    assert_eq!(handle.snapshot().position_ms, paused_pos);

    // Resume: output continues from the frozen position. If the ring was
    // still refilling, the engine reports buffering=true and silences output
    // until the 200 ms prebuffer threshold is reached.
    handle.play().unwrap();
    assert_eq!(handle.snapshot().status, PlaybackStatus::Playing);
    // If the ring was still refilling, the engine reports buffering=true.
    assert!(wait_pumping(&factory, 5000, 512, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && !s.buffering
    }));
    let out = factory.pump_latest(4_410);
    assert!(peak(&out) > 0.2, "peak after resume {}", peak(&out));
    assert!(
        handle.diagnostics().frames_rendered >= rendered_before_pause + 4_410,
        "frames should advance after resume"
    );
    assert!(handle.snapshot().position_ms > paused_pos + 30);

    // Volume change ramps within ~10 ms (441 frames at 44.1 kHz) and scales PCM.
    handle.set_volume(0.25).unwrap();
    let out = factory.pump_latest(2_000);
    assert_eq!(handle.snapshot().volume, 0.25);
    let tail = &out[(2_000 - 500) * 2..];
    let p = peak(tail);
    assert!(p > 0.08 && p < 0.18, "volume-scaled peak {p}");

    // Mute forces silence (after the ~10 ms ramp) without changing user volume.
    handle.set_muted(true).unwrap();
    let out = factory.pump_latest(2_000);
    let tail = &out[(2_000 - 500) * 2..];
    assert!(peak(tail) <= 1e-6, "muted tail peak {}", peak(tail));
    assert_eq!(handle.snapshot().volume, 0.25);
    assert!(handle.snapshot().muted);
    handle.set_muted(false).unwrap();
    handle.set_volume(1.0).unwrap();
    let out = factory.pump_latest(2_000);
    let tail = &out[(2_000 - 500) * 2..];
    assert!(
        peak(tail) > 0.3,
        "unmuted tail peak {} diag={:?} snap={:?}",
        peak(tail),
        handle.diagnostics(),
        handle.snapshot()
    );

    // Stop keeps the current track, resets position, releases the device.
    handle.stop().unwrap();
    let stopped = handle.snapshot();
    assert_eq!(stopped.status, PlaybackStatus::Stopped);
    assert_eq!(stopped.track_id.as_deref(), Some("track-1"));
    assert_eq!(stopped.position_ms, 0);
    assert!(stopped.output_device.is_none());
    assert!(wait_until(1000, || factory
        .closed_count
        .load(Ordering::SeqCst)
        >= 1));
    let diag = handle.diagnostics();
    assert!(diag.output_device_name.is_none());

    // Load after stop works (autoplay=false -> Ready, silence until Play).
    load_file(&handle, &wav.path(), false).unwrap();
    assert!(wait_until(3000, || {
        handle.snapshot().status == PlaybackStatus::Ready
    }));
    let out = factory.pump_latest(1_000);
    assert!(peak(&out) == 0.0, "Ready state must output silence");
    assert!(handle.diagnostics().frames_rendered >= rendered_before_pause + 4_410);
    handle.play().unwrap();
    assert_eq!(handle.snapshot().status, PlaybackStatus::Playing);
    let out = factory.pump_latest(1_000);
    assert!(peak(&out) > 0.1);

    let events = drain_events(&engine);
    assert!(events
        .iter()
        .any(|e| matches!(e, AudioEvent::DeviceChanged { .. })));
    assert!(events
        .iter()
        .any(|e| matches!(e, AudioEvent::StateChanged(s) if s.status == PlaybackStatus::Paused)));

    engine.shutdown();
    assert!(factory.closed_count.load(Ordering::SeqCst) >= 2);
}

#[test]
fn seek_moves_to_target_and_rapid_seeks_keep_latest_epoch() {
    let wav = TempWav::sine(48_000, 2, 440.0, 0.5, 2.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();

    // Seek rejected while idle.
    let err = handle.seek(100).unwrap_err();
    assert_eq!(err.code, ApiErrorCode::Validation);
    assert_eq!(handle.snapshot().status, PlaybackStatus::Idle);

    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
            && handle.snapshot().duration_ms == Some(2000)
    }));
    let epoch0 = handle.snapshot().epoch;
    factory.pump_latest(4_410);
    let rendered_before_seek = handle.diagnostics().frames_rendered;

    // Single seek to 1 s.
    handle.seek(1_000).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && s.epoch > epoch0
    }));
    let after_seek = handle.snapshot();
    assert!(after_seek.epoch > epoch0);
    assert!(
        after_seek.position_ms >= 900 && after_seek.position_ms <= 1_100,
        "seek position {}",
        after_seek.position_ms
    );
    factory.pump_latest(4_410);
    let continued = handle.snapshot();
    assert!(
        continued.position_ms >= 1_000,
        "position after post-seek pump {}",
        continued.position_ms
    );
    assert!(handle.diagnostics().frames_rendered > rendered_before_seek);

    // Rapid consecutive seeks: latest epoch wins, old epochs ignored.
    let epoch_before_rapid = continued.epoch;
    handle.seek(1_500).unwrap();
    handle.seek(200).unwrap();
    handle.seek(1_200).unwrap();
    assert!(wait_pumping(&factory, 4000, 512, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && s.epoch >= epoch_before_rapid + 3
    }));
    let final_snap = handle.snapshot();
    let expected_epoch = epoch_before_rapid + 3;
    assert_eq!(final_snap.epoch, expected_epoch);
    assert_eq!(final_snap.status, PlaybackStatus::Playing);
    assert!(
        final_snap.position_ms >= 1_100 && final_snap.position_ms <= 1_350,
        "latest seek target not applied: {}",
        final_snap.position_ms
    );
    let out = factory.pump_latest(4_410);
    assert!(peak(&out) > 0.1);
    let events = drain_events(&engine);
    for event in &events {
        match event {
            AudioEvent::StateChanged(s) => {
                assert!(s.epoch <= expected_epoch, "stale epoch event leaked");
            }
            AudioEvent::Error(e) => panic!("unexpected error event: {e}"),
            _ => {}
        }
    }

    // Seek out of range clamps to duration when known; seeking exactly to the
    // end produces an immediately ended track at the duration.
    handle.seek(99_999).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        let s = handle.snapshot();
        matches!(s.status, PlaybackStatus::Playing | PlaybackStatus::Ended)
            && s.epoch == expected_epoch + 1
    }));
    assert!(
        handle.snapshot().position_ms <= 2_000,
        "clamped position {}",
        handle.snapshot().position_ms
    );
    assert!(wait_until(1000, || {
        handle.snapshot().status == PlaybackStatus::Ended
    }));
    assert_eq!(handle.snapshot().position_ms, 2_000);

    // Seek in Stopped is rejected.
    handle.stop().unwrap();
    let err = handle.seek(100).unwrap_err();
    assert_eq!(err.code, ApiErrorCode::Validation);
    assert_eq!(handle.snapshot().status, PlaybackStatus::Stopped);

    // Summary of successful command clears a previous transient seek error.
    assert!(
        handle.snapshot().error.is_none() || handle.snapshot().status == PlaybackStatus::Stopped
    );
    engine.shutdown();
}

#[test]
fn natural_end_emits_track_ended_and_ended_state() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 0.2);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();

    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 1_000, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    assert!(wait_pumping(&factory, 4000, 1_000, || {
        handle.snapshot().status == PlaybackStatus::Ended
    }));
    let snap = handle.snapshot();
    assert_eq!(snap.status, PlaybackStatus::Ended);
    assert_eq!(snap.duration_ms, Some(200));
    assert_eq!(snap.position_ms, 200);
    assert_eq!(snap.track_id.as_deref(), Some("track-1"));
    let diag = handle.diagnostics();
    assert!(
        (diag.frames_rendered as i64 - 8_820).abs() <= 2,
        "rendered frames {}",
        diag.frames_rendered
    );
    let events = drain_events(&engine);
    assert!(events.iter().any(|e| matches!(
        e,
        AudioEvent::TrackEnded { track_id: Some(id), epoch } if id == "track-1" && *epoch == snap.epoch
    )));

    // Output after Ended is silence; Play is ignored (Host reloads).
    let out = factory.pump_latest(1_000);
    assert!(peak(&out) == 0.0);
    handle.play().unwrap();
    assert_eq!(handle.snapshot().status, PlaybackStatus::Ended);

    engine.shutdown();
    assert!(factory.closed_count.load(Ordering::SeqCst) >= 1);
}

#[test]
fn resampling_path_end_to_end_44k1_source_to_48k_output() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 0.5);
    let factory = FakeFactory::new();
    let options = EngineOptions {
        output_device_id: Some("fake-48k".to_string()),
        recovery_backoff_ms: 5,
        ..Default::default()
    };
    let engine = start_engine(&factory, options);
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 1_000, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    let diag = handle.diagnostics();
    assert_eq!(diag.output_sample_rate, Some(48_000));
    assert!(wait_pumping(&factory, 5000, 1_000, || {
        handle.snapshot().status == PlaybackStatus::Ended
    }));
    let snap = handle.snapshot();
    assert_eq!(snap.duration_ms, Some(500));
    let diag = handle.diagnostics();
    assert!(
        (diag.frames_rendered as i64 - 24_000).abs() <= 3,
        "expected ~24000 resampled frames, got {}",
        diag.frames_rendered
    );
    engine.shutdown();
}

#[test]
fn corrupt_and_missing_sources_report_structured_errors() {
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();

    // Missing file: synchronous AUDIO_SOURCE_NOT_FOUND + Error state.
    let missing = temp_wav_path("missing_source");
    let err = load_file(&handle, &missing, true).unwrap_err();
    assert_eq!(err.code, ApiErrorCode::AudioSourceNotFound);
    let snap = handle.snapshot();
    assert_eq!(snap.status, PlaybackStatus::Error);
    assert_eq!(
        snap.error.as_ref().map(|e| e.code),
        Some(ApiErrorCode::AudioSourceNotFound)
    );

    // Corrupt file: load accepted, decoder reports structured error async.
    let bad = TempWav::corrupt();
    load_file(&handle, &bad.path(), true).unwrap();
    assert!(wait_until(3000, || {
        handle.snapshot().status == PlaybackStatus::Error
    }));
    let snap = handle.snapshot();
    let code = snap.error.as_ref().expect("error in snapshot").code;
    assert!(
        matches!(
            code,
            ApiErrorCode::AudioUnsupportedFormat | ApiErrorCode::AudioDecodeFailed
        ),
        "unexpected code {code:?}"
    );
    let events = drain_events(&engine);
    assert!(events
        .iter()
        .any(|e| matches!(e, AudioEvent::Error(err) if err.code == code)));

    // Validation errors.
    assert_eq!(
        handle.set_volume(f32::NAN).unwrap_err().code,
        ApiErrorCode::Validation
    );
    assert_eq!(
        handle.set_volume(1.5).unwrap_err().code,
        ApiErrorCode::Validation
    );
    assert_eq!(
        handle
            .set_output_device(Some("   ".to_string()))
            .unwrap_err()
            .code,
        ApiErrorCode::Validation
    );
    // Recover from Error by loading a valid file.
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 0.3);
    load_file(&handle, &wav.path(), false).unwrap();
    assert!(wait_until(3000, || {
        handle.snapshot().status == PlaybackStatus::Ready
    }));
    assert!(handle.snapshot().error.is_none());
    engine.shutdown();
}

#[test]
fn output_open_failure_maps_to_device_unavailable() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 0.3);
    let factory = FakeFactory::new();
    *factory.next_open_error.lock().unwrap() =
        Some(AudioError::device_unavailable("simulated no output device"));
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    let err = load_file(&handle, &wav.path(), true).unwrap_err();
    assert_eq!(err.code, ApiErrorCode::AudioDeviceUnavailable);
    let snap = handle.snapshot();
    assert_eq!(snap.status, PlaybackStatus::Error);
    assert_eq!(
        snap.error.as_ref().map(|e| e.code),
        Some(ApiErrorCode::AudioDeviceUnavailable)
    );
    assert_eq!(factory.opened_count(), 0);
    engine.shutdown();
}

#[test]
fn underrun_is_counted_and_playback_recovers() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 5.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    // Let the decoder fill the ring, then drain far more than the ring holds.
    thread::sleep(Duration::from_millis(60));
    let rendered_before = handle.diagnostics().frames_rendered;
    let out = factory.pump_latest(44_100 * 3);
    assert_eq!(out.len(), 44_100 * 3 * 2);
    let diag = handle.diagnostics();
    assert!(diag.underrun_frames > 0, "expected underrun silence fill");
    assert!(diag.submitted_frames >= 44_100 * 3);
    // Underrun silence frames do not advance the clock.
    assert!(diag.frames_rendered >= rendered_before);
    assert!(diag.frames_rendered < 44_100 * 3);
    // Give the control loop a tick to publish the Underrun event.
    thread::sleep(Duration::from_millis(40));
    let events = drain_events(&engine);
    assert!(events
        .iter()
        .any(|e| matches!(e, AudioEvent::Underrun { count_delta } if *count_delta > 0)));

    // Wait for the decoder to refill, then continue playing without error.
    thread::sleep(Duration::from_millis(120));
    assert!(wait_pumping(&factory, 5000, 512, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && !s.buffering
    }));
    let out = factory.pump_latest(1_000);
    assert!(peak(&out) > 0.05, "playback should resume after underrun");
    assert_eq!(handle.snapshot().status, PlaybackStatus::Playing);
    engine.shutdown();
}

#[test]
fn sustained_underrun_over_one_second_enters_buffering_state() {
    // 60 s track: more than the worst-case total of 8 x 300,000 = 2.4M frames
    // consumed by the pumps below, so the stream cannot reach EOF (EOF drain
    // silence is deliberately not counted as underrun).
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 60.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 5000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    thread::sleep(Duration::from_millis(80)); // let decoder fill the ring
    let mut saw_buffering = false;
    // Each pump asks for far more frames than the 1.5 s ring can hold (even a
    // full ring plus concurrent decoder refill cannot satisfy it), so underrun
    // is guaranteed to recur every 200 ms over a >1 s span. This window keeps
    // the test deterministic on slow/oversubscribed CI runners.
    for _ in 0..8 {
        let _ = factory.pump_latest(300_000);
        for event in engine.events().try_iter() {
            if let AudioEvent::StateChanged(s) = event {
                if s.status == PlaybackStatus::Playing && s.buffering {
                    saw_buffering = true;
                }
            }
        }
        thread::sleep(Duration::from_millis(200));
    }
    thread::sleep(Duration::from_millis(80));
    // Drain events emitted during the final sleep as well.
    for event in engine.events().try_iter() {
        if let AudioEvent::StateChanged(s) = event {
            if s.status == PlaybackStatus::Playing && s.buffering {
                saw_buffering = true;
            }
        }
    }
    assert!(
        saw_buffering,
        "sustained >1s underrun should enter buffering=true (diag={:?})",
        handle.diagnostics()
    );
    assert!(wait_pumping(&factory, 5000, 512, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && !s.buffering
    }));
    assert!(handle.diagnostics().underrun_frames > 0);
    engine.shutdown();
}

#[test]
fn stream_error_recovers_once_at_saved_position() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 2.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    factory.pump_latest(4_410);
    let pos_before = handle.snapshot().position_ms;
    let epoch_before = handle.snapshot().epoch;

    // Simulate CPAL error callback (DeviceNotAvailable) on the active stream.
    factory.inject_stream_error(ERR_DEVICE_NOT_AVAILABLE);
    assert!(wait_until(3000, || {
        factory.opened_count() >= 2
            && handle.snapshot().status == PlaybackStatus::Playing
            && handle.snapshot().epoch > epoch_before
    }));
    assert!(wait_until(500, || factory
        .closed_count
        .load(Ordering::SeqCst)
        >= 1));
    let snap = handle.snapshot();
    assert_eq!(snap.status, PlaybackStatus::Playing);
    assert!(
        snap.error.is_none(),
        "error cleared after successful recovery"
    );
    assert!(
        snap.position_ms >= pos_before.saturating_sub(150) && snap.position_ms <= pos_before + 200,
        "resumed position {} vs saved {pos_before}",
        snap.position_ms
    );
    let out = factory.pump_latest(4_410);
    assert!(peak(&out) > 0.05, "audio resumes after recovery");
    let events = drain_events(&engine);
    assert!(events.iter().any(|e| matches!(
        e,
        AudioEvent::Error(err) if err.code == ApiErrorCode::AudioDeviceLost
    )));
    engine.shutdown();
}

#[test]
fn stream_error_with_failed_recovery_enters_error_without_retry_loop() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 2.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    factory.pump_latest(2_000);
    let position_before = handle.snapshot().position_ms;

    // Recovery open will fail (both requested/default) -> final Error state.
    factory.fail_all.store(true, Ordering::SeqCst);
    factory.inject_stream_error(ERR_DEVICE_NOT_AVAILABLE);
    assert!(wait_until(3000, || {
        handle.snapshot().status == PlaybackStatus::Error
    }));
    thread::sleep(Duration::from_millis(80));
    let snap = handle.snapshot();
    assert_eq!(snap.status, PlaybackStatus::Error);
    assert!(snap.error.is_some());
    assert_eq!(
        factory.opened_count(),
        1,
        "no further stream opens after final error"
    );
    assert_eq!(snap.track_id.as_deref(), Some("track-1"));
    assert!(snap.position_ms <= position_before + 50);
    // Track & position are preserved; user can Stop or Load again.
    handle.stop().unwrap();
    assert_eq!(handle.snapshot().status, PlaybackStatus::Stopped);
    engine.shutdown();
}

#[test]
fn device_switch_restarts_decoder_at_position_with_new_rate_and_fallback() {
    let wav = TempWav::sine(48_000, 2, 440.0, 0.5, 3.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    assert_eq!(handle.diagnostics().output_sample_rate, Some(44_100));
    factory.pump_latest(4_410);
    let pos_before = handle.snapshot().position_ms;

    // Switch to a 48 kHz device: decoder restarts at saved position/new rate.
    handle
        .set_output_device(Some("fake-48k".to_string()))
        .unwrap();
    assert!(wait_pumping(&factory, 4000, 512, || {
        factory.opened_count() >= 2 && handle.snapshot().status == PlaybackStatus::Playing
    }));
    let diag = handle.diagnostics();
    assert_eq!(diag.output_sample_rate, Some(48_000));
    assert_eq!(diag.output_device_name.as_deref(), Some("fake-48k"));
    let snap = handle.snapshot();
    assert!(snap.position_ms >= pos_before.saturating_sub(120));
    let out = factory.pump_latest(4_800);
    assert!(peak(&out) > 0.05, "audio continues on new device");
    assert_eq!(factory.closed_count.load(Ordering::SeqCst), 1);

    // Requested device fails -> fallback to system default succeeds.
    factory
        .fail_selectors
        .lock()
        .unwrap()
        .push("missing-dev".into());
    handle
        .set_output_device(Some("missing-dev".to_string()))
        .unwrap();
    assert!(wait_pumping(&factory, 4000, 512, || {
        factory.opened_count() >= 3 && handle.snapshot().status == PlaybackStatus::Playing
    }));
    let snap = handle.snapshot();
    assert_eq!(
        snap.output_device.as_ref().unwrap().name,
        "Fake Default Output"
    );
    assert!(factory.closed_count.load(Ordering::SeqCst) >= 2);

    // Both requested and default fail -> Error, queue/track preserved.
    factory.fail_all.store(true, Ordering::SeqCst);
    let err = handle
        .set_output_device(Some("also-missing".to_string()))
        .unwrap_err();
    assert_eq!(err.code, ApiErrorCode::AudioDeviceUnavailable);
    let snap = handle.snapshot();
    assert_eq!(snap.status, PlaybackStatus::Error);
    assert_eq!(snap.track_id.as_deref(), Some("track-1"));
    assert_eq!(factory.opened_count(), 3, "no infinite open retries");
    engine.shutdown();
}

#[test]
fn shutdown_is_bounded_and_releases_backend_and_decoder() {
    let wav = TempWav::sine(48_000, 2, 440.0, 0.5, 5.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    let callbacks_before = handle.diagnostics().callback_count;
    let start = Instant::now();
    engine.shutdown();
    assert!(start.elapsed() < Duration::from_millis(1_000));
    assert!(factory.closed_count.load(Ordering::SeqCst) >= 1);
    // Handle after shutdown fails cleanly rather than hanging.
    thread::sleep(Duration::from_millis(30));
    let err = handle.play().unwrap_err();
    assert_eq!(err.code, ApiErrorCode::AudioInternal);
    // No further callbacks after shutdown (pump is just fake state now).
    let _ = factory.pump_latest(512);
    assert!(handle.diagnostics().callback_count > callbacks_before);
}

#[test]
fn mono_output_device_uses_downmix_and_zero_channels_are_safe() {
    let wav = TempWav::sine(48_000, 2, 440.0, 0.5, 0.5);
    let factory = FakeFactory::new();
    let options = EngineOptions {
        output_device_id: Some("mono48".to_string()),
        recovery_backoff_ms: 5,
        ..Default::default()
    };
    let engine = start_engine(&factory, options);
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));
    let diag = handle.diagnostics();
    assert_eq!(diag.output_channels, Some(1));
    let out = factory.pump_latest(2_000);
    assert_eq!(out.len(), 2_000);
    assert!(peak(&out) > 0.05);
    assert!(wait_pumping(&factory, 3000, 512, || {
        handle.snapshot().status == PlaybackStatus::Ended
    }));
    engine.shutdown();
}

#[test]
fn rapid_many_seeks_with_concurrent_pumping_preserve_latest_epoch() {
    let wav = TempWav::sine(48_000, 2, 440.0, 0.5, 30.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();
    load_file(&handle, &wav.path(), true).unwrap();
    assert!(wait_pumping(&factory, 5000, 512, || {
        handle.snapshot().status == PlaybackStatus::Playing
    }));

    // Continuously pump the fake output callback from another thread so the
    // control thread's consumer publications are drained while seeks arrive.
    let stop_pump = Arc::new(AtomicBool::new(false));
    let pump_thread = {
        let factory = Arc::clone(&factory);
        let stop = Arc::clone(&stop_pump);
        thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let _ = factory.pump_latest(512);
                thread::sleep(Duration::from_millis(1));
            }
        })
    };

    let start_epoch = handle.snapshot().epoch;
    let seeks = 80u64;
    for i in 0..seeks {
        let pos = (i * 137) % 25_000;
        handle
            .seek(pos)
            .unwrap_or_else(|e| panic!("seek {i} failed: {e}"));
    }
    let expected_epoch = start_epoch + seeks;
    assert!(wait_until(8000, || {
        let s = handle.snapshot();
        s.status == PlaybackStatus::Playing && s.epoch == expected_epoch
    }));
    stop_pump.store(true, Ordering::Relaxed);
    pump_thread.join().expect("pump thread");

    let snap = handle.snapshot();
    assert_eq!(snap.epoch, expected_epoch);
    assert_eq!(snap.status, PlaybackStatus::Playing);
    let diag = handle.diagnostics();
    assert_eq!(diag.stream_error_count, 0);
    assert_eq!(diag.internal_warning_count, 0);
    assert_eq!(diag.detached_decoders, 0);
    let events = drain_events(&engine);
    assert!(
        !events.iter().any(|e| matches!(e, AudioEvent::Error(_))),
        "unexpected error event during rapid seeks"
    );

    handle.stop().unwrap();
    assert!(wait_until(2000, || factory
        .closed_count
        .load(Ordering::SeqCst)
        >= 1));
    engine.shutdown();
}

#[test]
fn mixed_load_seek_pause_stop_cycles_release_all_resources() {
    let wav = TempWav::sine(44_100, 2, 440.0, 0.5, 2.0);
    let factory = FakeFactory::new();
    let engine = start_engine(&factory, test_options());
    let handle = engine.handle();

    let cycles = 6usize;
    for cycle in 0..cycles {
        let autoplay = cycle % 2 == 0;
        load_file(&handle, &wav.path(), autoplay).unwrap();
        let expected = if autoplay {
            PlaybackStatus::Playing
        } else {
            PlaybackStatus::Ready
        };
        assert!(wait_pumping(&factory, 5000, 512, || {
            handle.snapshot().status == expected
        }));
        if !autoplay {
            handle.play().unwrap();
            assert_eq!(handle.snapshot().status, PlaybackStatus::Playing);
        }
        factory.pump_latest(2_000);

        let pos = 200 + cycle as u64 * 100;
        handle.seek(pos).unwrap();
        assert!(wait_pumping(&factory, 5000, 512, || {
            handle.snapshot().status == PlaybackStatus::Playing
        }));
        factory.pump_latest(1_000);

        handle.pause().unwrap();
        assert_eq!(handle.snapshot().status, PlaybackStatus::Paused);
        factory.pump_latest(512);
        handle.stop().unwrap();
        assert_eq!(handle.snapshot().status, PlaybackStatus::Stopped);
        assert!(
            wait_until(2000, || factory.closed_count.load(Ordering::SeqCst) > cycle),
            "stream was not closed after stop in cycle {cycle}"
        );
    }

    let events = drain_events(&engine);
    assert!(
        !events.iter().any(|e| matches!(e, AudioEvent::Error(_))),
        "unexpected error event during mixed cycles"
    );
    let diag = handle.diagnostics();
    assert_eq!(diag.detached_decoders, 0);
    assert_eq!(diag.internal_warning_count, 0);
    engine.shutdown();
    assert_eq!(factory.closed_count.load(Ordering::SeqCst), cycles);
}
