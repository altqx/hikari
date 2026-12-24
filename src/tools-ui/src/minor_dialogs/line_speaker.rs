use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Window, div, px,
};
use gpui_component::input::InputState;
use hikari_grid_core::{shared_detail, speakers};
use hikari_settings::WindowId;
use hikari_shell::{CommandRegistry, DialogContent};
use serde_json::json;

use super::kit::{
    self, DialogBody, Palette, body_column, button, editable_combo, input_text, new_input, tr,
};
use super::with_active_session;

const SET_LINE_SPEAKER: &str = "grid.set_line_speaker";
const DIALOG_ID: &str = "lineSpeaker";
const FIELD_WIDTH: f32 = 320.0;

pub(super) fn open(shell: WindowId, cx: &mut App) {
    kit::open_dialog(DIALOG_ID, true, shell, cx, move |window, cx| {
        LineSpeakerDialog::new(shell, window, cx)
    });
}

struct LineSpeakerDialog {
    shell: WindowId,
    focus: FocusHandle,
    name: Entity<InputState>,
    names: Vec<SharedString>,
}

impl LineSpeakerDialog {
    fn new(shell: WindowId, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (names, speaker) = with_active_session(shell, cx, |session| {
            let speaker = shared_detail(session, None, |line| line.details.speaker.clone());
            (speakers(session.document()), speaker.flatten())
        })
        .unwrap_or_default();
        Self {
            shell,
            focus: cx.focus_handle(),
            name: new_input(speaker.unwrap_or_default(), None, window, cx),
            names: names.into_iter().map(SharedString::from).collect(),
        }
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let args = json!({ "speaker": input_text(&self.name, cx) });
        let _ = CommandRegistry::dispatch_global(SET_LINE_SPEAKER, &args, Some(window), cx);
        kit::finish(DIALOG_ID, self.shell, true, cx);
    }
}

impl Focusable for LineSpeakerDialog {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl DialogBody for LineSpeakerDialog {
    fn title(&self, cx: &App) -> SharedString {
        tr(cx, "grid-speaker")
    }

    fn natural_width(&self) -> f32 {
        0.0
    }

    fn initial_focus(&self, cx: &App) -> Option<FocusHandle> {
        Some(self.name.read(cx).focus_handle(cx))
    }

    fn press_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.apply(window, cx);
    }
}

impl DialogContent for LineSpeakerDialog {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let shell = self.shell;
        vec![
            button(
                "lineSpeakerApply",
                tr(cx, "grid-set-speaker"),
                true,
                true,
                cx.listener(|this, _, window, cx| this.apply(window, cx)),
            )
            .into_any_element(),
            button(
                "lineSpeakerCancel",
                tr(cx, "grid-cancel"),
                false,
                true,
                move |_, _, cx| kit::finish(DIALOG_ID, shell, false, cx),
            )
            .into_any_element(),
        ]
    }
}

impl Render for LineSpeakerDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let hint = tr(cx, "grid-line-speaker");
        let muted = Palette::of(cx).muted;
        let field = editable_combo(
            "lineSpeakerName",
            tr(cx, "grid-speaker"),
            Some(hint.clone()),
            &self.name,
            &self.names,
            FIELD_WIDTH,
        );
        let hint = div().w(px(FIELD_WIDTH)).text_color(muted).child(hint);
        let body = body_column(cx).gap(px(10.0)).child(field).child(hint);
        div().track_focus(&self.focus).flex().flex_col().child(body)
    }
}
