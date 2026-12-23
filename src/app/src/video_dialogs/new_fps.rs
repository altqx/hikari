use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, EntityId, FocusHandle, Focusable,
    IntoElement, Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::InputState;
use hikari_grid_core::set_new_fps;
use hikari_i18n::FluentValue;
use hikari_shell::controls::{ControlColours, EditableComboBox};
use hikari_shell::{
    AppDialog, DialogContent, DialogWindowSpec, Modality, WorkspaceHandle, dialog_window_handle,
    program_direction, show_dialog_window,
};

use super::kit::{accept_only, column, form, note, push_button, text_input, tr, tr_args};

const DIALOG_ID: &str = "setNewFps";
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

pub(crate) struct SetNewFpsWindow {
    change_focus: FocusHandle,
    old: Entity<InputState>,
    new: Entity<InputState>,
    opened_for: Option<EntityId>,
    _subscriptions: Vec<Subscription>,
}

impl SetNewFpsWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (old, old_changes) = text_input(PRESETS[0], window, cx);
        let (new, new_changes) = text_input(PRESETS[2], window, cx);
        for input in [&old, &new] {
            accept_only(input, |c| c.is_ascii_digit() || c == '.', cx);
        }
        let mut subscriptions = vec![old_changes, new_changes];
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) {
            subscriptions.push(cx.observe(&workspace, |this, _, cx| {
                if active_session_id(cx) != this.opened_for {
                    cx.defer(reject);
                }
            }));
        }
        Self {
            change_focus: cx.focus_handle().tab_stop(true),
            old,
            new,
            opened_for: active_session_id(cx),
            _subscriptions: subscriptions,
        }
    }

    fn rates(&self, cx: &App) -> (Option<f64>, Option<f64>) {
        let typed = |input: &Entity<InputState>| rate(&input.read(cx).value());
        (typed(&self.old), typed(&self.new))
    }

    fn change(&mut self, cx: &mut Context<Self>) {
        let (Some(old), Some(new)) = self.rates(cx) else {
            return;
        };
        let session = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|w| w.0.read(cx).active_session_entity());
        let Some(session) = session.filter(|s| Some(s.entity_id()) == self.opened_for) else {
            reject(cx);
            return;
        };
        let changed = session.update(cx, |s, cx| {
            s.update_session(cx, |doc| set_new_fps(doc, old, new).is_ok())
        });
        if changed && let Some(handle) = dialog_window_handle(DIALOG_ID, cx) {
            handle.accept(cx);
        }
    }
}

fn reject(cx: &mut App) {
    if let Some(handle) = dialog_window_handle(DIALOG_ID, cx) {
        handle.reject(cx);
    }
}

impl Focusable for SetNewFpsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.change_focus.clone()
    }
}

impl AppDialog for SetNewFpsWindow {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.change(cx);
    }
}

impl Render for SetNewFpsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colours = ControlColours::active(cx);
        let dir = program_direction(cx);
        let problem = tr(cx, "conversion-type-a-frame-rate-such");
        let presets = PRESETS.map(SharedString::from);
        let rates = self.rates(cx);
        let scale = rates.0.zip(rates.1).map(|(old, new)| {
            let factor = FluentValue::from(format!("{:.3}", old / new));
            tr_args(
                cx,
                "conversion-every-start-and-end-time",
                &[("arg1", factor)],
            )
        });
        let field = |id: &'static str,
                     name: SharedString,
                     input: &Entity<InputState>,
                     valid: bool,
                     scale: Option<String>| {
            let said = if valid {
                scale.clone().map(SharedString::from).unwrap_or_default()
            } else {
                problem.clone()
            };
            let combo = EditableComboBox::new(id, input, presets.to_vec())
                .aria_label(name.clone())
                .aria_description(said);
            let column = column(6.0, dir)
                .child(div().w(px(112.0)).child(combo))
                .when(!valid, |column| {
                    column.child(note(problem.clone(), colours.danger))
                })
                .children(scale.map(|scale| note(scale, colours.muted)));
            (name, column.into_any_element())
        };
        let rows = [
            field(
                "fps-old",
                tr(cx, "conversion-subtitles-fps"),
                &self.old,
                rates.0.is_some(),
                None,
            ),
            field(
                "fps-new",
                tr(cx, "conversion-new-fps"),
                &self.new,
                rates.1.is_some(),
                scale,
            ),
        ];
        form(rows, cx)
    }
}

impl DialogContent for SetNewFpsWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let enabled = matches!(self.rates(cx), (Some(_), Some(_)));
        let change = push_button("fps-ok", tr(cx, "conversion-change-fps"), true, enabled)
            .track_focus(&self.change_focus)
            .on_click(cx.listener(|this, _, _, cx| this.change(cx)));
        let cancel = push_button("fps-cancel", tr(cx, "conversion-cancel"), false, true)
            .on_click(|_, _, cx| reject(cx));
        vec![change.into_any_element(), cancel.into_any_element()]
    }
}

pub(crate) fn open_set_new_fps(cx: &mut App) -> bool {
    if active_session_id(cx).is_none() {
        return false;
    }
    let mut spec = DialogWindowSpec::titled(DIALOG_ID, "conversion-set-new-fps");
    spec.modality = Modality::Window;
    spec.resizable = false;
    show_dialog_window(
        spec,
        |window, cx| cx.new(|cx| SetNewFpsWindow::new(window, cx)),
        cx,
    );
    true
}
