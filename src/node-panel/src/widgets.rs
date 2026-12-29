use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, Entity, FontFeatures, FontWeight, Hsla,
    IntoElement, Keystroke, ParentElement as _, Pixels, Rgba, SharedString, Stateful, Styled as _,
    Window, accesskit, div, prelude::*, px,
};
use gpui_component::input::{Input, InputState};
use hikari_shell::controls::with_tooltip;
use hikari_shell::{
    LayoutDirection, LocaleDirectionExt as _, TextMenu, active_theme, program_direction,
    show_menu_help,
};
use hikari_theme::ui_font::{TypeRole, UiFont, UiFontStyled as _};
use hikari_theme::{Colour, IconBridge, PortKind, ResolvedTheme};

/// A border of any pixel width on every edge.
pub trait BorderPx: gpui::Styled + Sized {
    fn border_px(mut self, width: Pixels) -> Self {
        let edges = &mut self.style().border_widths;
        edges.top = Some(width.into());
        edges.right = Some(width.into());
        edges.bottom = Some(width.into());
        edges.left = Some(width.into());
        self
    }
}

impl<T: gpui::Styled> BorderPx for T {}
pub const CONTROL_HEIGHT: f32 = 24.0;
pub const RADIUS: f32 = 4.0;
pub const POPUP_RADIUS: f32 = 6.0;
const KEYCAP: TypeRole = TypeRole::pixel_factor(0.8, FontWeight::BOLD);

pub(crate) fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

/// The theme colours the node views paint with.
#[derive(Clone, Copy)]
pub struct Pal {
    pub theme: ResolvedTheme,
    pub background: Rgba,
    pub panel: Rgba,
    pub raised: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub disabled: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub select: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub focus: Rgba,
    pub danger: Rgba,
    pub warning: Rgba,
    pub success: Rgba,
    pub high_contrast: bool,
    pub dir: LayoutDirection,
}

impl Pal {
    pub fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        let r = theme.roles;
        Self {
            theme,
            background: r.background().to_gpui_rgba(),
            panel: r.panel().to_gpui_rgba(),
            raised: r.raised().to_gpui_rgba(),
            field: r.field().to_gpui_rgba(),
            text: r.text().to_gpui_rgba(),
            muted: r.muted().to_gpui_rgba(),
            line: r.line().to_gpui_rgba(),
            control: r.control().to_gpui_rgba(),
            disabled: r.disabled().to_gpui_rgba(),
            accent: r.accent().to_gpui_rgba(),
            on_accent: r.on_accent().to_gpui_rgba(),
            select: r.select().to_gpui_rgba(),
            hover: r.hover().to_gpui_rgba(),
            pressed: r.pressed().to_gpui_rgba(),
            focus: r.focus().to_gpui_rgba(),
            danger: r.danger().to_gpui_rgba(),
            warning: r.warning().to_gpui_rgba(),
            success: r.success().to_gpui_rgba(),
            high_contrast: theme.theme_type.is_high_contrast(),
            dir: program_direction(cx),
        }
    }

    /// The colour of a port of `port_type` (`Theme.ports` in Qt), muted for unknown types.
    pub fn port(&self, port_type: &str) -> Rgba {
        let kind = match port_type {
            "Units" => PortKind::Units,
            "Tags" => PortKind::Tags,
            "Number" | "Time" | "Alpha" => PortKind::Number,
            "Text" => PortKind::Text,
            "Colour" => PortKind::Colour,
            "Point" => PortKind::Point,
            "Bool" => PortKind::Bool,
            "Drawing" => PortKind::Drawing,
            "Texture" => PortKind::Texture,
            _ => return self.muted,
        };
        self.theme.content.port(kind).to_gpui_rgba()
    }

    pub fn wire(&self, port_type: &str) -> Rgba {
        if self.high_contrast {
            self.text
        } else {
            self.port(port_type)
        }
    }

    pub fn colour(&self, rgba: Rgba) -> Colour {
        Colour::from_rgba(
            (rgba.r * 255.0).round() as u8,
            (rgba.g * 255.0).round() as u8,
            (rgba.b * 255.0).round() as u8,
            (rgba.a * 255.0).round() as u8,
        )
    }
}

pub fn alpha(c: Rgba, a: f32) -> Rgba {
    Rgba { a, ..c }
}

/// `Qt.darker(c, factor)`: the same hue at `1 / factor` of the value.
pub fn darker(c: Rgba, factor: f32) -> Rgba {
    Rgba {
        r: c.r / factor,
        g: c.g / factor,
        b: c.b / factor,
        a: c.a,
    }
}

pub fn hsla(c: Rgba) -> Hsla {
    Hsla::from(c)
}

/// A themed icon, or an empty box of the same size when the role has no artwork.
pub fn icon(
    role: &str,
    size: f32,
    colour: Rgba,
    accent: Rgba,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let pal = Pal::of(cx);
    IconBridge::try_global(cx)
        .and_then(|b| {
            b.icon_element(
                role,
                px(size),
                pal.colour(colour),
                pal.colour(accent),
                program_direction(cx).is_rtl(),
                window,
            )
        })
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size)).flex_shrink_0().into_any_element())
}

pub fn label(text: impl Into<SharedString>, colour: Rgba) -> Div {
    div()
        .text_color(colour)
        .whitespace_nowrap()
        .child(text.into())
}

pub fn bold(text: impl Into<SharedString>, colour: Rgba) -> Div {
    label(text, colour).font_weight(FontWeight::BOLD)
}

/// qt-final's `IconToolButton`: an icon whose `name` is its tool tip, and what a screen reader says.
#[allow(clippy::too_many_arguments)]
pub fn tool_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    name: String,
    enabled: bool,
    down: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let tip = name.clone();
    tab_stop(
        quiet_tool_button(id, icon_role, name, tip, enabled, down, pal, window, cx),
        pal,
    )
}

/// A [`tool_button`] that never takes the keyboard, with a tool tip that says more than its name.
#[allow(clippy::too_many_arguments)]
pub fn quiet_tool_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    name: String,
    tip: String,
    enabled: bool,
    down: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let button = icon_button(id, icon_role, enabled, down, pal, window, cx).aria_label(name);
    with_tooltip(button, enabled.then(|| tip.into()))
}

/// qt-final's flat `IconTextButton`: an icon with its text beside it.
pub fn icon_text_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    text: String,
    enabled: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let ink = if enabled { pal.text } else { pal.disabled };
    let button = icon_button(id, icon_role, enabled, false, pal, window, cx)
        .px(px(5.0))
        .aria_label(text.clone())
        .child(label(text, ink));
    tab_stop(button, pal)
}

/// Lets Tab reach `button`, and Space and Enter press it.
pub fn tab_stop(button: Stateful<Div>, pal: &Pal) -> Stateful<Div> {
    let ring = pal.focus;
    button
        .tab_index(0)
        .focus_visible(move |s| s.border_color(ring))
}

/// Runs `press` when the left button goes down on `opener`, or Space or Enter presses it.
pub fn on_press(
    opener: Stateful<Div>,
    press: impl Fn(&(), &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let press = Rc::new(press);
    let by_key = Rc::clone(&press);
    opener
        .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            press(&(), window, cx);
        })
        .on_click(move |event, window, cx| {
            if matches!(event, ClickEvent::Keyboard(_)) {
                by_key(&(), window, cx);
            }
        })
}

fn icon_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    enabled: bool,
    down: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let colour = if enabled { pal.text } else { pal.disabled };
    let accent = if enabled { pal.accent } else { pal.disabled };
    let hover = pal.hover;
    div()
        .id(id)
        .role(accesskit::Role::Button)
        .h(px(CONTROL_HEIGHT))
        .min_w(px(CONTROL_HEIGHT))
        .border_1()
        .border_color(alpha(pal.line, 0.0))
        .px(px(3.0))
        .flex()
        .flex_row_for(pal.dir)
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(RADIUS))
        .flex_shrink_0()
        .child(icon(icon_role, 16.0, colour, accent, window, cx))
        .when(down, |d| d.bg(pal.pressed))
        .when(enabled, |d| d.cursor_pointer().hover(move |s| s.bg(hover)))
}

/// A text button: `primary` fills it with the accent colour, `flat` drops its frame.
pub fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    flat: bool,
    enabled: bool,
    pal: &Pal,
) -> Stateful<Div> {
    if primary {
        return primary_button(id, text, enabled, false, pal);
    }
    let ink = if enabled { pal.text } else { pal.disabled };
    let (fill, border) = match (flat, enabled) {
        (true, _) => (alpha(pal.raised, 0.0), alpha(pal.line, 0.0)),
        (false, true) => (pal.raised, pal.control),
        (false, false) => (alpha(pal.raised, 0.0), pal.disabled),
    };
    let (hover, down) = (pal.hover, pal.pressed);
    button_frame(id, enabled, pal)
        .bg(fill)
        .border_color(border)
        .child(label(text, ink))
        .when(enabled, |b| {
            b.hover(move |s| s.bg(hover)).active(move |s| s.bg(down))
        })
}

/// A [`button`] with an icon before its text that stays down while its menu is open.
#[allow(clippy::too_many_arguments)]
pub fn icon_menu_button(
    id: impl Into<ElementId>,
    icon_role: &str,
    text: impl Into<SharedString>,
    enabled: bool,
    open: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let (ink, accent, border) = if enabled {
        (pal.text, pal.accent, pal.control)
    } else {
        (pal.disabled, pal.disabled, pal.disabled)
    };
    let hover = pal.hover;
    button_frame(id, enabled, pal)
        .when(enabled, |b| b.bg(pal.raised).hover(move |s| s.bg(hover)))
        .when(open, |b| b.bg(pal.pressed))
        .border_color(border)
        .child(icon(icon_role, 16.0, ink, accent, window, cx))
        .child(label(text, ink))
}

fn button_frame(id: impl Into<ElementId>, enabled: bool, pal: &Pal) -> Stateful<Div> {
    let frame = div()
        .id(id)
        .role(accesskit::Role::Button)
        .h(px(CONTROL_HEIGHT))
        .min_w(px(80.0))
        .px(px(11.0))
        .flex()
        .flex_row_for(pal.dir)
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .rounded(px(RADIUS))
        .border_1()
        .flex_shrink_0();
    if enabled {
        tab_stop(frame, pal).cursor_pointer()
    } else {
        frame
    }
}

/// A port's 10 px marker: a diamond for units, a rounded square for tags, else a dot.
pub fn port_marker(port_type: &str, hollow: bool, pal: &Pal) -> AnyElement {
    let colour = pal.port(port_type);
    let fill = if hollow { pal.field } else { colour };
    let edge = if hollow { colour } else { darker(colour, 1.25) };
    let width = if hollow { 2.0 } else { 1.0 };
    if port_type == "Units" {
        let (fill, edge) = (hsla(fill), hsla(edge));
        return gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let c = bounds.center();
                let half = px(4.0 * std::f32::consts::SQRT_2);
                let pts = [
                    gpui::point(c.x, c.y - half),
                    gpui::point(c.x + half, c.y),
                    gpui::point(c.x, c.y + half),
                    gpui::point(c.x - half, c.y),
                ];
                let mut f = gpui::PathBuilder::fill();
                f.move_to(pts[0]);
                for p in &pts[1..] {
                    f.line_to(*p);
                }
                f.close();
                if let Ok(path) = f.build() {
                    window.paint_path(path, fill);
                }
                let mut e = gpui::PathBuilder::stroke(px(width));
                e.move_to(pts[0]);
                for p in &pts[1..] {
                    e.line_to(*p);
                }
                e.close();
                if let Ok(path) = e.build() {
                    window.paint_path(path, edge);
                }
            },
        )
        .size(px(10.0))
        .flex_shrink_0()
        .into_any_element();
    }
    let d = 10.0;
    div()
        .size(px(d))
        .flex_shrink_0()
        .rounded(px(if port_type == "Tags" { 1.0 } else { d / 2.0 }))
        .bg(fill)
        .border_color(edge)
        .border_px(px(width))
        .into_any_element()
}

/// The accent button; `quiet` draws an enabled one outlined, like a disabled one.
pub fn primary_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    enabled: bool,
    quiet: bool,
    pal: &Pal,
) -> Stateful<Div> {
    let filled = enabled && !quiet;
    let dark = pal.theme.theme_type.is_dark();
    let ink = if filled {
        pal.on_accent
    } else if enabled {
        pal.text
    } else {
        pal.disabled
    };
    let (hover, down) = if filled {
        (
            darker(pal.accent, if dark { 1.1 } else { 1.15 }),
            darker(pal.accent, if dark { 1.25 } else { 1.35 }),
        )
    } else {
        (pal.hover, pal.pressed)
    };
    button_frame(id, enabled, pal)
        .border_color(if filled { pal.accent } else { pal.line })
        .when(filled, |b| b.bg(pal.accent))
        .child(label(text, ink).font_weight(FontWeight::SEMIBOLD))
        .when(enabled, |b| {
            b.hover(move |s| s.bg(hover)).active(move |s| s.bg(down))
        })
}

/// Shared look of a popup's frame: raised, outlined, rounded.
pub fn popup_frame(pal: &Pal) -> Div {
    div()
        .bg(pal.raised)
        .border_1()
        .border_color(pal.line)
        .rounded(px(POPUP_RADIUS))
        .shadow_md()
        .text_color(pal.text)
        .child(hikari_shell::covers_web_views())
}

/// The node card's rename field, with qt-final's own 2 px focus or problem border.
pub fn card_rename_field(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    name: String,
    problem: &str,
    menu: &TextMenu<InputState>,
    pal: &Pal,
    cx: &App,
) -> Stateful<Div> {
    menu.attach(div(), cx)
        .id(id)
        .h(px(CONTROL_HEIGHT))
        .px(px(6.0))
        .flex()
        .items_center()
        .rounded(px(2.0))
        .bg(pal.field)
        .border_2()
        .border_color(if problem.is_empty() {
            pal.focus
        } else {
            pal.danger
        })
        .child(
            Input::new(state)
                .aria_label(name)
                .when(!problem.is_empty(), |input| {
                    input.aria_description(problem.to_owned())
                })
                .appearance(false)
                .px(px(0.0))
                .py(px(0.0))
                .h_full()
                .text_size(px(11.0))
                .text_color(pal.text),
        )
}

/// One row of a [`Menu`].
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry {
    Item(MenuItem),
    Heading(String),
    Separator,
    Submenu {
        icon: Option<&'static str>,
        text: String,
        enabled: bool,
        entries: Vec<MenuEntry>,
    },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuItem {
    pub id: String,
    pub icon: Option<&'static str>,
    pub text: String,
    pub keys: String,
    pub enabled: bool,
    pub checkable: bool,
    pub checked: bool,
    pub danger: bool,
    pub help: String,
    pub help_as_tooltip: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            enabled: true,
            ..Self::default()
        }
    }

    pub fn icon(mut self, role: &'static str) -> Self {
        self.icon = Some(role);
        self
    }

    pub fn keys(mut self, keys: impl Into<String>) -> Self {
        self.keys = keys.into();
        self
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub fn checked(mut self, on: bool) -> Self {
        self.checkable = true;
        self.checked = on;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// What the status bar says about the row.
    pub fn help(mut self, text: String) -> Self {
        self.help = text;
        self
    }

    /// Shows `text` beside the row too.
    pub fn described(mut self, text: String) -> Self {
        self.help_as_tooltip = true;
        self.help(text)
    }

    pub fn entry(self) -> MenuEntry {
        MenuEntry::Item(self)
    }
}

/// An open popup menu: its rows, where it opened (window coordinates) and the keyboard state.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu {
    pub key: &'static str,
    pub entries: Vec<MenuEntry>,
    pub at: gpui::Point<Pixels>,
    /// The menu corner placed at `at`.
    pub corner: gpui::Anchor,
    /// The highlighted row of the menu and of each open submenu. A level opens from the row
    /// highlighted in the level before it.
    levels: Vec<Option<usize>>,
}

/// Records an element's bounds each frame, for a popup placed against it.
pub fn bounds_probe(slot: std::rc::Rc<std::cell::Cell<gpui::Bounds<Pixels>>>) -> impl IntoElement {
    gpui::canvas(move |b, _, _| slot.set(b), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// What a key did to an open menu.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuKey {
    Handled,
    Close,
    Pick(String),
}

impl Menu {
    pub fn new(key: &'static str, entries: Vec<MenuEntry>, at: gpui::Point<Pixels>) -> Self {
        Self {
            key,
            entries,
            at,
            corner: gpui::Anchor::TopLeft,
            levels: vec![None],
        }
    }

    /// Places the menu's `corner` at its point, as Qt's `popup(x - width, …)` right-aligns one.
    pub fn hung_from(mut self, corner: gpui::Anchor) -> Self {
        self.corner = corner;
        self
    }

    fn selectable(entries: &[MenuEntry], i: usize) -> bool {
        match entries.get(i) {
            Some(MenuEntry::Item(item)) => item.enabled,
            Some(MenuEntry::Submenu { enabled, .. }) => *enabled,
            _ => false,
        }
    }

    fn step(entries: &[MenuEntry], from: Option<usize>, down: bool) -> Option<usize> {
        let n = entries.len();
        if n == 0 {
            return None;
        }
        let mut i = from.unwrap_or(if down { n - 1 } else { 0 });
        for _ in 0..n {
            i = if down { (i + 1) % n } else { (i + n - 1) % n };
            if Self::selectable(entries, i) {
                return Some(i);
            }
        }
        None
    }

    fn entries_at(&self, level: usize) -> &[MenuEntry] {
        let mut entries = self.entries.as_slice();
        for row in &self.levels[..level] {
            entries = match row.and_then(|i| entries.get(i)) {
                Some(MenuEntry::Submenu { entries, .. }) => entries,
                _ => &[],
            };
        }
        entries
    }

    /// The level the keyboard moves in.
    fn active_level(&self) -> usize {
        self.levels.iter().rposition(Option::is_some).unwrap_or(0)
    }

    fn help(&self) -> Option<SharedString> {
        let level = self.active_level();
        match self.entries_at(level).get(self.levels[level]?)? {
            MenuEntry::Item(item) if !item.help.is_empty() => Some(item.help.clone().into()),
            _ => None,
        }
    }

    pub fn hover(&mut self, level: usize, i: usize) {
        self.levels.truncate(level);
        self.levels.push(Some(i));
        if matches!(
            self.entries_at(level).get(i),
            Some(MenuEntry::Submenu { enabled: true, .. })
        ) {
            self.levels.push(None);
        }
    }

    pub fn handle_key(&mut self, ks: &Keystroke, dir: LayoutDirection) -> MenuKey {
        let level = self.active_level();
        let current = self.levels[level];
        let key = match ks.key.as_str() {
            "left" if dir.is_rtl() => "right",
            "right" if dir.is_rtl() => "left",
            key => key,
        };
        match key {
            "escape" if level == 0 => return MenuKey::Close,
            "escape" => self.levels.truncate(level),
            "down" | "up" => {
                let next = Self::step(self.entries_at(level), current, key == "down");
                self.levels.truncate(level);
                self.levels.push(next);
            }
            "left" => self.levels.truncate(level.max(1)),
            "right" | "enter" | "space" => {
                match current.and_then(|i| self.entries_at(level).get(i)) {
                    Some(MenuEntry::Item(item)) if item.enabled && key != "right" => {
                        return MenuKey::Pick(item.id.clone());
                    }
                    Some(MenuEntry::Submenu {
                        enabled: true,
                        entries,
                        ..
                    }) => {
                        let first = Self::step(entries, None, true);
                        self.levels.truncate(level + 1);
                        self.levels.push(first);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        MenuKey::Handled
    }
}

/// Keeps the status bar on the lit row's help while its menu is open.
#[derive(IntoElement)]
struct MenuHelpLine(Option<SharedString>);

struct ClearsMenuHelp {
    _on_release: gpui::Subscription,
}

impl gpui::RenderOnce for MenuHelpLine {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        window.use_keyed_state("menu-help", cx, |_, cx| ClearsMenuHelp {
            _on_release: cx.on_release(|_, cx| show_menu_help(None, cx)),
        });
        cx.defer(move |cx| show_menu_help(self.0, cx));
        gpui::Empty
    }
}

pub const MENU_ROW_HEIGHT: f32 = 30.0;
pub const MENU_MIN_WIDTH: f32 = 202.0;
const MENU_SEPARATOR_HEIGHT: f32 = 3.0;

fn rows_height(entries: &[MenuEntry], cx: &App) -> f32 {
    let heading = f32::from(UiFont::current(cx).role_line_height(TypeRole::NOTE_BOLD)) + 6.0;
    entries
        .iter()
        .map(|e| match e {
            MenuEntry::Separator => MENU_SEPARATOR_HEIGHT,
            MenuEntry::Heading(_) => heading,
            _ => MENU_ROW_HEIGHT,
        })
        .sum()
}

/// An open [`Menu`] at its window point, with its open submenu beside the row that opened it.
/// `slot` finds the menu in the view; a pick clears it before `on_pick` runs.
pub fn menu_popup<V: 'static>(
    menu: &Menu,
    pal: &Pal,
    window: &Window,
    cx: &mut gpui::Context<V>,
    slot: fn(&mut V) -> &mut Option<Menu>,
    on_pick: impl Fn(&mut V, &str, &mut Window, &mut gpui::Context<V>) + 'static,
) -> AnyElement {
    let weak = cx.entity().downgrade();
    let on_pick = std::rc::Rc::new(on_pick);
    let pick = {
        let weak = weak.clone();
        let on_pick = on_pick.clone();
        move |id: &str, window: &mut Window, cx: &mut App| {
            let id = id.to_owned();
            let on_pick = on_pick.clone();
            let _ = weak.update(cx, |v, cx| {
                *slot(v) = None;
                on_pick(v, &id, window, cx);
                cx.notify();
            });
        }
    };
    let hover = {
        let weak = weak.clone();
        move |level: usize, i: usize, cx: &mut App| {
            let _ = weak.update(cx, |v, cx| {
                if let Some(m) = slot(v).as_mut()
                    && (m.active_level() != level || m.levels[level] != Some(i))
                {
                    m.hover(level, i);
                    cx.notify();
                }
            });
        }
    };
    let mut container = div();
    let mut level_bounds = Vec::with_capacity(menu.levels.len());
    for level in (0..menu.levels.len()).rev() {
        let entries = menu.entries_at(level);
        let row = menu.levels[level];
        let hover = hover.clone();
        let rows = render_menu_rows(
            &format!("menu-{}-{level}", menu.key),
            entries,
            row,
            pal,
            window,
            cx,
            pick.clone(),
            move |i, _, cx| hover(level, i, cx),
        )
        .occlude()
        .child(hikari_shell::covers_web_views());
        let bounds = Rc::new(std::cell::Cell::default());
        level_bounds.push(Rc::clone(&bounds));
        let mut shown = div().relative().child(rows).child(bounds_probe(bounds));
        if let Some(at) = row
            && level + 1 < menu.levels.len()
        {
            let near = if pal.dir.is_rtl() {
                gpui::Anchor::TopRight
            } else {
                gpui::Anchor::TopLeft
            };
            let beside = gpui::anchored()
                .anchor(near)
                .snap_to_window_with_margin(px(4.0))
                .child(container);
            shown = shown.child(
                div()
                    .absolute()
                    .top(px(rows_height(&entries[..at], cx)))
                    .map(|d| {
                        if pal.dir.is_rtl() {
                            d.right(gpui::relative(1.0))
                        } else {
                            d.left(gpui::relative(1.0))
                        }
                    })
                    .ms_for(pal.dir, px(-1.0))
                    .child(gpui::deferred(beside).with_priority(3 + level)),
            );
        }
        container = shown;
    }
    let container = container.child(MenuHelpLine(menu.help()));
    let close = weak.clone();
    gpui::deferred(
        gpui::anchored()
            .anchor(menu.corner)
            .position(menu.at)
            .snap_to_window_with_margin(px(4.0))
            .child(container.on_mouse_down_out(move |event, _, cx| {
                if level_bounds
                    .iter()
                    .any(|bounds| bounds.get().contains(&event.position))
                {
                    return;
                }
                let _ = close.update(cx, |v, cx| {
                    *slot(v) = None;
                    cx.notify();
                });
            })),
    )
    .with_priority(2)
    .into_any_element()
}

/// Text with `code` spans set in monospace on `fill`, as Qt's `CodeSpans.richText` shows them.
pub fn code_spans(text: &str, colour: Rgba, fill: Rgba, cx: &App) -> AnyElement {
    let ui = UiFont::current(cx);
    let base = gpui::font(ui.family);
    let mono = gpui::font(ui.mono_family);
    let mut out = String::new();
    let mut runs: Vec<gpui::TextRun> = Vec::new();
    let mut push = |s: &str, font: &gpui::Font, bg: Option<Rgba>| {
        if s.is_empty() {
            return;
        }
        out.push_str(s);
        runs.push(gpui::TextRun {
            len: s.len(),
            font: font.clone(),
            color: hsla(colour),
            background_color: bg.map(hsla),
            underline: None,
            strikethrough: None,
        });
    };
    let mut rest = text;
    loop {
        let span = rest
            .find('`')
            .and_then(|a| rest[a + 1..].find('`').map(|b| (a, a + 1 + b)));
        let Some((a, b)) = span else {
            push(rest, &base, None);
            break;
        };
        push(&rest[..a], &base, None);
        push("\u{202f}", &base, Some(fill));
        push(&rest[a + 1..b], &mono, Some(fill));
        push("\u{202f}", &base, Some(fill));
        rest = &rest[b + 1..];
    }
    div()
        .w_full()
        .child(gpui::StyledText::new(out).with_runs(runs))
        .into_any_element()
}

/// A key drawn as a keycap (`Keycap.qml`).
pub fn keycap(text: &str, pal: &Pal, cx: &App) -> Div {
    let size = f32::from(UiFont::current(cx).role_size(KEYCAP));
    div()
        .relative()
        .min_w(px(size + 7.0))
        .px(px(4.0))
        .pt(px(1.0))
        .pb(px(2.0))
        .flex()
        .justify_center()
        .rounded(px(3.0))
        .bg(pal.raised)
        .border_1()
        .border_color(pal.control)
        .type_role(KEYCAP, cx)
        .line_height(px(size + 4.0))
        .text_color(pal.text)
        .child(SharedString::from(text.to_owned()))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(pal.control),
        )
}

/// Paints one level of a menu. `on_pick` runs for an enabled item; `on_hover` reports the row
/// under the pointer so a submenu can open.
#[allow(clippy::too_many_arguments)]
pub fn render_menu_rows(
    id_prefix: &str,
    entries: &[MenuEntry],
    highlighted: Option<usize>,
    pal: &Pal,
    window: &Window,
    cx: &App,
    on_pick: impl Fn(&str, &mut Window, &mut App) + Clone + 'static,
    on_hover: impl Fn(usize, &mut Window, &mut App) + Clone + 'static,
) -> Div {
    let mut col = popup_frame(pal)
        .bg(pal.panel)
        .shadow(if pal.high_contrast {
            Vec::new()
        } else {
            vec![gpui::BoxShadow {
                color: gpui::hsla(0.0, 0.0, 0.0, 0.2),
                offset: gpui::point(px(1.0), px(1.0)),
                blur_radius: px(0.0),
                spread_radius: px(0.0),
                inset: false,
            }]
        })
        .min_w(px(MENU_MIN_WIDTH))
        .text_align_for(pal.dir)
        .flex()
        .flex_col();
    for (i, entry) in entries.iter().enumerate() {
        match entry {
            MenuEntry::Separator => {
                col = col.child(
                    div()
                        .h(px(1.0))
                        .my(px(1.0))
                        .mx(px(5.0))
                        .bg(gpui::hsla(0.0, 0.0, 0.0, 0.24)),
                );
            }
            MenuEntry::Heading(text) => {
                col = col.child(
                    div()
                        .px(px(12.0))
                        .pt(px(4.0))
                        .pb(px(2.0))
                        .type_role(TypeRole::NOTE_BOLD, cx)
                        .text_color(pal.muted)
                        .whitespace_nowrap()
                        .child(SharedString::from(text.clone())),
                );
            }
            MenuEntry::Item(item) => {
                let lit = item.enabled && highlighted == Some(i);
                let fg = if !item.enabled {
                    pal.disabled
                } else if lit {
                    pal.on_accent
                } else if item.danger {
                    pal.danger
                } else {
                    pal.text
                };
                let mut row = menu_row(format!("{id_prefix}-{i}"), lit, item.enabled, pal)
                    .child(menu_lead(
                        item.icon,
                        item.checkable.then_some(item.checked),
                        item.enabled,
                        lit,
                        pal,
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(SharedString::from(item.text.clone())),
                    );
                let keys_colour = if !item.enabled {
                    pal.disabled
                } else if lit {
                    pal.on_accent
                } else {
                    pal.muted
                };
                if !item.keys.is_empty() {
                    row = row.child(
                        div()
                            .ps_for(pal.dir, px(24.0))
                            .pe_for(pal.dir, px(5.0))
                            .text_color(keys_colour)
                            .whitespace_nowrap()
                            .child(SharedString::from(item.keys.clone())),
                    );
                }
                let hover = on_hover.clone();
                row = row.on_mouse_move(move |_, window, cx| hover(i, window, cx));
                if item.enabled {
                    let pick = on_pick.clone();
                    let id = item.id.clone();
                    row = row.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        pick(&id, window, cx);
                    });
                }
                let tip = item.help_as_tooltip.then(|| item.help.clone().into());
                col = col.child(with_tooltip(row, tip));
            }
            MenuEntry::Submenu {
                icon,
                text,
                enabled,
                ..
            } => {
                let lit = *enabled && highlighted == Some(i);
                let fg = if !*enabled {
                    pal.disabled
                } else if lit {
                    pal.on_accent
                } else {
                    pal.text
                };
                let mut row = menu_row(format!("{id_prefix}-{i}"), lit, *enabled, pal)
                    .child(menu_lead(*icon, None, *enabled, lit, pal, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .text_color(fg)
                            .whitespace_nowrap()
                            .child(SharedString::from(text.clone())),
                    )
                    .child(menu_arrow(fg, pal.dir));
                let hover = on_hover.clone();
                row = row.on_mouse_move(move |_, window, cx| hover(i, window, cx));
                if *enabled {
                    let hover = on_hover.clone();
                    row = row.on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| {
                        cx.stop_propagation();
                        hover(i, window, cx);
                    });
                }
                col = col.child(row);
            }
        }
    }
    col
}

fn menu_row(id: String, lit: bool, enabled: bool, pal: &Pal) -> Stateful<Div> {
    let mut row = div()
        .id(SharedString::from(id))
        .h(px(MENU_ROW_HEIGHT))
        .ps_for(pal.dir, px(6.0))
        .flex()
        .flex_row_for(pal.dir)
        .items_center();
    if lit {
        row = row.bg(pal.accent);
    }
    if enabled {
        row = row.cursor_pointer();
    }
    row
}

/// The check gutter and icon room every Qt menu row keeps, so labels line up.
fn menu_lead(
    role: Option<&'static str>,
    checked: Option<bool>,
    enabled: bool,
    lit: bool,
    pal: &Pal,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let mut check = div().size(px(14.0)).flex_shrink_0();
    if let Some(checked) = checked {
        let on = checked && enabled;
        check = check
            .rounded(px(3.0))
            .border_1()
            .bg(if on { pal.accent } else { pal.field })
            .border_color(if !enabled {
                pal.disabled
            } else if on && lit {
                pal.on_accent
            } else if on {
                pal.accent
            } else {
                pal.control
            });
        if checked {
            let mark = hsla(if enabled { pal.on_accent } else { pal.disabled });
            check = check.child(
                gpui::canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| {
                        let o = bounds.origin;
                        let mut path = gpui::PathBuilder::stroke(px(1.6));
                        path.move_to(o + gpui::point(px(2.5), px(7.0)));
                        path.line_to(o + gpui::point(px(5.4), px(9.9)));
                        path.line_to(o + gpui::point(px(11.0), px(3.6)));
                        if let Ok(path) = path.build() {
                            window.paint_path(path, mark);
                        }
                    },
                )
                .size_full(),
            );
        }
    }
    let room = div()
        .ml(px(6.0))
        .mr(px(6.0))
        .size(px(16.0))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center();
    let room = match role {
        Some(role) => {
            let (c, a) = if !enabled {
                (pal.disabled, pal.disabled)
            } else if lit {
                (pal.on_accent, pal.on_accent)
            } else {
                (pal.text, pal.accent)
            };
            room.child(icon(role, 16.0, c, a, window, cx))
        }
        None => room,
    };
    div()
        .flex()
        .flex_row_for(pal.dir)
        .items_center()
        .flex_shrink_0()
        .child(check)
        .child(room)
        .into_any_element()
}

/// Fusion's submenu arrow: a filled 3 × 6 triangle, 15 px in from the menu's right edge.
fn menu_arrow(colour: Rgba, dir: LayoutDirection) -> AnyElement {
    let colour = hsla(colour);
    div()
        .w(px(3.0))
        .h(px(6.0))
        .ml(px(14.0))
        .mr(px(14.0))
        .flex_shrink_0()
        .child(
            gpui::canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let o = bounds.origin;
                    let mut path = gpui::PathBuilder::fill();
                    let (back, tip) = if dir.is_rtl() { (3.0, 0.0) } else { (0.0, 3.0) };
                    path.move_to(o + gpui::point(px(back), px(0.0)));
                    path.line_to(o + gpui::point(px(tip), px(3.0)));
                    path.line_to(o + gpui::point(px(back), px(6.0)));
                    path.close();
                    if let Ok(path) = path.build() {
                        window.paint_path(path, colour);
                    }
                },
            )
            .size_full(),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_reach_an_item_two_submenus_deep_and_come_back() {
        let submenu = |text: &str, entries| MenuEntry::Submenu {
            icon: None,
            text: text.to_owned(),
            enabled: true,
            entries,
        };
        let graphs = vec![MenuItem::new("burst", "Burst").entry()];
        let library = vec![MenuEntry::Separator, submenu("Pack", graphs)];
        let entries = vec![submenu("From the library", library)];
        let mut menu = Menu::new("graph", entries, gpui::Point::default());
        let mut press = |key: &'static str| {
            menu.handle_key(&Keystroke::parse(key).unwrap(), LayoutDirection::Ltr)
        };

        for key in ["down", "right", "enter"] {
            assert_eq!(press(key), MenuKey::Handled);
        }
        assert_eq!(press("enter"), MenuKey::Pick("burst".to_owned()));
        for _ in 0..2 {
            assert_eq!(press("escape"), MenuKey::Handled);
        }
        assert_eq!(press("escape"), MenuKey::Close);
    }

    #[gpui::test]
    fn a_press_inside_a_submenu_keeps_the_menu_open(cx: &mut gpui::TestAppContext) {
        struct Host(Option<Menu>);
        impl Render for Host {
            fn render(
                &mut self,
                window: &mut Window,
                cx: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                let pal = Pal::of(cx);
                let menu = self
                    .0
                    .as_ref()
                    .map(|menu| menu_popup(menu, &pal, window, cx, |v| &mut v.0, |_, _, _, _| {}));
                div().size_full().children(menu)
            }
        }
        let submenu = |entries| MenuEntry::Submenu {
            icon: None,
            text: "Pack".to_owned(),
            enabled: true,
            entries,
        };
        let library = vec![
            submenu(vec![MenuItem::new("burst", "Burst").entry()]),
            MenuItem::new("off", "Off").enabled(false).entry(),
        ];
        let origin = gpui::point(px(10.0), px(10.0));
        let mut menu = Menu::new("graph", vec![submenu(library)], origin);
        menu.hover(0, 0);
        cx.update(gpui_component::init);
        let (host, vcx) = cx.add_window_view(|_, _| Host(Some(menu)));
        let mut levels_after_press = |x: f32, y: f32| {
            vcx.update(|window, cx| window.draw(cx).clear(cx));
            vcx.simulate_mouse_down(
                origin + gpui::point(px(x), px(y)),
                gpui::MouseButton::Left,
                gpui::Modifiers::default(),
            );
            host.read_with(vcx, |host, _| host.0.as_ref().map(|m| m.levels.clone()))
        };

        let in_submenu = MENU_MIN_WIDTH + 50.0;
        let group_open = Some(vec![Some(0), Some(0), None]);
        assert_eq!(levels_after_press(in_submenu, 15.0), group_open);
        assert_eq!(
            levels_after_press(in_submenu, MENU_ROW_HEIGHT + 15.0),
            group_open
        );
        assert_eq!(levels_after_press(in_submenu, 400.0), None);
    }
}
