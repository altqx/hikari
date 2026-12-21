use std::borrow::Cow;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, Focusable, Global, IntoElement,
    KeyDownEvent, Pixels, Point, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_i18n::FluentArgs;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, FileDialogOutcome, FileDialogRole,
    FileDialogService, I18nHandle, Modality, OpenFileRequest, all_files_filter, open_dialog_window,
};
use hikari_visual_tools::OrgMode;

use crate::dialog_kit::{
    DialogHandle, check_box, combo_box, icon_push_button, push_button, spin_box,
};
use crate::dialogs::PerspectiveTrackingDialogState;
use crate::views::translate;
use crate::widgets::{BoundsCell, MenuEntry, Palette, below, bounds_probe, icon, popup_menu};

fn format1(cx: &App, id: &'static str, args: &[(&'static str, String)]) -> String {
    let mut fa = FluentArgs::new();
    for (k, v) in args {
        fa.set(*k, v.clone());
    }
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &fa))
        .unwrap_or_else(|| id.to_owned())
}

struct OpenPerspectiveTracking(DialogWindowHandle);

impl Global for OpenPerspectiveTracking {}

/// qt-final `PerspectiveTrackingWindow`: pastes or opens Power-Pin data and applies it to the selected lines.
pub struct PerspectiveTrackingWindow {
    focus: FocusHandle,
    apply_focus: FocusHandle,
    handle: DialogHandle,
    state: PerspectiveTrackingDialogState,
    origin_at: Option<Point<Pixels>>,
    origin_cell: BoundsCell,
    load_error: String,
}

impl Focusable for PerspectiveTrackingWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl PerspectiveTrackingWindow {
    fn set_data(&mut self, text: String, cx: &mut Context<Self>) {
        self.load_error.clear();
        self.state.set_data(text, cx);
        cx.notify();
    }

    fn paste(&mut self, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        self.set_data(text, cx);
    }

    fn open_file(&mut self, cx: &mut Context<Self>) {
        let Some(service) = cx.try_global::<FileDialogService>() else {
            return;
        };
        let backend = service.backend().clone();
        let this = cx.entity().downgrade();
        let prompt = translate(cx, "tracking-open-tracking-data");
        backend.open_files(
            OpenFileRequest {
                role: FileDialogRole::Custom("tracking"),
                prompt_ftl: Cow::Borrowed("tracking-open-tracking-data"),
                filters: vec![all_files_filter()],
                multiple: false,
                initial_dir: None,
            },
            PathBuf::new(),
            prompt,
            cx,
            Box::new(move |outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = this.update(cx, |w, cx| match std::fs::read(&path) {
                    Ok(bytes) => w.set_data(String::from_utf8_lossy(&bytes).into_owned(), cx),
                    Err(err) => {
                        w.load_error = format1(
                            cx,
                            "tracking-could-not-read-the-file",
                            &[("arg1", err.to_string())],
                        );
                        cx.notify();
                    }
                });
            }),
        );
    }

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

    fn apply(&mut self, cx: &mut Context<Self>) {
        if self.state.apply(cx) {
            self.accept(cx);
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        match ks.key.as_str() {
            "escape" if self.origin_at.is_some() => {
                self.origin_at = None;
                cx.notify();
            }
            "v" if ks.modifiers.control || ks.modifiers.platform => self.paste(cx),
            _ => return,
        }
        cx.stop_propagation();
    }
}

impl Render for PerspectiveTrackingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let t = |id: &'static str| translate(cx, id);
        let (kind, status) = if !self.load_error.is_empty() {
            ("error", self.load_error.clone())
        } else if self.state.data.trim().is_empty() {
            ("idle", t("tracking-paste-the-power-pin-data").to_string())
        } else if self.state.apply_enabled {
            ("ok", self.state.status_text.clone())
        } else {
            ("error", self.state.status_text.clone())
        };
        let tint = match kind {
            "error" => p.danger,
            "idle" => p.muted,
            _ => p.text,
        };
        let status_icon = match kind {
            "ok" => "run-applied",
            "error" => "notice-error",
            _ => "notice-info",
        };
        let tint_colour = match kind {
            "error" => p.roles.danger(),
            "idle" => p.roles.muted(),
            _ => p.roles.text(),
        };

        let data_field = div()
            .w(px(400.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(12.0))
                            .font_weight(gpui::FontWeight::SEMIBOLD)
                            .child(t("tracking-power-pin-data")),
                    )
                    .child(
                        icon_push_button(
                            "perspective-tracking-paste",
                            "edit-paste",
                            &p,
                            window,
                            cx,
                        )
                        .tooltip(crate::widgets::tip_builder(t("tracking-paste")))
                        .on_click(cx.listener(|this, _, _, cx| this.paste(cx))),
                    )
                    .child(
                        icon_push_button(
                            "perspective-tracking-open",
                            "folder-open",
                            &p,
                            window,
                            cx,
                        )
                        .tooltip(crate::widgets::tip_builder(t("tracking-open-file")))
                        .on_click(cx.listener(|this, _, _, cx| this.open_file(cx))),
                    ),
            )
            .child(
                div()
                    .id("perspective-tracking-data")
                    .h(px(236.0))
                    .p(px(6.0))
                    .overflow_y_scroll()
                    .bg(p.field)
                    .border_1()
                    .border_color(p.line)
                    .font_family("monospace")
                    .text_size(px(12.0))
                    .child(SharedString::from(self.state.data.clone())),
            )
            .child(
                div()
                    .min_h(px(34.0))
                    .flex()
                    .flex_row()
                    .gap(px(6.0))
                    .children(icon(status_icon, 14.0, tint_colour, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(12.0))
                            .text_color(tint)
                            .child(SharedString::from(status)),
                    ),
            );

        let frames = self.state.frame_count.max(1);
        let origin_names = [
            t("tracking-centre").to_string(),
            format1(cx, "tracking-no", &[("arg1", "\\fax".to_owned())]),
            t("tracking-keep").to_string(),
        ];
        let origin_ix = self.state.org_mode as usize;
        let origin_cell = self.origin_cell.clone();
        let relative = self.state.relative_frame;
        let options = div()
            .w(px(300.0))
            .mt(px(22.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .h(px(24.0))
                                    .flex()
                                    .items_center()
                                    .child(t("tracking-relative-to-frame")),
                            )
                            .child(
                                div()
                                    .h(px(24.0))
                                    .flex()
                                    .items_center()
                                    .child(t("tracking-origin")),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(
                                        spin_box("perspective-tracking-frame", relative, &p, {
                                            let this = cx.entity().downgrade();
                                            move |dir, _, cx| {
                                                let _ = this.update(cx, |w, cx| {
                                                    w.state.relative_frame =
                                                        (w.state.relative_frame + dir)
                                                            .clamp(1, w.state.frame_count.max(1));
                                                    w.state.revalidate(cx);
                                                    cx.notify();
                                                });
                                            }
                                        })
                                        .w(px(120.0)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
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
                            .child(
                                combo_box(
                                    "perspective-tracking-origin",
                                    origin_names[origin_ix].clone().into(),
                                    120.0,
                                    self.origin_at.is_some(),
                                    &p,
                                )
                                .relative()
                                .child(bounds_probe(self.origin_cell.clone(), None))
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.origin_at = Some(below(origin_cell.get()));
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .child(div().h(px(1.0)).bg(p.line))
            .child(
                check_box(
                    "perspective-tracking-fit-flat",
                    t("tracking-fit-flat-lines-to-the"),
                    self.state.fit_flat,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.fit_flat = !this.state.fit_flat;
                    cx.notify();
                })),
            )
            .child(
                check_box(
                    "perspective-tracking-clips",
                    t("tracking-move-clips-with-the-plane"),
                    self.state.move_clips,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.move_clips = !this.state.move_clips;
                    cx.notify();
                })),
            )
            .child(
                check_box(
                    "perspective-tracking-borders",
                    t("tracking-scale-outline-and-shadow"),
                    self.state.scale_borders,
                    &p,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state.scale_borders = !this.state.scale_borders;
                    cx.notify();
                })),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.muted)
                    .child(t("tracking-the-plane-is-saved-with")),
            );

        let mut body = div()
            .id("perspective-tracking")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_row()
            .gap(px(24.0))
            .child(data_field)
            .child(options);

        if let Some(at) = self.origin_at {
            let entries = origin_names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    let mut e = MenuEntry::new(n.clone());
                    e.checked = Some(i == origin_ix);
                    e
                })
                .collect();
            let this = cx.entity().downgrade();
            let close = this.clone();
            body = body.child(popup_menu(
                "perspective-tracking-origin-menu",
                at,
                entries,
                Rc::new(move |ix, _, cx| {
                    let _ = this.update(cx, |w, cx| {
                        w.state.org_mode = match ix {
                            0 => OrgMode::Center,
                            1 => OrgMode::NoFax,
                            _ => OrgMode::Keep,
                        };
                        cx.notify();
                    });
                }),
                None,
                Rc::new(move |_, cx| {
                    let _ = close.update(cx, |w, cx| {
                        w.origin_at = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }
        body
    }
}

impl DialogContent for PerspectiveTrackingWindow {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let frames = self.state.frame_count.max(1);
        let footer = div()
            .text_size(px(12.0))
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
        let p = Palette::of(cx);
        let apply = push_button(
            "perspective-tracking-apply",
            translate(cx, "tracking-apply"),
            true,
            self.state.apply_enabled,
            &p,
        )
        .track_focus(&self.apply_focus);
        let apply = if self.state.apply_enabled {
            apply.on_click(cx.listener(|this, _, _, cx| this.apply(cx)))
        } else {
            apply
        };
        let cancel = push_button(
            "perspective-tracking-cancel",
            translate(cx, "tracking-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![apply.into_any_element(), cancel.into_any_element()]
    }
}

/// Opens the "Apply Power-Pin data" window when the selection can be tracked.
pub fn open_perspective_tracking(window: &mut Window, cx: &mut App) -> bool {
    if let Some(open) = cx
        .try_global::<OpenPerspectiveTracking>()
        .map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let mut state = PerspectiveTrackingDialogState::default();
    if !state.open_from_clipboard(cx) {
        return false;
    }
    state.org_mode = OrgMode::Keep;
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| PerspectiveTrackingWindow {
        focus: cx.focus_handle(),
        apply_focus: cx.focus_handle().tab_stop(true),
        handle: handle.clone(),
        state,
        origin_at: None,
        origin_cell: Rc::new(std::cell::Cell::new(gpui::Bounds::default())),
        load_error: String::new(),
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
    cx.set_global(OpenPerspectiveTracking(opened));
    true
}
