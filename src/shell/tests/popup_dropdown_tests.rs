use std::sync::{Arc, Mutex};

use gpui::{
    Bounds, Context, Point, Render, Size, TestAppContext, VisualTestContext, Window, div,
    prelude::*, px,
};
use hikari_shell::{
    OverlayOcclusionHandle, PopupDropdownGeometry, PopupDropdownOutcome, PopupDropdownSpec,
    PopupDropdownState, PopupPlacementSide, install_shell_globals, open_popup_dropdown,
};
use hikari_theme::ThemeMetrics;

struct DummyDialogView;

impl Render for DummyDialogView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[test]
fn sixty_item_dropdown_extends_beyond_small_dialog_and_stays_on_screen() {
    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(1280.0), px(720.0)),
    };
    let dialog = Bounds {
        origin: Point::new(px(400.0), px(120.0)),
        size: Size::new(px(260.0), px(110.0)),
    };
    let anchor = Bounds {
        origin: Point::new(px(416.0), px(136.0)),
        size: Size::new(px(180.0), px(28.0)),
    };

    let items: Vec<String> = (1..=60)
        .map(|i| {
            if i == 42 {
                "Item 42 — an intentionally wide dropdown option label that exceeds anchor width"
                    .to_owned()
            } else {
                format!("Item {i:02}")
            }
        })
        .collect();
    let state = PopupDropdownState::new(items, Some(0));
    let longest_w = state.max_item_width_estimate(8.5);
    let layout = PopupDropdownGeometry::place(
        anchor,
        state.items().len(),
        longest_w,
        screen,
        px(ThemeMetrics::CONTROL_HEIGHT),
        state.filters(),
    );

    assert!(state.filters());
    assert_eq!(layout.side, PopupPlacementSide::Below);
    assert!(
        layout.bounds.size.height > dialog.size.height,
        "popup height {:?} must exceed small dialog height {:?}",
        layout.bounds.size.height,
        dialog.size.height
    );
    assert!(
        layout.bounds.size.width > anchor.size.width,
        "popup width {:?} must grow for longest item beyond anchor {:?}",
        layout.bounds.size.width,
        anchor.size.width
    );
    assert!(layout.bounds.origin.x >= screen.origin.x);
    assert!(layout.bounds.origin.y >= screen.origin.y);
    assert!(layout.bounds.origin.x + layout.bounds.size.width <= screen.size.width);
    assert!(layout.bounds.origin.y + layout.bounds.size.height <= screen.size.height);
    assert!(layout.scrollable);
}

#[test]
fn popup_flips_above_near_bottom_edge_and_clamps_near_right_edge() {
    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(800.0), px(600.0)),
    };
    let anchor = Bounds {
        origin: Point::new(px(680.0), px(540.0)),
        size: Size::new(px(110.0), px(28.0)),
    };
    let layout = PopupDropdownGeometry::place(
        anchor,
        20,
        px(280.0),
        screen,
        px(ThemeMetrics::CONTROL_HEIGHT),
        true,
    );

    assert_eq!(layout.side, PopupPlacementSide::Above);
    assert!(layout.bounds.origin.y + layout.bounds.size.height <= anchor.origin.y + px(1.0));
    assert!(layout.bounds.origin.y >= screen.origin.y);
    assert!(layout.bounds.origin.x + layout.bounds.size.width <= screen.size.width);
}

#[test]
fn state_reaches_every_item_of_sixty_via_navigation_and_filtering() {
    let items: Vec<String> = (1..=60).map(|i| format!("Option {i:02}")).collect();
    let mut state = PopupDropdownState::new(items, Some(0));
    let visible = 12;

    state.move_end(visible);
    assert_eq!(state.highlighted(), Some(59));
    assert!(state.scroll_offset() <= 59 && 59 < state.scroll_offset() + visible);

    state.move_home(visible);
    assert_eq!(state.highlighted(), Some(0));
    assert_eq!(state.scroll_offset(), 0);

    state.set_ime_composing(Some("5".to_owned()));
    assert_eq!(state.filter(), "");
    state.commit_ime("59");
    assert_eq!(state.filter(), "59");
    assert_eq!(state.matches(), vec![58]);
    assert_eq!(state.confirm(), Some(58));
    assert_eq!(state.selected_text(), Some("Option 59"));
}

#[test]
fn short_list_uses_typeahead_without_filter_bar() {
    let mut state = PopupDropdownState::new(
        vec![
            "alpha".into(),
            "beta".into(),
            "bravo".into(),
            "gamma".into(),
        ],
        Some(0),
    );
    assert!(!state.filters());
    assert!(state.typeahead_char('b', 4));
    assert_eq!(state.highlighted(), Some(1));
    assert!(state.typeahead_char('r', 4));
    assert_eq!(state.highlighted(), Some(2));
    assert_eq!(state.confirm(), Some(2));
}

#[gpui::test]
async fn sixty_item_popup_opens_as_separate_window_larger_than_small_dialog(
    cx: &mut TestAppContext,
) {
    cx.update(install_shell_globals);

    let dialog_bounds = Bounds {
        origin: Point::new(px(120.0), px(80.0)),
        size: Size::new(px(260.0), px(110.0)),
    };
    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(1280.0), px(720.0)),
    };

    let dialog_win = cx.add_window(|_window, _cx| DummyDialogView);
    let anchor_screen = Bounds {
        origin: Point::new(px(136.0), px(96.0)),
        size: Size::new(px(180.0), px(28.0)),
    };

    let items: Vec<String> = (1..=60).map(|i| format!("Script Option {i:02}")).collect();
    let outcome = Arc::new(Mutex::new(None));
    let outcome_cb = Arc::clone(&outcome);

    let task = cx.update(|cx| {
        open_popup_dropdown(
            PopupDropdownSpec::new(items, Some(0), anchor_screen, screen, "Dropdown"),
            move |res, _| {
                *outcome_cb.lock().unwrap() = Some(res);
            },
            cx,
        )
    });
    let handle = task.await.expect("popup dropdown window opens");

    assert_ne!(handle.window.window_id(), dialog_win.window_id());
    assert!(
        handle.layout.bounds.size.height > dialog_bounds.size.height,
        "popup height {:?} must exceed small dialog height {:?}",
        handle.layout.bounds.size.height,
        dialog_bounds.size.height
    );
    assert!(handle.layout.bounds.origin.y + handle.layout.bounds.size.height <= screen.size.height);

    let mut visual = VisualTestContext::from_window(handle.window.into(), cx);
    visual.update(|window, cx| {
        handle.view.update(cx, |view, cx| {
            view.handle_key("end", None, window, cx);
            assert_eq!(view.state().highlighted(), Some(59));
            view.handle_key("enter", None, window, cx);
        });
    });
    cx.run_until_parked();

    assert_eq!(
        *outcome.lock().unwrap(),
        Some(PopupDropdownOutcome::Selected(59))
    );
}

#[gpui::test]
async fn programmatic_remove_window_releases_overlay_occlusion(cx: &mut TestAppContext) {
    cx.update(install_shell_globals);

    let screen = Bounds {
        origin: Point::new(px(0.0), px(0.0)),
        size: Size::new(px(1280.0), px(720.0)),
    };
    let anchor = Bounds {
        origin: Point::new(px(100.0), px(100.0)),
        size: Size::new(px(160.0), px(28.0)),
    };
    let items: Vec<String> = (1..=8).map(|i| format!("Item {i}")).collect();
    let task = cx.update(|cx| {
        open_popup_dropdown(
            PopupDropdownSpec::new(items, Some(0), anchor, screen, "Dropdown"),
            |_, _| {},
            cx,
        )
    });
    let handle = task.await.expect("popup dropdown window opens");
    let win_id = handle.window.window_id();

    let mut visual = VisualTestContext::from_window(handle.window.into(), cx);
    let _ = visual.refresh();
    cx.run_until_parked();

    let active_while_open = cx.update(|cx| {
        cx.global::<OverlayOcclusionHandle>()
            .0
            .read(cx)
            .active_count(win_id)
    });
    assert!(
        active_while_open > 0,
        "popup dropdown must register global OverlayOcclusion while open"
    );

    let _ = cx.update(|cx| {
        handle
            .window
            .update(cx, |_, window, _| window.remove_window())
    });
    cx.run_until_parked();

    let active_after_remove = cx.update(|cx| {
        cx.global::<OverlayOcclusionHandle>()
            .0
            .read(cx)
            .active_count(win_id)
    });
    assert_eq!(
        active_after_remove, 0,
        "programmatic remove_window must release OverlayOcclusion via on_release"
    );
}
