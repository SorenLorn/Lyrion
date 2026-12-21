//! M2-B.1 callback consumer lifecycle stress tests.
//!
//! Drives the production `CallbackState::callback` through `CallbackProbe`
//! (no audio hardware) while deliberately delaying control-side draining of
//! retired consumers, filling the retired ring and overflow area, filling the
//! pending queue, and creating hundreds of epochs. Verifies:
//! - no old-epoch PCM leaks into a newer epoch;
//! - no `RingConsumer` is lost (accounting invariant at every callback);
//! - no deadlock/panic and bounded memory (fixed capacities);
//! - everything is released on the control side / explicit teardown.

use lyrion_audio::ring::RingConsumer;
use lyrion_audio::testing::CallbackProbe;

fn drain_all(probe: &mut CallbackProbe) -> usize {
    let mut drained: Vec<RingConsumer> = Vec::new();
    probe.drain_retired_into(&mut drained);
    let count = drained.len();
    // Dropped here on the test (control-side) thread, never in the callback.
    drop(drained);
    count
}

fn value_for(epoch: u64) -> f32 {
    0.02 + 0.01 * ((epoch % 7) as f32)
}

/// Consumers owned by the callback but not visible through public getters
/// (overflow parking area). Must stay within the fixed overflow capacity.
fn parked_consumers(created: usize, retired_drained: usize, probe: &CallbackProbe) -> isize {
    created as isize
        - 1 // the active consumer held by the callback
        - retired_drained as isize
        - probe.retired_len() as isize
        - probe.pending_len() as isize
}

#[test]
fn delayed_control_drain_overflow_pressure_and_epoch_isolation() {
    let rate = 8_000u32;
    let mut probe = CallbackProbe::new(rate, 2, 1.0, 64);
    let mut out = vec![0.0f32; 64 * 2];
    // Adopt the initial epoch-1 consumer; pending ring starts empty.
    probe.render(&mut out);

    let pending_cap = probe.pending_capacity();
    let retired_cap = probe.retired_capacity();
    let overflow_cap = probe.overflow_capacity();
    assert!(overflow_cap >= pending_cap);

    let mut epoch = 1u64;
    let mut created = 1usize;
    let mut retired_drained_total = 0usize;
    let mut saw_retired_full = false;
    let mut saw_overflow_used = false;
    let mut saw_overflow_full = false;
    let mut saw_pending_full = false;
    let mut rendered_frames_total = 0u64;

    // 16 rounds; the control side deliberately delays draining retired
    // consumers until round 8 (and then only periodically), forcing retired
    // ring capacity, overflow capacity and pending backlog all to be hit.
    for round in 0..16usize {
        for _ in 0..pending_cap {
            let next_epoch = epoch + 1;
            let value = value_for(next_epoch);
            if probe.replace_ring_for_epoch(next_epoch, 64, value, value) {
                epoch = next_epoch;
                created += 1;
            } else {
                saw_pending_full = true;
                break;
            }
        }

        let before_adopted = probe.adopted_epoch();
        let before_rendered = probe.frames_rendered();
        let frames = [64usize, 17, 32, 7][round % 4];
        let mut buf = vec![0.0f32; frames * 2];
        probe.render(&mut buf);
        let after_adopted = probe.adopted_epoch();
        let rendered_delta = probe.frames_rendered() - before_rendered;
        rendered_frames_total += rendered_delta;
        assert!(
            after_adopted >= before_adopted,
            "adopted epoch must be monotonic"
        );
        assert!(
            rendered_delta <= frames as u64,
            "frames_rendered advanced beyond callback frames"
        );

        if after_adopted < epoch {
            // The newest epoch has not been adopted yet (retired/overflow full
            // or pending backlog): output must be pure silence, so old PCM can
            // never leak into the newer epoch.
            assert!(
                buf.iter().all(|v| *v == 0.0),
                "round {round}: old-epoch PCM leaked while newest epoch {epoch} not adopted (adopted {after_adopted})"
            );
            assert_eq!(rendered_delta, 0, "silent callback must not advance clock");
        } else {
            // Any non-silent frame must come from the adopted epoch's ring.
            let expected = value_for(after_adopted);
            for sample in &buf {
                assert!(
                    *sample == 0.0 || (*sample - expected).abs() < 1e-5,
                    "round {round}: unexpected PCM sample {sample} (expected {expected} or 0, adopted {after_adopted})"
                );
            }
        }

        saw_retired_full |= probe.retired_len() == retired_cap;
        let parked = parked_consumers(created, retired_drained_total, &probe);
        assert!(
            parked >= 0,
            "round {round}: consumer accounting went negative (lost consumer? parked={parked})"
        );
        assert!(
            parked <= overflow_cap as isize,
            "round {round}: overflow exceeded fixed capacity (parked={parked}, cap={overflow_cap})"
        );
        saw_overflow_used |= parked > 0;
        saw_overflow_full |= parked == overflow_cap as isize;

        if round % 9 == 8 {
            retired_drained_total += drain_all(&mut probe);
            probe.render(&mut out);
            rendered_frames_total += probe.frames_rendered() - before_rendered - rendered_delta;
        }
    }

    // Let the control side drain everything and pump until fully settled.
    for _ in 0..128 {
        retired_drained_total += drain_all(&mut probe);
        probe.render(&mut out);
        let parked = parked_consumers(created, retired_drained_total, &probe);
        if probe.pending_len() == 0 && probe.adopted_epoch() == epoch && parked == 0 {
            break;
        }
    }
    retired_drained_total += drain_all(&mut probe);

    assert!(
        saw_retired_full,
        "stress did not reach retired ring capacity"
    );
    assert!(saw_overflow_used, "stress did not use overflow parking");
    assert!(
        saw_overflow_full,
        "stress did not fill the overflow parking area"
    );
    assert!(saw_pending_full, "stress did not fill the pending ring");
    assert_eq!(probe.pending_len(), 0, "pending consumers left behind");
    assert_eq!(probe.retired_len(), 0, "retired consumers left undrained");
    assert_eq!(probe.adopted_epoch(), epoch, "latest epoch not adopted");
    assert_eq!(
        retired_drained_total,
        created - 1,
        "every consumer except the active one must be handed to the control side"
    );
    assert!(
        created > retired_cap + overflow_cap,
        "stress must exceed retired+overflow capacity (created={created})"
    );
    // Sanity: real PCM was rendered during the stress run.
    assert!(rendered_frames_total > 0);
}

#[test]
fn pending_backlog_is_bounded_and_recovers_completely() {
    let mut probe = CallbackProbe::new(8_000, 2, 1.0, 64);
    let mut out = vec![0.0f32; 64 * 2];
    probe.render(&mut out); // adopt initial consumer
    let pending_cap = probe.pending_capacity();

    let mut epoch = 1u64;
    for _ in 0..pending_cap {
        epoch += 1;
        let value = value_for(epoch);
        assert!(probe.replace_ring_for_epoch(epoch, 64, value, value));
    }
    assert_eq!(probe.pending_len(), pending_cap);
    // Extra publish while backlogged is rejected; consumer stays with control.
    assert!(!probe.replace_ring_for_epoch(epoch + 1, 64, 0.5, 0.5));
    assert_eq!(probe.pending_len(), pending_cap);

    probe.render(&mut out);
    assert_eq!(probe.adopted_epoch(), epoch);
    assert_eq!(probe.pending_len(), 0);
    let expected = value_for(epoch);
    for sample in &out {
        assert!(*sample == 0.0 || (*sample - expected).abs() < 1e-5);
    }
    let retired = drain_all(&mut probe);
    assert_eq!(retired, pending_cap);
    assert_eq!(probe.retired_len(), 0);
}

#[test]
fn interleaved_epochs_output_toggles_and_partial_drains_never_lose_consumers() {
    let mut probe = CallbackProbe::new(8_000, 2, 1.0, 64);
    let mut out = vec![0.0f32; 48 * 2];
    probe.render(&mut out);
    let pending_cap = probe.pending_capacity();
    let overflow_cap = probe.overflow_capacity();

    let mut epoch = 1u64;
    let mut created = 1usize;
    let mut retired_drained = 0usize;
    let mut last_adopted = probe.adopted_epoch();
    let mut rendered_total = 0u64;

    // Deterministic mixed workload: publish variable-size batches, render with
    // variable sizes, toggle output/volume/mute, drain retired intermittently.
    for step in 0..120usize {
        let publish = (step % 7) + 1;
        for _ in 0..publish {
            if probe.pending_len() >= pending_cap {
                break;
            }
            let next_epoch = epoch + 1;
            let value = value_for(next_epoch);
            if probe.replace_ring_for_epoch(next_epoch, 64, value, value) {
                epoch = next_epoch;
                created += 1;
            } else {
                break;
            }
        }
        if step % 11 == 0 {
            probe.set_output_enabled(false);
        } else if step % 11 == 1 {
            probe.set_output_enabled(true);
        }
        if step % 5 == 0 {
            probe.set_volume(0.25 + 0.75 * ((step % 4) as f32 / 3.0));
        }
        if step % 13 == 0 {
            probe.set_muted(step % 26 == 0);
        }
        if step % 17 == 0 {
            retired_drained += drain_all(&mut probe);
        }

        let frames = 1 + (step * 37) % 48;
        let mut buf = vec![0.0f32; frames * 2];
        let before = probe.frames_rendered();
        probe.render(&mut buf);
        let delta = probe.frames_rendered() - before;
        rendered_total += delta;
        assert!(delta <= frames as u64);
        let adopted = probe.adopted_epoch();
        assert!(adopted >= last_adopted);
        last_adopted = adopted;

        let parked = parked_consumers(created, retired_drained, &probe);
        assert!(
            (0..=overflow_cap as isize).contains(&parked),
            "step {step}: consumer accounting out of bounds (parked={parked}, cap={overflow_cap})"
        );
        assert!(probe.pending_len() <= pending_cap);
        assert!(probe.retired_len() <= probe.retired_capacity());
    }

    // Settle everything.
    for _ in 0..256 {
        retired_drained += drain_all(&mut probe);
        probe.render(&mut out);
        let parked = parked_consumers(created, retired_drained, &probe);
        if probe.pending_len() == 0 && probe.adopted_epoch() == epoch && parked == 0 {
            break;
        }
    }
    retired_drained += drain_all(&mut probe);
    assert_eq!(probe.pending_len(), 0);
    assert_eq!(probe.retired_len(), 0);
    assert_eq!(probe.adopted_epoch(), epoch);
    assert_eq!(retired_drained, created - 1);
    assert!(rendered_total > 0);
}
