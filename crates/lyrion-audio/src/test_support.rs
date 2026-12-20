//! Test-only helpers (generated WAV fixtures, callback probe). Not part of
//! the product API; hidden from documentation.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub fn temp_wav_path(prefix: &str) -> PathBuf {
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut path = std::env::temp_dir();
    path.push(format!(
        "lyrion-audio-test-{}-{}-{}.wav",
        std::process::id(),
        prefix,
        id
    ));
    let _ = std::fs::remove_file(&path);
    path
}

pub fn write_pcm16_wav(path: &std::path::Path, rate: u32, channels: u16, samples: &[i16]) {
    let data_len = samples.len() * 2;
    let block_align = channels * 2;
    let byte_rate = rate * u32::from(block_align);
    let mut bytes = Vec::with_capacity(44 + data_len);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&((36 + data_len) as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVE");
    bytes.extend_from_slice(b"fmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&byte_rate.to_le_bytes());
    bytes.extend_from_slice(&block_align.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in samples {
        bytes.extend_from_slice(&s.to_le_bytes());
    }
    std::fs::write(path, bytes).expect("write wav fixture");
}

pub fn write_sine_wav(
    path: &std::path::Path,
    rate: u32,
    channels: u16,
    freq_hz: f64,
    amplitude: f32,
    seconds: f64,
) {
    let frames = (f64::from(rate) * seconds).round() as usize;
    let mut samples = Vec::with_capacity(frames * usize::from(channels));
    for n in 0..frames {
        let phase = std::f64::consts::TAU * freq_hz * (n as f64) / f64::from(rate);
        let value = (phase.sin() as f32) * amplitude * 32767.0;
        let sample = value.round().clamp(-32768.0, 32767.0) as i16;
        for _ in 0..channels {
            samples.push(sample);
        }
    }
    write_pcm16_wav(path, rate, channels, &samples);
}
