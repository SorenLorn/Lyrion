//! Public test-only harness for verifying the real-time callback path
//! (not used by the production engine). Hidden from generated documentation.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpal::{
    FromSample, OutputCallbackInfo, OutputStreamTimestamp, Sample, SizedSample, StreamInstant,
};
use ringbuf::traits::{Consumer, Observer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::ring::{create_stereo_ring, RingConsumer, RingProducer};
use crate::stream::{
    CallbackState, StreamShared, PENDING_CONSUMER_CAPACITY, RETIRED_CONSUMER_CAPACITY,
    RETIRED_OVERFLOW_CAPACITY,
};

/// Drives the exact production `CallbackState::callback` path against a
/// preallocated ring buffer for allocation/deallocation, lifecycle, stress and
/// behavior tests.
pub struct CallbackProbe {
    shared: Arc<StreamShared>,
    state: CallbackState,
    producer: RingProducer,
    pending_prod: HeapProd<(u64, RingConsumer)>,
    retired_cons: HeapCons<RingConsumer>,
    sample_rate: u32,
    channels: usize,
}

impl CallbackProbe {
    pub fn new(sample_rate: u32, channels: usize, volume: f32, prefill_frames: usize) -> Self {
        let ring = create_stereo_ring(sample_rate);
        let pending_ring = HeapRb::<(u64, RingConsumer)>::new(PENDING_CONSUMER_CAPACITY);
        let (mut pending_prod, pending_cons) = pending_ring.split();
        let retired_ring = HeapRb::<RingConsumer>::new(RETIRED_CONSUMER_CAPACITY);
        let (retired_prod, retired_cons) = retired_ring.split();
        let shared = Arc::new(StreamShared::new(volume, false));
        let epoch = 1u64;
        shared.current_epoch.store(epoch, Ordering::Release);
        shared.ready_epoch.store(epoch, Ordering::Release);
        shared.output_enabled.store(1, Ordering::Release);
        assert!(pending_prod.try_push((epoch, ring.consumer)).is_ok());
        let state = CallbackState::new(pending_cons, retired_prod, volume);
        let mut probe = Self {
            shared,
            state,
            producer: ring.producer,
            pending_prod,
            retired_cons,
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

    /// Publish a fresh R1 ring for `epoch` and make it ready. Returns `false`
    /// when the pending ring is full (the ring/consumer is then released on
    /// the caller's thread, never in the callback).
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
        if self.pending_prod.try_push((epoch, ring.consumer)).is_err() {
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

    pub fn adopted_epoch(&self) -> u64 {
        self.shared.adopted_epoch.load(Ordering::Acquire)
    }

    pub fn consumer_epoch(&self) -> u64 {
        self.shared.consumer_epoch.load(Ordering::Acquire)
    }

    pub fn pending_capacity(&self) -> usize {
        PENDING_CONSUMER_CAPACITY
    }

    pub fn retired_capacity(&self) -> usize {
        RETIRED_CONSUMER_CAPACITY
    }

    pub fn overflow_capacity(&self) -> usize {
        RETIRED_OVERFLOW_CAPACITY
    }

    pub fn pending_len(&self) -> usize {
        self.pending_prod.occupied_len()
    }

    pub fn retired_len(&self) -> usize {
        self.retired_cons.occupied_len()
    }

    /// Drain retired consumers on the caller's thread (non-real-time control
    /// path). Dropping them here releases their ring buffers outside the
    /// callback.
    pub fn drain_retired_into(&mut self, out: &mut Vec<RingConsumer>) {
        while let Some(consumer) = self.retired_cons.try_pop() {
            out.push(consumer);
        }
    }

    /// Drain and count retired consumers (dropping them on the caller thread).
    pub fn retired_count(&mut self) -> usize {
        let mut count = 0usize;
        while self.retired_cons.try_pop().is_some() {
            count += 1;
        }
        count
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
