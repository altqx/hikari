use std::borrow::Cow;
use std::rc::Rc;

use gpui::{AnyElement, FontWeight, Keystroke, WeakEntity};
use hikari_shell::controls::{Button, FooterRole, RADIUS, footer_order};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, HotkeyCapture, HotkeyWindow, KeymapHandle,
    Modality, RECORDS_KEYS_CONTEXT, capture_hotkey, capture_refusal_text, dialog_body,
    display_shortcut, open_dialog_window,
};

use super::*;
use crate::macro_keys;

const RECORDER_MIN_WIDTH: f32 = 120.0;
const QUESTION_WIDTH: f32 = 360.0;
const REASSIGN_DIALOG_ID: &str = "automationReassignShortcut";

struct Pressed {
    accel: String,
    keys: SharedString,
}

/// The macro whose row records a shortcut, qt-final's `recording`.
pub(super) struct Recording {
    id: String,
    name: String,
    pressed: Option<Pressed>,
    blocked: Option<SharedString>,
    refusal: Option<SharedString>,
}

pub(super) struct ReassignShortcutDialogView {
    panel: WeakEntity<AutomationPanelView>,
    i18n: Entity<I18nEntity>,
    keys: String,
    holders: String,
    macro_name: String,
    can_keep_both: bool,
    committed: bool,
    reassign_focus: FocusHandle,
    dialog: Option<DialogWindowHandle>,
}

impl ReassignShortcutDialogView {
    pub(super) fn choose(&mut self, take: bool, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        let _ = self.panel.update(cx, |panel, cx| {
            panel.apply_reassign(take, cx);
        });
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.accept(cx));
        }
    }

    fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.committed {
            return;
        }
        self.committed = true;
        if let Some(dialog) = self.dialog.take() {
            cx.defer(move |cx| dialog.reject(cx));
        }
    }
}

impl Render for ReassignShortcutDialogView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let args = [
            ("arg1", self.keys.as_str()),
            ("arg2", self.holders.as_str()),
            ("arg3", self.macro_name.as_str()),
        ];
        let text = format_text(&self.i18n, "automation-is-assigned-to-assign-it", &args, cx);
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let body = div()
            .id("automationReassign")
            .text_align_for(dir)
            .text_color(colour_to_rgba(roles.text()))
            .child(text);
        dialog_body(QUESTION_WIDTH, body)
    }
}

impl DialogContent for ReassignShortcutDialogView {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let tr = |id: &str| SharedString::from(self.i18n.read(cx).get(id).into_owned());
        let mut roles = Vec::with_capacity(3);
        let mut buttons: Vec<Option<AnyElement>> = Vec::with_capacity(3);

        roles.push(FooterRole::Accept);
        buttons.push(Some(
            Button::new("reassignOk", tr("automation-reassign"))
                .primary()
                .track_focus(&self.reassign_focus)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.choose(true, cx);
                }))
                .into_any_element(),
        ));
        if self.can_keep_both {
            roles.push(FooterRole::Action);
            buttons.push(Some(
                Button::new("reassignKeepBoth", tr("automation-keep-both"))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.choose(false, cx);
                    }))
                    .into_any_element(),
            ));
        }
        roles.push(FooterRole::Reject);
        buttons.push(Some(
            Button::new("reassignCancel", tr("automation-cancel"))
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.cancel(cx);
                }))
                .into_any_element(),
        ));

        footer_order(&roles)
            .into_iter()
            .filter_map(|i| buttons[i].take())
            .collect()
    }
}

impl AutomationPanelView {
    fn position_of(&self, path: &str, ordinal: usize, cx: &App) -> Option<(usize, String)> {
        let (rows, _) = self.rows(cx);
        rows.into_iter()
            .enumerate()
            .find_map(|(at, row)| match row {
                Row::Macro {
                    path: p,
                    ordinal: o,
                    name,
                    ..
                } if p == path && o == ordinal => Some((at, name)),
                _ => None,
            })
    }

    pub(super) fn is_recording(&self, id: &str) -> bool {
        self.recording.as_ref().is_some_and(|r| r.id == id)
    }

    /// Records a shortcut in the macro's row, showing the row first when a filter or a folded
    /// section hides it.
    pub(super) fn record(
        &mut self,
        path: &str,
        ordinal: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.view = ManagerView::Scripts;
        let mut row = self.position_of(path, ordinal, cx);
        if row.is_none() {
            self.clear_filter(window, cx);
            self.folded.retain(|section| *section == "missing");
            row = self.position_of(path, ordinal, cx);
        }
        let Some((index, name)) = row else {
            return;
        };
        let blocked = macro_keys::is_ambiguous(&self.runtime, path, cx)
            .then(|| self.tr("automation-several-loaded-scripts-have-this-954b2f58", cx));
        self.current = Some(Current::Macro(path.to_owned(), ordinal));
        self.scroll.scroll_to_item(index);
        self.recording = Some(Recording {
            id: macro_keys::shortcut_id(path, ordinal),
            name,
            pressed: None,
            refusal: blocked.clone(),
            blocked,
        });
        window.focus(&self.recorder, cx);
        self.recorder_blur = Some(cx.on_blur(&self.recorder, window, |this, _, cx| {
            let asking = this
                .reassign_dialog
                .as_ref()
                .is_some_and(|(_, dialog)| dialog.is_open(cx));
            if !asking {
                this.end_recording(cx);
            }
        }));
        cx.notify();
    }

    fn end_recording(&mut self, cx: &mut Context<Self>) {
        if let Some((_, dialog)) = self.reassign_dialog.take()
            && dialog.is_open(cx)
        {
            dialog.reject(cx);
        }
        self.recording = None;
        self.recorder_blur = None;
        cx.notify();
    }

    fn stop_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.end_recording(cx);
        window.focus(&self.focus, cx);
    }

    /// Takes a key for the row that records; `false` lets it do what it does elsewhere.
    pub(super) fn record_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.recorder.is_focused(window) {
            return false;
        }
        let Some(recording) = &mut self.recording else {
            return false;
        };
        let plain = !keystroke.modifiers.modified();
        match keystroke.key.as_str() {
            "tab" => return false,
            "escape" if plain => self.stop_recording(window, cx),
            "enter" if plain => self.save_recording(window, cx),
            _ => {
                let keymap = cx.try_global::<KeymapHandle>();
                let pressed = keymap.map_or(Cow::Borrowed(keystroke), |keymap| {
                    keymap.0.read(cx).pressed(keystroke)
                });
                match capture_hotkey(&pressed, HotkeyWindow::Global, None) {
                    HotkeyCapture::Accepted(accel) => {
                        recording.refusal = recording.blocked.clone();
                        recording.pressed = Some(Pressed {
                            keys: display_shortcut(&accel).into(),
                            accel,
                        });
                    }
                    HotkeyCapture::Refused(refusal) => {
                        let text = capture_refusal_text(refusal, self.i18n.read(cx).runtime());
                        recording.refusal = Some(text.into_owned().into());
                        recording.pressed = None;
                    }
                    HotkeyCapture::Ignored => {}
                }
                cx.notify();
            }
        }
        true
    }

    fn holders(&self, id: &str, accel: &str, cx: &App) -> Vec<String> {
        cx.try_global::<KeymapHandle>().map_or_else(Vec::new, |h| {
            let i18n = self.i18n.read(cx).runtime();
            h.0.read(cx).holders_of(accel, id, i18n)
        })
    }

    fn save_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(recording) = &self.recording else {
            return;
        };
        let Some(pressed) = recording.pressed.as_ref() else {
            return;
        };
        if recording.blocked.is_some() {
            return;
        }
        let holders = self.holders(&recording.id, &pressed.accel, cx);
        if holders.is_empty() {
            self.assign(false, window, cx);
            return;
        }
        let taken_everywhere = cx.try_global::<KeymapHandle>().is_some_and(|h| {
            let holders = h.0.read(cx).keymap().conflicts_for(&pressed.accel);
            holders.iter().any(|(w, _)| *w == HotkeyWindow::Global)
        });
        let keys = pressed.keys.to_string();
        let macro_name = recording.name.clone();
        self.open_reassign_dialog(
            keys,
            holders.join(", "),
            macro_name,
            !taken_everywhere,
            window,
            cx,
        );
    }

    fn open_reassign_dialog(
        &mut self,
        keys: String,
        holders: String,
        macro_name: String,
        can_keep_both: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((_, prev)) = self.reassign_dialog.take()
            && prev.is_open(cx)
        {
            prev.reject(cx);
        }
        let panel = cx.entity().downgrade();
        let i18n = self.i18n.clone();
        let view = cx.new(|cx| ReassignShortcutDialogView {
            panel: panel.clone(),
            i18n,
            keys,
            holders,
            macro_name,
            can_keep_both,
            committed: false,
            reassign_focus: cx.focus_handle().tab_stop(true),
            dialog: None,
        });
        let mut spec = DialogWindowSpec::titled(REASSIGN_DIALOG_ID, "automation-reassign-shortcut");
        spec.modality = Modality::Window;
        spec.default_button = Some(view.read(cx).reassign_focus.clone());
        let enter_view = view.downgrade();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            let _ = enter_view.update(cx, |this, cx| this.choose(true, cx));
        }));
        let accept_panel = panel.clone();
        let accept_view = view.downgrade();
        spec.on_accept = Some(Rc::new(move |window, cx| {
            let _ = accept_panel.update(cx, |this, cx| {
                if this
                    .reassign_dialog
                    .as_ref()
                    .is_some_and(|(v, _)| Some(v) == accept_view.upgrade().as_ref())
                {
                    this.reassign_dialog = None;
                    window.focus(&this.focus, cx);
                    cx.notify();
                }
            });
        }));
        let reject_panel = panel;
        let reject_view = view.downgrade();
        spec.on_reject = Some(Rc::new(move |window, cx| {
            let _ = reject_panel.update(cx, |this, cx| {
                if this
                    .reassign_dialog
                    .as_ref()
                    .is_some_and(|(v, _)| Some(v) == reject_view.upgrade().as_ref())
                {
                    this.reassign_dialog = None;
                    this.stop_recording(window, cx);
                }
            });
        }));
        if let Some(handle) = open_dialog_window(window, cx, view.clone(), spec) {
            view.update(cx, |this, _| this.dialog = Some(handle.clone()));
            self.reassign_dialog = Some((view, handle));
        }
        cx.notify();
    }

    fn apply_reassign(&mut self, take: bool, cx: &mut Context<Self>) {
        let recording = self.recording.take();
        self.recorder_blur = None;
        if let Some(recording) = recording
            && let Some(pressed) = recording.pressed
        {
            macro_keys::assign(&recording.id, &pressed.accel, take, cx);
        }
        cx.notify();
    }

    fn assign(&mut self, take: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_reassign(take, cx);
        self.stop_recording(window, cx);
    }

    /// The row's shortcut, "Add shortcut" on the current row and its room on others, or the recorder.
    pub(super) fn render_keys(
        &self,
        index: usize,
        path: &str,
        ordinal: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = macro_keys::shortcut_id(path, ordinal);
        if self.is_recording(&id) {
            return self.render_recorder(cx);
        }
        let roles = active_theme(cx).roles;
        let keys = macro_keys::keys_of(&id, cx).map(|(keys, accel)| {
            let taken = self.built_in_holder(&accel, cx).is_some();
            (keys, taken)
        });
        let (path, current) = (path.to_owned(), Current::Macro(path.to_owned(), ordinal));
        let frame = div()
            .flex_shrink_0()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(gpui::transparent_black())
            .text_size(small_px(window, 2.0));
        let add = self.tr("automation-add-shortcut", cx);
        if keys.is_none() && self.current.as_ref() != Some(&current) {
            return frame.invisible().child(add).into_any_element();
        }
        let taken = keys.as_ref().is_some_and(|(_, taken)| *taken);
        let hover = colour_to_rgba(roles.hover());
        let (text, name, flat) = match keys {
            Some((keys, _)) => {
                let name = [("arg1", keys.clone())];
                let name = self.tr_args("automation-shortcut-96edc4dc", &name, cx);
                (SharedString::from(keys), name, true)
            }
            None => (add.clone(), add, false),
        };
        frame
            .id(("keys", index))
            .a11y_button(name)
            .cursor_pointer()
            .text_color(colour_to_rgba(if taken {
                roles.warning()
            } else {
                roles.muted()
            }))
            .when(!flat, |button| {
                button
                    .border_color(colour_to_rgba(roles.line()))
                    .bg(colour_to_rgba(roles.raised()))
            })
            .hover(move |s| s.bg(hover))
            .child(text)
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                this.record(&path, ordinal, window, cx);
            }))
            .into_any_element()
    }

    fn render_recorder(&self, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let pressed = self.recording.as_ref().and_then(|r| r.pressed.as_ref());
        let shown = pressed.map(|pressed| pressed.keys.clone());
        let clear = self.tr("automation-clear-shortcut", cx);
        let text = div()
            .flex_1()
            .text_color(colour_to_rgba(if shown.is_some() {
                roles.text()
            } else {
                roles.muted()
            }))
            .when(shown.is_some(), |text| text.font_weight(FontWeight::BOLD))
            .child(shown.unwrap_or_else(|| self.tr("automation-press-a-shortcut", cx)));
        div()
            .id("automationRecorder")
            .key_context(RECORDS_KEYS_CONTEXT)
            .track_focus(&self.recorder)
            .a11y_text_field(self.tr("automation-shortcut-3cde763b", cx), "", false)
            .flex_shrink_0()
            .min_w(px(RECORDER_MIN_WIDTH))
            .py(px(2.0))
            .ps_for(dir, px(6.0))
            .pe_for(dir, px(2.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(2.0))
            .bg(colour_to_rgba(roles.field()))
            .border_2()
            .border_color(colour_to_rgba(roles.accent()))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(text)
            .child(
                div()
                    .on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .child(
                        ToolButton::new("clearKeys", "clear", clear)
                            .icon_size(14.0)
                            .no_focus()
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                cx.stop_propagation();
                                if let Some(recording) = &this.recording {
                                    macro_keys::clear(&recording.id, cx);
                                }
                                this.stop_recording(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    fn built_in_holder(&self, accel: &str, cx: &App) -> Option<String> {
        let keymap = cx.try_global::<KeymapHandle>()?.0.read(cx);
        keymap.built_in_holder(accel, self.i18n.read(cx).runtime())
    }

    /// Why the pressed keys can't be used or who has them, under the macro's row.
    pub(super) fn render_keys_note(
        &self,
        id: &str,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let roles = active_theme(cx).roles;
        let recording = self.recording.as_ref().filter(|r| r.id == id);
        let (text, colour) = if let Some(recording) = recording {
            if let Some(refusal) = &recording.refusal {
                (refusal.clone(), roles.danger())
            } else {
                let holders = self.holders(id, &recording.pressed.as_ref()?.accel, cx);
                if holders.is_empty() {
                    return None;
                }
                let holders = [("arg1", holders.join(", "))];
                let text = self.tr_args("automation-already-assigned-to", &holders, cx);
                (text, roles.warning())
            }
        } else {
            let (keys, accel) = macro_keys::keys_of(id, cx)?;
            let holder = self.built_in_holder(&accel, cx)?;
            let args = [("arg1", holder), ("arg2", keys)];
            let text = self.tr_args("automation-also-uses-and-takes-it", &args, cx);
            (text, roles.warning())
        };
        Some(
            div()
                .mb(px(4.0))
                .text_size(small_px(window, 2.0))
                .text_color(colour_to_rgba(colour))
                .text_align_by(&text)
                .child(text)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{TestAppContext, VisualTestContext};
    use hikari_i18n::I18n;
    use hikari_shell::{DialogHost, ensure_theme_initialized};

    use super::*;
    use crate::runtime::AutomationRuntimeConfig;

    #[gpui::test]
    fn reassign_shortcut_dialog_guards_stale_reject_and_commits_once(cx: &mut TestAppContext) {
        struct Host {
            panel: Entity<AutomationPanelView>,
            dialogs: Entity<DialogHost>,
        }
        impl Render for Host {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(self.panel.clone())
                    .child(self.dialogs.clone())
            }
        }

        let i18n = cx.update(|cx| {
            gpui_component::init(cx);
            ensure_theme_initialized(cx);
            let keymap = cx.new(|_| hikari_shell::KeymapEntity::with_defaults());
            cx.set_global(KeymapHandle(keymap));
            cx.new(|_| I18nEntity::new(I18n::bundled()))
        });
        let runtime = cx.update(|cx| {
            let rt = cx.new(|cx| {
                AutomationRuntime::new(
                    AutomationRuntimeConfig {
                        helper_path: "no-helper".into(),
                        shipped_dir: "no-scripts".into(),
                        user_dir: None,
                        behind_drive: None,
                    },
                    None,
                    cx,
                )
            });
            cx.set_global(AutomationRuntimeHandle(rt.clone()));
            rt
        });
        let (root, vcx) = cx.add_window_view(|window, cx| Host {
            panel: cx.new(|cx| AutomationPanelView::new(runtime.clone(), i18n.clone(), window, cx)),
            dialogs: cx.new(|_| DialogHost::new(i18n.clone())),
        });
        let (panel, dialogs) = vcx.read(|cx| {
            let r = root.read(cx);
            (r.panel.clone(), r.dialogs.clone())
        });
        let settle = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.run_until_parked();
        };
        settle(vcx);

        let macro_id = macro_keys::shortcut_id("/tmp/sample.lua", 0);
        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.recording = Some(Recording {
                    id: macro_id.clone(),
                    name: "Sample macro".to_owned(),
                    pressed: Some(Pressed {
                        accel: "Ctrl+Alt+S".to_owned(),
                        keys: "Ctrl+Alt+S".into(),
                    }),
                    blocked: None,
                    refusal: None,
                });
                p.open_reassign_dialog(
                    "Ctrl+Alt+S".to_owned(),
                    "Other Action".to_owned(),
                    "Sample macro".to_owned(),
                    true,
                    window,
                    cx,
                );
                p.open_reassign_dialog(
                    "Ctrl+Alt+S".to_owned(),
                    "Other Action".to_owned(),
                    "Sample macro".to_owned(),
                    true,
                    window,
                    cx,
                );
            });
        });
        settle(vcx);

        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 1);
        assert_eq!(
            vcx.read(|cx| dialogs.read(cx).top_id().map(str::to_owned)),
            Some(REASSIGN_DIALOG_ID.to_owned())
        );
        assert!(
            vcx.read(|cx| panel.read(cx).reassign_dialog.is_some()),
            "stale on_reject from superseded dialog must not clear active reassign_dialog"
        );
        assert!(
            vcx.read(|cx| panel.read(cx).recording.is_some()),
            "stale on_reject from superseded dialog must not cancel active recording"
        );

        let dialog_view = vcx.read(|cx| {
            panel
                .read(cx)
                .reassign_dialog
                .as_ref()
                .expect("active dialog")
                .0
                .clone()
        });
        vcx.update(|_, cx| {
            dialog_view.update(cx, |d, cx| {
                d.choose(true, cx);
                d.choose(true, cx);
            });
        });
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        assert!(vcx.read(|cx| panel.read(cx).reassign_dialog.is_none()));
        let saved = vcx.read(|cx| {
            cx.global::<KeymapHandle>()
                .0
                .read(cx)
                .script_registry()
                .saved_bindings()
                .into_iter()
                .find(|b| b.id == macro_id)
                .map(|b| b.shortcut)
        });
        assert_eq!(saved.as_deref(), Some("Alt-Ctrl-S"));

        vcx.update(|window, cx| {
            panel.update(cx, |p, cx| {
                p.recording = Some(Recording {
                    id: macro_id.clone(),
                    name: "Sample macro".to_owned(),
                    pressed: Some(Pressed {
                        accel: "Ctrl+Alt+D".to_owned(),
                        keys: "Ctrl+Alt+D".into(),
                    }),
                    blocked: None,
                    refusal: None,
                });
                p.open_reassign_dialog(
                    "Ctrl+Alt+D".to_owned(),
                    "Other Action".to_owned(),
                    "Sample macro".to_owned(),
                    false,
                    window,
                    cx,
                );
            });
        });
        settle(vcx);
        let dialog_win = vcx.read(|cx| dialogs.read(cx).dialog_windows()[0]);
        let mut in_dialog = VisualTestContext::from_window(dialog_win, vcx);
        in_dialog.run_until_parked();
        in_dialog.simulate_keystrokes("escape");
        in_dialog.run_until_parked();
        settle(vcx);
        assert_eq!(vcx.read(|cx| dialogs.read(cx).depth()), 0);
        assert!(vcx.read(|cx| panel.read(cx).recording.is_none()));
    }
}
