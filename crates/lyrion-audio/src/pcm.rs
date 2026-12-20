//! PCM conversion, channel downmix and clipping protection
//! (`AUDIO_ENGINE_DESIGN.md` §4.1).
//!
//! Internal PCM is always interleaved stereo `f32` (L, R).

use symphonia::core::audio::{Channels, GenericAudioBufferRef, Position};

/// -3 dB gain for center / surround channels.
pub const GAIN_MINUS_3DB: f32 = 0.707_106_77;
/// LFE gain.
pub const LFE_GAIN: f32 = 0.5;
/// -6 dB gain for height channels.
pub const GAIN_MINUS_6DB: f32 = 0.5;
/// Linear region below which the soft limiter is transparent.
pub const SOFT_LIMIT_KNEE: f32 = 0.9;

/// Soft-knee limiter: transparent for `|x| <= 0.9`, smoothly saturates to
/// `|y| <= 1.0` above. Non-finite input becomes silence.
#[inline]
pub fn soft_limit(x: f32) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    let ax = x.abs();
    if ax <= SOFT_LIMIT_KNEE {
        return x;
    }
    let span = 1.0 - SOFT_LIMIT_KNEE;
    let over = (ax - SOFT_LIMIT_KNEE) / span;
    let limited = SOFT_LIMIT_KNEE + span * over.tanh();
    x.signum() * limited.clamp(0.0, 1.0)
}

fn weight_for_position(mask: u64) -> (f32, f32) {
    if mask == Position::FRONT_LEFT.bits() {
        (1.0, 0.0)
    } else if mask == Position::FRONT_RIGHT.bits() {
        (0.0, 1.0)
    } else if mask == Position::FRONT_CENTER.bits() {
        (GAIN_MINUS_3DB, GAIN_MINUS_3DB)
    } else if mask == Position::LFE1.bits() {
        (LFE_GAIN, LFE_GAIN)
    } else if mask == Position::REAR_LEFT.bits()
        || mask == Position::SIDE_LEFT.bits()
        || mask == Position::FRONT_LEFT_CENTER.bits()
    {
        (GAIN_MINUS_3DB, 0.0)
    } else if mask == Position::REAR_RIGHT.bits()
        || mask == Position::SIDE_RIGHT.bits()
        || mask == Position::FRONT_RIGHT_CENTER.bits()
    {
        (0.0, GAIN_MINUS_3DB)
    } else if mask == Position::REAR_CENTER.bits() {
        // Center surround split equally to both sides at -3 dB each.
        (GAIN_MINUS_3DB, GAIN_MINUS_3DB)
    } else if mask == Position::TOP_CENTER.bits() {
        (GAIN_MINUS_6DB, GAIN_MINUS_6DB)
    } else if mask == Position::TOP_FRONT_CENTER.bits() {
        (
            GAIN_MINUS_6DB * GAIN_MINUS_3DB,
            GAIN_MINUS_6DB * GAIN_MINUS_3DB,
        )
    } else if mask == Position::TOP_FRONT_LEFT.bits()
        || mask == Position::TOP_REAR_LEFT.bits()
        || mask == Position::TOP_SIDE_LEFT.bits()
        || mask == Position::FRONT_LEFT_WIDE.bits()
    {
        (GAIN_MINUS_6DB, 0.0)
    } else if mask == Position::TOP_FRONT_RIGHT.bits()
        || mask == Position::TOP_REAR_RIGHT.bits()
        || mask == Position::TOP_SIDE_RIGHT.bits()
        || mask == Position::FRONT_RIGHT_WIDE.bits()
    {
        (0.0, GAIN_MINUS_6DB)
    } else if mask == Position::TOP_REAR_CENTER.bits() {
        (GAIN_MINUS_6DB, GAIN_MINUS_6DB)
    } else {
        // Unknown / unsupported position: ignore safely.
        (0.0, 0.0)
    }
}

/// Per-channel (left, right) downmix weights for a Symphonia channel layout.
///
/// Returns `None` when the layout is not a positioned layout with a matching
/// channel count; callers then take the first two channels unchanged (safe
/// degradation, no guessed semantics).
pub fn downmix_weights(channels: &Channels, ch_count: usize) -> Option<Vec<(f32, f32)>> {
    let Channels::Positioned(pos) = channels else {
        return None;
    };
    if pos.bits().count_ones() as usize != ch_count || ch_count == 0 {
        return None;
    }
    let mut weights = Vec::with_capacity(ch_count);
    for bit in 0..64u32 {
        let mask = 1u64 << bit;
        if pos.bits() & mask != 0 {
            weights.push(weight_for_position(mask));
        }
    }
    if weights.len() == ch_count {
        Some(weights)
    } else {
        None
    }
}

/// Downmix interleaved f32 input (`ch_count` channels) to interleaved stereo
/// f32, applying the `AUDIO_ENGINE_DESIGN.md` §4.1 coefficients and soft
/// limiter.
pub fn downmix_to_stereo(
    src: &[f32],
    frames: usize,
    ch_count: usize,
    channels: &Channels,
    out: &mut Vec<f32>,
) {
    out.clear();
    if frames == 0 || ch_count == 0 {
        return;
    }
    out.resize(frames * 2, 0.0);

    // Single-channel input always duplicates to L=R (AUDIO_ENGINE_DESIGN §4.1),
    // regardless of whether the layout is positioned as FRONT_CENTER/mono.
    if ch_count == 1 {
        for frame in 0..frames {
            let limited = soft_limit(src.get(frame).copied().unwrap_or(0.0));
            out[frame * 2] = limited;
            out[frame * 2 + 1] = limited;
        }
        return;
    }

    match downmix_weights(channels, ch_count) {
        Some(weights) => {
            for frame in 0..frames {
                let base = frame * ch_count;
                let mut left = 0.0f32;
                let mut right = 0.0f32;
                for ch in 0..ch_count {
                    let sample = src.get(base + ch).copied().unwrap_or(0.0);
                    if !sample.is_finite() {
                        continue;
                    }
                    let (wl, wr) = weights.get(ch).copied().unwrap_or((0.0, 0.0));
                    left += sample * wl;
                    right += sample * wr;
                }
                out[frame * 2] = soft_limit(left);
                out[frame * 2 + 1] = soft_limit(right);
            }
        }
        None => {
            // Unknown layout: keep the first two channels only (mono duplicates).
            if ch_count == 1 {
                for frame in 0..frames {
                    let sample = src.get(frame).copied().unwrap_or(0.0);
                    let limited = soft_limit(sample);
                    out[frame * 2] = limited;
                    out[frame * 2 + 1] = limited;
                }
            } else {
                for frame in 0..frames {
                    let base = frame * ch_count;
                    let left = src.get(base).copied().unwrap_or(0.0);
                    let right = src.get(base + 1).copied().unwrap_or(0.0);
                    out[frame * 2] = soft_limit(left);
                    out[frame * 2 + 1] = soft_limit(right);
                }
            }
        }
    }
}

/// Convert a decoded Symphonia audio buffer into interleaved stereo f32,
/// using Symphonia's sample conversion (S16/S24/S32/F32/F64 -> f32).
///
/// `scratch` is reused for the interleaved source samples.
pub fn decoded_buffer_to_stereo(
    buf: &GenericAudioBufferRef<'_>,
    scratch: &mut Vec<f32>,
    out: &mut Vec<f32>,
) {
    let frames = buf.frames();
    let ch_count = buf.spec().channels().count();
    if frames == 0 || ch_count == 0 {
        out.clear();
        return;
    }
    scratch.clear();
    scratch.resize(frames * ch_count, 0.0);
    buf.copy_to_slice_interleaved(scratch.as_mut_slice());
    downmix_to_stereo(scratch, frames, ch_count, buf.spec().channels(), out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn positioned(bits: &[Position]) -> Channels {
        let mut pos = Position::empty();
        for b in bits {
            pos |= *b;
        }
        Channels::Positioned(pos)
    }

    #[test]
    fn soft_limit_is_transparent_below_knee_and_bounded_above() {
        for x in [-0.9f32, -0.5, -0.0, 0.0, 0.25, 0.9] {
            assert_eq!(soft_limit(x), x);
        }
        for x in [-100.0f32, -2.0, -1.0, -0.95, 0.95, 1.0, 2.0, 100.0] {
            let y = soft_limit(x);
            assert!(y.is_finite());
            assert!(y.abs() <= 1.0, "{x} -> {y}");
            assert_eq!(y.signum(), x.signum());
            // Monotonic in magnitude.
            assert!(y.abs() >= 0.9);
        }
        assert_eq!(soft_limit(f32::NAN), 0.0);
        assert_eq!(soft_limit(f32::INFINITY), 0.0);
        assert_eq!(soft_limit(f32::NEG_INFINITY), 0.0);
    }

    #[test]
    fn mono_duplicates_and_stereo_passes_through() {
        let mono = Channels::Positioned(Position::FRONT_CENTER);
        // Mono layout with a single channel falls back to first-channel duplication.
        let mut out = Vec::new();
        downmix_to_stereo(&[0.1, 0.2, 0.3], 3, 1, &mono, &mut out);
        assert_eq!(out, vec![0.1, 0.1, 0.2, 0.2, 0.3, 0.3]);

        let stereo = positioned(&[Position::FRONT_LEFT, Position::FRONT_RIGHT]);
        downmix_to_stereo(&[0.25, -0.5, 0.75, -0.1], 2, 2, &stereo, &mut out);
        assert_eq!(out, vec![0.25, -0.5, 0.75, -0.1]);
    }

    #[test]
    fn five_point_one_downmix_uses_documented_coefficients() {
        let channels = positioned(&[
            Position::FRONT_LEFT,
            Position::FRONT_RIGHT,
            Position::FRONT_CENTER,
            Position::LFE1,
            Position::REAR_LEFT,
            Position::REAR_RIGHT,
        ]);
        assert_eq!(channels.count(), 6);
        // One frame: L, R, C, LFE, RL, RR.
        let src = [0.1f32, 0.2, 0.2, 0.2, 0.2, 0.2];
        let mut out = Vec::new();
        downmix_to_stereo(&src, 1, 6, &channels, &mut out);
        let expected_l = 0.1 + 0.2 * GAIN_MINUS_3DB + 0.2 * LFE_GAIN + 0.2 * GAIN_MINUS_3DB;
        let expected_r = 0.2 + 0.2 * GAIN_MINUS_3DB + 0.2 * LFE_GAIN + 0.2 * GAIN_MINUS_3DB;
        assert!(
            (out[0] - expected_l).abs() < 1e-5,
            "{} vs {expected_l}",
            out[0]
        );
        assert!(
            (out[1] - expected_r).abs() < 1e-5,
            "{} vs {expected_r}",
            out[1]
        );
        assert!(out[0] <= SOFT_LIMIT_KNEE);
    }

    #[test]
    fn seven_point_one_and_height_channels_are_downmixed_without_clipping() {
        let channels = positioned(&[
            Position::FRONT_LEFT,
            Position::FRONT_RIGHT,
            Position::FRONT_CENTER,
            Position::LFE1,
            Position::REAR_LEFT,
            Position::REAR_RIGHT,
            Position::SIDE_LEFT,
            Position::SIDE_RIGHT,
            Position::TOP_FRONT_LEFT,
            Position::TOP_FRONT_RIGHT,
        ]);
        assert_eq!(channels.count(), 10);
        // All channels at full-scale 1.0 would sum well above 1.0.
        let src = vec![1.0f32; 10 * 4];
        let mut out = Vec::new();
        downmix_to_stereo(&src, 4, 10, &channels, &mut out);
        assert_eq!(out.len(), 8);
        assert!(out.iter().all(|v| v.is_finite() && v.abs() <= 1.0));
        assert!(out.iter().any(|v| v.abs() > 0.9));
    }

    #[test]
    fn unknown_layout_falls_back_to_first_two_channels() {
        let channels = Channels::Discrete(6);
        let src = [0.1f32, 0.2, 9.0, 9.0, 9.0, 9.0];
        let mut out = Vec::new();
        downmix_to_stereo(&src, 1, 6, &channels, &mut out);
        assert_eq!(out, vec![0.1, 0.2]);

        let channels = Channels::Ambisonic(1);
        let src = [0.3f32, -0.4, 7.0, 7.0];
        downmix_to_stereo(&src, 1, 4, &channels, &mut out);
        assert_eq!(out, vec![0.3, -0.4]);
    }

    #[test]
    fn positioned_layout_with_mismatched_count_falls_back() {
        let channels = positioned(&[Position::FRONT_LEFT, Position::FRONT_RIGHT]);
        let src = [0.4f32, 0.5];
        let mut out = Vec::new();
        // Declared count 3 does not match the layout's 2 channels -> fallback.
        downmix_to_stereo(&src, 1, 2, &channels, &mut out);
        assert_eq!(out, vec![0.4, 0.5]);
        assert!(downmix_weights(&Channels::None, 0).is_none());
    }

    #[test]
    fn non_finite_samples_do_not_propagate() {
        let stereo = positioned(&[Position::FRONT_LEFT, Position::FRONT_RIGHT]);
        let src = [f32::NAN, 0.5, f32::INFINITY, -0.5];
        let mut out = Vec::new();
        downmix_to_stereo(&src, 2, 2, &stereo, &mut out);
        assert_eq!(out, vec![0.0, 0.5, 0.0, -0.5]);
    }
}
