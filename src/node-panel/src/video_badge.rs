use gpui::{
    AnyElement, App, ClickEvent, FontWeight, SharedString, StyledText, Window, accesskit, div,
    prelude::*, px,
};
use hikari_shell::HotkeyWindow;
use hikari_shell::controls::{ControlColours, over, rgba, with_tooltip};

use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{shortcut_text, tr, tr_args};
use crate::widgets::{CONTROL_HEIGHT, Pal};

/// What the video panel shows for Node effects over the picture (`VideoNodeBadge.qml` and the
/// `videoNodeDim` rectangle in Qt's `Main.qml`).
#[derive(Debug, Clone, PartialEq)]
pub struct VideoNodeOverlay {
    /// Show the badge 10 px in from the picture's top-left corner (only while a video is open).
    pub badge: bool,
    /// Cover the picture with black at 40 % opacity under the badge.
    pub dim: bool,
}

/// Whether the video panel shows the badge and the dim now.
pub fn video_node_overlay(cx: &App) -> VideoNodeOverlay {
    let Some(effects) = NodeEffects::try_global(cx) else {
        return VideoNodeOverlay {
            badge: false,
            dim: false,
        };
    };
    let c = effects.read(cx).controller();
    let badge = c.video_preview() || !c.preview_blocked().is_empty();
    let comparing = c.video_preview() && c.comparing_source();
    let dim = badge && !comparing && (c.preview_kept() || c.preview_blocked() == "problems");
    VideoNodeOverlay { badge, dim }
}

/// The badge itself; the video panel places it absolutely over the picture.
pub fn video_node_badge(window: &Window, cx: &mut App) -> Option<AnyElement> {
    let effects = NodeEffects::try_global(cx)?;
    let pal = Pal::of(cx);
    let e = effects.read(cx);
    let c = e.controller();
    let can_compare = c.video_preview();
    let comparing = can_compare && c.comparing_source();
    let blocked = c.preview_blocked();
    let resolution = c.preview_resolution().filter(|r| r.width > 0);
    let kept = c.preview_kept();
    let warns = !comparing && (kept || !blocked.is_empty() || resolution.is_some());
    let number = e.document(cx).map_or(0, |d| c.source_number(d)).to_string();
    let bold = |id: &str| tr(cx, id);
    let (title, text) = if comparing {
        let t = bold("node-effects-source");
        (
            t.clone(),
            tr_args(cx, "node-effects-line-e6f3ab74", &[&t, &number]),
        )
    } else {
        let t = bold("node-effects-preview");
        let text = match blocked {
            "noSource" => tr_args(cx, "node-effects-no-source-line-here", &[&t]),
            "untrusted" => tr_args(cx, "node-effects-off-until-you-trust-this", &[&t]),
            "problems" => tr_args(cx, "node-effects-fix-the-problems-to-see", &[&t]),
            _ => match resolution {
                Some(r) => tr_args(
                    cx,
                    "node-effects-no-script-resolution-apply-sets",
                    &[&t, &r.width.to_string(), &r.height.to_string()],
                ),
                None => tr_args(
                    cx,
                    "node-effects-line-570a0075",
                    &[
                        &t,
                        &number,
                        &tr(
                            cx,
                            if kept {
                                "node-effects-last-run-that-worked"
                            } else {
                                "node-effects-not-applied"
                            },
                        ),
                    ],
                ),
            },
        };
        (t, text)
    };
    let key = {
        let k = shortcut_text(cx, "NODE_GRAPH_COMPARE_SOURCE", HotkeyWindow::NodeGraph);
        if k.is_empty() {
            shortcut_text(cx, "VIDEO_COMPARE_SOURCE", HotkeyWindow::Video)
        } else {
            k
        }
    };
    let tip = if key.is_empty() {
        tr(cx, "node-effects-compare-with-the-source-d5cd1eb2")
    } else {
        tr_args(cx, "node-effects-compare-with-the-source-e7ec67de", &[&key])
    };
    let colour = if warns { pal.muted } else { pal.text };
    let mut font = window.text_style().font();
    let base = font.clone();
    font.weight = FontWeight::SEMIBOLD;
    let mut runs = Vec::new();
    let split = text.find(&title).filter(|_| !title.is_empty());
    let run = |len: usize, f: &gpui::Font| gpui::TextRun {
        len,
        font: f.clone(),
        color: colour.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    match split {
        Some(at) => {
            if at > 0 {
                runs.push(run(at, &base));
            }
            runs.push(run(title.len(), &font));
            let rest = text.len() - at - title.len();
            if rest > 0 {
                runs.push(run(rest, &base));
            }
        }
        None => runs.push(run(text.len(), &base)),
    }
    let dot = if comparing {
        pal.muted
    } else if warns {
        pal.warning
    } else {
        pal.accent
    };
    let colours = ControlColours::active(cx);
    let hover = rgba(over(colours.hover, Some(colours.raised)));
    let down = rgba(over(colours.pressed, Some(colours.raised)));
    let ring = pal.focus;
    let badge = div()
        .id("video-node-badge")
        .role(accesskit::Role::Button)
        .aria_label(text.clone())
        .h(px(CONTROL_HEIGHT))
        .px(px(10.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(CONTROL_HEIGHT / 2.0))
        .bg(pal.raised)
        .border_1()
        .border_color(pal.line)
        .when(can_compare, move |d| {
            d.aria_toggled(comparing.into())
                .tab_index(0)
                .focus_visible(move |s| s.border_color(ring))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(down))
                .on_click(move |_: &ClickEvent, _, cx| {
                    effects.update(cx, |e, cx| {
                        let c = e.controller_mut(cx);
                        let on = !c.comparing_source();
                        c.set_comparing_source(on);
                        e.request(NodeEffectsEvent::Changed, cx);
                    });
                })
        })
        .child(div().size(px(8.0)).rounded(px(4.0)).bg(dot))
        .child(StyledText::new(SharedString::from(text)).with_runs(runs));
    Some(with_tooltip(badge, can_compare.then(|| tip.into())).into_any_element())
}
