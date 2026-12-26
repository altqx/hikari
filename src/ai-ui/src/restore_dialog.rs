use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, CheckBox};
use hikari_shell::{
    AppDialog, DialogContent, DialogWindowSpec, Modality, active_theme, colour_to_rgba,
    dialog_body, dialog_window_handle, show_dialog_window,
};

use crate::direction::flow_row;
use crate::review::{AiReviewHub, ReviewCheckpoint};
use crate::widgets::tnum;
use crate::{tr_cx, tr_fmt_cx};

const DIALOG_ID: &str = "restoreCheckpoint";
const TEXT_WIDTH: f32 = 420.0;

struct RestoreCheckpointView {
    turn: u64,
    checkpoint: Rc<ReviewCheckpoint>,
    also_my_edits: bool,
    also_changed_files: bool,
    restore: FocusHandle,
}

/// Opens the Restore checkpoint dialog for `turn`, as Main.qml's `restoreCheckpointDialog.openFor`.
pub fn open_restore_checkpoint(turn: u64, cx: &mut App) {
    let Some(hub) = AiReviewHub::global(cx) else {
        return;
    };
    let checkpoint = Rc::new(hub.read(cx).checkpoint(turn, cx));
    let mut spec = DialogWindowSpec::new(DIALOG_ID, tr_cx(cx, "review-restore-checkpoint"));
    spec.modality = Modality::Window;
    show_dialog_window(
        spec,
        move |_, cx| {
            cx.new(|cx| RestoreCheckpointView {
                turn,
                checkpoint: Rc::clone(&checkpoint),
                also_my_edits: false,
                also_changed_files: false,
                restore: cx.focus_handle().tab_stop(true),
            })
        },
        cx,
    );
}

fn close(cx: &mut App) {
    if let Some(dialog) = dialog_window_handle(DIALOG_ID, cx) {
        dialog.reject(cx);
    }
}

fn counted(cx: &App, id: &str, count: usize) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    tr_fmt_cx(cx, id, &args)
}

fn row(name: SharedString, count: SharedString, cx: &App) -> gpui::Div {
    flow_row(cx)
        .gap(px(5.0))
        .child(div().flex_1().min_w_0().truncate().child(name))
        .child(
            div()
                .flex_none()
                .font_features(tnum())
                .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                .child(count),
        )
}

impl RestoreCheckpointView {
    fn restore(&mut self, cx: &mut Context<Self>) {
        if self.checkpoint.is_empty() {
            return;
        }
        if let Some(hub) = AiReviewHub::global(cx) {
            let (turn, edits, files) = (self.turn, self.also_my_edits, self.also_changed_files);
            hub.update(cx, |hub, cx| hub.restore(turn, edits, files, cx));
        }
        close(cx);
    }
}

impl Render for RestoreCheckpointView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let checkpoint = Rc::clone(&self.checkpoint);
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(colour_to_rgba(roles.text()))
            .child(tr_cx(cx, "review-every-ai-change-from-this"));
        for document in &checkpoint.documents {
            let mut count = counted(cx, "review-line-s", document.lines);
            if document.others > 0 {
                let others = counted(cx, "review-other-change-s", document.others);
                count = format!("{count}, {others}").into();
            }
            body = body.child(row(document.title.clone().into(), count, cx));
        }
        if checkpoint.files > 0 {
            let count = counted(cx, "review-file-s", checkpoint.files);
            body = body.child(row(tr_cx(cx, "review-project-files"), count, cx));
        }
        if checkpoint.files_changed_since > 0 {
            let label = counted(
                cx,
                "review-also-put-back-file-s",
                checkpoint.files_changed_since,
            );
            body = body.child(
                CheckBox::new("restoreAlsoChangedFiles", label)
                    .checked(self.also_changed_files)
                    .on_toggle(cx.processor(|this, checked: bool, _, cx| {
                        this.also_changed_files = checked;
                        cx.notify();
                    })),
            );
        }
        let edited = checkpoint.edited_since();
        if edited > 0 {
            let label = counted(cx, "review-also-undo-my-edits-to", edited);
            body = body.child(
                CheckBox::new("restoreAlsoMyEdits", label)
                    .checked(self.also_my_edits)
                    .on_toggle(cx.processor(|this, checked: bool, _, cx| {
                        this.also_my_edits = checked;
                        cx.notify();
                    })),
            );
        }
        let body = body.child(
            div()
                .text_color(colour_to_rgba(roles.muted()))
                .child(tr_cx(cx, "review-your-other-edits-stay-undo")),
        );
        dialog_body(TEXT_WIDTH, body)
    }
}

impl Focusable for RestoreCheckpointView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.restore.clone()
    }
}

impl AppDialog for RestoreCheckpointView {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.restore(cx);
    }
}

impl DialogContent for RestoreCheckpointView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new("restoreCheckpointButton", tr_cx(cx, "review-restore"))
                .primary()
                .disabled(self.checkpoint.is_empty())
                .track_focus(&self.restore)
                .on_click(cx.listener(|this, _, _, cx| this.restore(cx)))
                .into_any_element(),
            Button::new("restoreCheckpointCancel", tr_cx(cx, "review-cancel"))
                .on_click(|_, _, cx| close(cx))
                .into_any_element(),
        ]
    }
}
