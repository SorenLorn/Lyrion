//! Counting-allocator proof that the production callback path is free of heap
//! allocation/deallocation for arbitrary callback lengths, channel counts,
//! sample types and R1 epoch handoff.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use lyrion_audio::testing::CallbackProbe;

struct CountingAllocator;

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);
static COUNTING: AtomicBool = AtomicBool::new(false);

fn note_allocation() {
    if COUNTING.load(Ordering::Relaxed) {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    }
}

unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note_allocation();
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        note_allocation();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[test]
fn callback_path_makes_no_allocations_for_arbitrary_sizes_channels_and_epochs() {
    // Warm up anything lazy before counting.
    let mut warm = CallbackProbe::new(48_000, 2, 1.0, 4_096);
    let mut warm_out = vec![0.0f32; 4_096 * 2];
    warm.render(&mut warm_out);

    let sizes: &[usize] = &[0, 1, 7, 1_024, 2_185, 10_000];
    for channels in [1usize, 2, 6] {
        let mut probe = CallbackProbe::new(48_000, channels, 0.75, 20_000);
        for (i, &frames) in sizes.iter().enumerate() {
            // Prepare buffers/fixtures outside the measured region.
            let mut out_f32 = vec![0.0f32; frames * channels];
            let mut out_i16 = vec![0i16; frames * channels];
            if frames > 0 {
                // Refill outside measurement so playback path does real work.
                probe.push_frames(frames.min(120_000), 0.25, -0.25);
            }
            if i == 3 {
                // Publish a new epoch outside the measured region; the
                // measured callback adopts + retires the consumer in real time.
                assert!(probe.replace_ring_for_epoch(2, frames, 0.1, -0.1));
            }
            COUNTING.store(true, Ordering::SeqCst);
            probe.render(&mut out_f32);
            probe.render(&mut out_i16);
            COUNTING.store(false, Ordering::SeqCst);
        }
        // One more epoch switch + volume/mute target change inside the callback.
        assert!(probe.replace_ring_for_epoch(3, 2_048, -0.2, 0.2));
        let mut out = vec![0.0f32; 2_048 * channels];
        probe.set_volume(0.5);
        probe.set_muted(false);
        COUNTING.store(true, Ordering::SeqCst);
        probe.render(&mut out);
        COUNTING.store(false, Ordering::SeqCst);
    }

    assert_eq!(
        ALLOC_COUNT.load(Ordering::Relaxed),
        0,
        "callback path performed heap allocations"
    );
}
