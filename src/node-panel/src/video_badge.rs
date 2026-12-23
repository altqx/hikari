use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, BorrowAppContext as _, ClickEvent, Context, Entity, FontWeight,
    Render, SharedString, StyledText, Subscription, Window, WindowId, accesskit, div, prelude::*,
    px,
};
use hikari_shell::controls::{ControlColours, over, rgba, with_tooltip};
use hikari_shell::{
    CommandAvailability, CommandRegistry, CompareKey, HotkeyWindow, LocaleDirectionExt as _,
    VideoCover, VideoCoverHandle, command_window,
};

use crate::controller::NodeEffectsController;
use crate::state::{NodeEffects, NodeEffectsEvent};
use crate::text::{shortcut_text, tr, tr_args};
use crate::widgets::{CONTROL_HEIGHT, Pal};

const COMMAND_COMPARE_SOURCE: &str = "VIDEO_COMPARE_SOURCE";
const DIM: u32 = 0x0000_0066;
const BADGE_INSET: f32 = 10.0;
const TEXT_GAP: f32 = 12.0;

/// Shows Node effects over the Video panel's picture and connects its compare key and command.
pub fn install_video_node_cover(cx: &mut App) {
    cx.set_global(VideoCoverHandle(Rc::new(NodeCover)));
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let can_compare =
        |cx: &App| NodeEffects::active(cx).is_some_and(|e| e.read(cx).controller().video_preview());
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(COMMAND_COMPARE_SOURCE, |_, window, cx| {
            let shell = command_window(window.as_deref(), cx);
            if let Some(effects) = shell.and_then(|shell| NodeEffects::in_window(shell, cx)) {
                toggle_comparing(&effects, cx);
            }
            Ok(serde_json::Value::Null)
        });
        registry.set_availability(COMMAND_COMPARE_SOURCE, move |cx| {
            if can_compare(cx) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
    });
}

fn change_comparing(
    effects: &Entity<NodeEffects>,
    cx: &mut App,
    change: impl FnOnce(&mut NodeEffectsController),
) {
    effects.update(cx, |e, cx| {
        change(e.controller_mut(cx));
        e.request(NodeEffectsEvent::Changed, cx);
    });
}

fn toggle_comparing(effects: &Entity<NodeEffects>, cx: &mut App) {
    change_comparing(effects, cx, |c| {
        c.set_comparing_source(!c.comparing_source())
    });
}

struct NodeCover;

impl VideoCover for NodeCover {
    fn view(&self, window: WindowId, cx: &mut App) -> AnyView {
        let effects = NodeEffects::of_id(window, cx);
        cx.new(|cx| NodeCoverView {
            _changed: cx.observe(&effects, |_, _, cx| cx.notify()),
            effects,
        })
        .into()
    }

    fn text_top(&self, window: WindowId, cx: &App) -> Option<f32> {
        let effects = NodeEffects::try_of_id(window, cx)?;
        shows_badge(effects.read(cx).controller()).then_some(CONTROL_HEIGHT + TEXT_GAP)
    }

    fn compare_key(&self, key: CompareKey, window: WindowId, cx: &mut App) -> bool {
        let Some(effects) = NodeEffects::try_of_id(window, cx) else {
            return false;
        };
        if !effects.read(cx).controller().video_preview() {
            return false;
        }
        change_comparing(&effects, cx, |c| match key {
            CompareKey::Pressed => c.compare_key_pressed(false),
            CompareKey::Released => c.compare_key_released(false),
            CompareKey::Cancelled => c.cancel_compare_hold(),
        });
        true
    }
}

struct NodeCoverView {
    effects: Entity<NodeEffects>,
    _changed: Subscription,
}

impl Render for NodeCoverView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cover = div().size_full().relative();
        let c = self.effects.read(cx).controller();
        if !shows_badge(c) {
            return cover;
        }
        cover
            .when(dims_picture(c), |d| {
                d.child(div().absolute().inset_0().bg(gpui::rgba(DIM)))
            })
            .child(
                div()
                    .absolute()
                    .top(px(BADGE_INSET))
                    .left(px(BADGE_INSET))
                    .child(video_node_badge(self.effects.clone(), window, cx)),
            )
    }
}

fn shows_badge(c: &NodeEffectsController) -> bool {
    c.video_preview() || !c.preview_blocked().is_empty()
}

fn dims_picture(c: &NodeEffectsController) -> bool {
    let comparing = c.video_preview() && c.comparing_source();
    !comparing && (c.preview_kept() || c.preview_blocked() == "problems")
}

fn video_node_badge(effects: Entity<NodeEffects>, window: &Window, cx: &mut App) -> AnyElement {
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
            shortcut_text(cx, COMMAND_COMPARE_SOURCE, HotkeyWindow::Video)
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
        .flex_row_for(pal.dir)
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
                .occlude()
                .on_click(move |_: &ClickEvent, _, cx| toggle_comparing(&effects, cx))
        })
        .child(div().size(px(8.0)).rounded(px(4.0)).bg(dot))
        .child(StyledText::new(SharedString::from(text)).with_runs(runs));
    with_tooltip(badge, can_compare.then(|| tip.into())).into_any_element()
}
