use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable, IntoElement, Render,
    SharedString, Window, div, prelude::*, px,
};
use hikari_shell::{
    DialogContent, DialogWindowSpec, LocaleDirectionExt as _, Modality, dialog_text_size,
};
use hikari_visual_tools::OrgMode;

use crate::dialog_kit::{
    Choices, DialogHandle, Number, NumberBoxes, accept_dialog, check_box, combo_box, footer_note,
    on_enter, push_button, reject_dialog,
};
use crate::dialogs::PerspectiveTrackingDialogState;
use crate::motion_window::{DataField, DataFieldView, DataFields, tr};
use crate::read_lines::{
    LineTool, ReadLines, Standing, current_frame_button, lines_bar, use_selected_button,
    watch_lines,
};
use crate::views::translate;
use crate::widgets::{Palette, column, row};
use crate::window_tools::{
    ToolDialog, open_dialog, set_view_in, shell_of, show_tool_dialog, view_in,
};

pub struct PerspectiveTrackingWindow {
    numbers: NumberBoxes<Self>,
    focus: FocusHandle,
    apply_focus: FocusHandle,
    handle: DialogHandle,
    state: PerspectiveTrackingDialogState,
    data: DataField,
    opened_with: Option<PowerPinChoices>,
}

#[derive(PartialEq)]
struct PowerPinChoices {
    data: String,
    relative_frame: i32,
    org_mode: OrgMode,
    flags: [bool; 3],
}

impl LineTool for PerspectiveTrackingWindow {
    fn lines(&mut self) -> &mut ReadLines {
        &mut self.state.reading
    }

    fn lines_moved(&mut self, cx: &mut Context<Self>) {
        self.state.lines_moved(cx);
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        let lines = self.state.reading.read_again(cx);
        self.take_lines(lines, cx);
    }

    fn use_selected(&mut self, cx: &mut Context<Self>) {
        let lines = self.state.reading.read_selected(cx);
        self.take_lines(lines, cx);
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        reject_dialog(&self.handle, cx);
    }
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
    fn choices(&self) -> PowerPinChoices {
        PowerPinChoices {
            data: self.state.data.clone(),
            relative_frame: self.state.relative_frame,
            org_mode: self.state.org_mode,
            flags: [
                self.state.fit_flat,
                self.state.move_clips,
                self.state.scale_borders,
            ],
        }
    }

    fn take_lines(&mut self, lines: Option<ReadLines>, cx: &mut Context<Self>) {
        if lines.is_some_and(|lines| self.state.take_lines(lines, cx)) {
            watch_lines(self, cx);
        }
        cx.notify();
    }

    /// Takes the selection when the user changed nothing here since the window opened.
    fn opened_again(&mut self, cx: &mut Context<Self>) {
        if self.opened_with != Some(self.choices()) || !self.state.reading.others_selected(cx) {
            return;
        }
        let shell = self.state.reading.shell();
        if let Some(state) = PerspectiveTrackingDialogState::open(shell, cx) {
            self.data.text.clone_from(&state.data);
            self.state = state;
            self.opened_with = Some(self.choices());
            watch_lines(self, cx);
            cx.notify();
        }
    }

    fn use_current_frame(&mut self, cx: &mut Context<Self>) {
        self.state.use_current_frame(cx);
        cx.notify();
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
            accept_dialog(&self.handle, cx);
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
                tr(cx, "tracking-no", None, &[("arg1", "\\fax".to_owned())]).into(),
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
                                            .child(SharedString::from(tr(
                                                cx,
                                                "tracking-of-video-frame",
                                                None,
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
            .child(row(0.0, dir).child(current_frame_button(
                self.state.reading.standing(cx) == Standing::AsRead,
                &cx.weak_entity(),
                Self::use_current_frame,
                cx,
            )))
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

        column(10.0, dir)
            .id("perspective-tracking")
            .track_focus(&self.focus)
            .children(lines_bar(
                &self.state.reading,
                &cx.weak_entity(),
                window,
                cx,
            ))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(24.0))
                    .child(data)
                    .child(options),
            )
    }
}

impl DialogContent for PerspectiveTrackingWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let frames = self.state.frame_count.max(1);
        let text = tr(
            cx,
            "tracking-frames-3b0f5b9f",
            None,
            &[
                ("arg1", self.state.lines.clone()),
                ("arg2", self.state.first_frame.to_string()),
                ("arg3", (self.state.first_frame + frames - 1).to_string()),
            ],
        );
        vec![
            footer_note(text, cx),
            use_selected_button(&self.state.reading, &cx.weak_entity(), cx),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let can_apply = self.state.can_apply(cx);
        let apply = push_button(
            "perspective-tracking-apply",
            translate(cx, "tracking-apply"),
            true,
            can_apply,
        )
        .track_focus(&self.apply_focus);
        let apply = if can_apply {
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
        .on_click(cx.listener(|this, _, _, cx| reject_dialog(&this.handle, cx)));
        vec![apply.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens the "Apply Power-Pin data" window when the selection can be tracked.
pub fn open_perspective_tracking(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if let Some(open) = open_dialog(shell, ToolDialog::PerspectiveTracking, cx) {
        if let Some(view) = view_in::<PerspectiveTrackingWindow>(shell, cx) {
            view.update(cx, PerspectiveTrackingWindow::opened_again);
        }
        open.raise(cx);
        return true;
    }
    let Some(state) = PerspectiveTrackingDialogState::open(shell, cx) else {
        return false;
    };
    let data = DataField::with(state.data.clone());
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| {
        let mut view = PerspectiveTrackingWindow {
            numbers: NumberBoxes::default(),
            focus: cx.focus_handle(),
            apply_focus: cx.focus_handle().tab_stop(true),
            handle: handle.clone(),
            state,
            data,
            opened_with: None,
        };
        view.opened_with = Some(view.choices());
        watch_lines(&mut view, cx);
        view
    });
    set_view_in(shell, view.downgrade(), cx);
    let mut spec = DialogWindowSpec::new(
        "perspectiveTracking",
        translate(cx, "tracking-apply-power-pin-data"),
    );
    spec.modality = Modality::None;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).apply_focus.clone());
    spec.on_enter = on_enter(&view, PerspectiveTrackingWindow::apply);
    let tool = ToolDialog::PerspectiveTracking;
    show_tool_dialog(shell, tool, &handle, view, spec, window, cx)
}
