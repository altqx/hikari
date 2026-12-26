use gpui::{
    AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton,
    MouseDownEvent, Pixels, Point, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    CommandRegistry, HotkeyWindow, I18nEntity, KeymapHandle, LocaleDirectionExt as _,
    ShellPreferences, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

pub const PANEL_REFERENCE: &str = "Reference";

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
    OpenMenuFromKeyboard,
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

/// Dock tab title, "Reference · <file>".
pub fn dock_title(file: &str, i18n: &I18nEntity) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", file.to_owned());
    i18n.format("reference-reference-d360c10e", &args)
}

/// Screen reader name of the panel, "Reference (protected, read-only): <file>".
pub fn pane_name(file: &str, i18n: &I18nEntity) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", file.to_owned());
    i18n.format("reference-reference-protected-read-only", &args)
}

fn opens_menu(event: &KeyDownEvent) -> bool {
    let ks = &event.keystroke;
    ks.key == "menu" || (ks.key == "f10" && ks.modifiers.shift && !ks.modifiers.control)
}

/// Runs the Grid shortcut for `event` on the editing target, as qt-final's runGridHotkey does.
fn run_grid_hotkey(event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
    let allow_numpad = cx
        .try_global::<ShellPreferences>()
        .is_some_and(|p| p.allow_numpad_hotkeys);
    let Some(action) = cx.try_global::<KeymapHandle>().and_then(|h| {
        h.0.read(cx)
            .keymap()
            .resolve_keystroke(HotkeyWindow::Grid, &event.keystroke, false, allow_numpad)
            .map(str::to_owned)
    }) else {
        return false;
    };
    let handled = cx
        .try_global::<CommandRegistry>()
        .is_some_and(|registry| registry.has_handler(&action));
    if handled {
        window.defer(cx, move |window, cx| {
            let _ = CommandRegistry::dispatch_global(&action, &Value::Null, Some(window), cx);
        });
    }
    handled
}

impl ReferencePanel {
    pub fn new(i18n: Entity<I18nEntity>, grid: AnyView, cx: &mut Context<Self>) -> Self {
        Self {
            i18n,
            grid,
            focus: cx.focus_handle(),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let action = clipboard_action(event)
            .or_else(|| opens_menu(event).then_some(ReferenceAction::OpenMenuFromKeyboard));
        if let Some(action) = action {
            cx.emit(action);
            cx.stop_propagation();
        } else if run_grid_hotkey(event, window, cx) {
            cx.stop_propagation();
        }
    }
}

impl Render for ReferencePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let i18n = self.i18n.read(cx);
        let dir = i18n.direction();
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
            .capture_key_down(cx.listener(Self::on_key_down))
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
                    .px(panel_padding_px())
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .text_align_for(dir)
                    .text_size(px(FOOTER_TEXT_SIZE))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .truncate()
                            .child(footer),
                    ),
            )
    }
}
