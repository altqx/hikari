use std::alloc::{GlobalAlloc, Layout, System};
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hikari_theme::{BuiltinTheme, IconBridge, ThemePicks, builtin_resolved};

struct CountingAlloc;

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Every method delegates directly to `std::alloc::System` with identical invariants.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: Forwarded unchanged to the system allocator.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

#[test]
fn icon_bridge_cache_hits_allocate_nothing() {
    let bridge = IconBridge::with_default_budget();
    let dark = builtin_resolved(BuiltinTheme::Dark, &ThemePicks::default());
    let colour = dark.roles.text();
    let accent = dark.roles.accent();

    let first = bridge
        .render_image("open-subtitles", 16.0, 16.0, 2.0, colour, accent, false)
        .expect("cold miss renders icon");
    let second = bridge
        .render_image("save", 16.0, 16.0, 2.0, colour, accent, false)
        .expect("second cold miss renders icon");

    let before = ALLOCATIONS.load(Ordering::SeqCst);
    for _ in 0..1_000 {
        let hit_a = bridge
            .render_image(
                black_box("open-subtitles"),
                16.0,
                16.0,
                2.0,
                colour,
                accent,
                false,
            )
            .expect("cache hit a");
        let hit_b = bridge
            .render_image(black_box("save"), 16.0, 16.0, 2.0, colour, accent, false)
            .expect("cache hit b");
        assert!(Arc::ptr_eq(&first, &hit_a));
        assert!(Arc::ptr_eq(&second, &hit_b));
        black_box((hit_a, hit_b));
    }
    let after = ALLOCATIONS.load(Ordering::SeqCst);

    assert_eq!(
        after - before,
        0,
        "expected 0 heap allocations on 2,000 cache hits"
    );
    let stats = bridge.stats();
    assert_eq!(stats.hits, 2_000);
    assert_eq!(stats.misses, 2);
    assert_eq!(stats.renders, 2);
}
