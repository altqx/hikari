use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Div, Entity, FocusHandle, Focusable as _,
    FontWeight, HighlightStyle, IntoElement, KeyDownEvent, MouseButton, Render, SharedString,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, OutdentInline, Redo, TextDecoration, TextareaState,
    Undo,
};
use hikari_a11y::ControlA11yExt;
use hikari_document::DraftChange;
use hikari_editor_core::editor_time_texts;
use hikari_editor_core::syntax::{TextState, colour_runs, text_state};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{Button, Segment, SegmentedButtons, TextArea, mark_focused_as_tab};
use hikari_shell::{
    CommandAvailability, CommandRegistry, ContextMenuSpec, FullscreenTypesettingChrome, I18nHandle,
    LocaleDirectionExt as _, MenuItem, SettingsHandle, VideoFullscreenControl,
    VideoFullscreenRequest, VideoFullscreenState, WorkspaceHandle, active_theme, colour_to_rgba,
};
use hikari_subtitle::{Line, LineId, SubtitleFormat};
use hikari_theme::{ThemeMetrics, UiFont};
use hikari_visual_tools::{Family, family_info};
use serde_json::{Value, json};

use crate::all_tags_window::AllTagsWindow;
use crate::bar::VisualSubBar;
use crate::commands::shell_for;
use crate::controller::VisualToolsController;
use crate::dialog_kit::InputsHome;
use crate::dialogs::AllTagsEditorState;
use crate::host::{editable_session_entity, session_entity};
use crate::rail::{bound_keys, family_icon_role, family_name, observe_visual_sources};
use crate::shapes_window::ShapesWindow;
use crate::style_picker::StylePicker;
use crate::views::{family_short_ftl, translate};
use crate::widgets::{
    BoundsCell, MenuButton, Palette, bounds_probe, click_menu_button, icon, tip_builder,
    tool_button,
};
use crate::window_tools::{active_shell, set_view_in, view_in};

const COMMAND: &str = "GLOBAL_FULL_SCREEN_TYPESETTING";
const RAIL_GROUPS: [&[Family]; 5] = [
    &[Family::Crosshair],
    &[
        Family::Position,
        Family::Move,
        Family::Scale,
        Family::RotationZ,
        Family::RotationXY,
        Family::Perspective,
    ],
    &[Family::RectangleClip, Family::VectorClip],
    &[Family::Drawing, Family::Gradient, Family::TextOnPath],
    &[Family::PositionShifter, Family::Hydra],
];

pub(crate) fn register(reg: &mut CommandRegistry) {
    reg.register_handler(COMMAND, |_args, window, cx| {
        let shell = shell_for(COMMAND, window.as_deref(), cx)?;
        let state =
            VideoFullscreenControl::request(VideoFullscreenRequest::ToggleTypesetting, window, cx)
                .unwrap_or_default();
        if !state.typesetting {
            clear_tool(shell, cx);
        }
        Ok(json!({ "typesetting": state.typesetting }))
    });
    reg.set_checked(COMMAND, |cx| is_active(active_shell(cx), cx));
    reg.set_availability(COMMAND, |cx| {
        if video_state(active_shell(cx), cx).has_video {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(Some("main-window-open-a-video-first"))
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FullscreenToolKind {
    Shapes,
    Tags,
}

pub(crate) fn is_active(shell: WindowId, cx: &App) -> bool {
    VideoFullscreenControl::state(shell, cx).is_some_and(|s| s.typesetting)
}

pub(crate) fn inspector_width(window: &Window) -> f32 {
    if f32::from(window.viewport_size().width) < 1400.0 {
        288.0
    } else {
        320.0
    }
}

pub(crate) fn open_tool(shell: WindowId, kind: FullscreenToolKind, cx: &mut App) -> bool {
    let Some(host) = view_in::<InspectorHost>(shell, cx) else {
        return false;
    };
    host.update(cx, |host, cx| {
        host.pending = Some(kind);
        cx.notify();
    });
    true
}

pub(crate) fn close_tool(shell: WindowId, window: &mut Window, cx: &mut App) {
    if let Some(host) = view_in::<InspectorHost>(shell, cx) {
        host.update(cx, |host, cx| {
            host.pending = None;
            host.close(window, cx);
        });
    }
}

pub(crate) fn clear_tool(shell: WindowId, cx: &mut App) {
    if let Some(host) = view_in::<InspectorHost>(shell, cx) {
        host.update(cx, |host, cx| {
            host.pending = None;
            if host.active.take().is_some() {
                cx.notify();
            }
        });
    }
}

enum ActiveTool {
    Shapes(Entity<ShapesWindow>),
    Tags(Entity<AllTagsWindow>),
}

struct InspectorHost {
    tools: Entity<VisualToolsController>,
    pending: Option<FullscreenToolKind>,
    bar: Entity<VisualSubBar>,
    active: Option<ActiveTool>,
    dialog_focus: FocusHandle,
    subs: Option<Vec<Subscription>>,
}

impl InspectorHost {
    fn new(tools: Entity<VisualToolsController>, cx: &mut Context<Self>) -> Self {
        Self {
            bar: cx.new(|_| VisualSubBar::inspector(tools.clone())),
            tools,
            pending: None,
            active: None,
            dialog_focus: cx.focus_handle(),
            subs: None,
        }
    }

    fn take_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(kind) = self.pending.take() else {
            return;
        };
        let shell = self.tools.read(cx).shell();
        match kind {
            FullscreenToolKind::Shapes => {
                if let Some(ActiveTool::Shapes(view)) = &self.active {
                    let focus = view.read(cx).first_focus();
                    window.focus(&focus, cx);
                    return;
                }
                let view = crate::shapes_window::new_inspector_shapes(shell, cx);
                let focus = view.read(cx).first_focus();
                self.active = Some(ActiveTool::Shapes(view));
                window.focus(&focus, cx);
            }
            FullscreenToolKind::Tags => {
                if let Some(ActiveTool::Tags(view)) = &self.active {
                    let focus = view.read(cx).first_focus();
                    window.focus(&focus, cx);
                    return;
                }
                let view = crate::all_tags_window::new_inspector_tags(shell, cx);
                let focus = view.read(cx).first_focus();
                self.active = Some(ActiveTool::Tags(view));
                window.focus(&focus, cx);
            }
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active.is_none() {
            return;
        }
        let had_focus = self.dialog_focus.contains_focused(window, cx);
        self.active = None;
        if had_focus {
            let bar = self.bar.clone();
            window.defer(cx, move |window, cx| {
                let focus = bar.update(cx, |bar, cx| bar.ensure_focus(cx));
                window.focus(&focus, cx);
            });
        }
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.keystroke.key.as_str() == "escape" && self.active.is_some() {
            self.close(window, cx);
            cx.stop_propagation();
        }
    }
}

impl Render for InspectorHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(&self.tools, cx));
        }
        self.take_pending(window, cx);
        let Some(active) = &self.active else {
            return self.bar.clone().into_any_element();
        };
        let p = Palette::of(cx);
        let (title, pane) = match active {
            ActiveTool::Shapes(view) => (
                translate(cx, "visual-tools-edit-shapes-ecc46347"),
                view.clone().into_any_element(),
            ),
            ActiveTool::Tags(view) => (
                SharedString::from(AllTagsEditorState::title(cx)),
                view.clone().into_any_element(),
            ),
        };
        let close_text = translate(cx, "visual-tools-close");
        let header = div()
            .w_full()
            .flex_shrink_0()
            .pt(px(12.0))
            .px(px(12.0))
            .pb(px(4.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title.clone()),
            )
            .child(
                tool_button(
                    "fullscreen-tool-dialog-close",
                    "window-close",
                    24.0,
                    false,
                    true,
                    window,
                    cx,
                )
                .a11y_button(close_text.clone())
                .tooltip(tip_builder(close_text))
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))),
            );
        div()
            .id("fullscreen-tool-dialog")
            .text_align_for(p.dir)
            .role(gpui::accesskit::Role::Pane)
            .aria_label(title)
            .track_focus(&self.dialog_focus)
            .on_key_down(cx.listener(Self::on_key))
            .w(px(inspector_width(window)))
            .flex_shrink_0()
            .h_full()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(13.0))
            .flex()
            .flex_col()
            .child(header)
            .child(
                div()
                    .id("fullscreen-tool-dialog-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .child(div().w_full().px(px(12.0)).pb(px(24.0)).child(pane)),
            )
            .into_any_element()
    }
}

pub(crate) fn build(
    tools: Entity<VisualToolsController>,
    cx: &mut App,
) -> FullscreenTypesettingChrome {
    let inspector = cx.new(|cx| InspectorHost::new(tools.clone(), cx));
    set_view_in(tools.read(cx).shell(), inspector.downgrade(), cx);
    FullscreenTypesettingChrome {
        top: cx.new(|_| TopBar::new(tools.clone())).into(),
        rail: cx.new(|_| NamedRail::new(tools.clone())).into(),
        inspector: inspector.into(),
        line_box: cx.new(|cx| LineBox::new(tools.clone(), cx)).into(),
        status: cx.new(|_| StatusRow::new(tools)).into(),
    }
}

pub(crate) fn translate_args(cx: &App, ftl_id: &str, args: &[&str]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return ftl_id.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (i, arg) in args.iter().enumerate() {
        fluent.set(format!("arg{}", i + 1), arg.to_string());
    }
    i18n.0.read(cx).format(ftl_id, &fluent)
}

fn video_state(shell: WindowId, cx: &App) -> VideoFullscreenState {
    VideoFullscreenControl::state(shell, cx).unwrap_or_default()
}

fn run(command: &str, window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx);
}

fn tip_with_key(text: &str, symbol: &str, fallback: &str, cx: &App) -> String {
    let key = bound_keys(symbol, cx);
    let key = if key.is_empty() { fallback } else { &key };
    if key.is_empty() {
        text.to_owned()
    } else {
        format!("{text} ({key})")
    }
}

pub(crate) struct SegmentChoice {
    text: SharedString,
    icon: Option<&'static str>,
    tip: Option<SharedString>,
}

impl SegmentChoice {
    pub(crate) fn new(text: impl Into<SharedString>) -> Self {
        Self {
            text: text.into(),
            icon: None,
            tip: None,
        }
    }

    pub(crate) fn icon(mut self, role: &'static str) -> Self {
        self.icon = Some(role);
        self
    }

    pub(crate) fn tip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }
}

pub(crate) type SegmentPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

pub(crate) struct Segmented {
    pub(crate) id: &'static str,
    pub(crate) choices: Vec<SegmentChoice>,
    pub(crate) current: usize,
    pub(crate) enabled: bool,
    pub(crate) fill: bool,
    pub(crate) height: f32,
}

pub(crate) fn segmented(shown: Segmented, on_pick: SegmentPick, window: &Window) -> Div {
    let segments = shown.choices.into_iter().map(|choice| {
        let mut segment = Segment::new(choice.text);
        if let Some(role) = choice.icon {
            segment = segment.icon(role);
        }
        match choice.tip {
            Some(tip) => segment.tip(tip),
            None => segment,
        }
    });
    let buttons = SegmentedButtons::new(shown.id, segments.collect(), shown.current)
        .disabled(!shown.enabled)
        .height(shown.height)
        .on_activate(move |index, window, cx| on_pick(index, window, cx));
    let group = div().h(px(shown.height));
    if shown.fill {
        group.w_full().child(buttons.shortens())
    } else {
        let width = buttons.least_width(window);
        group.flex_none().w(px(width)).child(buttons)
    }
}

fn muted_label(text: impl Into<SharedString>, p: &Palette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_color(p.muted)
        .child(text.into())
}

fn background(cx: &App) -> gpui::Rgba {
    colour_to_rgba(Palette::of(cx).roles.background())
}

fn document_title(shell: WindowId, cx: &App) -> String {
    let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
        return String::new();
    };
    let ws = ws.0.read(cx);
    ws.active_in(shell)
        .and_then(|id| ws.tab_label(id, cx))
        .unwrap_or_default()
}

struct TopBar {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
    zoom_cell: Option<BoundsCell>,
    zoom_menu: MenuButton,
}

impl TopBar {
    fn new(tools: Entity<VisualToolsController>) -> Self {
        Self {
            tools,
            subs: None,
            zoom_cell: None,
            zoom_menu: MenuButton::default(),
        }
    }
}

fn zoom_levels() -> Vec<MenuItem> {
    vec![
        MenuItem::command("GLOBAL_VIDEO_ZOOM_FIT", "main-window-fit-to-panel"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_50", "video-50"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_100", "video-100"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_200", "video-200"),
        MenuItem::command(
            "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
            "main-window-1-1-device-pixels",
        ),
        MenuItem::Separator,
        MenuItem::command("GLOBAL_VIDEO_ZOOM_IN", "main-window-zoom-in"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_OUT", "main-window-zoom-out"),
    ]
}

impl TopBar {
    fn zoom_readout(
        &mut self,
        state: &VideoFullscreenState,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !state.has_video {
            return None;
        }
        let p = Palette::of(cx);
        let cell = self
            .zoom_cell
            .get_or_insert_with(|| Rc::new(Cell::new(Bounds::default())))
            .clone();
        let open = self.zoom_menu.is_open();
        let hover = p.hover;
        let mut readout = div()
            .id("fullscreen-zoom-readout")
            .relative()
            .h(px(24.0))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(2.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .text_color(p.text)
            .hover(move |s| s.bg(hover))
            .a11y_button(translate_args(
                cx,
                "video-video-zoom-2fde3857",
                &[state.zoom_text.to_string().as_str()],
            ))
            .child(bounds_probe(cell.clone(), None))
            .child(state.zoom_text.clone())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.zoom_menu.press()),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                let at = cell.get();
                let spec = ContextMenuSpec::new(at.origin, zoom_levels()).below(at);
                click_menu_button(this, |bar| &mut bar.zoom_menu, spec, window, cx);
            }));
        if open {
            readout = readout.bg(p.hover);
        } else {
            readout = readout.tooltip(tip_builder(translate(cx, "video-video-zoom-dbfbb2a3")));
        }
        Some(readout.into_any_element())
    }
}

impl Render for TopBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(&self.tools, cx));
        }
        let p = Palette::of(cx);
        let state = video_state(self.tools.read(cx).shell(), cx);
        let shell = self.tools.read(cx).shell();
        let title = translate(cx, "video-full-screen-typesetting");
        let document = document_title(shell, cx);
        let mode = Segmented {
            id: "fullscreen-mode",
            choices: vec![
                SegmentChoice::new(translate(cx, "video-simple"))
                    .icon("media-play")
                    .tip(translate(cx, "video-simple-switch-to-full-screen")),
                SegmentChoice::new(translate(cx, "video-typesetting")).icon("tool-position"),
            ],
            current: 1,
            enabled: true,
            fill: false,
            height: 28.0,
        };
        let mode = segmented(
            mode,
            Rc::new(move |index: usize, window: &mut Window, cx: &mut App| {
                if index == 0 {
                    clear_tool(shell, cx);
                    VideoFullscreenControl::request(
                        VideoFullscreenRequest::Simple,
                        Some(window),
                        cx,
                    );
                }
            }),
            window,
        );
        let leave = translate(cx, "video-leave-full-screen");
        let esc = translate(cx, "visual-tools-key-esc");
        let leave_tip = tip_with_key(&leave, "VIDEO_FULL_SCREEN", &esc, cx);
        let exit = tool_button(
            "fullscreen-typesetting-exit",
            "fullscreen-exit",
            24.0,
            false,
            true,
            window,
            cx,
        )
        .a11y_button(leave)
        .tooltip(tip_builder(leave_tip))
        .on_click(move |_, window, cx| {
            clear_tool(shell, cx);
            VideoFullscreenControl::request(VideoFullscreenRequest::Leave, Some(window), cx);
        });
        div()
            .id("fullscreen-top-bar")
            .text_align_for(p.dir)
            .role(gpui::accesskit::Role::Toolbar)
            .aria_label(title)
            .h(px(40.0))
            .w_full()
            .flex_shrink_0()
            .ps_for(p.dir, px(8.0))
            .pe_for(p.dir, px(4.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(12.0))
            .bg(background(cx))
            .text_color(p.text)
            .text_size(px(13.0))
            .child(mode)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis_middle()
                    .text_color(p.muted)
                    .text_align_by(&document)
                    .child(document),
            )
            .children(self.zoom_readout(&state, cx))
            .child(exit)
    }
}

struct NamedRail {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
}

impl NamedRail {
    fn new(tools: Entity<VisualToolsController>) -> Self {
        Self { tools, subs: None }
    }
}

impl Render for NamedRail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(&self.tools, cx));
        }
        let p = Palette::of(cx);
        let tools = self.tools.read(cx);
        let (active, enabled) = (tools.active_family(), tools.rail_enabled(cx));
        let narrow = f32::from(window.viewport_size().width) < 1400.0;
        let mut list = div()
            .id("fullscreen-tool-rail")
            .text_align_for(p.dir)
            .role(gpui::accesskit::Role::List)
            .aria_label(translate(cx, "visual-tools-visual-tools"))
            .w(px(if narrow { 160.0 } else { 188.0 }))
            .flex_shrink_0()
            .h_full()
            .pt(px(4.0))
            .overflow_y_scroll()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(13.0))
            .flex()
            .flex_col();
        for (g, group) in RAIL_GROUPS.iter().enumerate() {
            for (j, &family) in group.iter().enumerate() {
                if g > 0 && j == 0 {
                    list = list.child(div().h(px(1.0)).w_full().flex_shrink_0().bg(p.line));
                }
                let chosen = family == active;
                let name = family_name(family, cx);
                let key = bound_keys(family_info(family).hotkey, cx);
                let tip = if key.is_empty() {
                    name.to_string()
                } else {
                    format!("{name} ({key})")
                };
                let tint = if enabled {
                    p.roles.text()
                } else {
                    p.roles.disabled()
                };
                let mut label = div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(if enabled { p.text } else { p.disabled })
                    .child(translate(cx, family_short_ftl(family)));
                if chosen {
                    label = label.font_weight(FontWeight::SEMIBOLD);
                }
                let mut row = div()
                    .id(("fullscreen-tool-row", family as usize))
                    .w_full()
                    .h(px(28.0))
                    .flex_shrink_0()
                    .ps_for(p.dir, px(10.0))
                    .pe_for(p.dir, px(8.0))
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(8.0))
                    .a11y_checkbox(name, chosen)
                    .tooltip(tip_builder(tip))
                    .children(icon(family_icon_role(family), 16.0, tint, window, cx))
                    .child(label);
                if chosen {
                    row = row.bg(p.select);
                    if p.high_contrast {
                        row = row.border_1().border_color(p.accent);
                    }
                }
                if enabled {
                    let hover = p.hover;
                    let pressed = p.pressed;
                    if !chosen {
                        row = row.hover(move |s| s.bg(hover));
                    }
                    row = row.active(move |s| s.bg(pressed)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.tools
                                .update(cx, |tools, cx| tools.toggle_family(family, cx));
                        },
                    ));
                }
                list = list.child(row);
            }
        }
        list
    }
}

struct StatusRow {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
}

impl StatusRow {
    fn new(tools: Entity<VisualToolsController>) -> Self {
        Self { tools, subs: None }
    }
}

impl Render for StatusRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(&self.tools, cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        let p = Palette::of(cx);
        let shell = self.tools.read(cx).shell();
        let state = video_state(shell, cx);
        let prev_text = translate(cx, "video-previous-frame");
        let next_text = translate(cx, "video-next-frame");
        let play_text = translate(
            cx,
            if state.playing {
                "video-pause"
            } else {
                "video-play"
            },
        );
        let prev = status_button(
            "fullscreen-typesetting-previous-frame",
            "frame-previous",
            prev_text.clone(),
            tip_with_key(&prev_text, "GLOBAL_PREVIOUS_FRAME", "", cx),
            state.has_video && state.frame > 0,
            "GLOBAL_PREVIOUS_FRAME",
            window,
            cx,
        );
        let play = status_button(
            "fullscreen-typesetting-play-pause",
            if state.playing {
                "media-pause"
            } else {
                "media-play"
            },
            play_text,
            tip_with_key(
                &translate(cx, "video-play-or-pause"),
                "VIDEO_PLAY_PAUSE",
                "",
                cx,
            ),
            state.has_video,
            "VIDEO_PLAY_PAUSE",
            window,
            cx,
        );
        let next = status_button(
            "fullscreen-typesetting-next-frame",
            "frame-next",
            next_text.clone(),
            tip_with_key(&next_text, "GLOBAL_NEXT_FRAME", "", cx),
            state.has_video && state.frame + 1 < state.frame_count,
            "GLOBAL_NEXT_FRAME",
            window,
            cx,
        );
        let time = VideoFullscreenControl::time_field(shell, cx);
        let line_of = active_line_position(shell, cx).map(|(number, total)| {
            translate_args(
                cx,
                "video-line-of",
                &[number.to_string().as_str(), total.to_string().as_str()],
            )
        });
        let size = (state.has_video && state.width > 0 && state.height > 0)
            .then(|| format!("{} × {}", state.width, state.height));
        div()
            .id("fullscreen-status-row")
            .role(gpui::accesskit::Role::Status)
            .aria_label(translate(cx, "video-video-status"))
            .h(px(28.0))
            .w_full()
            .flex_shrink_0()
            .ps_for(p.dir, px(4.0))
            .pe_for(p.dir, px(12.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(2.0))
            .bg(background(cx))
            .text_color(p.text)
            .text_size(px(13.0))
            .child(prev)
            .child(play)
            .child(next)
            .child(div().ms_for(p.dir, px(10.0)).children(time))
            .child(
                muted_label(
                    translate_args(
                        cx,
                        "video-frame-389133e0",
                        &[state.frame.max(0).to_string().as_str()],
                    ),
                    &p,
                )
                .ms_for(p.dir, px(10.0)),
            )
            .child(div().flex_1())
            .children(line_of.map(|t| muted_label(t, &p)))
            .children(size.map(|t| muted_label(t, &p).ms_for(p.dir, px(12.0))))
    }
}

#[allow(clippy::too_many_arguments)]
fn status_button(
    id: &'static str,
    role: &str,
    label: SharedString,
    tip: String,
    enabled: bool,
    command: &'static str,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<Div> {
    let button = tool_button(id, role, 24.0, false, enabled, window, cx)
        .a11y_button(label)
        .tooltip(tip_builder(tip));
    if enabled {
        button.on_click(move |_, window, cx| run(command, window, cx))
    } else {
        button
    }
}

fn line_button(
    id: &'static str,
    role: &str,
    label_ftl: &'static str,
    symbol: &str,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<Div> {
    let label = translate(cx, label_ftl);
    let tip = tip_with_key(&label, symbol, "", cx);
    tool_button(id, role, 24.0, false, true, window, cx)
        .a11y_button(label)
        .tooltip(tip_builder(tip))
}

fn active_line_position(shell: WindowId, cx: &App) -> Option<(usize, usize)> {
    let session = session_entity(shell, cx)?;
    let session = session.read(cx);
    let active = session.selection().active?;
    let mut total = 0;
    let mut number = None;
    for line in session.document().lines() {
        total += 1;
        if line.id == active {
            number = Some(total);
        }
    }
    Some((number?, total))
}

struct LineView {
    id: LineId,
    number: usize,
    text: String,
    times: String,
    style: String,
    syntax: Option<TextState>,
    editable: bool,
    draft: bool,
}

fn edits_translation(cx: &App) -> bool {
    cx.try_global::<CommandRegistry>()
        .is_some_and(|commands| commands.is_checked("GLOBAL_TRANSLATION_MODE", cx))
}

fn line_view(shell: WindowId, cx: &App) -> Option<LineView> {
    let entity = session_entity(shell, cx)?;
    let ent = entity.read(cx);
    let session = ent.session();
    let id = session.selection().active?;
    let (number, _) = active_line_position(shell, cx)?;
    let draft = ent.draft_line() == Some(id);
    let line = match ent.draft_record().filter(|_| draft) {
        Some(record) => record,
        None => Line::clone(session.document().line(id)?),
    };
    let format = ent.parts().format;
    let times = editor_time_texts(&line, format, None);
    let times = if times.end.is_empty() {
        times.start
    } else {
        format!("{} – {}", times.start, times.end)
    };
    let shown = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    Some(LineView {
        id,
        number,
        text: shown(if edits_translation(cx) {
            &line.translation
        } else {
            &line.text
        }),
        times,
        style: shown(&line.style),
        syntax: (format == SubtitleFormat::Ass)
            .then(|| text_state(line.comment, &shown(&line.effect))),
        editable: editable_session_entity(shell, cx).is_some(),
        draft,
    })
}

fn syntax_marks(line: &LineView, cx: &App) -> Vec<TextDecoration> {
    let Some(state) = line.syntax else {
        return Vec::new();
    };
    let colours = active_theme(cx).content.syntax;
    colour_runs(&line.text, state)
        .into_iter()
        .filter_map(|run| {
            let style = HighlightStyle {
                color: Some(colours[run.role as usize]?.to_hsla()),
                ..HighlightStyle::default()
            };
            Some(TextDecoration::new(run.start..run.end, style))
        })
        .collect()
}

fn on_one_line(text: &str, line_break: &str) -> String {
    text.replace("\r\n", "\n")
        .replace(['\r', '\n', '\u{2028}', '\u{2029}'], line_break)
}

struct LineBox {
    tools: Entity<VisualToolsController>,
    subs: Option<Vec<Subscription>>,
    session: Option<(gpui::EntityId, Subscription)>,
    home: InputsHome,
    field: Option<(Entity<TextareaState>, Subscription)>,
    style_button: BoundsCell,
    styles: Entity<StylePicker>,
}

impl LineBox {
    fn new(tools: Entity<VisualToolsController>, cx: &mut Context<Self>) -> Self {
        let shell = tools.read(cx).shell();
        Self {
            tools,
            subs: None,
            session: None,
            home: InputsHome::default(),
            field: None,
            style_button: BoundsCell::default(),
            styles: cx.new(|_| StylePicker::new(shell)),
        }
    }
}

impl LineBox {
    fn shell(&self, cx: &App) -> WindowId {
        self.tools.read(cx).shell()
    }

    fn observe_session(&mut self, cx: &mut Context<Self>) {
        let current = session_entity(self.shell(cx), cx);
        match (current, &self.session) {
            (Some(ent), Some((id, _))) if ent.entity_id() == *id => {}
            (Some(ent), _) => {
                let id = ent.entity_id();
                let sub = cx.observe(&ent, |_, _, cx| cx.notify());
                self.session = Some((id, sub));
            }
            (None, _) => self.session = None,
        }
    }

    fn step(&mut self, direction: i32, cx: &mut Context<Self>) {
        let Some(entity) = session_entity(self.shell(cx), cx) else {
            return;
        };
        let target = {
            let session = entity.read(cx).session();
            let Some(active) = session.selection().active else {
                return;
            };
            let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
            let Some(at) = ids.iter().position(|id| *id == active) else {
                return;
            };
            let next = at as i64 + i64::from(direction);
            if next < 0 || next as usize >= ids.len() {
                return;
            }
            ids[next as usize]
        };
        entity.update(cx, |s, cx| {
            s.navigate_to(target, cx);
        });
    }

    fn field(
        &mut self,
        line: &LineView,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if self.home.moves_to(window) {
            self.field = None;
        }
        let (field, _) = self.field.get_or_insert_with(|| {
            let field = cx.new(|cx| TextareaState::new(window, cx).auto_grow(1, 2));
            let typed =
                cx.subscribe_in(&field, window, |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change) {
                        this.typed(window, cx);
                    }
                });
            (field, typed)
        });
        let field = field.clone();
        let marks = syntax_marks(line, cx);
        field.update(cx, |field, cx| {
            if field.value() != line.text.as_str() {
                let caret = line.text.floor_char_boundary(field.cursor());
                field.set_value(line.text.clone(), window, cx);
                field.set_selected_range(caret..caret, cx);
            }
            field.set_decorations(marks, cx);
        });
        field
    }

    fn typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell(cx);
        let (Some(line), Some((field, _))) = (line_view(shell, cx), &self.field) else {
            return;
        };
        let soft = cx.try_global::<SettingsHandle>().is_some_and(|settings| {
            settings
                .0
                .read(cx)
                .boolean(ids::EDITOR_SOFT_LINE_BREAK, shell)
        });
        let line_break = if soft { "\\n" } else { "\\N" };
        let text = field.update(cx, |field, cx| {
            let typed = field.value();
            let text = on_one_line(&typed, line_break);
            if text != typed.as_str() {
                let caret = on_one_line(&typed[..field.cursor()], line_break).len();
                field.set_value(text.clone(), window, cx);
                field.set_selected_range(caret..caret, cx);
            }
            text
        });
        cx.notify();
        if text == line.text {
            return;
        }
        let Some(entity) = editable_session_entity(shell, cx) else {
            return;
        };
        let text = Some(text.into_bytes());
        let change = if edits_translation(cx) {
            DraftChange {
                translation: text,
                ..DraftChange::default()
            }
        } else {
            DraftChange {
                text,
                ..DraftChange::default()
            }
        };
        entity.update(cx, |session, cx| session.edit_draft(line.id, &change, cx));
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        if let Some(entity) = editable_session_entity(self.shell(cx), cx) {
            entity.update(cx, |session, cx| {
                session.commit_draft_to_selected(*b"Edit Line", false, None, None, cx)
            });
        }
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = self.shell(cx);
        if line_view(shell, cx).is_some_and(|line| line.draft) {
            if let Some(entity) = editable_session_entity(shell, cx) {
                entity.update(cx, |session, cx| session.discard_draft(cx));
            }
        } else {
            VideoFullscreenControl::request(VideoFullscreenRequest::FocusPicture, Some(window), cx);
        }
    }

    fn with_line_keys(text_area: TextArea, cx: &mut Context<Self>) -> Div {
        div()
            .w_full()
            .capture_action(cx.listener(|this, _: &Enter, _, cx| {
                cx.stop_propagation();
                this.apply(cx);
            }))
            .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.escape(window, cx);
            }))
            .capture_action(|_: &Undo, window, cx| {
                cx.stop_propagation();
                run("GLOBAL_UNDO", window, cx);
            })
            .capture_action(|_: &Redo, window, cx| {
                cx.stop_propagation();
                run("GLOBAL_REDO", window, cx);
            })
            .capture_action(|_: &IndentInline, window, cx| {
                cx.stop_propagation();
                window.focus_next(cx);
                mark_focused_as_tab(window, cx);
            })
            .capture_action(|_: &OutdentInline, window, cx| {
                cx.stop_propagation();
                window.focus_prev(cx);
                mark_focused_as_tab(window, cx);
            })
            .child(text_area)
    }
}

impl Render for LineBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(&self.tools, cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        self.observe_session(cx);
        let p = Palette::of(cx);
        let line = line_view(self.shell(cx), cx);
        let mut focused = false;

        let mut column = div()
            .w_full()
            .px(px(12.0))
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap(px(4.0));
        match line {
            None => {
                column = column.child(
                    div()
                        .text_color(p.muted)
                        .child(translate(cx, "video-no-line-at-this-time")),
                );
            }
            Some(line) => {
                let raised = p.raised;
                let button_at = self.style_button.clone();
                let styles = self.styles.clone();
                let style = Button::new("fullscreen-line-style", line.style.clone())
                    .flat()
                    .icon("styles")
                    .elide()
                    .disabled(!line.editable || line.syntax.is_none())
                    .aria_label(translate_args(cx, "video-style", &[line.style.as_str()]))
                    .tooltip(translate(cx, "video-choose-the-line-s-style"))
                    .on_click(move |_, window, cx| {
                        let at = button_at.get();
                        styles.update(cx, |styles, cx| styles.open_for(at, window, cx));
                    });
                let top = div()
                    .w_full()
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        line_button(
                            "fullscreen-line-previous",
                            "chevron-up",
                            "hotkeys-previous-line",
                            "GLOBAL_PREVIOUS_LINE",
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.step(-1, cx))),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(6.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(raised)
                            .child(line.number.to_string()),
                    )
                    .child(
                        line_button(
                            "fullscreen-line-next",
                            "chevron-down",
                            "hotkeys-next-line",
                            "GLOBAL_NEXT_LINE",
                            window,
                            cx,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.step(1, cx))),
                    )
                    .child(
                        div()
                            .ms_for(p.dir, px(8.0))
                            .flex_shrink(1.0)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family("monospace")
                            .text_color(p.muted)
                            .child(line.times.clone()),
                    )
                    .child(
                        div()
                            .relative()
                            .ms_for(p.dir, px(8.0))
                            .max_w(px(200.0))
                            .min_w_0()
                            .child(style)
                            .child(bounds_probe(self.style_button.clone(), None)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex_shrink(1.0)
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_color(p.muted)
                            .child(translate(cx, "video-enter-applies-esc-reverts")),
                    )
                    .child(
                        line_button(
                            "fullscreen-line-undo",
                            "undo",
                            "hotkeys-undo",
                            "GLOBAL_UNDO",
                            window,
                            cx,
                        )
                        .on_click(|_, window, cx| run("GLOBAL_UNDO", window, cx)),
                    )
                    .child(
                        line_button(
                            "fullscreen-line-redo",
                            "redo",
                            "hotkeys-redo",
                            "GLOBAL_REDO",
                            window,
                            cx,
                        )
                        .on_click(|_, window, cx| run("GLOBAL_REDO", window, cx)),
                    );

                let state = self.field(&line, window, cx);
                focused = state.read(cx).focus_handle(cx).is_focused(window);
                let number = line.number.to_string();
                let text_area = TextArea::new("fullscreen-line-text", &state)
                    .aria_label(translate_args(cx, "video-line-text", &[number.as_str()]))
                    .read_only(!line.editable)
                    .line_height(UiFont::label_height(cx));
                let field = Self::with_line_keys(text_area, cx).text_align_by(&line.text);
                column = column.child(top).child(field);
            }
        }
        div()
            .id("fullscreen-line-box")
            .relative()
            .text_align_for(p.dir)
            .w_full()
            .flex_shrink_0()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(13.0))
            .child(column)
            .child(self.styles.clone())
            .children(focused.then(|| {
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(colour_to_rgba(p.roles.focus()))
            }))
    }
}
