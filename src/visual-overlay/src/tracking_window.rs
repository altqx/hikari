use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Window, div, prelude::*, px,
};
use hikari_i18n::FluentArgs;
use hikari_shell::{
    DialogContent, DialogWindowSpec, I18nHandle, LocaleDirectionExt as _, Modality,
    dialog_text_size, open_dialog_window,
};
use hikari_visual_tools::OrgMode;

use crate::dialog_kit::{
    Choices, DialogHandle, Number, NumberBoxes, check_box, combo_box, push_button,
};
use crate::dialogs::PerspectiveTrackingDialogState;
use crate::host::commit_typed_text;
use crate::motion_window::{DataField, DataFieldView, DataFields};
use crate::views::translate;
use crate::widgets::{Palette, column, row};
use crate::window_tools::{ToolDialog, dialog_opened, open_dialog, shell_of};

fn format1(cx: &App, id: &'static str, args: &[(&'static str, String)]) -> String {
    let mut fa = FluentArgs::new();
    for (k, v) in args {
        fa.set(*k, v.clone());
    }
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &fa))
        .unwrap_or_else(|| id.to_owned())
}

/// qt-final `PerspectiveTrackingWindow`: pastes or opens Power-Pin data and applies it to the selected lines.
pub struct PerspectiveTrackingWindow {
    numbers: NumberBoxes<Self>,
    focus: FocusHandle,
    apply_focus: FocusHandle,
    handle: DialogHandle,
    state: PerspectiveTrackingDialogState,
    data: DataField,
}

impl DataFields for PerspectiveTrackingWindow {
    fn field(&mut self, _index: usize) -> &mut DataField {
        &mut self.data
    }

    fn touched(&mut self, cx: &mut Context<Self>) {
        self.state.set_data(self.data.text.clone(), cx);
    }
}

impl Focusable for PerspectiveTrackingWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PerspectiveTrackingWindow {
    fn accept(&self, cx: &mut App) {
        if let Some(handle) = self.handle.borrow().clone() {
            handle.accept(cx);
        }
    }

    fn reject(&self, cx: &mut App) {
        if let Some(handle) = self.handle.borrow().clone() {
            handle.reject(cx);
        }
    }

    fn set_relative_frame(&mut self, frame: i32, cx: &mut Context<Self>) {
        self.state.relative_frame = frame.clamp(1, self.state.frame_count.max(1));
        self.state.revalidate(cx);
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        for (changed, value) in self.numbers.typed(cx) {
            changed(self, value, cx);
        }
        if self.state.apply(cx) {
            self.accept(cx);
        }
        cx.notify();
    }
}

impl Render for PerspectiveTrackingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let dir = p.dir;
        let status = self.state.status();
        let data = DataFieldView {
            id: "perspective-tracking-data",
            index: 0,
            title: translate(cx, "tracking-power-pin-data"),
            height: 236.0,
            status: (status.kind, status.text.clone()),
        };
        let data = DataField::show(self, data, window, cx);

        let frames = self.state.frame_count.max(1);
        let relative = self.state.relative_frame;
        let origin = Choices {
            id: "perspective-tracking-origin",
            name: translate(cx, "tracking-origin"),
            items: vec![
                translate(cx, "tracking-centre"),
                format1(cx, "tracking-no", &[("arg1", "\\fax".to_owned())]).into(),
                translate(cx, "tracking-keep"),
            ],
            current: self.state.org_mode as usize,
            width: 120.0,
        };
        let label = |id: &'static str, cx: &App| {
            div()
                .h(px(24.0))
                .flex()
                .items_center()
                .whitespace_nowrap()
                .child(translate(cx, id))
        };
        let options = column(10.0, dir)
            .w(px(300.0))
            .mt(px(22.0))
            .child(
                row(10.0, dir)
                    .child(
                        column(8.0, dir)
                            .flex_none()
                            .child(label("tracking-relative-to-frame", cx))
                            .child(label("tracking-origin", cx)),
                    )
                    .child(
                        column(8.0, dir)
                            .child(
                                row(6.0, dir)
                                    .child(
                                        self.numbers
                                            .show(
                                                Number {
                                                    id: "perspective-tracking-frame",
                                                    name_id: "tracking-relative-to-frame",
                                                    value: relative,
                                                    enabled: true,
                                                },
                                                Self::set_relative_frame,
                                                window,
                                                cx,
                                            )
                                            .w(px(120.0)),
                                    )
                                    .child(
                                        div()
                                            .text_size(dialog_text_size(12.0, cx))
                                            .text_color(p.muted)
                                            .whitespace_nowrap()
                                            .child(SharedString::from(format1(
                                                cx,
                                                "tracking-of-video-frame",
                                                &[
                                                    ("arg1", frames.to_string()),
                                                    (
                                                        "arg2",
                                                        (self.state.first_frame + relative - 1)
                                                            .to_string(),
                                                    ),
                                                ],
                                            ))),
                                    ),
                            )
                            .child(combo_box(origin, cx, |view: &mut Self, index, cx| {
                                view.state.org_mode = match index {
                                    0 => OrgMode::Center,
                                    1 => OrgMode::NoFax,
                                    _ => OrgMode::Keep,
                                };
                                cx.notify();
                            })),
                    ),
            )
            .child(div().w_full().h(px(1.0)).bg(p.line))
            .child(check_box(
                "perspective-tracking-fit-flat",
                translate(cx, "tracking-fit-flat-lines-to-the"),
                self.state.fit_flat,
                cx,
                |view: &mut Self, cx| {
                    view.state.fit_flat = !view.state.fit_flat;
                    cx.notify();
                },
            ))
            .child(check_box(
                "perspective-tracking-clips",
                translate(cx, "tracking-move-clips-with-the-plane"),
                self.state.move_clips,
                cx,
                |view: &mut Self, cx| {
                    view.state.move_clips = !view.state.move_clips;
                    cx.notify();
                },
            ))
            .child(check_box(
                "perspective-tracking-borders",
                translate(cx, "tracking-scale-outline-and-shadow"),
                self.state.scale_borders,
                cx,
                |view: &mut Self, cx| {
                    view.state.scale_borders = !view.state.scale_borders;
                    cx.notify();
                },
            ))
            .child(
                div()
                    .w_full()
                    .text_size(dialog_text_size(12.0, cx))
                    .text_color(p.muted)
                    .child(translate(cx, "tracking-the-plane-is-saved-with")),
            );

        div()
            .id("perspective-tracking")
            .track_focus(&self.focus)
            .flex()
            .flex_row_for(dir)
            .gap(px(24.0))
            .child(data)
            .child(options)
    }
}

impl DialogContent for PerspectiveTrackingWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let frames = self.state.frame_count.max(1);
        let footer = div()
            .text_size(dialog_text_size(12.0, cx))
            .text_color(p.muted)
            .child(SharedString::from(format1(
                cx,
                "tracking-frames-3b0f5b9f",
                &[
                    ("arg1", self.state.lines.clone()),
                    ("arg2", self.state.first_frame.to_string()),
                    ("arg3", (self.state.first_frame + frames - 1).to_string()),
                ],
            )));
        vec![footer.into_any_element()]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let apply = push_button(
            "perspective-tracking-apply",
            translate(cx, "tracking-apply"),
            true,
            self.state.status().can_apply,
        )
        .track_focus(&self.apply_focus);
        let apply = if self.state.status().can_apply {
            apply.on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
        } else {
            apply
        };
        let cancel = push_button(
            "perspective-tracking-cancel",
            translate(cx, "tracking-cancel"),
            false,
            true,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![apply.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens the "Apply Power-Pin data" window when the selection can be tracked.
pub fn open_perspective_tracking(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if let Some(open) = open_dialog(shell, ToolDialog::PerspectiveTracking, cx) {
        open.raise(cx);
        return true;
    }
    commit_typed_text(shell, cx);
    let mut state = PerspectiveTrackingDialogState::new(shell);
    if !state.open_from_clipboard(cx) {
        return false;
    }
    let data = DataField::with(state.data.clone());
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| PerspectiveTrackingWindow {
        numbers: NumberBoxes::default(),
        focus: cx.focus_handle(),
        apply_focus: cx.focus_handle().tab_stop(true),
        handle: handle.clone(),
        state,
        data,
    });
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::new(
        "perspectiveTracking",
        translate(cx, "tracking-apply-power-pin-data"),
    );
    spec.modality = Modality::Window;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).apply_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.apply(cx));
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    dialog_opened(shell, ToolDialog::PerspectiveTracking, opened, cx);
    true
}
