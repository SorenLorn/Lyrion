//! Playback clock model and latency estimation (`AUDIO_ENGINE_DESIGN.md` §7).
//!
//! Only `frames_rendered` (actual valid PCM frames consumed by the callback)
//! advances the clock. Underrun silence and paused/not-ready output do not
//! increment `frames_rendered`, so they never advance `position_ms`.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub const LATENCY_DEFAULT_MS: f32 = 30.0;
pub const LATENCY_MIN_US: u32 = 0;
pub const LATENCY_MAX_US: u32 = 500_000;
pub const LATENCY_EMA_ALPHA: f32 = 0.05;

/// One EMA step for the device latency estimate.
pub fn ema_latency_us(current_us: f32, sample_us: Option<u32>) -> f32 {
    let current = current_us.clamp(LATENCY_MIN_US as f32, LATENCY_MAX_US as f32);
    let Some(sample) = sample_us else {
        return current;
    };
    let target = sample.clamp(LATENCY_MIN_US, LATENCY_MAX_US) as f32;
    let next = current + LATENCY_EMA_ALPHA * (target - current);
    next.clamp(LATENCY_MIN_US as f32, LATENCY_MAX_US as f32)
}

/// Compute a latency sample from CPAL timestamps (playback - callback).
/// Returns `None` if the platform did not provide a usable value.
pub fn latency_sample_from_duration_ms(duration_ms: Option<f64>) -> Option<u32> {
    let ms = duration_ms?;
    if !ms.is_finite() {
        return None;
    }
    let us = (ms * 1000.0).clamp(LATENCY_MIN_US as f64, LATENCY_MAX_US as f64);
    Some(us.round() as u32)
}

const UNKNOWN_DURATION: u64 = u64::MAX;

/// Shared atomics implementing the §7 clock model. Written by the callback
/// (`frames_rendered`, `latency_us`) and by the control thread (baselines);
/// readable from any thread (Host snapshot) without locks.
#[derive(Debug)]
pub struct ClockModel {
    frames_rendered: AtomicU64,
    latency_us: AtomicU32,
    out_rate: AtomicU32,
    epoch_start_position_ms: AtomicU64,
    start_rendered_frames: AtomicU64,
    frozen_position_ms: AtomicU64,
    duration_ms: AtomicU64,
    advancing: AtomicBool,
    epoch: AtomicU64,
}

impl Default for ClockModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ClockModel {
    pub fn new() -> Self {
        Self {
            frames_rendered: AtomicU64::new(0),
            latency_us: AtomicU32::new((LATENCY_DEFAULT_MS * 1000.0) as u32),
            out_rate: AtomicU32::new(0),
            epoch_start_position_ms: AtomicU64::new(0),
            start_rendered_frames: AtomicU64::new(0),
            frozen_position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(UNKNOWN_DURATION),
            advancing: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
        }
    }

    /// Callback-side: count only actual valid PCM frames consumed.
    #[inline]
    pub fn add_rendered(&self, frames: u64) {
        self.frames_rendered.fetch_add(frames, Ordering::Relaxed);
    }

    #[inline]
    pub fn frames_rendered(&self) -> u64 {
        self.frames_rendered.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn latency_us(&self) -> u32 {
        self.latency_us.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn set_latency_us(&self, us: u32) {
        self.latency_us.store(us, Ordering::Relaxed);
    }

    /// Control-side: apply an EMA update from a timestamp sample.
    pub fn update_latency(&self, sample_us: Option<u32>) {
        if let Some(sample) = sample_us {
            let current = self.latency_us.load(Ordering::Relaxed) as f32;
            let next = ema_latency_us(current, Some(sample));
            self.latency_us
                .store(next.round() as u32, Ordering::Relaxed);
        }
    }

    pub fn out_rate(&self) -> u32 {
        self.out_rate.load(Ordering::Relaxed)
    }

    pub fn duration_ms(&self) -> Option<u64> {
        let v = self.duration_ms.load(Ordering::Relaxed);
        if v == UNKNOWN_DURATION {
            None
        } else {
            Some(v)
        }
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Relaxed)
    }

    /// Reset clock metadata for a new epoch (Load / Seek / device restart).
    /// The clock is frozen at `position_ms` until `start_advancing` is called.
    pub fn reset_epoch(
        &self,
        epoch: u64,
        out_rate: u32,
        duration_ms: Option<u64>,
        position_ms: u64,
    ) {
        self.advancing.store(false, Ordering::Release);
        self.epoch.store(epoch, Ordering::Relaxed);
        self.out_rate.store(out_rate, Ordering::Relaxed);
        self.duration_ms
            .store(duration_ms.unwrap_or(UNKNOWN_DURATION), Ordering::Relaxed);
        self.frozen_position_ms
            .store(position_ms, Ordering::Relaxed);
        self.epoch_start_position_ms
            .store(position_ms, Ordering::Relaxed);
        self.start_rendered_frames.store(
            self.frames_rendered.load(Ordering::Relaxed),
            Ordering::Relaxed,
        );
    }

    /// Start or resume advancing from `position_ms`, using the current
    /// `frames_rendered` as baseline.
    pub fn start_advancing(&self, position_ms: u64) {
        self.advancing.store(false, Ordering::Release);
        let base = self.frames_rendered.load(Ordering::Relaxed);
        self.epoch_start_position_ms
            .store(position_ms, Ordering::Relaxed);
        self.start_rendered_frames.store(base, Ordering::Relaxed);
        self.frozen_position_ms
            .store(position_ms, Ordering::Relaxed);
        self.advancing.store(true, Ordering::Release);
    }

    /// Freeze the clock at `position_ms` (pause / buffering / ended / stop).
    pub fn freeze_at(&self, position_ms: u64) {
        self.frozen_position_ms
            .store(position_ms, Ordering::Relaxed);
        self.advancing.store(false, Ordering::Release);
    }

    /// Current logical playback position in milliseconds.
    pub fn position_ms(&self) -> u64 {
        if !self.advancing.load(Ordering::Acquire) {
            return self.frozen_position_ms.load(Ordering::Relaxed);
        }
        let rate = self.out_rate.load(Ordering::Relaxed);
        if rate == 0 {
            return self.frozen_position_ms.load(Ordering::Relaxed);
        }
        let start_pos = self.epoch_start_position_ms.load(Ordering::Relaxed);
        let start_frames = self.start_rendered_frames.load(Ordering::Relaxed);
        let now_frames = self.frames_rendered.load(Ordering::Relaxed);
        let rendered = now_frames.saturating_sub(start_frames) as f64;
        let rendered_ms = rendered * 1000.0 / f64::from(rate);
        let latency_ms = f64::from(self.latency_us.load(Ordering::Relaxed)) / 1000.0;
        let raw = start_pos as f64 + rendered_ms - latency_ms;
        let mut pos = raw.max(0.0) as u64;
        if let Some(duration) = self.duration_ms() {
            pos = pos.min(duration);
        }
        pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn position_subtracts_latency_and_clamps() {
        let clock = ClockModel::new();
        clock.set_latency_us(30_000);
        clock.reset_epoch(1, 48_000, Some(10_000), 0);
        assert_eq!(clock.position_ms(), 0);
        clock.start_advancing(0);
        // 2000 ms rendered - 30 ms latency = 1970 ms.
        clock.add_rendered(96_000);
        assert_eq!(clock.position_ms(), 1_970);
        // Clamp at 0 when rendered < latency.
        clock.start_advancing(0);
        clock.freeze_at(0);
        clock.set_latency_us(30_000);
        clock.reset_epoch(2, 48_000, Some(10_000), 10);
        clock.start_advancing(10);
        clock.add_rendered(480); // 10 ms rendered, 30 ms latency -> clamp 0
        assert_eq!(clock.position_ms(), 0);
    }

    #[test]
    fn pause_freezes_and_resume_uses_new_baseline() {
        let clock = ClockModel::new();
        clock.set_latency_us(0);
        clock.reset_epoch(1, 1_000, Some(60_000), 0);
        clock.start_advancing(0);
        clock.add_rendered(5_000);
        assert_eq!(clock.position_ms(), 5_000);
        // Pause freezes at computed position; rendered must not advance while paused.
        let paused = clock.position_ms();
        clock.freeze_at(paused);
        assert_eq!(clock.position_ms(), 5_000);
        // Resume from 5000 ms; baseline resets; prior frames are not double-counted.
        clock.start_advancing(5_000);
        clock.add_rendered(2_500);
        assert_eq!(clock.position_ms(), 7_500);
    }

    #[test]
    fn seek_resets_zero_point_and_clamps_to_duration() {
        let clock = ClockModel::new();
        clock.set_latency_us(0);
        clock.reset_epoch(1, 1_000, Some(10_000), 0);
        clock.start_advancing(0);
        clock.add_rendered(4_000);
        // Seek to 8000 ms: new epoch starts at target.
        clock.reset_epoch(2, 1_000, Some(10_000), 8_000);
        assert_eq!(clock.position_ms(), 8_000);
        clock.start_advancing(8_000);
        clock.add_rendered(5_000); // overruns duration
        assert_eq!(clock.position_ms(), 10_000);
    }

    #[test]
    fn latency_ema_converges_and_clamps() {
        let mut current = LATENCY_DEFAULT_MS * 1000.0;
        for _ in 0..300 {
            current = ema_latency_us(current, Some(80_000));
        }
        assert!((current - 80_000.0).abs() < 1.0);
        // Invalid sample leaves current unchanged.
        assert_eq!(ema_latency_us(25_000.0, None), 25_000.0);
        // Out-of-range sample is clamped to [0, 500 ms].
        let mut high = 30_000.0;
        for _ in 0..300 {
            high = ema_latency_us(high, Some(u32::MAX));
        }
        assert!(high <= LATENCY_MAX_US as f32);
        assert!((high - LATENCY_MAX_US as f32).abs() < 5.0);
        assert_eq!(latency_sample_from_duration_ms(None), None);
        assert_eq!(latency_sample_from_duration_ms(Some(-5.0)), Some(0));
        assert_eq!(latency_sample_from_duration_ms(Some(0.02)), Some(20));
        assert_eq!(
            latency_sample_from_duration_ms(Some(10_000.0)),
            Some(500_000)
        );
    }
}
