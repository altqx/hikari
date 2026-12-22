use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Bounds, Context, Div, Entity,
    FocusHandle, FontWeight, Global, HighlightStyle, IntoElement, KeyDownEvent, Pixels, Point,
    Render, SharedString, StyledText, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_editor_core::editor_time_texts;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    CommandAvailability, CommandRegistry, FullscreenTypesettingChrome, I18nHandle,
    VideoFullscreenControl, VideoFullscreenRequest, VideoFullscreenState, WorkspaceHandle,
    colour_to_rgba,
};
use hikari_subtitle::LineId;
use hikari_theme::ThemeMetrics;
use hikari_video::fullscreen::fullscreen_timecode;
use hikari_visual_tools::{Family, family_info};
use serde_json::{Value, json};

use crate::all_tags_window::AllTagsWindow;
use crate::bar::VisualSubBar;
use crate::controller::{VisualToolsHandle, toggle_family};
use crate::dialogs::AllTagsEditorState;
use crate::host::editable_session_entity;
use crate::rail::{bound_keys, family_icon_role, family_name, observe_visual_sources};
use crate::shapes_window::ShapesWindow;
use crate::views::{family_short_ftl, translate};
use crate::widgets::{
    BoundsCell, MenuEntry, Palette, below, bounds_probe, icon, popup_menu, tip_builder, tool_button,
};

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
        let state =
            VideoFullscreenControl::request(VideoFullscreenRequest::ToggleTypesetting, window, cx)
                .unwrap_or_default();
        if !state.typesetting {
            clear_tool(cx);
        }
        Ok(json!({ "typesetting": state.typesetting }))
    });
    reg.set_checked(COMMAND, |cx| {
        VideoFullscreenControl::state(cx).is_some_and(|s| s.typesetting)
    });
    reg.set_availability(COMMAND, |cx| {
        if VideoFullscreenControl::state(cx).is_some_and(|s| s.has_video) {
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

#[derive(Default)]
struct FullscreenToolState {
    pending: Option<FullscreenToolKind>,
    hosts: Vec<WeakEntity<InspectorHost>>,
}

impl Global for FullscreenToolState {}

pub(crate) fn is_active(cx: &App) -> bool {
    VideoFullscreenControl::state(cx).is_some_and(|s| s.typesetting)
}

pub(crate) fn inspector_width(window: &Window) -> f32 {
    if f32::from(window.viewport_size().width) < 1400.0 {
        288.0
    } else {
        320.0
    }
}

fn ensure_tool_state(cx: &mut App) {
    if !cx.has_global::<FullscreenToolState>() {
        cx.set_global(FullscreenToolState::default());
    }
}

pub(crate) fn open_tool(kind: FullscreenToolKind, cx: &mut App) -> bool {
    ensure_tool_state(cx);
    let hosts = cx.update_global::<FullscreenToolState, _>(|state, _| {
        state.pending = Some(kind);
        state.hosts.retain(|h| h.upgrade().is_some());
        state.hosts.clone()
    });
    let mut notified = false;
    for weak in hosts {
        if weak.update(cx, |_, cx| cx.notify()).is_ok() {
            notified = true;
        }
    }
    notified
}

pub(crate) fn close_tool(window: &mut Window, cx: &mut App) {
    if !cx.has_global::<FullscreenToolState>() {
        return;
    }
    let hosts = cx.update_global::<FullscreenToolState, _>(|state, _| {
        state.pending = None;
        state.hosts.retain(|h| h.upgrade().is_some());
        state.hosts.clone()
    });
    for weak in hosts {
        let _ = weak.update(cx, |host, cx| host.close(window, cx));
    }
}

pub(crate) fn clear_tool(cx: &mut App) {
    if !cx.has_global::<FullscreenToolState>() {
        return;
    }
    let hosts = cx.update_global::<FullscreenToolState, _>(|state, _| {
        state.pending = None;
        state.hosts.retain(|h| h.upgrade().is_some());
        state.hosts.clone()
    });
    for weak in hosts {
        let _ = weak.update(cx, |host, cx| {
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
    bar: Entity<VisualSubBar>,
    active: Option<ActiveTool>,
    dialog_focus: FocusHandle,
    subs: Option<Vec<Subscription>>,
}

impl InspectorHost {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            bar: cx.new(|_| VisualSubBar::inspector()),
            active: None,
            dialog_focus: cx.focus_handle(),
            subs: None,
        }
    }

    fn take_pending(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_global::<FullscreenToolState>() {
            return;
        }
        let pending = cx.update_global::<FullscreenToolState, _>(|state, _| state.pending.take());
        let Some(kind) = pending else {
            return;
        };
        match kind {
            FullscreenToolKind::Shapes => {
                if let Some(ActiveTool::Shapes(view)) = &self.active {
                    let focus = view.read(cx).first_focus();
                    window.focus(&focus, cx);
                    return;
                }
                if let Some(view) = crate::shapes_window::new_inspector_shapes(window, cx) {
                    let focus = view.read(cx).first_focus();
                    self.active = Some(ActiveTool::Shapes(view));
                    window.focus(&focus, cx);
                }
            }
            FullscreenToolKind::Tags => {
                if let Some(ActiveTool::Tags(view)) = &self.active {
                    let focus = view.read(cx).first_focus();
                    window.focus(&focus, cx);
                    return;
                }
                if let Some(view) = crate::all_tags_window::new_inspector_tags(cx) {
                    let focus = view.read(cx).first_focus();
                    self.active = Some(ActiveTool::Tags(view));
                    window.focus(&focus, cx);
                }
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
                let focus = bar.update(cx, |bar, cx| bar.ensure_focus(window, cx));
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
            self.subs = Some(observe_visual_sources(cx));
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
            .flex_row()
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

pub(crate) fn build(cx: &mut App) -> FullscreenTypesettingChrome {
    let inspector = cx.new(InspectorHost::new);
    ensure_tool_state(cx);
    let weak = inspector.downgrade();
    cx.update_global::<FullscreenToolState, _>(|state, _| {
        state.hosts.retain(|h| h.upgrade().is_some());
        state.hosts.push(weak);
    });
    FullscreenTypesettingChrome {
        top: cx.new(|_| TopBar::default()).into(),
        rail: cx.new(|_| NamedRail::default()).into(),
        inspector: inspector.into(),
        line_box: cx.new(|_| LineBox::default()).into(),
        status: cx.new(|_| StatusRow::default()).into(),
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

fn video_state(cx: &App) -> VideoFullscreenState {
    VideoFullscreenControl::state(cx).unwrap_or_default()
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

#[allow(clippy::too_many_arguments)]
pub(crate) fn segmented(
    id: &'static str,
    choices: Vec<SegmentChoice>,
    current: usize,
    enabled: bool,
    fill: bool,
    on_pick: SegmentPick,
    window: &Window,
    cx: &App,
) -> Div {
    let p = Palette::of(cx);
    let edge = if enabled { p.control } else { p.line };
    let count = choices.len();
    let corner = px(ThemeMetrics::RADIUS - 1.0);
    let mut group = div()
        .flex()
        .flex_row()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(edge);
    if fill {
        group = group.w_full();
    }
    for (i, choice) in choices.into_iter().enumerate() {
        let checked = i == current;
        let mut cell = div()
            .id((id, i))
            .relative()
            .h_full()
            .px(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .a11y_checkbox(choice.text.clone(), checked);
        if fill {
            cell = cell.flex_1().min_w_0();
        }
        if i == 0 {
            cell = cell.rounded_tl(corner).rounded_bl(corner);
        }
        if i + 1 == count {
            cell = cell.rounded_tr(corner).rounded_br(corner);
        }
        if i > 0 {
            cell = cell.border_l_1().border_color(edge);
        }
        if checked {
            cell = cell.bg(p.select).child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(2.0))
                    .bg(p.accent),
            );
        } else if enabled {
            let mut hover = p.raised;
            hover.a = 0.6;
            let raised = p.raised;
            cell = cell
                .hover(move |s| s.bg(hover))
                .active(move |s| s.bg(raised));
        }
        if let Some(role) = choice.icon {
            let tint = if enabled {
                p.roles.text()
            } else {
                p.roles.disabled()
            };
            cell = cell.children(icon(role, 16.0, tint, window, cx));
        }
        let mut label = div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_color(if enabled { p.text } else { p.disabled })
            .child(choice.text);
        if checked {
            label = label.font_weight(FontWeight::SEMIBOLD);
        }
        cell = cell.child(label);
        if let Some(tip) = choice.tip {
            cell = cell.tooltip(tip_builder(tip));
        }
        if enabled && !checked {
            let pick = on_pick.clone();
            cell = cell.on_click(move |_, window, cx| pick(i, window, cx));
        }
        group = group.child(cell);
    }
    group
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

fn document_title(cx: &App) -> String {
    let Some(ws) = cx.try_global::<WorkspaceHandle>() else {
        return String::new();
    };
    let ws = ws.0.read(cx);
    ws.active_document()
        .and_then(|id| ws.tab_label(id, cx))
        .unwrap_or_default()
}

#[derive(Default)]
struct TopBar {
    subs: Option<Vec<Subscription>>,
    zoom_cell: Option<BoundsCell>,
    zoom_menu: Option<Point<Pixels>>,
}

const ZOOM_LEVELS: [(&str, &str, &str); 7] = [
    ("GLOBAL_VIDEO_ZOOM_FIT", "hotkeys-zoom-to-fit", "zoom-reset"),
    ("GLOBAL_VIDEO_ZOOM_50", "video-50", "zoom"),
    ("GLOBAL_VIDEO_ZOOM_100", "video-100", "zoom"),
    ("GLOBAL_VIDEO_ZOOM_200", "video-200", "zoom"),
    (
        "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
        "hotkeys-zoom-to-1-1-device",
        "zoom",
    ),
    ("GLOBAL_VIDEO_ZOOM_IN", "hotkeys-zoom-in", "add"),
    ("GLOBAL_VIDEO_ZOOM_OUT", "hotkeys-zoom-out", "remove"),
];

impl TopBar {
    fn zoom_readout(
        &mut self,
        state: &VideoFullscreenState,
        window: &mut Window,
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
        let open = self.zoom_menu.is_some();
        let hover = p.hover;
        let mut readout = div()
            .id("fullscreen-zoom-readout")
            .relative()
            .h(px(24.0))
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(2.0))
            .flex()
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
            .on_click(cx.listener(move |this, _, _, cx| {
                this.zoom_menu = match this.zoom_menu {
                    Some(_) => None,
                    None => Some(below(cell.get())),
                };
                cx.notify();
            }));
        if open {
            readout = readout.bg(p.hover);
        } else {
            readout = readout.tooltip(tip_builder(translate(cx, "video-video-zoom-dbfbb2a3")));
        }
        let mut out = div().child(readout);
        if let Some(at) = self.zoom_menu {
            let entries = ZOOM_LEVELS
                .iter()
                .enumerate()
                .map(|(i, &(_, ftl, role))| {
                    let mut entry = MenuEntry::new(translate(cx, ftl));
                    entry.icon = Some(SharedString::from(role));
                    entry.separator_before = i == 5;
                    entry
                })
                .collect();
            let close_this = cx.entity().downgrade();
            out = out.child(popup_menu(
                "fullscreen-zoom-menu",
                at,
                entries,
                Rc::new(|ix: usize, window: &mut Window, cx: &mut App| {
                    run(ZOOM_LEVELS[ix].0, window, cx)
                }),
                None,
                Rc::new(move |_: &mut Window, cx: &mut App| {
                    let _ = close_this.update(cx, |bar, cx| {
                        bar.zoom_menu = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }
        Some(out.into_any_element())
    }
}

impl Render for TopBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(cx));
        }
        let p = Palette::of(cx);
        let state = video_state(cx);
        let title = translate(cx, "video-full-screen-typesetting");
        let mode = segmented(
            "fullscreen-mode",
            vec![
                SegmentChoice::new(translate(cx, "video-simple"))
                    .icon("media-play")
                    .tip(translate(cx, "video-simple-switch-to-full-screen")),
                SegmentChoice::new(translate(cx, "video-typesetting")).icon("tool-position"),
            ],
            1,
            true,
            false,
            Rc::new(|index: usize, window: &mut Window, cx: &mut App| {
                if index == 0 {
                    clear_tool(cx);
                    VideoFullscreenControl::request(
                        VideoFullscreenRequest::Simple,
                        Some(window),
                        cx,
                    );
                }
            }),
            window,
            cx,
        )
        .h(px(28.0));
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
        .on_click(|_, window, cx| {
            clear_tool(cx);
            VideoFullscreenControl::request(VideoFullscreenRequest::Leave, Some(window), cx);
        });
        div()
            .id("fullscreen-top-bar")
            .role(gpui::accesskit::Role::Toolbar)
            .aria_label(title)
            .h(px(40.0))
            .w_full()
            .flex_shrink_0()
            .pl(px(8.0))
            .pr(px(4.0))
            .flex()
            .flex_row()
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
                    .child(document_title(cx)),
            )
            .children(self.zoom_readout(&state, window, cx))
            .child(exit)
    }
}

#[derive(Default)]
struct NamedRail {
    subs: Option<Vec<Subscription>>,
}

impl Render for NamedRail {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            self.subs = Some(observe_visual_sources(cx));
        }
        let p = Palette::of(cx);
        let (active, enabled) = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| {
                let ctrl = h.0.read(cx);
                (ctrl.active_family(), ctrl.rail_enabled(cx))
            })
            .unwrap_or((Family::Crosshair, false));
        let narrow = f32::from(window.viewport_size().width) < 1400.0;
        let mut list = div()
            .id("fullscreen-tool-rail")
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
                    .pl(px(10.0))
                    .pr(px(8.0))
                    .flex()
                    .flex_row()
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
                    row = row
                        .active(move |s| s.bg(pressed))
                        .on_click(move |_, _, cx| {
                            toggle_family(family, cx);
                        });
                }
                list = list.child(row);
            }
        }
        list
    }
}

#[derive(Default)]
struct StatusRow {
    subs: Option<Vec<Subscription>>,
}

impl Render for StatusRow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        let p = Palette::of(cx);
        let state = video_state(cx);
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
        let time = fullscreen_timecode(if state.has_video {
            state.position_ms
        } else {
            0
        });
        let line_of = active_line_position(cx).map(|(number, total)| {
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
            .pl(px(4.0))
            .pr(px(12.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .bg(background(cx))
            .text_color(p.text)
            .text_size(px(13.0))
            .child(prev)
            .child(play)
            .child(next)
            .child(
                div()
                    .id("fullscreen-typesetting-time")
                    .ml(px(10.0))
                    .font_family("monospace")
                    .a11y_static_text(translate_args(cx, "video-video-time", &[time.as_str()]))
                    .child(time.clone()),
            )
            .child(
                muted_label(
                    translate_args(
                        cx,
                        "video-frame-389133e0",
                        &[state.frame.max(0).to_string().as_str()],
                    ),
                    &p,
                )
                .ml(px(10.0)),
            )
            .child(div().flex_1())
            .children(line_of.map(|t| muted_label(t, &p)))
            .children(size.map(|t| muted_label(t, &p).ml(px(12.0))))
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

fn active_line_position(cx: &App) -> Option<(usize, usize)> {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_session_entity())?;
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
    editable: bool,
    draft: bool,
}

fn line_view(cx: &App) -> Option<LineView> {
    let entity = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_session_entity())?;
    let ent = entity.read(cx);
    let session = ent.session();
    let id = session.selection().active?;
    let line = session.document().line(id)?;
    let (number, _) = active_line_position(cx)?;
    let draft = ent.draft_line() == Some(id);
    let text = match ent.draft_text().filter(|_| draft) {
        Some(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        None => String::from_utf8_lossy(&line.text).into_owned(),
    };
    let times = editor_time_texts(line, ent.parts().format, None);
    let times = if times.end.is_empty() {
        times.start
    } else {
        format!("{} – {}", times.start, times.end)
    };
    Some(LineView {
        id,
        number,
        text,
        times,
        style: String::from_utf8_lossy(&line.style).into_owned(),
        editable: editable_session_entity(cx).is_some(),
        draft,
    })
}

#[derive(Default)]
struct LineBox {
    subs: Option<Vec<Subscription>>,
    session: Option<(gpui::EntityId, Subscription)>,
    focus: Option<FocusHandle>,
    caret: Option<(LineId, usize)>,
}

impl LineBox {
    fn observe_session(&mut self, cx: &mut Context<Self>) {
        let current = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|w| w.0.read(cx).active_session_entity());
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
        let Some(entity) = cx
            .try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).active_session_entity())
        else {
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

    fn set_text(&mut self, line: &LineView, text: String, caret: usize, cx: &mut Context<Self>) {
        let Some(entity) = editable_session_entity(cx) else {
            return;
        };
        self.caret = Some((line.id, caret));
        let id = line.id;
        entity.update(cx, |s, cx| {
            s.edit_draft_text(id, text.into_bytes(), cx);
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(line) = line_view(cx) else {
            return;
        };
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let text = line.text.clone();
        let len = text.len();
        let mut caret = match self.caret {
            Some((id, at)) if id == line.id => at.min(len),
            _ => len,
        };
        while caret > 0 && !text.is_char_boundary(caret) {
            caret -= 1;
        }
        let prev = |at: usize| text[..at].char_indices().last().map_or(0, |(i, _)| i);
        let next = |at: usize| {
            text[at..]
                .char_indices()
                .nth(1)
                .map_or(len, |(i, _)| at + i)
        };
        let ctrl = m.control || m.platform;
        let key = ks.key.as_str();
        let handled = match key {
            "tab" => false,
            "enter" => {
                if let Some(entity) = editable_session_entity(cx) {
                    entity.update(cx, |s, cx| {
                        s.commit_draft(cx);
                    });
                }
                true
            }
            "escape" => {
                if line.draft {
                    if let Some(entity) = editable_session_entity(cx) {
                        entity.update(cx, |s, cx| s.discard_draft(cx));
                    }
                } else {
                    VideoFullscreenControl::request(
                        VideoFullscreenRequest::FocusPicture,
                        Some(window),
                        cx,
                    );
                }
                true
            }
            "z" if ctrl && !m.shift => {
                run("GLOBAL_UNDO", window, cx);
                true
            }
            "z" if ctrl && m.shift => {
                run("GLOBAL_REDO", window, cx);
                true
            }
            "y" if ctrl && !m.shift => {
                run("GLOBAL_REDO", window, cx);
                true
            }
            "left" => {
                self.caret = Some((line.id, prev(caret)));
                true
            }
            "right" => {
                self.caret = Some((line.id, next(caret)));
                true
            }
            "home" => {
                self.caret = Some((line.id, 0));
                true
            }
            "end" => {
                self.caret = Some((line.id, len));
                true
            }
            "backspace" if line.editable && caret > 0 => {
                let from = prev(caret);
                let mut edited = text.clone();
                edited.replace_range(from..caret, "");
                self.set_text(&line, edited, from, cx);
                true
            }
            "delete" if line.editable && caret < len => {
                let to = next(caret);
                let mut edited = text.clone();
                edited.replace_range(caret..to, "");
                self.set_text(&line, edited, caret, cx);
                true
            }
            _ => match ks.key_char.as_deref() {
                Some(typed) if line.editable && !ctrl && !m.alt && !typed.is_empty() => {
                    let mut edited = text.clone();
                    edited.insert_str(caret, typed);
                    self.set_text(&line, edited, caret + typed.len(), cx);
                    true
                }
                _ => false,
            },
        };
        if handled {
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl Render for LineBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.subs.is_none() {
            let mut subs = observe_visual_sources(cx);
            if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
            }
            self.subs = Some(subs);
        }
        self.observe_session(cx);
        let focus = self.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        let focused = focus.is_focused(window);
        let p = Palette::of(cx);
        let line = line_view(cx);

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
                let style_tip = translate(cx, "video-choose-the-line-s-style");
                let top = div()
                    .w_full()
                    .flex()
                    .flex_row()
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
                            .ml(px(8.0))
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
                            .id("fullscreen-line-style")
                            .ml(px(8.0))
                            .h(px(24.0))
                            .px(px(6.0))
                            .max_w(px(200.0))
                            .flex_shrink(1.0)
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(4.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .a11y_button(translate_args(cx, "video-style", &[line.style.as_str()]))
                            .tooltip(tip_builder(style_tip))
                            .children(icon("styles", 16.0, p.roles.text(), window, cx))
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(line.style.clone()),
                            ),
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

                let caret = match self.caret {
                    Some((id, at)) if id == line.id => at.min(line.text.len()),
                    _ => line.text.len(),
                };
                let mut caret = caret;
                while caret > 0 && !line.text.is_char_boundary(caret) {
                    caret -= 1;
                }
                let field_text: SharedString = if focused {
                    format!("{}▏{}", &line.text[..caret], &line.text[caret..]).into()
                } else {
                    line.text.clone().into()
                };
                let mut styled = StyledText::new(field_text);
                if focused {
                    styled = styled.with_highlights(vec![(
                        caret..caret + '▏'.len_utf8(),
                        HighlightStyle {
                            color: Some(p.accent.into()),
                            ..HighlightStyle::default()
                        },
                    )]);
                }
                let focus_for_click = focus.clone();
                let field = div()
                    .id("fullscreen-line-text")
                    .track_focus(&focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .on_click(cx.listener(move |_, _, window, cx| {
                        window.focus(&focus_for_click, cx);
                        cx.notify();
                    }))
                    .a11y_text_field(
                        translate_args(cx, "video-line-text", &[line.number.to_string().as_str()]),
                        line.text.clone(),
                        true,
                    )
                    .w_full()
                    .max_h(px(52.0))
                    .overflow_y_scroll()
                    .px(px(6.0))
                    .py(px(4.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(p.field)
                    .border_1()
                    .border_color(if focused {
                        colour_to_rgba(p.roles.focus())
                    } else {
                        p.control
                    })
                    .text_color(if line.editable { p.text } else { p.muted })
                    .child(styled);
                column = column.child(top).child(field);
            }
        }
        div()
            .id("fullscreen-line-box")
            .w_full()
            .flex_shrink_0()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(13.0))
            .child(column)
    }
}
