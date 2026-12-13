use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use gpui::{Bounds, WindowId as GpuiWindowId, point, px, size};
use hikari_shell::{
    InlineOverlayPlacement, OcclusionRegion, OverlayOcclusion, OverlayOcclusionHandle,
    PrepareOutcome, compute_inline_overlay_bounds, install_shell_globals,
};

#[test]
fn inline_overlay_bounds_clamps_and_auto_flips_above() {
    let viewport = size(px(800.0), px(600.0));
    let overlay_size = size(px(300.0), px(120.0));

    let top_anchor = Bounds {
        origin: point(px(100.0), px(80.0)),
        size: size(px(200.0), px(24.0)),
    };
    let placed = compute_inline_overlay_bounds(
        top_anchor,
        overlay_size,
        InlineOverlayPlacement::Auto,
        viewport,
    );
    assert_eq!(placed.origin.x, px(100.0));
    assert_eq!(placed.origin.y, px(108.0));

    let bottom_anchor = Bounds {
        origin: point(px(650.0), px(540.0)),
        size: size(px(120.0), px(24.0)),
    };
    let flipped = compute_inline_overlay_bounds(
        bottom_anchor,
        overlay_size,
        InlineOverlayPlacement::Auto,
        viewport,
    );
    assert_eq!(flipped.origin.x, px(496.0));
    assert_eq!(flipped.origin.y, px(416.0));
}

#[test]
fn overlay_occlusion_prepare_fallback_timer_fires_once() {
    let fired = Arc::new(AtomicUsize::new(0));
    let fired_inner = Arc::clone(&fired);

    gpui_platform::headless().run(move |cx| {
        install_shell_globals(cx);
        let occ = cx.global::<OverlayOcclusionHandle>().0.clone();
        let win = GpuiWindowId::from(99);
        occ.update(cx, |o, _| {
            o.register_prepare_hook(
                "stalled-webview",
                Arc::new(|_, _, _, _| PrepareOutcome::Pending),
            );
        });
        let fired_cb = Arc::clone(&fired_inner);
        OverlayOcclusion::prepare_and_run(
            &occ,
            win,
            OcclusionRegion::Window,
            Duration::from_millis(15),
            cx,
            move |cx| {
                fired_cb.fetch_add(1, Ordering::Relaxed);
                cx.quit();
            },
        );
        assert_eq!(fired_inner.load(Ordering::Relaxed), 0);
    });

    assert_eq!(fired.load(Ordering::Relaxed), 1);
}
