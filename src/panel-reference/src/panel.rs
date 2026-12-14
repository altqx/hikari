use gpui::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_shell::{I18nEntity, active_theme, colour_to_rgba};
use hikari_theme::ThemeMetrics;

pub const PANEL_REFERENCE: &str = "Reference";

const FOOTER_PADDING: f32 = 8.0;
const FOOTER_TEXT_SIZE: f32 = 12.0;
pub const MIN_BODY_WIDTH: f32 = 240.0;
pub const MIN_BODY_ROWS: usize = 3;

/// A request from the Reference panel or its header row; the app owns the reference and runs it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ReferenceAction {
    SetLinked(bool),
    StepMatch(isize),
    ShowNearest,
    Copy,
    RefuseChange,
    Cut,
    OpenContextMenu(Point<Pixels>),
    ChooseOccurrence(usize),
}

/// qt-final's ReferenceTray body: the read-only reference grid over its muted footer line.
pub struct ReferencePanel {
    i18n: Entity<I18nEntity>,
    grid: AnyView,
    focus: FocusHandle,
}

impl EventEmitter<ReferenceAction> for ReferencePanel {}

impl Focusable for ReferencePanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Ctrl+C, Ctrl+X and Ctrl+V with no other modifier, which the reference grid answers itself.
pub fn clipboard_action(event: &KeyDownEvent) -> Option<ReferenceAction> {
    let m = event.keystroke.modifiers;
    if !m.control || m.shift || m.alt || m.platform {
        return None;
    }
    match event.keystroke.key.as_str() {
        "c" => Some(ReferenceAction::Copy),
        "x" => Some(ReferenceAction::Cut),
        "v" => Some(ReferenceAction::RefuseChange),
        _ => None,
    }
}

impl ReferencePanel {
    pub fn new(i18n: Entity<I18nEntity>, grid: AnyView, cx: &mut Context<Self>) -> Self {
        Self {
            i18n,
            grid,
            focus: cx.focus_handle(),
        }
    }

    /// Dock tab title, "Reference · <file>".
    pub fn dock_title(&self, file: &str, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", file.to_owned());
        self.i18n
            .read(cx)
            .format("reference-reference-d360c10e", &args)
    }

    /// Panel title, "Reference (protected, read-only): <file>".
    pub fn panel_title(&self, file: &str, cx: &App) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", file.to_owned());
        self.i18n
            .read(cx)
            .format("reference-reference-protected-read-only", &args)
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(action) = clipboard_action(event) {
            cx.emit(action);
            cx.stop_propagation();
        }
    }
}

impl Render for ReferencePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let i18n = self.i18n.read(cx);
        let grid_label: SharedString = i18n
            .get("reference-reference-lines-protected-read-only")
            .into_owned()
            .into();
        let footer: SharedString = i18n
            .get("reference-read-only-independent-it-moves")
            .into_owned()
            .into();
        div()
            .id("referenceTray")
            .track_focus(&self.focus)
            .key_context("ReferenceTray")
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("referenceGrid")
                    .aria_label(grid_label)
                    .flex_1()
                    .min_h_0()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|_, event: &MouseDownEvent, _, cx| {
                            cx.emit(ReferenceAction::OpenContextMenu(event.position));
                        }),
                    )
                    .child(self.grid.clone()),
            )
            .child(
                div()
                    .id("referenceFooter")
                    .a11y_static_text(footer.clone())
                    .flex_none()
                    .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                    .px(px(FOOTER_PADDING))
                    .flex()
                    .items_center()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(FOOTER_TEXT_SIZE))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(footer),
            )
    }
}
