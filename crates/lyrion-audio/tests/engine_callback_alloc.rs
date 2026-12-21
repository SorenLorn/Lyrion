//! Counting-allocator proof for the production real-time callback path.
//!
//! Counters are thread-local and only enabled on the thread that invokes
//! `CallbackState::callback` (through `CallbackProbe::render`). Allocations
//! made by the test harness, assertions, other test threads or the Rust test
//! runner on other threads are therefore not attributed to the callback.
//! `alloc`, `alloc_zeroed`, `realloc` and `dealloc` are counted separately.
//!
//! The callback is expected to perform **zero allocations and zero
//! deallocations** on every path, including R1 epoch adoption, retired-ring
//! full / overflow parking, volume ramp and arbitrary callback lengths.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use lyrion_audio::testing::CallbackProbe;

thread_local! {
    static COUNTING_ENABLED: Cell<bool> = const { Cell::new(false) };
    static ALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static ALLOC_ZEROED_COUNT: Cell<usize> = const { Cell::new(0) };
    static REALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
    static DEALLOC_COUNT: Cell<usize> = const { Cell::new(0) };
}

fn record(counter: &'static std::thread::LocalKey<Cell<usize>>) {
    let enabled = COUNTING_ENABLED
        .try_with(|enabled| enabled.get())
        .unwrap_or(false);
    if enabled {
        let _ = counter.try_with(|value| value.set(value.get() + 1));
    }
}

struct CountingAllocator;

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(&ALLOC_COUNT);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(&ALLOC_ZEROED_COUNT);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record(&DEALLOC_COUNT);
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record(&REALLOC_COUNT);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    alloc: usize,
    alloc_zeroed: usize,
    realloc: usize,
    dealloc: usize,
}

fn reset_counts() {
    let _ = ALLOC_COUNT.try_with(|c| c.set(0));
    let _ = ALLOC_ZEROED_COUNT.try_with(|c| c.set(0));
    let _ = REALLOC_COUNT.try_with(|c| c.set(0));
    let _ = DEALLOC_COUNT.try_with(|c| c.set(0));
}

fn set_enabled(enabled: bool) {
    let _ = COUNTING_ENABLED.try_with(|c| c.set(enabled));
}

fn snapshot() -> Counts {
    let get =
        |key: &'static std::thread::LocalKey<Cell<usize>>| key.try_with(|c| c.get()).unwrap_or(0);
    Counts {
        alloc: get(&ALLOC_COUNT),
        alloc_zeroed: get(&ALLOC_ZEROED_COUNT),
        realloc: get(&REALLOC_COUNT),
        dealloc: get(&DEALLOC_COUNT),
    }
}

/// Run `f` on the current thread with counting enabled; returns `f`'s result
/// and the allocation/deallocation counts recorded on this thread only.
fn measure<R>(f: impl FnOnce() -> R) -> (R, Counts) {
    reset_counts();
    set_enabled(true);
    let result = f();
    set_enabled(false);
    let counts = snapshot();
    (result, counts)
}

#[test]
fn counting_allocator_tracks_all_four_operations() {
    // Sanity check that alloc/dealloc are instrumented.
    let (_, counts) = measure(|| {
        let buffer: Vec<u8> = Vec::with_capacity(64);
        std::hint::black_box(&buffer);
        drop(buffer);
    });
    assert_eq!(counts.alloc, 1, "expected one alloc, got {counts:?}");
    assert_eq!(counts.dealloc, 1, "expected one dealloc, got {counts:?}");
    assert_eq!(
        counts.alloc_zeroed, 0,
        "unexpected alloc_zeroed: {counts:?}"
    );
    assert_eq!(counts.realloc, 0, "unexpected realloc: {counts:?}");

    // alloc_zeroed path (zeroed allocation of a non-const size).
    let size = std::hint::black_box(1024usize);
    let (_, zeroed) = measure(|| {
        let buffer: Vec<u8> = vec![0u8; size];
        std::hint::black_box(&buffer);
    });
    assert!(
        zeroed.alloc_zeroed >= 1,
        "expected alloc_zeroed, got {zeroed:?}"
    );
    assert_eq!(zeroed.dealloc, 1, "expected dealloc, got {zeroed:?}");

    // realloc path.
    let target = std::hint::black_box(4096usize);
    let (_, reallocated) = measure(|| {
        let mut buffer: Vec<u8> = Vec::with_capacity(16);
        buffer.resize(target, 1);
        std::hint::black_box(&buffer);
    });
    assert!(
        reallocated.realloc >= 1,
        "expected realloc, got {reallocated:?}"
    );
    assert!(
        reallocated.dealloc >= 1,
        "expected dealloc after realloc, got {reallocated:?}"
    );
}

#[test]
fn counters_are_isolated_per_thread() {
    // Counting is thread-local: allocations on other threads must not be
    // attributed to the measured callback thread.
    let noisy = std::thread::spawn(|| {
        for _ in 0..2_000 {
            let buffer = vec![1u8; 512];
            std::hint::black_box(&buffer);
        }
    });
    let (_, counts) = measure(|| {
        let buffer: Vec<u8> = Vec::with_capacity(32);
        std::hint::black_box(&buffer);
    });
    noisy.join().expect("noisy thread");
    assert_eq!(counts.alloc, 1, "other threads polluted counts: {counts:?}");
    assert_eq!(
        counts.dealloc, 1,
        "other threads polluted counts: {counts:?}"
    );
}

#[test]
fn callback_path_makes_no_allocations_or_deallocations_for_arbitrary_sizes_channels_and_epochs() {
    // Warm up lazy state outside the measured region.
    {
        let mut warm = CallbackProbe::new(48_000, 2, 1.0, 4_096);
        let mut warm_out = vec![0.0f32; 4_096 * 2];
        warm.render(&mut warm_out);
    }

    let sizes: &[usize] = &[0, 1, 7, 1_024, 2_185, 10_000];
    for channels in [1usize, 2, 6] {
        let mut probe = CallbackProbe::new(48_000, channels, 0.75, 20_000);
        for (i, &frames) in sizes.iter().enumerate() {
            // Prepare buffers/fixtures and publish epochs outside measurement.
            let mut out_f32 = vec![0.0f32; frames * channels];
            let mut out_i16 = vec![0i16; frames * channels];
            if frames > 0 {
                probe.push_frames(frames.min(120_000), 0.25, -0.25);
            }
            if i == 3 {
                assert!(probe.replace_ring_for_epoch(2, frames, 0.1, -0.1));
            }
            // Only `CallbackState::callback` runs inside the measured region.
            let (_, c_f32) = measure(|| probe.render(&mut out_f32));
            assert_eq!(
                c_f32,
                Counts::default(),
                "channels={channels} frames={frames} f32 callback touched heap: {c_f32:?}"
            );
            let (_, c_i16) = measure(|| probe.render(&mut out_i16));
            assert_eq!(
                c_i16,
                Counts::default(),
                "channels={channels} frames={frames} i16 callback touched heap: {c_i16:?}"
            );
        }
        // Epoch switch + volume/mute target change inside the callback.
        assert!(probe.replace_ring_for_epoch(3, 2_048, -0.2, 0.2));
        let mut out = vec![0.0f32; 2_048 * channels];
        probe.set_volume(0.5);
        probe.set_muted(false);
        let (_, counts) = measure(|| probe.render(&mut out));
        assert_eq!(
            counts,
            Counts::default(),
            "channels={channels} epoch/volume callback touched heap: {counts:?}"
        );
    }
}

#[test]
fn callback_with_full_retired_ring_and_overflow_makes_no_allocations_or_deallocations() {
    let sample_rate = 8_000u32;
    let mut probe = CallbackProbe::new(sample_rate, 2, 1.0, 64);
    let pending_cap = probe.pending_capacity();
    let retired_cap = probe.retired_capacity();
    let mut out = vec![0.0f32; 32 * 2];
    // Adopt the initial epoch-1 consumer outside measurement so the pending
    // ring starts empty before the batches below.
    probe.render(&mut out);
    let mut epoch = 1u64;

    // Fill the retired ring to capacity (all outside the measured region).
    while probe.retired_len() < retired_cap {
        for _ in 0..pending_cap {
            epoch += 1;
            assert!(probe.replace_ring_for_epoch(epoch, 64, 0.1, 0.1));
        }
        probe.render(&mut out);
    }
    assert_eq!(probe.retired_len(), retired_cap);

    // Batch A: fills 32 of 34 overflow slots.
    for _ in 0..pending_cap {
        epoch += 1;
        assert!(probe.replace_ring_for_epoch(epoch, 64, 0.1, 0.1));
    }
    probe.render(&mut out);

    // Batch B: measured callback parks the remaining 2 overflow slots, then
    // stops adopting because both retired ring and overflow are full. It must
    // not allocate, free, block or drop the pending consumers.
    let epoch_before_b = epoch;
    for _ in 0..pending_cap {
        epoch += 1;
        assert!(probe.replace_ring_for_epoch(epoch, 64, 0.75, 0.75));
    }
    let (_, blocked) = measure(|| probe.render(&mut out));
    assert_eq!(
        blocked,
        Counts::default(),
        "overflow-full callback touched heap: {blocked:?}"
    );
    assert_eq!(probe.adopted_epoch(), epoch_before_b + 2);
    assert!(
        out.iter().all(|v| *v == 0.0),
        "blocked epoch must be silent"
    );

    // Control thread drains retired consumers outside the measured region.
    let mut drained = Vec::new();
    probe.drain_retired_into(&mut drained);
    assert_eq!(drained.len(), retired_cap);
    drop(drained);

    // Measured callback flushes overflow into the retired ring and adopts all
    // remaining pending consumers up to the newest epoch.
    let (_, flushed) = measure(|| probe.render(&mut out));
    assert_eq!(
        flushed,
        Counts::default(),
        "overflow-flush callback touched heap: {flushed:?}"
    );
    assert_eq!(probe.adopted_epoch(), epoch);
    assert_eq!(probe.pending_len(), 0);
    assert!(
        out.iter().all(|v| (*v - 0.75).abs() < 1e-5),
        "expected newest-epoch PCM without old-epoch leakage"
    );

    // Every consumer except the active one was handed to the control side.
    let mut total_retired = retired_cap;
    let mut more = Vec::new();
    probe.drain_retired_into(&mut more);
    total_retired += more.len();
    drop(more);
    assert_eq!(total_retired, (epoch - 1) as usize);
}
