use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, EntityId, FocusHandle, Global, IntoElement,
    KeyDownEvent, Render, Window, div, prelude::*, px,
};
use hikari_grid_core::set_new_fps;
use hikari_i18n::FluentValue;
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, Modality, WorkspaceHandle,
    open_dialog_window,
};

use super::kit::{
    DialogHandle, Palette, TextKey, editable_combo, form_row, note, popup_list, push_button,
    text_key, tr, tr_args,
};

const PRESETS: [&str; 6] = ["23.976", "24", "25", "29.97", "30", "60"];

fn rate(text: &str) -> Option<f64> {
    let t = text.trim();
    let well_formed = match t.split_once('.') {
        None => !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()),
        Some((whole, frac)) => {
            whole.bytes().all(|b| b.is_ascii_digit())
                && frac.bytes().all(|b| b.is_ascii_digit())
                && (!whole.is_empty() || !frac.is_empty())
        }
    };
    if !well_formed {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| *v > 0.0)
}

fn active_session_id(cx: &App) -> Option<EntityId> {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|w| w.0.read(cx).active_session_entity())
        .map(|s| s.entity_id())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    Old,
    New,
}

struct OpenSetNewFps(DialogWindowHandle);

impl Global for OpenSetNewFps {}

pub(crate) struct SetNewFpsWindow {
    focus: FocusHandle,
    change_focus: FocusHandle,
    handle: DialogHandle,
    old: String,
    new: String,
    field: Field,
    menu: Option<Field>,
    opened_for: Option<EntityId>,
}

impl SetNewFpsWindow {
    fn new(handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            change_focus: cx.focus_handle().tab_stop(true),
            handle,
            old: PRESETS[0].to_owned(),
            new: PRESETS[2].to_owned(),
            field: Field::Old,
            menu: None,
            opened_for: active_session_id(cx),
        }
    }

    fn text_mut(&mut self, field: Field) -> &mut String {
        match field {
            Field::Old => &mut self.old,
            Field::New => &mut self.new,
        }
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

    fn change(&mut self, cx: &mut Context<Self>) {
        let (Some(old), Some(new)) = (rate(&self.old), rate(&self.new)) else {
            return;
        };
        let session = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|w| w.0.read(cx).active_session_entity());
        let Some(session) = session.filter(|s| Some(s.entity_id()) == self.opened_for) else {
            self.reject(cx);
            return;
        };
        let changed = session.update(cx, |s, cx| {
            s.update_session(cx, |doc| set_new_fps(doc, old, new).is_ok())
        });
        if changed {
            self.accept(cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match text_key(ev) {
            TextKey::Escape if self.menu.is_some() => {
                self.menu = None;
                cx.stop_propagation();
            }
            TextKey::Escape | TextKey::Enter => return,
            TextKey::Tab => {
                self.field = if self.field == Field::Old {
                    Field::New
                } else {
                    Field::Old
                };
                cx.stop_propagation();
            }
            TextKey::Backspace => {
                self.text_mut(self.field).pop();
                cx.stop_propagation();
            }
            TextKey::Insert(text) => {
                let field = self.field;
                let target = self.text_mut(field);
                target.extend(text.chars().filter(|c| c.is_ascii_digit() || *c == '.'));
                cx.stop_propagation();
            }
            TextKey::Other => return,
        }
        cx.notify();
    }

    fn combo(&self, field: Field, id: &'static str, cx: &mut Context<Self>) -> gpui::Div {
        let p = Palette::of(cx);
        let text = match field {
            Field::Old => self.old.clone(),
            Field::New => self.new.clone(),
        };
        let focused = self.field == field && self.menu.is_none();
        let entity = cx.entity().downgrade();
        let arrow_entity = entity.clone();
        let combo = editable_combo(
            id,
            &text,
            112.0,
            focused,
            self.menu == Some(field),
            &p,
            move |_, window, cx| {
                if let Some(this) = entity.upgrade() {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.field = field;
                        this.menu = None;
                        cx.notify();
                    });
                }
            },
            move |_, window, cx| {
                if let Some(this) = arrow_entity.upgrade() {
                    this.update(cx, |this, cx| {
                        window.focus(&this.focus, cx);
                        this.field = field;
                        this.menu = if this.menu == Some(field) {
                            None
                        } else {
                            Some(field)
                        };
                        cx.notify();
                    });
                }
            },
        );
        let mut wrap = div().relative().child(combo);
        if self.menu == Some(field) {
            let entries: Vec<String> = PRESETS.iter().map(|s| (*s).to_owned()).collect();
            let current = PRESETS.iter().position(|s| *s == text.as_str());
            wrap = wrap.child(div().absolute().top(px(26.0)).left_0().child(popup_list(
                id,
                None,
                112.0,
                &entries,
                current,
                &p,
                cx,
                move |this: &mut Self, picked, _, cx| {
                    if let Some(ix) = picked {
                        *this.text_mut(field) = PRESETS[ix].to_owned();
                    }
                    this.menu = None;
                    cx.notify();
                },
            )));
        }
        wrap
    }
}

impl Render for SetNewFpsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let old = rate(&self.old);
        let new = rate(&self.new);
        let problem = tr(cx, "conversion-type-a-frame-rate-such");
        let old_combo = self.combo(Field::Old, "fps-old", cx);
        let new_combo = self.combo(Field::New, "fps-new", cx);
        let mut old_col = div().flex().flex_col().gap(px(6.0)).child(old_combo);
        if old.is_none() {
            old_col = old_col.child(note(problem.clone(), p.danger));
        }
        let mut new_col = div().flex().flex_col().gap(px(6.0)).child(new_combo);
        match (old, new) {
            (_, None) => new_col = new_col.child(note(problem, p.danger)),
            (Some(o), Some(n)) => {
                let scale = tr_args(
                    cx,
                    "conversion-every-start-and-end-time",
                    &[("arg1", FluentValue::from(format!("{:.3}", o / n)))],
                );
                new_col = new_col.child(note(scale, p.muted));
            }
            (None, Some(_)) => {}
        }
        let label_width = 104.0;
        div()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(form_row(
                tr(cx, "conversion-subtitles-fps"),
                label_width,
                old_col,
            ))
            .child(form_row(tr(cx, "conversion-new-fps"), label_width, new_col))
    }
}

impl DialogContent for SetNewFpsWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let enabled = rate(&self.old).is_some() && rate(&self.new).is_some();
        let mut change = push_button("fps-ok", tr(cx, "conversion-change-fps"), true, enabled, &p)
            .track_focus(&self.change_focus);
        if enabled {
            change = change.on_click(cx.listener(|this, _, _, cx| this.change(cx)));
        }
        let cancel = push_button("fps-cancel", tr(cx, "conversion-cancel"), false, true, &p)
            .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        vec![change.into_any_element(), cancel.into_any_element()]
    }
}

pub(crate) fn open_set_new_fps(window: &mut Window, cx: &mut App) -> bool {
    if active_session_id(cx).is_none() {
        return false;
    }
    if let Some(open) = cx.try_global::<OpenSetNewFps>().map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| SetNewFpsWindow::new(handle.clone(), cx));
    let enter = view.downgrade();
    let mut spec = DialogWindowSpec::new("setNewFps", tr(cx, "conversion-set-new-fps"));
    spec.modality = Modality::Window;
    spec.resizable = false;
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).change_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter.upgrade() {
            view.update(cx, |this, cx| this.change(cx));
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.set_global(OpenSetNewFps(opened));
    true
}
