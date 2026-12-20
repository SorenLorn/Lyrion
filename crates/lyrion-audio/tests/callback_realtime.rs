//! Verifies the M2-A callback hot path has deterministic bounded work:
//! no heap allocations/deallocations, no panics for odd/large buffers, and
//! handles multiple sample formats and channel counts.
//!
//! This uses a swapping/counting global allocator enabled only for the current
//! thread while `ToneRenderer::render` runs; all test allocations happen
//! outside the tracked region.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use lyrion_audio::{PocCounters, ToneRenderer, ToneSpec};

struct CountingAlloc;

thread_local! {
    static TRACK_ALLOC: Cell<bool> = const { Cell::new(false) };
}

static ALLOC_COUNT: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if TRACK_ALLOC.with(|t| t.get()) {
            ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if TRACK_ALLOC.with(|t| t.get()) {
            ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        System.dealloc(ptr, layout)
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if TRACK_ALLOC.with(|t| t.get()) {
            ALLOC_COUNT.fetch_add(1, Ordering::SeqCst);
        }
        System.realloc(ptr, layout, new_size)
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn callback_render_makes_no_allocations_and_handles_arbitrary_sizes() {
    let spec = ToneSpec::new(440.0, 0.15).unwrap();
    let counters = PocCounters::new();

    // Warm up thread-local storage before tracking.
    TRACK_ALLOC.with(|t| t.set(false));

    // Preallocate all buffers before enabling allocation tracking.
    let mut f32_buffer = vec![0.0f32; 480_000];
    let mut f64_buffer = vec![0.0f64; 480_000];
    let mut i16_buffer = vec![0i16; 480_000];
    let mut u16_buffer = vec![0u16; 480_000];
    let mut i32_buffer = vec![0i32; 480_000];

    ALLOC_COUNT.store(0, Ordering::SeqCst);
    TRACK_ALLOC.with(|t| t.set(true));

    for channels in [1usize, 2, 6] {
        let mut renderer = ToneRenderer::new(&spec, 48_000, channels);
        // Odd length not divisible by channels; 0 length; typical and very large buffers.
        for len in [0usize, 7, 1024, 4_096, 48_000, 480_000] {
            renderer.render(&mut f32_buffer[..len], &counters);
            renderer.render(&mut i16_buffer[..len], &counters);
            renderer.render(&mut u16_buffer[..len], &counters);
            renderer.render(&mut i32_buffer[..len], &counters);
            renderer.render(&mut f64_buffer[..len], &counters);
        }
    }

    TRACK_ALLOC.with(|t| t.set(false));
    let allocations = ALLOC_COUNT.load(Ordering::SeqCst);
    assert_eq!(
        allocations, 0,
        "audio callback path must not allocate/deallocate on the audio thread"
    );

    let stats = counters.snapshot();
    assert_eq!(stats.stream_errors, 0);
    assert_eq!(stats.internal_errors, 0);
    assert!(stats.callbacks > 0);
    assert!(stats.frames_submitted > 0);
    // At least one render submitted the full 480_000-frame buffer (channels=1).
    assert!(stats.max_callback_frames >= 480_000);
}
