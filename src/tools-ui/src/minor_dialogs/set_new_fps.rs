use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, accesskit::Role, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::DocumentId;
use hikari_grid_core::set_new_fps;
use hikari_i18n::FluentValue;
use hikari_settings::WindowId;
use hikari_shell::DialogContent;

use super::active_session;
use super::kit::{
    self, DialogBody, Palette, body_column, button, caption_cells, caption_grid, editable_combo,
    input_text, label, mirrored_row, tr, tr_args,
};

const DIALOG_ID: &str = "setNewFps";
const PRESETS: [&str; 6] = ["23.976", "24", "25", "29.97", "30", "60"];

pub(super) fn open(shell: WindowId, cx: &mut App) {
    kit::open_dialog(DIALOG_ID, true, shell, cx, move |window, cx| {
        SetNewFpsWindow::new(shell, window, cx)
    });
}

fn rate(text: &str) -> Option<f64> {
    let t = text.trim();
    let well_formed = !t.is_empty()
        && t.chars().all(|c| c.is_ascii_digit() || c == '.')
        && t.matches('.').count() <= 1
        && t != ".";
    if !well_formed {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| *v > 0.0)
}

struct SetNewFpsWindow {
    shell: WindowId,
    focus: FocusHandle,
    default_button: FocusHandle,
    opened_for: Option<DocumentId>,
    old_fps: Entity<InputState>,
    new_fps: Entity<InputState>,
    _subs: Vec<Subscription>,
}

impl SetNewFpsWindow {
    fn new(shell: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let digits = |window: &mut Window, cx: &mut Context<Self>, value: &'static str| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .validate(|text, _| text.chars().all(|c| c.is_ascii_digit() || c == '.'))
            })
        };
        let old_fps = digits(window, cx, PRESETS[0]);
        let new_fps = digits(window, cx, PRESETS[2]);
        let subs = [&old_fps, &new_fps]
            .map(|state| {
                cx.subscribe(state, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                })
            })
            .into_iter()
            .collect();
        Self {
            shell,
            focus: cx.focus_handle(),
            default_button: cx.focus_handle().tab_stop(true),
            opened_for: active_session(shell, cx).map(|(id, _)| id),
            old_fps,
            new_fps,
            _subs: subs,
        }
    }

    fn rates(&self, cx: &App) -> (Option<f64>, Option<f64>) {
        (
            rate(&input_text(&self.old_fps, cx)),
            rate(&input_text(&self.new_fps, cx)),
        )
    }

    fn change(&mut self, cx: &mut Context<Self>) {
        let (Some(old), Some(new)) = self.rates(cx) else {
            return;
        };
        let Some((id, session)) = active_session(self.shell, cx) else {
            kit::finish(DIALOG_ID, self.shell, false, cx);
            return;
        };
        if Some(id) != self.opened_for {
            kit::finish(DIALOG_ID, self.shell, false, cx);
            return;
        }
        let done = session.update(cx, |s, cx| {
            s.update_session(cx, |session| set_new_fps(session, old, new))
        });
        if done.is_ok() {
            kit::finish(DIALOG_ID, self.shell, true, cx);
        }
    }

    fn field(
        id: &'static str,
        name: SharedString,
        description: Option<SharedString>,
        state: &Entity<InputState>,
    ) -> gpui::Div {
        let presets: Vec<SharedString> = PRESETS
            .iter()
            .map(|p| SharedString::new_static(p))
            .collect();
        editable_combo(id, name, description, state, &presets, 112.0)
    }
}

impl Focusable for SetNewFpsWindow {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for SetNewFpsWindow {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "conversion-set-new-fps")
    }

    fn natural_width(&self) -> f32 {
        0.0
    }

    fn default_button(&self, cx: &App) -> Option<FocusHandle> {
        ({
            let (old, new) = self.rates(cx);
            old.is_some() && new.is_some()
        })
        .then(|| self.default_button.clone())
    }

    fn press_enter(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.change(cx);
    }
}

impl DialogContent for SetNewFpsWindow {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        let (old, new) = self.rates(cx);
        let usable = old.is_some() && new.is_some();
        vec![
            button(
                "fpsOk",
                tr(cx, "conversion-change-fps"),
                true,
                usable,
                cx.listener(|this, _, _, cx| this.change(cx)),
            )
            .track_focus(&self.default_button)
            .into_any_element(),
            button(
                "fpsCancel",
                tr(cx, "conversion-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for SetNewFpsWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let (old, new) = self.rates(cx);
        let problem_text = tr(cx, "conversion-type-a-frame-rate-such");
        let problem = |id: &'static str| {
            div()
                .id(id)
                .role(Role::Alert)
                .aria_label(problem_text.clone())
                .text_color(p.danger)
                .child(problem_text.clone())
        };
        let old_description = old.is_none().then(|| problem_text.clone());
        let caption = |text: SharedString| label(text).pt(px(6.0));
        let old_column = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(mirrored_row(cx).child(Self::field(
                "oldFps",
                tr(cx, "conversion-subtitles-fps"),
                old_description,
                &self.old_fps,
            )))
            .when(old.is_none(), |d| d.child(problem("oldFpsProblem")));
        let scale = old.zip(new).map(|(o, n)| {
            tr_args(
                cx,
                "conversion-every-start-and-end-time",
                &[("arg1", FluentValue::from(format!("{:.3}", o / n)))],
            )
        });
        let new_description = match new {
            None => Some(problem_text.clone()),
            Some(_) => scale.clone().map(SharedString::from),
        };
        let new_column = div()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .child(mirrored_row(cx).child(Self::field(
                "newFps",
                tr(cx, "conversion-new-fps"),
                new_description,
                &self.new_fps,
            )))
            .when(new.is_none(), |d| d.child(problem("newFpsProblem")))
            .when_some(scale, |d, text| {
                d.child(div().text_color(p.muted).child(text))
            });
        div().track_focus(&self.focus).flex().flex_col().child(
            body_column(cx).child(
                caption_grid(cx)
                    .gap_x(px(12.0))
                    .gap_y(px(12.0))
                    .children(caption_cells(
                        caption(tr(cx, "conversion-subtitles-fps")),
                        old_column,
                        cx,
                    ))
                    .children(caption_cells(
                        caption(tr(cx, "conversion-new-fps")),
                        new_column,
                        cx,
                    )),
            ),
        )
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Empty, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_shell::{WorkspaceEntity, WorkspaceHandle, install_shell_globals};

    use super::*;

    const LINE: &[u8] = b"[Events]\nDialogue: 0,0:01:00.00,0:01:02.00,Default,,0,0,0,,a\n";

    #[gpui::test]
    fn retimes_its_own_windows_document_while_another_window_is_active(cx: &mut TestAppContext) {
        const OWN: WindowId = WindowId(0);
        const OTHER: WindowId = WindowId(1);
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            workspace
        });
        let [own, other] = [OWN, OTHER].map(|shell| {
            let document = SubtitleDocument::new(load_ass(LINE).document);
            workspace.update(cx, |ws, cx| ws.create_unsaved_in(shell, document, cx))
        });
        let window = cx.add_window(|_, _| Empty);
        let dialog = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| SetNewFpsWindow::new(OWN, window, cx))
            })
            .expect("window");

        workspace.update(cx, |ws, cx| ws.activate_window(OTHER, cx));
        dialog.update(cx, |dialog, cx| dialog.change(cx));

        let start = |id| {
            workspace.read_with(cx, |ws, cx| {
                let session = ws.session(id, cx).expect("open");
                let line = session.document().lines().next().expect("line");
                line.start.value.microseconds()
            })
        };
        assert_ne!(start(own), 60_000_000);
        assert_eq!(start(other), 60_000_000);
    }
}
