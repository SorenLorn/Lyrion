//! Sample-rate conversion for the decoder thread using rubato 5.1 `Fft`
//! (synchronous, `FixedSync::Both`).
//!
//! - Internal format is always stereo interleaved f32.
//! - When source rate == output rate the stage is completely bypassed (zero
//!   resampling cost).
//! - The resampler is created and used only on the decoder thread; the output
//!   callback never resamples or allocates.
//! - The FFT resampler has an inherent output delay (`output_delay()`); the
//!   stage discards those leading frames so the emitted timeline starts at
//!   source frame 0, and flushes the filter tail at EOF so the final output
//!   length matches `round(source_frames * out_rate / src_rate)`.

use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Indexing, Resampler};

use crate::error::AudioError;

const RESAMPLER_CHANNELS: usize = 2;
const RESAMPLER_CHUNK_HINT: usize = 1024;

/// Streaming stereo resampler (source rate -> output rate).
pub struct StereoResampler {
    src_rate: u32,
    out_rate: u32,
    inner: Fft<f32>,
    chunk_in: usize,
    chunk_out: usize,
    delay_remaining: usize,
    in_buf: Vec<f32>,
    out_buf: Vec<f32>,
    pending: Vec<f32>,
    pending_frames: usize,
    total_in_frames: u64,
    total_out_frames: u64,
}

impl std::fmt::Debug for StereoResampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StereoResampler")
            .field("src_rate", &self.src_rate)
            .field("out_rate", &self.out_rate)
            .field("chunk_in", &self.chunk_in)
            .field("chunk_out", &self.chunk_out)
            .field("pending_frames", &self.pending_frames)
            .field("total_in_frames", &self.total_in_frames)
            .field("total_out_frames", &self.total_out_frames)
            .finish()
    }
}

fn expected_out_frames(src_frames: u64, src_rate: u32, out_rate: u32) -> u64 {
    let num = u128::from(src_frames) * u128::from(out_rate);
    let den = u128::from(src_rate);
    ((num + den / 2) / den) as u64
}

impl StereoResampler {
    pub fn new(src_rate: u32, out_rate: u32) -> Result<Self, AudioError> {
        if src_rate == 0 || out_rate == 0 {
            return Err(AudioError::invalid_argument(
                "resampler sample rates must be > 0",
            ));
        }
        if src_rate == out_rate {
            return Err(AudioError::internal(
                "StereoResampler must not be constructed for equal sample rates",
            ));
        }
        let inner = Fft::<f32>::new(
            src_rate as usize,
            out_rate as usize,
            RESAMPLER_CHUNK_HINT,
            RESAMPLER_CHANNELS,
            FixedSync::Both,
        )
        .map_err(|e| AudioError::internal(format!("failed to create rubato resampler: {e}")))?;
        let chunk_in = inner.input_frames_next();
        let chunk_out = inner.output_frames_next();
        let delay = inner.output_delay();
        if chunk_in == 0 || chunk_out == 0 {
            return Err(AudioError::internal("resampler reported zero chunk size"));
        }
        Ok(Self {
            src_rate,
            out_rate,
            inner,
            chunk_in,
            chunk_out,
            delay_remaining: delay,
            in_buf: vec![0.0; chunk_in * RESAMPLER_CHANNELS],
            out_buf: vec![0.0; chunk_out * RESAMPLER_CHANNELS],
            pending: Vec::with_capacity(chunk_in * RESAMPLER_CHANNELS * 2),
            pending_frames: 0,
            total_in_frames: 0,
            total_out_frames: 0,
        })
    }

    pub fn chunk_in(&self) -> usize {
        self.chunk_in
    }

    pub fn chunk_out(&self) -> usize {
        self.chunk_out
    }

    pub fn output_delay(&self) -> usize {
        self.inner.output_delay()
    }

    /// Feed stereo interleaved source frames and append produced output frames
    /// (stereo interleaved, after delay compensation) to `out`.
    pub fn push(&mut self, stereo: &[f32], out: &mut Vec<f32>) -> Result<(), AudioError> {
        out.clear();
        debug_assert_eq!(stereo.len() % RESAMPLER_CHANNELS, 0);
        let frames = stereo.len() / RESAMPLER_CHANNELS;
        if frames == 0 {
            return Ok(());
        }
        self.total_in_frames += frames as u64;
        self.pending.extend_from_slice(stereo);
        self.pending_frames += frames;

        let chunk_samples = self.chunk_in * RESAMPLER_CHANNELS;
        while self.pending_frames >= self.chunk_in {
            self.in_buf.copy_from_slice(&self.pending[..chunk_samples]);
            self.process_chunk(None, out, None)?;
            let remaining = self.pending.len() - chunk_samples;
            self.pending.copy_within(chunk_samples.., 0);
            self.pending.truncate(remaining);
            self.pending_frames -= self.chunk_in;
        }
        Ok(())
    }

    /// Flush remaining input and the resampler filter tail. Appends the final
    /// output frames to `out`, capped so that total output equals
    /// `round(total_input_frames * out_rate / src_rate)`.
    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), AudioError> {
        out.clear();
        let expected = expected_out_frames(self.total_in_frames, self.src_rate, self.out_rate);
        if self.pending_frames > 0 {
            let pending_samples = self.pending_frames * RESAMPLER_CHANNELS;
            self.in_buf[..pending_samples].copy_from_slice(&self.pending[..pending_samples]);
            for slot in self.in_buf[pending_samples..].iter_mut() {
                *slot = 0.0;
            }
            let pending = self.pending_frames;
            self.pending.clear();
            self.pending_frames = 0;
            self.process_chunk(Some(pending), out, Some(expected))?;
        }
        // Flush the resampler delay with zero-input chunks until the expected
        // output length has been produced. Each zero-input chunk advances the
        // output timeline (chunk_out > output_delay), so this is bounded.
        let mut guard = 0usize;
        while self.total_out_frames < expected {
            for slot in self.in_buf.iter_mut() {
                *slot = 0.0;
            }
            self.process_chunk(Some(0), out, Some(expected))?;
            guard += 1;
            if guard > 16 {
                return Err(AudioError::internal(
                    "resampler flush did not reach expected output length",
                ));
            }
        }
        Ok(())
    }

    fn process_chunk(
        &mut self,
        partial_in_frames: Option<usize>,
        out: &mut Vec<f32>,
        cap_total: Option<u64>,
    ) -> Result<(), AudioError> {
        let indexing = partial_in_frames.map(|n| Indexing::new().partial_len(n));
        let in_frames = self.chunk_in;
        let out_frames = self.chunk_out;
        let input = InterleavedSlice::new(
            &self.in_buf[..in_frames * RESAMPLER_CHANNELS],
            RESAMPLER_CHANNELS,
            in_frames,
        )
        .map_err(|e| AudioError::internal(format!("resampler input adapter: {e}")))?;
        let mut output = InterleavedSlice::new_mut(
            &mut self.out_buf[..out_frames * RESAMPLER_CHANNELS],
            RESAMPLER_CHANNELS,
            out_frames,
        )
        .map_err(|e| AudioError::internal(format!("resampler output adapter: {e}")))?;
        let (_consumed, produced) = self
            .inner
            .process_into_buffer(&input, &mut output, indexing.as_ref())
            .map_err(|e| AudioError::internal(format!("resampler process failed: {e}")))?;
        let produced = produced.min(out_frames);

        // Discard the leading filter delay once per resampler instance.
        let mut start = 0usize;
        if self.delay_remaining > 0 {
            let drop_frames = self.delay_remaining.min(produced);
            self.delay_remaining -= drop_frames;
            start = drop_frames;
        }
        let mut emit_frames = produced.saturating_sub(start);
        if let Some(total_cap) = cap_total {
            let remaining_allowed = total_cap.saturating_sub(self.total_out_frames);
            if emit_frames as u64 > remaining_allowed {
                emit_frames = remaining_allowed as usize;
            }
        }
        if emit_frames > 0 {
            let sample_start = start * RESAMPLER_CHANNELS;
            let sample_end = (start + emit_frames) * RESAMPLER_CHANNELS;
            out.extend_from_slice(&self.out_buf[sample_start..sample_end]);
            self.total_out_frames += emit_frames as u64;
        }
        Ok(())
    }
}

/// Decoder-stage sample-rate conversion. Equal rates take the zero-cost bypass.
pub enum ResampleStage {
    Bypass,
    Fft(Box<StereoResampler>),
}

impl ResampleStage {
    pub fn new(src_rate: u32, out_rate: u32) -> Result<Self, AudioError> {
        if src_rate == 0 || out_rate == 0 {
            return Err(AudioError::invalid_argument("sample rates must be > 0"));
        }
        if src_rate == out_rate {
            Ok(Self::Bypass)
        } else {
            Ok(Self::Fft(Box::new(StereoResampler::new(
                src_rate, out_rate,
            )?)))
        }
    }

    pub fn is_bypass(&self) -> bool {
        matches!(self, Self::Bypass)
    }

    pub fn push(&mut self, stereo: &[f32], out: &mut Vec<f32>) -> Result<(), AudioError> {
        match self {
            Self::Bypass => {
                out.clear();
                out.extend_from_slice(stereo);
                Ok(())
            }
            Self::Fft(r) => r.push(stereo, out),
        }
    }

    pub fn finish(&mut self, out: &mut Vec<f32>) -> Result<(), AudioError> {
        match self {
            Self::Bypass => {
                out.clear();
                Ok(())
            }
            Self::Fft(r) => r.finish(out),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine_stereo(rate: u32, freq: f64, seconds: f64, amplitude: f32) -> Vec<f32> {
        let frames = (rate as f64 * seconds).round() as usize;
        let mut v = Vec::with_capacity(frames * 2);
        for n in 0..frames {
            let phase = std::f64::consts::TAU * freq * (n as f64) / f64::from(rate);
            let s = (phase.sin() as f32) * amplitude;
            v.push(s);
            v.push(s * 0.5);
        }
        v
    }

    fn rms(samples: &[f32]) -> f32 {
        if samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = samples.iter().map(|v| f64::from(*v) * f64::from(*v)).sum();
        (sum / samples.len() as f64).sqrt() as f32
    }

    fn estimate_freq_hz(left: &[f32], rate: u32) -> f64 {
        // Positive-going zero crossings on the left channel.
        let mut crossings = 0usize;
        let mut first = None;
        let mut last = None;
        for i in 1..left.len() {
            if left[i - 1] <= 0.0 && left[i] > 0.0 {
                let frac = (-left[i - 1]) / (left[i] - left[i - 1]);
                let pos = (i - 1) as f64 + f64::from(frac);
                if first.is_none() {
                    first = Some(pos);
                }
                last = Some(pos);
                crossings += 1;
            }
        }
        if crossings < 2 {
            return 0.0;
        }
        let span = last.unwrap() - first.unwrap();
        (crossings - 1) as f64 * f64::from(rate) / span
    }

    #[test]
    fn equal_rates_bypass_exactly() {
        let mut stage = ResampleStage::new(48_000, 48_000).unwrap();
        assert!(stage.is_bypass());
        let input = sine_stereo(48_000, 440.0, 0.1, 0.5);
        let mut out = Vec::new();
        stage.push(&input, &mut out).unwrap();
        assert_eq!(out, input);
        out.clear();
        stage.finish(&mut out).unwrap();
        assert!(out.is_empty());
    }

    #[test]
    fn upsample_44k1_to_48k_preserves_length_frequency_and_amplitude() {
        let mut stage = ResampleStage::new(44_100, 48_000).unwrap();
        let input = sine_stereo(44_100, 440.0, 1.0, 0.5);
        let mut out = Vec::new();
        let mut piece = Vec::new();
        // Push in irregular chunk sizes to verify streaming state handling.
        let mut pos = 0usize;
        let chunks = [147, 1000, 1, 2048, 3333, 9999];
        let mut ci = 0usize;
        while pos < input.len() {
            let frames_left = (input.len() - pos) / 2;
            let want = chunks[ci % chunks.len()].min(frames_left);
            ci += 1;
            if want == 0 {
                break;
            }
            stage.push(&input[pos..pos + want * 2], &mut piece).unwrap();
            out.extend_from_slice(&piece);
            pos += want * 2;
        }
        stage.finish(&mut piece).unwrap();
        out.extend_from_slice(&piece);

        let out_frames = out.len() / 2;
        assert!(
            (out_frames as i64 - 48_000).abs() <= 2,
            "expected ~48000 output frames, got {out_frames}"
        );
        let left: Vec<f32> = out.chunks(2).map(|c| c[0]).collect();
        let right: Vec<f32> = out.chunks(2).map(|c| c[1]).collect();
        // Skip the first/last few ms affected by filter edges.
        let body = &left[480..left.len() - 480];
        let freq = estimate_freq_hz(body, 48_000);
        assert!((freq - 440.0).abs() < 1.0, "frequency estimate {freq}");
        let body_rms = rms(body);
        let expected_rms = 0.5 / 2.0f32.sqrt();
        assert!(
            (body_rms - expected_rms).abs() < 0.01,
            "rms {body_rms} vs {expected_rms}"
        );
        let right_body = &right[480..right.len() - 480];
        let right_rms = rms(right_body);
        assert!((right_rms - body_rms * 0.5).abs() < 0.01);
    }

    #[test]
    fn downsample_48k_to_44k1_and_96k_to_48k_work() {
        for (src, dst) in [(48_000u32, 44_100u32), (96_000, 48_000)] {
            let mut stage = ResampleStage::new(src, dst).unwrap();
            let input = sine_stereo(src, 1000.0, 0.5, 0.4);
            let mut out = Vec::new();
            let mut piece = Vec::new();
            stage.push(&input, &mut piece).unwrap();
            out.extend_from_slice(&piece);
            stage.finish(&mut piece).unwrap();
            out.extend_from_slice(&piece);
            let expected = (src as f64 * 0.5 * f64::from(dst) / f64::from(src)).round() as i64;
            let frames = (out.len() / 2) as i64;
            assert!(
                (frames - expected).abs() <= 2,
                "{src}->{dst}: expected {expected}, got {frames}"
            );
            assert!(out.iter().all(|v| v.is_finite()));
            let left: Vec<f32> = out.chunks(2).map(|c| c[0]).collect();
            let body = &left[(dst / 200) as usize..left.len() - (dst / 200) as usize];
            let freq = estimate_freq_hz(body, dst);
            assert!(
                (freq - 1000.0).abs() < 3.0,
                "{src}->{dst}: freq estimate {freq}"
            );
        }
    }

    #[test]
    fn delay_is_compensated_at_start_of_stream() {
        // A constant DC input should produce DC output immediately after the
        // delay is dropped (no leading zero padding of output_delay frames).
        let mut stage = ResampleStage::new(44_100, 48_000).unwrap();
        let mut input = vec![0.25f32; 44_100 * 2];
        // First 2 input frames are a marker impulse.
        input[0] = 0.75;
        input[1] = 0.75;
        let mut out = Vec::new();
        let mut piece = Vec::new();
        stage.push(&input, &mut piece).unwrap();
        out.extend_from_slice(&piece);
        stage.finish(&mut piece).unwrap();
        out.extend_from_slice(&piece);
        let first = out[0];
        // Without delay compensation the first output frames would be ~0.
        assert!(
            first > 0.05,
            "first output sample {first} suggests uncompensated delay"
        );
        assert!(out[2] > 0.05);
    }

    #[test]
    fn empty_input_and_short_input_finish_cleanly() {
        let mut stage = ResampleStage::new(44_100, 48_000).unwrap();
        let mut out = Vec::new();
        stage.push(&[], &mut out).unwrap();
        stage.finish(&mut out).unwrap();
        assert!(out.is_empty());

        let mut stage = ResampleStage::new(44_100, 48_000).unwrap();
        let short = vec![0.1f32; 10]; // 5 frames
        let mut piece = Vec::new();
        stage.push(&short, &mut piece).unwrap();
        stage.finish(&mut piece).unwrap();
        let out = piece;
        let frames = out.len() / 2;
        // round(5 * 48000 / 44100) = 5
        assert!((4..=6).contains(&frames), "short output frames {frames}");
    }

    #[test]
    fn invalid_rates_are_rejected() {
        assert!(ResampleStage::new(0, 48_000).is_err());
        assert!(ResampleStage::new(48_000, 0).is_err());
        assert!(StereoResampler::new(48_000, 48_000).is_err());
    }
}
