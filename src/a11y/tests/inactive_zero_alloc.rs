use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicUsize, Ordering};

use gpui::{
    AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window, div, prelude::*,
};
use hikari_a11y::core::{
    A11yColumnKey, A11yLineKey, FoldState, LivePoliteness, PendingAnnouncement, ViewportWindow,
    VirtualTableSource,
};
use hikari_a11y::{
    AnnouncementHost, TextRunsA11y, VirtualTableA11yState, attach_virtual_table_a11y,
};

struct CountingAllocator;

thread_local! {
    static COUNTING: Cell<bool> = const { Cell::new(false) };
}
static ALLOC_CALLS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: Delegates directly to `std::alloc::System` while counting allocations on the test thread.
unsafe impl GlobalAlloc for CountingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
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
        if COUNTING.try_with(Cell::get).unwrap_or(false) {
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
        panic!("source must not be built when accessibility is inactive")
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

struct EmptyView {
    state: Entity<VirtualTableA11yState>,
    announcements: Entity<AnnouncementHost>,
}

impl Render for EmptyView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[gpui::test]
fn gpui_bridge_inactive_fast_paths_allocate_nothing(cx: &mut TestAppContext) {
    let (view, cx) = cx.add_window_view(|_, cx| EmptyView {
        state: cx.new(|_| VirtualTableA11yState::new()),
        announcements: cx.new(|_| AnnouncementHost::new()),
    });

    cx.update(|window, cx| {
        assert!(!window.is_a11y_active());
        let state = view.read(cx).state.clone();
        let announcements = view.read(cx).announcements.clone();
        let mut container = div().id("grid");

        ALLOC_CALLS.store(0, Ordering::SeqCst);
        COUNTING.with(|c| c.set(true));

        for _ in 0..1_000 {
            container = attach_virtual_table_a11y(
                container,
                window,
                cx,
                state.clone(),
                || PanicSource,
                |_, _, _| {},
            );
            assert!(
                TextRunsA11y::capture_if_active(window, || "Hello world", Some((0, 5)), |_| None)
                    .is_none()
            );
            announcements.update(cx, |host, cx| {
                host.announce_if_active(
                    window,
                    || {
                        Some(PendingAnnouncement {
                            text: String::from("1 selected"),
                            politeness: LivePoliteness::Polite,
                        })
                    },
                    cx,
                );
            });
        }

        COUNTING.with(|c| c.set(false));
        let allocs = ALLOC_CALLS.load(Ordering::SeqCst);
        assert_eq!(
            allocs, 0,
            "GPUI bridge inactive fast paths must perform zero heap allocations"
        );
    });
}
