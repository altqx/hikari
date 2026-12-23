use std::ops::Range;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, HighlightStyle, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    StrikethroughStyle, Styled as _, StyledText, Subscription, Window, div, px,
};
use hikari_editor_core::{DiffKind, word_diff};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind, ToolButton, control_scope};
use hikari_shell::{I18nHandle, LocaleChanged, active_theme, colour_to_rgba};
use hikari_theme::{Colour, ThemeMetrics};

use crate::review::{
    AiReviewHub, ReviewCurrent, ReviewCurrentChanged, ReviewHubAsk, ReviewHubChanged,
};
use crate::widgets::{ICON_PX, icon, themed_icon};
use crate::{tr_cx, tr_fmt_cx};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffRun {
    Same,
    Removed,
    Added,
}

/// The before → now word diff as one string with styled runs: removed words keep their place.
pub fn word_diff_runs(before: &str, now: &str) -> (String, Vec<(Range<usize>, DiffRun)>) {
    let a: Vec<u16> = before.encode_utf16().collect();
    let b: Vec<u16> = now.encode_utf16().collect();
    let mut text = String::new();
    let mut runs = Vec::new();
    for part in word_diff(&a, &b) {
        let source = if part.kind == DiffKind::Removed {
            &a
        } else {
            &b
        };
        let slice = String::from_utf16_lossy(&source[part.start..part.start + part.length]);
        let start = text.len();
        text.push_str(&slice);
        let kind = match part.kind {
            DiffKind::Same => DiffRun::Same,
            DiffKind::Removed => DiffRun::Removed,
            DiffKind::Added => DiffRun::Added,
        };
        runs.push((start..text.len(), kind));
    }
    (text, runs)
}

fn diff_text(before: &str, now: &str, danger: Colour, success: Colour) -> StyledText {
    let (text, runs) = word_diff_runs(before, now);
    let highlights: Vec<(Range<usize>, HighlightStyle)> = runs
        .into_iter()
        .filter_map(|(range, kind)| match kind {
            DiffRun::Same => None,
            DiffRun::Removed => Some((
                range,
                HighlightStyle {
                    color: Some(colour_to_rgba(danger).into()),
                    strikethrough: Some(StrikethroughStyle {
                        thickness: px(1.0),
                        color: Some(colour_to_rgba(danger).into()),
                    }),
                    ..HighlightStyle::default()
                },
            )),
            DiffRun::Added => Some((
                range,
                HighlightStyle {
                    background_color: Some(colour_to_rgba(success.with_alpha(56)).into()),
                    ..HighlightStyle::default()
                },
            )),
        })
        .collect();
    StyledText::new(text).with_highlights(highlights)
}

/// The strip above the Line text for the active Line's waiting AI change. Embed it in the line
/// editor; it renders nothing while the active Line has no waiting change.
pub struct ReviewStripView {
    hub: Option<Entity<AiReviewHub>>,
    confirming: bool,
    shown: Option<ReviewCurrent>,
    _subs: Vec<Subscription>,
}

impl ReviewStripView {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let hub = AiReviewHub::global(cx);
        let mut subs = Vec::new();
        if let Some(hub) = &hub {
            subs.push(cx.subscribe(hub, |this, hub, _: &ReviewHubChanged, cx| {
                this.follow(&hub, cx);
            }));
            subs.push(
                cx.subscribe(hub, |this, hub, _: &ReviewCurrentChanged, cx| {
                    this.follow(&hub, cx);
                }),
            );
            subs.push(cx.subscribe(hub, |this, _, ask: &ReviewHubAsk, cx| {
                if *ask == ReviewHubAsk::Line && this.shown.is_some() {
                    this.confirming = true;
                    cx.notify();
                }
            }));
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        let shown = hub.as_ref().and_then(|h| h.read(cx).current(cx));
        Self {
            hub,
            confirming: false,
            shown,
            _subs: subs,
        }
    }

    fn follow(&mut self, hub: &Entity<AiReviewHub>, cx: &mut Context<Self>) {
        let now = hub.read(cx).current(cx);
        if now != self.shown {
            self.confirming = false;
            self.shown = now;
            cx.notify();
        }
    }

    pub fn is_visible(&self) -> bool {
        self.shown.is_some()
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        let Some(hub) = self.hub.clone() else {
            return;
        };
        if hub.read(cx).line_edited_since(cx) > 0 {
            self.confirming = true;
            cx.notify();
            return;
        }
        hub.update(cx, |h, cx| h.undo_line(false, cx));
    }

    fn render_strip(
        &self,
        current: &ReviewCurrent,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let success = roles.success();
        let mut title_args = FluentArgs::new();
        title_args.set("arg1", current.caller.as_str());
        let mut of_args = FluentArgs::new();
        of_args.set("arg1", current.index as i64);
        of_args.set("arg2", current.count as i64);
        let hub = self.hub.clone();
        let hub_prev = hub.clone();
        let hub_next = hub.clone();
        let hub_keep = hub.clone();
        let head = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(themed_icon("ai-assistant", ICON_PX, window, cx))
            .child(
                div()
                    .id("reviewStripTitle")
                    .flex_shrink_0()
                    .font_weight(FontWeight::BOLD)
                    .child(tr_fmt_cx(cx, "review-changed-by", &title_args)),
            )
            .child(
                div()
                    .id("reviewStripName")
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(SharedString::from(current.name.clone())),
            )
            .child(
                Button::new("reviewStripUndo", tr_cx(cx, "review-undo"))
                    .icon("undo")
                    .tooltip(tr_cx(cx, "review-undo-ai-change"))
                    .on_click(cx.listener(|this, _, _, cx| this.undo(cx))),
            )
            .child(
                Button::new("reviewStripKeep", tr_cx(cx, "review-keep"))
                    .icon("review-keep")
                    .kind(ButtonKind::Highlighted)
                    .tooltip(tr_cx(cx, "review-keep-ai-change"))
                    .on_click(move |_, _, cx| {
                        if let Some(hub) = &hub_keep {
                            hub.update(cx, |h, cx| h.keep_line(cx));
                        }
                    }),
            )
            .child(
                ToolButton::new(
                    "reviewStripPrevious",
                    "chevron-left",
                    tr_cx(cx, "review-previous-ai-change"),
                )
                .on_click(move |_, _, cx| {
                    if let Some(hub) = &hub_prev {
                        hub.update(cx, |h, cx| h.step(-1, cx));
                    }
                }),
            )
            .child(
                div()
                    .id("reviewStripPosition")
                    .flex_shrink_0()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_fmt_cx(cx, "review-of", &of_args)),
            )
            .child(
                ToolButton::new(
                    "reviewStripNext",
                    "chevron-right",
                    tr_cx(cx, "review-next-ai-change"),
                )
                .on_click(move |_, _, cx| {
                    if let Some(hub) = &hub_next {
                        hub.update(cx, |h, cx| h.step(1, cx));
                    }
                }),
            );
        let mut strip = control_scope(div().id("reviewStrip"))
            .role(gpui::accesskit::Role::Group)
            .aria_label(tr_fmt_cx(cx, "review-changed-by", &title_args))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .pt(px(6.0))
            .pb(px(6.0))
            .pl(px(10.0))
            .pr(px(6.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(colour_to_rgba(success.with_alpha(115)))
            .bg(colour_to_rgba(success.with_alpha(31)))
            .text_color(colour_to_rgba(roles.text()))
            .child(head);
        if current.inserted {
            strip = strip.child(
                div()
                    .id("reviewStripNew")
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "review-the-ai-added-this-line")),
            );
        } else if !current.before.is_empty() || !current.now.is_empty() {
            strip = strip.child(div().id("reviewStripDiff").w_full().child(diff_text(
                &current.before,
                &current.now,
                roles.danger(),
                success,
            )));
        }
        if self.confirming {
            let warning = roles.warning();
            let hub_force = hub.clone();
            strip = strip.child(
                div()
                    .id("reviewStripConfirm")
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(icon(
                        "notice-warning",
                        ICON_PX,
                        warning,
                        warning,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(tr_cx(cx, "review-you-changed-this-line-after")),
                    )
                    .child(
                        Button::new("reviewStripUndoAnyway", tr_cx(cx, "review-undo-anyway"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.confirming = false;
                                cx.notify();
                                if let Some(hub) = &hub_force {
                                    hub.update(cx, |h, cx| h.undo_line(true, cx));
                                }
                            })),
                    )
                    .child(
                        Button::new("reviewStripCancel", tr_cx(cx, "review-cancel")).on_click(
                            cx.listener(|this, _, _, cx| {
                                this.confirming = false;
                                cx.notify();
                            }),
                        ),
                    ),
            );
        }
        strip.into_any_element()
    }
}

impl Render for ReviewStripView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(current) = self.shown.clone() else {
            return div().id("reviewStripHidden").absolute().into_any_element();
        };
        self.render_strip(&current, window, cx)
    }
}

pub fn review_strip(cx: &mut App) -> Entity<ReviewStripView> {
    gpui::AppContext::new(cx, ReviewStripView::new)
}
