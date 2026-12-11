use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hikari_a11y_core::{
    A11yColumnKey, A11yLineKey, FoldState, GridAnnouncementTracker, ViewportWindow,
    VirtualTableCache, VirtualTableSource,
};

struct CountingAllocator;

static COUNTING: AtomicBool = AtomicBool::new(false);
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates directly to `std::alloc::System` while incrementing an atomic counter.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: Forwards unchanged `layout` to the global system allocator.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` and `layout` came from `System.alloc`.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if COUNTING.load(Ordering::Relaxed) {
            ALLOC_CALLS.fetch_add(1, Ordering::Relaxed);
        }
        // SAFETY: `ptr` and `layout` came from `System.alloc`.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator;

struct PanicSource;

impl VirtualTableSource for PanicSource {
    fn table_name(&self) -> String {
        panic!("source must not be queried when accessibility is inactive")
    }
    fn row_count(&self) -> usize {
        0
    }
    fn column_count(&self) -> usize {
        0
    }
    fn column_key(&self, _: usize) -> A11yColumnKey {
        A11yColumnKey(0)
    }
    fn column_title(&self, _: usize) -> String {
        String::new()
    }
    fn line_key(&self, _: usize) -> Option<A11yLineKey> {
        None
    }
    fn row_of_line(&self, _: A11yLineKey) -> Option<usize> {
        None
    }
    fn cell_text(&self, _: usize, _: usize) -> String {
        String::new()
    }
    fn row_state_text(&self, _: usize) -> String {
        String::new()
    }
    fn fold_state(&self, _: usize, _: usize) -> FoldState {
        FoldState::None
    }
    fn is_row_selected(&self, _: usize) -> bool {
        false
    }
    fn hidden_selected_count(&self) -> usize {
        0
    }
    fn shown_selected_count(&self) -> usize {
        0
    }
    fn active_cell(&self) -> Option<(usize, usize)> {
        None
    }
    fn viewport(&self) -> ViewportWindow {
        ViewportWindow::default()
    }
    fn cell_bounds(&self, _: usize, _: usize) -> Option<[f64; 4]> {
        None
    }
}

#[test]
fn inactive_fast_path_allocates_nothing_per_frame() {
    ALLOC_CALLS.store(0, Ordering::SeqCst);
    COUNTING.store(true, Ordering::SeqCst);

    let mut cache = VirtualTableCache::default();
    let mut announcements = GridAnnouncementTracker::new();
    for frame in 0..10_000usize {
        assert!(cache.sync_frame_if_active(false, || PanicSource).is_none());
        assert!(
            announcements
                .on_selection_update_if_active(false, frame % 5, 0, |s, _| format!("{s} selected"))
                .is_none()
        );
    }

    COUNTING.store(false, Ordering::SeqCst);
    assert_eq!(
        ALLOC_CALLS.load(Ordering::SeqCst),
        0,
        "a11y-inactive fast path must allocate zero times per frame"
    );
}
