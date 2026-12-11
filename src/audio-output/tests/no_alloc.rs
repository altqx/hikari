use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use hikari_audio_output::{CallbackTiming, OutputEngine, OutputFormat};

struct CountingAlloc;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: Delegates directly to the system allocator after updating thread-local counters.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        COUNTING.with(|c| {
            if c.get() {
                ALLOCS.with(|n| n.set(n.get() + 1));
            }
        });
        // SAFETY: Forwarding to the system global allocator with the original layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarding to the system global allocator with the original pointer and layout.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// parity: OutputEngine.RenderNeverAllocates
#[test]
fn output_engine_render_never_allocates() {
    const FRAMES: usize = 256;
    const BUFFER: f64 = (FRAMES as f64) / 48_000.0;
    let engine = OutputEngine::new(
        OutputFormat {
            sample_rate: 48_000,
            channels: 2,
        },
        0.02,
        0.1,
    );
    engine.started();
    let data: Vec<f32> = (0..(FRAMES * 2 * 3)).map(|i| 1.0 + i as f32).collect();
    engine.write(&data);
    let mut out = vec![0.0f32; FRAMES * 2];

    ALLOCS.with(|n| n.set(0));
    COUNTING.with(|c| c.set(true));

    for i in 0..6 {
        let s = 10.0 + (i as f64) * BUFFER;
        engine.render(
            &mut out,
            CallbackTiming {
                dac_time: s + 0.05,
                stream_time: s,
                monotonic: s,
                output_underflow: false,
            },
        );
    }
    engine.render(
        &mut out,
        CallbackTiming {
            dac_time: 10.0 + 6.0 * BUFFER + 0.05,
            stream_time: 10.0 + 6.0 * BUFFER,
            monotonic: 10.0 + 6.0 * BUFFER,
            output_underflow: true,
        },
    );
    engine.render(
        &mut out,
        CallbackTiming {
            dac_time: 15.0 + 7.0 * BUFFER + 0.05,
            stream_time: 15.0 + 7.0 * BUFFER,
            monotonic: 15.0 + 7.0 * BUFFER,
            output_underflow: false,
        },
    );
    engine.inject_loss();
    let continued = engine.render(
        &mut out,
        CallbackTiming {
            dac_time: 15.0 + 8.0 * BUFFER + 0.05,
            stream_time: 15.0 + 8.0 * BUFFER,
            monotonic: 15.0 + 8.0 * BUFFER,
            output_underflow: false,
        },
    );

    COUNTING.with(|c| c.set(false));
    let count = ALLOCS.with(Cell::get);
    assert_eq!(count, 0);
    assert!(!continued);
}
