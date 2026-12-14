use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, Global, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored, deferred, div,
    point, px,
};
use hikari_i18n::FluentArgs;
use hikari_shell::{I18nHandle, LocaleChanged, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

use crate::review::{AiReviewHub, ReviewCheckpoint};
use crate::widgets::{Button, check_box, primary_button};
use crate::{tr_cx, tr_fmt_cx};

struct RestoreDialog {
    turn: u64,
    checkpoint: ReviewCheckpoint,
    also_my_edits: bool,
    also_changed_files: bool,
}

/// The Restore checkpoint dialog, shared by the Review panel and the Agent panel's timeline.
pub struct RestoreCheckpointView {
    dialog: Option<RestoreDialog>,
    _subs: Vec<Subscription>,
}

pub struct RestoreCheckpointHandle(pub Entity<RestoreCheckpointView>);

impl Global for RestoreCheckpointHandle {}

/// Opens the Restore checkpoint dialog for `turn`, as Main.qml's `restoreCheckpointDialog.openFor`.
pub fn open_restore_checkpoint(turn: u64, cx: &mut App) {
    let Some(view) = cx
        .try_global::<RestoreCheckpointHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    let Some(hub) = AiReviewHub::global(cx) else {
        return;
    };
    let checkpoint = hub.read(cx).checkpoint(turn, cx);
    view.update(cx, |v, cx| {
        v.dialog = Some(RestoreDialog {
            turn,
            checkpoint,
            also_my_edits: false,
            also_changed_files: false,
        });
        cx.notify();
    });
}

impl RestoreCheckpointView {
    pub fn install(cx: &mut App) -> Entity<Self> {
        let view = cx.new(|cx: &mut Context<Self>| {
            let mut subs = Vec::new();
            if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
                subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
            }
            Self {
                dialog: None,
                _subs: subs,
            }
        });
        cx.set_global(RestoreCheckpointHandle(view.clone()));
        view
    }

    pub fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    fn render_dialog(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let dialog = self.dialog.as_ref()?;
        let roles = active_theme(cx).roles;
        let mut body = div()
            .id("restoreCheckpointDialog")
            .occlude()
            .w(px(468.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(24.0))
            .bg(colour_to_rgba(roles.panel()))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(
                div()
                    .w(px(420.0))
                    .child(tr_cx(cx, "review-every-ai-change-from-this")),
            );
        for doc in &dialog.checkpoint.documents {
            let mut lines = FluentArgs::new();
            lines.set("count", doc.lines as i64);
            let mut text = tr_fmt_cx(cx, "review-line-s", &lines).to_string();
            if doc.others > 0 {
                let mut others = FluentArgs::new();
                others.set("count", doc.others as i64);
                text = format!(
                    "{text}, {}",
                    tr_fmt_cx(cx, "review-other-change-s", &others)
                );
            }
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(SharedString::from(doc.title.clone())),
                    )
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(text)),
                    ),
            );
        }
        if dialog.checkpoint.files > 0 {
            let mut args = FluentArgs::new();
            args.set("count", dialog.checkpoint.files as i64);
            body = body.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(div().flex_1().child(tr_cx(cx, "review-project-files")))
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_fmt_cx(cx, "review-file-s", &args)),
                    ),
            );
        }
        if dialog.checkpoint.files_changed_since > 0 {
            let mut args = FluentArgs::new();
            args.set("count", dialog.checkpoint.files_changed_since as i64);
            body = body.child(
                check_box(
                    "restoreAlsoChangedFiles",
                    dialog.also_changed_files,
                    true,
                    Some(tr_fmt_cx(cx, "review-also-put-back-file-s", &args)),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(d) = this.dialog.as_mut() {
                        d.also_changed_files = !d.also_changed_files;
                    }
                    cx.notify();
                })),
            );
        }
        let edited = dialog.checkpoint.edited_since();
        if edited > 0 {
            let mut args = FluentArgs::new();
            args.set("count", edited as i64);
            body = body.child(
                check_box(
                    "restoreAlsoMyEdits",
                    dialog.also_my_edits,
                    true,
                    Some(tr_fmt_cx(cx, "review-also-undo-my-edits-to", &args)),
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(d) = this.dialog.as_mut() {
                        d.also_my_edits = !d.also_my_edits;
                    }
                    cx.notify();
                })),
            );
        }
        body = body
            .child(
                div()
                    .w(px(420.0))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_cx(cx, "review-your-other-edits-stay-undo")),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .pt(px(4.0))
                    .child(
                        primary_button(
                            "restoreCheckpointButton",
                            tr_cx(cx, "review-restore"),
                            !dialog.checkpoint.is_empty(),
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            if let Some(d) = this.dialog.take()
                                && let Some(hub) = AiReviewHub::global(cx)
                            {
                                hub.update(cx, |h, cx| {
                                    h.restore(d.turn, d.also_my_edits, d.also_changed_files, cx)
                                });
                            }
                            cx.notify();
                        })),
                    )
                    .child(
                        Button::new("restoreCheckpointCancel", tr_cx(cx, "review-cancel"))
                            .on_click({
                                let this = cx.entity().downgrade();
                                move |_, _, cx| {
                                    let _ = this.update(cx, |v, cx| {
                                        v.dialog = None;
                                        cx.notify();
                                    });
                                }
                            })
                            .render(window, cx),
                    ),
            );
        let viewport = window.viewport_size();
        Some(
            deferred(
                anchored().position(point(px(0.0), px(0.0))).child(
                    div()
                        .id("restoreCheckpointBackdrop")
                        .occlude()
                        .w(viewport.width)
                        .h(viewport.height)
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(colour_to_rgba(roles.background().with_alpha(110)))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(body),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

impl Render for RestoreCheckpointView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_dialog(window, cx)
            .unwrap_or_else(|| div().id("restoreCheckpointClosed").into_any_element())
    }
}
