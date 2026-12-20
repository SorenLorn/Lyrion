//! Fixed-capacity SPSC ring buffer for the M2-B audio engine.
//!
//! Ownership rules (`AUDIO_ENGINE_DESIGN.md` §4.3):
//! - the producer is owned only by the decoder thread for an epoch;
//! - the consumer is owned only by the CPAL callback (or the test callback);
//! - capacity is fixed per epoch at 1.5 s x output sample rate in stereo f32
//!   frames (`2 * frames` samples), never resized;
//! - R1 (double ring): every epoch uses a separate `HeapRb`, so frames from
//!   an old epoch physically cannot enter a new epoch's ring.

use ringbuf::traits::{Observer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

/// Ring capacity target in milliseconds of output audio (fixed, no resize).
pub const RING_BUFFER_MS: u32 = 1_500;
/// Prebuffer threshold before playback/ready is reported (200 ms).
pub const PREBUFFER_MS: u32 = 200;
/// Upper bound for a single decoder write batch (~10 ms at 48 kHz).
pub const DECODER_WRITE_BATCH_MS: u32 = 10;

/// Capacity in stereo frames for a fixed ring at `out_rate`.
pub fn ring_capacity_frames(out_rate: u32) -> usize {
    let frames = (u64::from(out_rate) * u64::from(RING_BUFFER_MS) / 1000) as usize;
    frames.max(2)
}

/// Prebuffer threshold in stereo frames for `out_rate`.
pub fn prebuffer_frames(out_rate: u32) -> usize {
    let frames = (u64::from(out_rate) * u64::from(PREBUFFER_MS) / 1000) as usize;
    frames.max(1)
}

/// Maximum frames the decoder writes per batch (keeps command/seek latency low).
pub fn decoder_batch_frames(out_rate: u32) -> usize {
    let frames = (u64::from(out_rate) * u64::from(DECODER_WRITE_BATCH_MS) / 1000) as usize;
    frames.max(64)
}

pub type RingProducer = HeapProd<f32>;
pub type RingConsumer = HeapCons<f32>;

/// An R1 stereo ring instance: one producer for the decoder, one consumer for
/// the output callback. Created fresh for every epoch (load/seek/device change).
pub struct StereoRing {
    pub producer: RingProducer,
    pub consumer: RingConsumer,
    pub capacity_frames: usize,
}

/// Allocate a fixed-capacity stereo f32 ring for `out_rate`.
pub fn create_stereo_ring(out_rate: u32) -> StereoRing {
    let capacity_frames = ring_capacity_frames(out_rate);
    let ring = HeapRb::<f32>::new(capacity_frames * 2);
    let (producer, consumer) = ring.split();
    StereoRing {
        producer,
        consumer,
        capacity_frames,
    }
}

/// Convenience wrapper used by tests and diagnostics: number of stereo frames
/// currently readable/writable (approximate across threads).
pub fn occupied_frames(consumer: &RingConsumer) -> usize {
    consumer.occupied_len() / 2
}

pub fn free_frames(producer: &RingProducer) -> usize {
    producer.vacant_len() / 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::traits::{Consumer, Producer};

    #[test]
    fn capacity_and_prebuffer_targets() {
        assert_eq!(ring_capacity_frames(48_000), 72_000);
        assert_eq!(ring_capacity_frames(44_100), 66_150);
        assert_eq!(prebuffer_frames(48_000), 9_600);
        assert_eq!(prebuffer_frames(44_100), 8_820);
        assert_eq!(decoder_batch_frames(48_000), 480);
        let ring = create_stereo_ring(48_000);
        assert_eq!(ring.capacity_frames, 72_000);
        // ringbuf reports capacity as element count (samples).
        let cap = ring.producer.capacity().get();
        assert_eq!(cap, 72_000 * 2);
    }

    #[test]
    fn stereo_frames_are_preserved_across_push_pop() {
        let mut ring = create_stereo_ring(8_000);
        let mut frame_values = Vec::new();
        for i in 0..100u32 {
            frame_values.push(i as f32);
            frame_values.push(-(i as f32));
        }
        let written = ring.producer.push_slice(&frame_values);
        assert_eq!(written, frame_values.len());
        let mut out = vec![0.0f32; frame_values.len()];
        let read = ring.consumer.pop_slice(&mut out);
        assert_eq!(read, out.len());
        assert_eq!(out, frame_values);
        assert!(ring.consumer.is_empty());
    }

    #[test]
    fn full_ring_never_accepts_more_than_capacity_and_preserves_order() {
        let mut ring = create_stereo_ring(8_000); // 12_000 frames * 2 samples
        let cap_samples = ring.capacity_frames * 2;
        let data: Vec<f32> = (0..cap_samples + 100).map(|i| i as f32).collect();
        let written = ring.producer.push_slice(&data);
        assert_eq!(written, cap_samples);
        assert_eq!(written % 2, 0);
        let mut out = vec![0.0f32; written];
        assert_eq!(ring.consumer.pop_slice(&mut out), written);
        assert!(out.iter().enumerate().all(|(i, v)| *v == i as f32));
    }

    #[test]
    fn r1_two_rings_isolate_epochs() {
        // Two independent rings: old epoch PCM can never appear in the new ring.
        let mut old = create_stereo_ring(48_000);
        let mut new = create_stereo_ring(48_000);
        let old_frames: Vec<f32> = std::iter::repeat_n(1.0f32, 200).collect();
        old.producer.push_slice(&old_frames);
        let new_frames: Vec<f32> = std::iter::repeat_n(-1.0f32, 200).collect();
        new.producer.push_slice(&new_frames);

        // Even if the old producer still has buffered audio, it cannot reach
        // the new ring; the new consumer only reads new epoch frames.
        let mut out = [0.0f32; 200];
        assert_eq!(new.consumer.pop_slice(&mut out), 200);
        assert!(out.iter().all(|v| *v == -1.0));
        drop(old); // dropping the old ring pair releases the old buffer
        assert!(new.consumer.is_empty());
    }
}
