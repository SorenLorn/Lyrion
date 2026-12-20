//! Public test-only harness for verifying the real-time callback path
//! (not used by the production engine). Hidden from generated documentation.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpal::{
    FromSample, OutputCallbackInfo, OutputStreamTimestamp, Sample, SizedSample, StreamInstant,
};
use crossbeam_channel::{bounded, Receiver, Sender};
use ringbuf::traits::Producer;

use crate::ring::{create_stereo_ring, RingConsumer, RingProducer};
use crate::stream::{CallbackState, StreamShared};

/// Drives the exact production `CallbackState::callback` path against a
/// preallocated ring buffer for allocation/latency/behavior tests.
pub struct CallbackProbe {
    shared: Arc<StreamShared>,
    state: CallbackState,
    producer: RingProducer,
    pending_tx: Sender<(u64, RingConsumer)>,
    retired_rx: Receiver<RingConsumer>,
    sample_rate: u32,
    channels: usize,
}

impl CallbackProbe {
    pub fn new(sample_rate: u32, channels: usize, volume: f32, prefill_frames: usize) -> Self {
        let ring = create_stereo_ring(sample_rate);
        let (pending_tx, pending_rx) = bounded(16);
        let (retired_tx, retired_rx) = bounded(64);
        let shared = Arc::new(StreamShared::new(volume, false));
        let epoch = 1u64;
        shared.current_epoch.store(epoch, Ordering::Release);
        shared.ready_epoch.store(epoch, Ordering::Release);
        shared.output_enabled.store(1, Ordering::Release);
        pending_tx.try_send((epoch, ring.consumer)).unwrap();
        let state = CallbackState::new(pending_rx, retired_tx, volume);
        let mut probe = Self {
            shared,
            state,
            producer: ring.producer,
            pending_tx,
            retired_rx,
            sample_rate,
            channels,
        };
        if prefill_frames > 0 {
            probe.push_frames(prefill_frames, 0.25, -0.25);
        }
        probe
    }

    /// Push `frames` stereo frames (L=left, R=right) into the current ring.
    /// Returns frames actually written. Allocates outside the callback path.
    pub fn push_frames(&mut self, frames: usize, left: f32, right: f32) -> usize {
        let mut data = Vec::with_capacity(frames * 2);
        for _ in 0..frames {
            data.push(left);
            data.push(right);
        }
        let written = self.producer.push_slice(&data);
        written / 2
    }

    /// Publish a fresh R1 ring for `epoch` and make it ready.
    pub fn replace_ring_for_epoch(
        &mut self,
        epoch: u64,
        prefill_frames: usize,
        left: f32,
        right: f32,
    ) -> bool {
        let mut ring = create_stereo_ring(self.sample_rate);
        let mut data = Vec::with_capacity(prefill_frames * 2);
        for _ in 0..prefill_frames {
            data.push(left);
            data.push(right);
        }
        ring.producer.push_slice(&data);
        self.shared.current_epoch.store(epoch, Ordering::Release);
        self.shared.ready_epoch.store(epoch, Ordering::Release);
        if self.pending_tx.try_send((epoch, ring.consumer)).is_err() {
            return false;
        }
        self.producer = ring.producer;
        true
    }

    pub fn set_output_enabled(&self, enabled: bool) {
        self.shared
            .output_enabled
            .store(u8::from(enabled), Ordering::Release);
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.set_volume(volume);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.set_muted(muted);
    }

    pub fn frames_rendered(&self) -> u64 {
        self.shared.clock.frames_rendered()
    }

    pub fn submitted_frames(&self) -> u64 {
        self.shared.submitted_frames.load(Ordering::Relaxed)
    }

    pub fn underrun_frames(&self) -> u64 {
        self.shared.underrun_frames.load(Ordering::Relaxed)
    }

    pub fn callback_count(&self) -> u64 {
        self.shared.callback_count.load(Ordering::Relaxed)
    }

    pub fn latency_us(&self) -> u32 {
        self.shared.clock.latency_us()
    }

    pub fn retired_count(&self) -> usize {
        self.retired_rx.try_iter().count()
    }

    /// Invoke the production callback body on a preallocated output buffer.
    pub fn render<T>(&mut self, out: &mut [T])
    where
        T: SizedSample + FromSample<f32> + Sample,
    {
        let info = OutputCallbackInfo::new(OutputStreamTimestamp {
            callback: StreamInstant::new(0, 0),
            playback: StreamInstant::new(0, 0),
        });
        self.state
            .callback::<T>(out, &info, &self.shared, self.channels, self.sample_rate);
    }

    /// Convenience helper that allocates an f32 output buffer around `render`.
    pub fn render_f32(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; frames * self.channels];
        self.render(&mut out);
        out
    }
}
