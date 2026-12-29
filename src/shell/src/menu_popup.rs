use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::Entity;
use gpui::{
    Anchor, AnyElement, AnyView, App, Bounds, ClickEvent, Context, FontWeight, HighlightStyle,
    Keystroke, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, PathBuilder, Pixels, Point,
    Rgba, ScrollHandle, SharedString, Size, StyledText, UnderlineStyle, Window, accesskit,
    anchored, canvas, deferred, div, point, prelude::*, px, size,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::I18n;
use hikari_theme::{IconBridge, ResolvedTheme, TypeRole, UiFont, UiFontStyled as _};

use crate::adapters::I18nEntity;
use crate::command_needs::needs_met;
use crate::commands::{CommandAvailability, CommandRegistry, MenuRowExtras};
use crate::controls::{
    ControlColours, INDICATOR, POPUP_RADIUS, RADIUS, paint_check_mark, rgba, with_opacity,
    with_tooltip,
};
use crate::dynamic_menu::SubmenuClosed;
use crate::i18n_layout::LayoutDirection;
use crate::keymap::{Keymap, KeymapHandle, open_button_shortcut_gesture, open_shortcut_gesture};
use crate::menu_bar::{
    LiteralMenuItem, MenuItem, MenuRowColours, RenderedMenuRow, menu_row_colours, parse_mnemonic,
};
use crate::menu_help::{menu_help_text, show_menu_help};
use crate::menu_icons::menu_icon_role;
use crate::menu_placement::MenuHoverMotionGuard;
use crate::theme_bridge::{active_theme, colour_to_rgba};

pub const MENU_ROW_HEIGHT: f32 = 28.0;
const ITEM_PADDING_X: f32 = 8.0;
const ITEM_PADDING_Y: f32 = 6.0;
const ITEM_SPACING: f32 = 6.0;
const ICON_SIZE: f32 = 16.0;
const ARROW_SLOT: f32 = 16.0;
const ARROW_OPACITY: f32 = 0.72;
const KEYS_GAP: f32 = 24.0;
const SEPARATOR_HEIGHT: f32 = 9.0;
const SEPARATOR_INSET: f32 = 8.0;
const POPUP_PADDING: f32 = 4.0;
const POPUP_MIN_WIDTH: f32 = 200.0;
const POPUP_MAX_WIDTH: f32 = 480.0;
const SUBMENU_OVERLAP: f32 = 1.0;
const BACKDROP_PRIORITY: usize = 10;

/// Where the root popup of a menu opens.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MenuAnchor {
    /// Top-left corner at a window point.
    Point(Point<Pixels>),
    /// Hangs from the bottom edge of `Bounds`, left edges aligned.
    Below(Bounds<Pixels>),
    /// Hangs from the bottom edge of `Bounds`, right edges aligned.
    BelowRight(Bounds<Pixels>),
    /// Bottom-left at `at`; rows past `max_rows` scroll.
    Above {
        at: Point<Pixels>,
        max_width: Pixels,
        max_rows: usize,
    },
}

impl MenuAnchor {
    fn largest_popup(self, viewport_height: Pixels) -> Size<Pixels> {
        match self {
            Self::Above {
                max_width,
                max_rows,
                ..
            } => size(
                max_width,
                px(max_rows as f32 * MENU_ROW_HEIGHT + 2.0 + 2.0 * POPUP_PADDING)
                    .min(viewport_height),
            ),
            Self::Point(_) | Self::Below(_) | Self::BelowRight(_) => size(
                px(POPUP_MAX_WIDTH + 2.0 + 2.0 * POPUP_PADDING),
                viewport_height,
            ),
        }
    }
}

/// Keyboard and hover state of one open menu and its open submenu chain.
#[derive(Debug, Default)]
pub struct MenuNav {
    path: Vec<usize>,
    levels: Vec<MenuLevel>,
    hover_guard: Option<MenuHoverMotionGuard>,
    guard_pending: bool,
    geometry: Rc<RefCell<MenuGeometry>>,
    filled: Option<Vec<usize>>,
    revision: Option<usize>,
    watched: Vec<WatchedSubmenu>,
}

struct WatchedSubmenu {
    level: usize,
    closed: SubmenuClosed,
}

impl Drop for WatchedSubmenu {
    fn drop(&mut self) {
        (self.closed)();
    }
}

impl std::fmt::Debug for WatchedSubmenu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WatchedSubmenu")
            .field("level", &self.level)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Default)]
struct MenuLevel {
    highlight: Option<usize>,
    scroll: ScrollHandle,
}

#[derive(Debug, Default)]
struct MenuGeometry {
    rows: HashMap<(usize, usize), Bounds<Pixels>>,
    popups: Vec<Option<Bounds<Pixels>>>,
}

/// What a key press did to an open menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuKeyOutcome {
    Handled,
    Activate(MenuItem),
    Dismiss,
    /// Up with no row above the highlight: leaves a menu bar's menu, does nothing in a context menu.
    PastFirstRow,
    PreviousMenu,
    NextMenu,
    Unhandled,
}

impl MenuNav {
    pub fn opened() -> Self {
        Self {
            path: Vec::new(),
            levels: vec![MenuLevel::default()],
            hover_guard: None,
            guard_pending: true,
            geometry: Rc::default(),
            filled: None,
            revision: None,
            watched: Vec::new(),
        }
    }

    pub(crate) fn take_refresh(&mut self, revision: usize) -> bool {
        self.revision
            .replace(revision)
            .is_some_and(|filled| filled != revision)
    }

    pub(crate) fn take_unfilled_level(&mut self) -> Option<usize> {
        let first = match &self.filled {
            None => 0,
            Some(filled) => {
                let first = filled
                    .iter()
                    .zip(&self.path)
                    .take_while(|(a, b)| a == b)
                    .count()
                    + 1;
                self.watched.retain(|submenu| submenu.level < first);
                first
            }
        };
        self.filled = Some(self.path.clone());
        (first <= self.path.len()).then_some(first)
    }

    pub(crate) fn call_when_closed(&mut self, level: usize, closed: SubmenuClosed) {
        if self.watched.iter().all(|submenu| submenu.level != level) {
            self.watched.push(WatchedSubmenu { level, closed });
        }
    }

    pub(crate) fn retain_valid(&mut self, root: &[MenuItem], cx: &App) {
        let mut items = root;
        let mut depth = 0;
        while let Some(&idx) = self.path.get(depth) {
            match items.get(idx) {
                Some(MenuItem::Submenu {
                    items: children, ..
                }) if !children.is_empty() => {
                    items = children;
                    depth += 1;
                }
                _ => break,
            }
        }
        self.path.truncate(depth);
        self.levels.truncate(depth + 1);
        self.watched.retain(|submenu| submenu.level <= depth);
        self.filled = None;
        for level in 0..self.levels.len() {
            if let Some(level_rows) = level_items(root, &self.path[..level]) {
                self.revalidate_highlight(level, level_rows, cx);
            }
        }
    }

    pub(crate) fn revalidate_highlight(&mut self, level: usize, items: &[MenuItem], cx: &App) {
        if let Some(slot) = self.levels.get_mut(level)
            && let Some(idx) = slot.highlight
            && !items
                .get(idx)
                .is_some_and(|item| row_state(item, cx).selectable)
        {
            slot.highlight = step_selectable(items, None, 1, cx);
        }
    }

    pub(crate) fn highlight_first(&mut self, root: &[MenuItem], cx: &App) {
        self.highlight_deepest(step_selectable(root, None, 1, cx));
    }

    pub fn depth(&self) -> usize {
        self.path.len()
    }

    pub fn open_path(&self) -> &[usize] {
        &self.path
    }

    pub fn highlighted(&self, level: usize) -> Option<usize> {
        self.levels.get(level)?.highlight
    }

    pub fn deepest_highlight(&self) -> Option<usize> {
        self.levels.last()?.highlight
    }

    fn current_row(&self) -> Option<(usize, usize)> {
        self.levels
            .iter()
            .enumerate()
            .rev()
            .find_map(|(level, state)| Some((level, state.highlight?)))
    }

    pub fn popup_bounds(&self) -> Option<Bounds<Pixels>> {
        let geometry = self.geometry.borrow();
        geometry
            .popups
            .iter()
            .take(self.path.len() + 1)
            .flatten()
            .copied()
            .reduce(|a, b| a.union(&b))
    }

    pub fn move_highlight(&mut self, root: &[MenuItem], delta: isize, cx: &App) -> bool {
        let Some(items) = level_items(root, &self.path) else {
            return false;
        };
        let current = self.deepest_highlight();
        if current.is_none() && delta < 0 {
            return false;
        }
        let next = step_selectable(items, current, delta, cx);
        if next.is_none() || next == current {
            return false;
        }
        self.highlight_deepest(next);
        true
    }

    pub fn open_highlighted_submenu(&mut self, root: &[MenuItem], cx: &App) -> bool {
        let Some(items) = level_items(root, &self.path) else {
            return false;
        };
        let Some(idx) = self.deepest_highlight() else {
            return false;
        };
        let Some(MenuItem::Submenu {
            items: children, ..
        }) = items.get(idx)
        else {
            return false;
        };
        let first = step_selectable(children, None, 1, cx);
        self.open_level(idx, first);
        true
    }

    pub fn close_submenu(&mut self) -> bool {
        if self.path.pop().is_some() {
            self.levels.pop();
            true
        } else {
            false
        }
    }

    /// Returns the highlighted actionable item, opening it instead when it is a submenu.
    pub fn activate_highlighted(&mut self, root: &[MenuItem], cx: &App) -> Option<MenuItem> {
        let items = level_items(root, &self.path)?;
        let item = items.get(self.deepest_highlight()?)?;
        match item {
            MenuItem::Submenu { .. } => {
                self.open_highlighted_submenu(root, cx);
                None
            }
            MenuItem::Command { .. } | MenuItem::Literal(_) if row_state(item, cx).enabled => {
                Some(item.clone())
            }
            _ => None,
        }
    }

    pub fn skip_hover_guard(&mut self) {
        self.guard_pending = false;
        self.hover_guard = None;
    }

    fn hover(&mut self, root: &[MenuItem], level: usize, idx: usize, cx: &App) -> bool {
        if level > self.path.len() || level >= self.levels.len() {
            return false;
        }
        let Some(items) = level_items(root, &self.path[..level]) else {
            return false;
        };
        let Some(item) = items.get(idx) else {
            return false;
        };
        let target = row_state(item, cx).selectable.then_some(idx);
        let already = self.highlighted(level) == target
            && match item {
                MenuItem::Submenu { .. } => self.path.get(level) == Some(&idx),
                _ => self.path.len() == level,
            };
        if already {
            return false;
        }
        self.path.truncate(level);
        self.levels.truncate(level + 1);
        self.levels[level].highlight = target;
        if target.is_some() && matches!(item, MenuItem::Submenu { .. }) {
            self.open_level(idx, None);
        }
        true
    }

    fn enter_submenu(&mut self, root: &[MenuItem], level: usize, idx: usize, cx: &App) {
        self.hover(root, level, idx, cx);
        if self.path.get(level) == Some(&idx) {
            self.path.truncate(level + 1);
            self.levels.truncate(level + 2);
            self.set_deepest(root, |items| step_selectable(items, None, 1, cx));
        }
    }

    fn accepts_hover(&mut self, pointer: Point<Pixels>) -> bool {
        self.hover_guard
            .as_mut()
            .is_none_or(|guard| guard.should_accept_hover(pointer))
    }

    fn arm_hover_guard(&mut self, window: &Window) {
        if self.guard_pending {
            self.guard_pending = false;
            self.hover_guard = Some(MenuHoverMotionGuard::on_menu_shown(window.mouse_position()));
        }
    }

    /// Applies menu navigation keys (arrows, Enter, Space, Escape, mnemonics).
    pub fn handle_key(
        &mut self,
        root: &[MenuItem],
        keystroke: &Keystroke,
        i18n: &I18n,
        rtl: bool,
        cx: &App,
    ) -> MenuKeyOutcome {
        let m = keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return MenuKeyOutcome::Unhandled;
        }
        let (forward, back) = if rtl {
            ("left", "right")
        } else {
            ("right", "left")
        };
        match keystroke.key.as_str() {
            "down" => {
                self.move_highlight(root, 1, cx);
                MenuKeyOutcome::Handled
            }
            "up" => {
                if self.move_highlight(root, -1, cx) {
                    MenuKeyOutcome::Handled
                } else {
                    MenuKeyOutcome::PastFirstRow
                }
            }
            "home" | "end" | "pageup" | "pagedown" => MenuKeyOutcome::Handled,
            key if key == forward => {
                if self.open_highlighted_submenu(root, cx) {
                    MenuKeyOutcome::Handled
                } else {
                    MenuKeyOutcome::NextMenu
                }
            }
            key if key == back => {
                if self.close_submenu() {
                    MenuKeyOutcome::Handled
                } else {
                    MenuKeyOutcome::PreviousMenu
                }
            }
            "escape" => {
                if self.close_submenu() {
                    MenuKeyOutcome::Handled
                } else {
                    MenuKeyOutcome::Dismiss
                }
            }
            "enter" | "space" => match self.activate_highlighted(root, cx) {
                Some(item) => MenuKeyOutcome::Activate(item),
                None => MenuKeyOutcome::Handled,
            },
            key => {
                let Some(ch) = single_char(key) else {
                    return MenuKeyOutcome::Unhandled;
                };
                let Some(items) = level_items(root, &self.path) else {
                    return MenuKeyOutcome::Handled;
                };
                let Some(idx) = items.iter().position(|item| {
                    row_state(item, cx).selectable && item_mnemonic(item, i18n) == Some(ch)
                }) else {
                    return MenuKeyOutcome::Handled;
                };
                self.highlight_deepest(Some(idx));
                match self.activate_highlighted(root, cx) {
                    Some(item) => MenuKeyOutcome::Activate(item),
                    None => MenuKeyOutcome::Handled,
                }
            }
        }
    }

    fn set_deepest(&mut self, root: &[MenuItem], pick: impl FnOnce(&[MenuItem]) -> Option<usize>) {
        if let Some(items) = level_items(root, &self.path) {
            let picked = pick(items);
            self.highlight_deepest(picked);
        }
    }

    fn open_level(&mut self, idx: usize, highlight: Option<usize>) {
        self.path.push(idx);
        let level = self.path.len();
        self.geometry
            .borrow_mut()
            .rows
            .retain(|(l, _), _| *l < level);
        self.levels.push(MenuLevel {
            highlight,
            scroll: ScrollHandle::new(),
        });
    }

    fn highlight_deepest(&mut self, row: Option<usize>) {
        if let Some(level) = self.levels.last_mut() {
            level.highlight = row;
        }
        self.scroll_highlight_into_view(self.path.len());
    }

    fn scroll_highlight_into_view(&self, level: usize) {
        let Some(MenuLevel {
            highlight: Some(idx),
            scroll,
        }) = self.levels.get(level)
        else {
            return;
        };
        let mut geometry = self.geometry.borrow_mut();
        let Some(row) = geometry.rows.get(&(level, *idx)).copied() else {
            return;
        };
        let view = scroll.bounds();
        let shift = if row.top() < view.top() {
            view.top() - row.top()
        } else if row.bottom() > view.bottom() {
            view.bottom() - row.bottom()
        } else {
            return;
        };
        scroll.set_offset(scroll.offset() + point(px(0.0), shift));
        for ((l, _), bounds) in &mut geometry.rows {
            if *l == level {
                bounds.origin.y += shift;
            }
        }
    }
}

fn single_char(key: &str) -> Option<char> {
    let mut chars = key.chars();
    let ch = chars.next()?;
    chars
        .next()
        .is_none()
        .then(|| ch.to_lowercase().next())
        .flatten()
}

fn item_mnemonic(item: &MenuItem, i18n: &I18n) -> Option<char> {
    match item {
        MenuItem::Command { label_ftl, .. } | MenuItem::Submenu { label_ftl, .. } => {
            parse_mnemonic(&i18n.get(label_ftl.as_ref())).mnemonic
        }
        MenuItem::Literal(lit) => parse_mnemonic(&lit.label).mnemonic,
        _ => None,
    }
}

pub fn level_items<'a>(root: &'a [MenuItem], path: &[usize]) -> Option<&'a [MenuItem]> {
    let mut items = root;
    for &idx in path {
        match items.get(idx)? {
            MenuItem::Submenu {
                items: children, ..
            } => items = children,
            _ => return None,
        }
    }
    Some(items)
}

/// Visibility, enabled state and check style of one menu row.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuRowState {
    pub visible: bool,
    pub enabled: bool,
    pub selectable: bool,
    pub check: MenuCheck,
    pub reason_ftl: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuCheck {
    None,
    Check(bool),
    Radio(bool),
}

impl MenuCheck {
    fn state(self) -> Option<bool> {
        match self {
            Self::None => None,
            Self::Check(on) | Self::Radio(on) => Some(on),
        }
    }
}

pub fn row_state(item: &MenuItem, cx: &App) -> MenuRowState {
    let registry = cx.try_global::<CommandRegistry>();
    let availability =
        |id: &str| registry.map_or(CommandAvailability::Enabled, |reg| reg.availability(id, cx));
    let command_check = |id: &str| {
        registry.map_or(MenuCheck::None, |reg| {
            if let Some(on) = reg.menu_row(id, cx).checked {
                MenuCheck::Check(on)
            } else if !reg.is_checkable(id) {
                MenuCheck::None
            } else if RADIO_COMMANDS.contains(&id) {
                MenuCheck::Radio(reg.is_checked(id, cx))
            } else {
                MenuCheck::Check(reg.is_checked(id, cx))
            }
        })
    };
    let from_availability = |avail: CommandAvailability, check: MenuCheck| {
        let reason_ftl = match &avail {
            CommandAvailability::Disabled(reason) => reason.as_ref().map(|r| r.to_string()),
            _ => None,
        };
        MenuRowState {
            visible: avail.is_visible(),
            enabled: avail.is_enabled(),
            selectable: avail.is_enabled(),
            check,
            reason_ftl,
        }
    };
    match item {
        MenuItem::Command { command_id, .. } => {
            from_availability(availability(command_id), command_check(command_id))
        }
        MenuItem::Literal(lit) => {
            let avail = match lit.enabled {
                Some(true) => CommandAvailability::Enabled,
                Some(false) => CommandAvailability::Disabled(None),
                None if lit.command_id.is_empty() => CommandAvailability::Disabled(None),
                None => availability(&lit.command_id),
            };
            let check = match (lit.checked, lit.radio) {
                (Some(on), true) => MenuCheck::Radio(on),
                (Some(on), false) => MenuCheck::Check(on),
                (None, _) => command_check(&lit.command_id),
            };
            from_availability(avail, check)
        }
        MenuItem::Submenu {
            items,
            enabled,
            needs,
            checked,
            ..
        } => {
            let open = !items.is_empty() && enabled.unwrap_or(true) && needs_met(needs, cx);
            let hidden = |item: &MenuItem| {
                matches!(item, MenuItem::Separator) || !row_state(item, cx).visible
            };
            MenuRowState {
                visible: items.is_empty() || !items.iter().all(hidden),
                enabled: open,
                selectable: open,
                check: checked.map_or(MenuCheck::None, MenuCheck::Check),
                reason_ftl: None,
            }
        }
        MenuItem::LabelOnly { .. } => MenuRowState {
            visible: true,
            enabled: false,
            selectable: false,
            check: MenuCheck::None,
            reason_ftl: None,
        },
        MenuItem::Heading { .. } | MenuItem::Separator | MenuItem::View(_) => MenuRowState {
            visible: true,
            enabled: false,
            selectable: false,
            check: MenuCheck::None,
            reason_ftl: None,
        },
    }
}

fn step_selectable(
    items: &[MenuItem],
    current: Option<usize>,
    delta: isize,
    cx: &App,
) -> Option<usize> {
    let selectable: Vec<usize> = items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let state = row_state(item, cx);
            (state.visible && state.selectable).then_some(idx)
        })
        .collect();
    if selectable.is_empty() {
        return None;
    }
    let Some(cur) = current.and_then(|cur| selectable.iter().position(|&idx| idx == cur)) else {
        return if delta >= 0 {
            selectable.first().copied()
        } else {
            selectable.last().copied()
        };
    };
    let next = cur.checked_add_signed(delta)?;
    selectable.get(next).copied()
}

/// Callbacks a view hosting a menu popup implements so the shared renderer can drive it.
pub trait MenuPopupHost: Sized + 'static {
    fn menu_parts(&mut self) -> Option<(&[MenuItem], &mut MenuNav)>;
    fn menu_activate(
        &mut self,
        item: MenuItem,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    );
    fn menu_dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>);
    /// Returns `true` when a press outside the popups was taken (a menu bar title switching menus).
    fn menu_backdrop_press(
        &mut self,
        _position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }
    fn menu_backdrop_move(
        &mut self,
        _position: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}

fn leave_menu_rows(_: &MouseMoveEvent, _: &mut Window, cx: &mut App) {
    show_menu_help(None, cx);
}

fn hover_row<V: MenuPopupHost>(
    this: &mut V,
    level: usize,
    idx: usize,
    pointer: Point<Pixels>,
    cx: &mut Context<V>,
) {
    let changed = {
        let Some((root, nav)) = this.menu_parts() else {
            return;
        };
        if !nav.accepts_hover(pointer) {
            return;
        }
        let root = root.to_vec();
        nav.hover(&root, level, idx, cx)
    };
    if changed {
        cx.notify();
    }
}

fn click_row<V: MenuPopupHost>(
    this: &mut V,
    level: usize,
    idx: usize,
    modifiers: Modifiers,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let item = {
        let Some((root, nav)) = this.menu_parts() else {
            return;
        };
        let root = root.to_vec();
        let Some(items) = level_items(&root, &nav.path[..level.min(nav.path.len())]) else {
            return;
        };
        let Some(item) = items.get(idx).cloned() else {
            return;
        };
        if matches!(item, MenuItem::Submenu { .. }) {
            nav.hover_guard = None;
            nav.enter_submenu(&root, level, idx, cx);
            None
        } else if row_state(&item, cx).enabled {
            Some(item)
        } else {
            None
        }
    };
    match item {
        Some(item) => this.menu_activate(item, modifiers, window, cx),
        None => cx.notify(),
    }
}

/// Inputs to [`render_menu_popups`].
pub struct MenuPopupProps<'a> {
    pub root: &'a [MenuItem],
    pub anchor: MenuAnchor,
    pub a11y_name: SharedString,
    pub id_prefix: &'static str,
    pub keymap: &'a Keymap,
    pub i18n: Entity<I18nEntity>,
    pub direction: LayoutDirection,
}

/// Renders an open menu and its open submenus above the whole window through `deferred(anchored())`.
pub fn render_menu_popups<V: MenuPopupHost>(
    props: MenuPopupProps<'_>,
    nav: &mut MenuNav,
    rows_out: &mut Vec<RenderedMenuRow>,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    nav.arm_hover_guard(window);
    let theme = active_theme(cx);
    let painter = RowPainter::new(&theme, props.keymap, props.direction, cx);
    let viewport = window.viewport_size();
    let backdrop = div()
        .id((props.id_prefix, usize::MAX))
        .w(viewport.width)
        .h(viewport.height)
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                backdrop_press(this, ev.position, window, cx)
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                backdrop_press(this, ev.position, window, cx)
            }),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                backdrop_press(this, ev.position, window, cx)
            }),
        )
        .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
            show_menu_help(None, cx);
            this.menu_backdrop_move(ev.position, window, cx);
        }));
    let mut layers = div().child(
        deferred(anchored().position(point(px(0.0), px(0.0))).child(backdrop))
            .with_priority(BACKDROP_PRIORITY),
    );

    let geometry = nav.geometry.clone();
    geometry
        .borrow_mut()
        .popups
        .resize(nav.path.len() + 1, None);
    let mut items = props.root;
    for level in 0..=nav.path.len() {
        let largest = if level == 0 {
            props.anchor.largest_popup(viewport.height)
        } else {
            size(
                px(POPUP_MAX_WIDTH + 2.0 + 2.0 * POPUP_PADDING),
                viewport.height,
            )
        };
        let popup = render_level(
            &props,
            &painter,
            items,
            level,
            size(largest.width.min(viewport.width), largest.height),
            nav,
            rows_out,
            &geometry,
            cx,
        );
        let placed = if level == 0 {
            match props.anchor {
                MenuAnchor::Point(at) => anchored().position(at),
                MenuAnchor::Below(bounds) => anchored().position(bounds.bottom_left()),
                MenuAnchor::BelowRight(bounds) => anchored()
                    .position(bounds.bottom_right())
                    .anchor(Anchor::TopRight),
                MenuAnchor::Above { at, .. } => anchored().position(at).anchor(Anchor::BottomLeft),
            }
        } else {
            let parent_idx = nav.path[level - 1];
            let row = geometry
                .borrow()
                .rows
                .get(&(level - 1, parent_idx))
                .copied()
                .unwrap_or_default();
            let edge_shift = POPUP_PADDING + 1.0 - SUBMENU_OVERLAP;
            let (corner, anchor, dx) = if props.direction.is_rtl() {
                (Anchor::TopLeft, Anchor::TopRight, -edge_shift)
            } else {
                (Anchor::TopRight, Anchor::TopLeft, edge_shift)
            };
            anchored()
                .attach(row, corner)
                .anchor(anchor)
                .offset(point(px(dx), px(-(POPUP_PADDING + 1.0))))
        }
        .snap_to_window()
        .child(popup);
        layers = layers.child(deferred(placed).with_priority(BACKDROP_PRIORITY + 1 + level));
        if let Some(&idx) = nav.path.get(level) {
            match items.get(idx) {
                Some(MenuItem::Submenu {
                    items: children, ..
                }) => items = children,
                _ => break,
            }
        }
    }
    layers.into_any_element()
}

fn backdrop_press<V: MenuPopupHost>(
    this: &mut V,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    if !this.menu_backdrop_press(position, window, cx) {
        this.menu_dismiss(window, cx);
    }
    cx.stop_propagation();
}

struct RowPainter<'a> {
    theme: ResolvedTheme,
    keymap: &'a Keymap,
    direction: LayoutDirection,
    user_keymap: Option<Keymap>,
}

impl<'a> RowPainter<'a> {
    fn new(
        theme: &ResolvedTheme,
        keymap: &'a Keymap,
        direction: LayoutDirection,
        cx: &App,
    ) -> Self {
        Self {
            theme: *theme,
            keymap,
            direction,
            user_keymap: cx
                .try_global::<KeymapHandle>()
                .map(|h| h.0.read(cx).keymap().clone()),
        }
    }

    fn colour(&self, f: impl Fn(&hikari_theme::Roles) -> hikari_theme::Colour) -> Rgba {
        colour_to_rgba(f(&self.theme.roles))
    }

    fn shortcut(&self, command_id: &str) -> Option<SharedString> {
        self.user_keymap
            .as_ref()
            .unwrap_or(self.keymap)
            .display_shortcut_for(command_id, None)
            .map(SharedString::from)
    }
}

fn label(i18n: &I18n, ftl_or_text: &str) -> (SharedString, Option<Range<usize>>) {
    let raw = i18n.get(ftl_or_text);
    let parsed = parse_mnemonic(&raw);
    (
        SharedString::from(parsed.text.to_string()),
        parsed.mnemonic_range,
    )
}

struct RowContent {
    reason: Option<SharedString>,
    label: SharedString,
    is_file_name: bool,
    mnemonic: Option<Range<usize>>,
    keys: Option<SharedString>,
    detail: Option<SharedString>,
    icon: Option<SharedString>,
    strong: bool,
    danger: bool,
    help: Option<SharedString>,
    tooltip: Option<SharedString>,
    description: Option<SharedString>,
}

fn row_content(item: &MenuItem, painter: &RowPainter<'_>, i18n: &I18n) -> Option<RowContent> {
    match item {
        MenuItem::Command {
            command_id,
            label_ftl,
        } => {
            let (label, mnemonic) = label(i18n, label_ftl);
            Some(RowContent {
                reason: None,
                label,
                is_file_name: false,
                mnemonic,
                keys: painter.shortcut(command_id),
                detail: None,
                icon: menu_icon_role(command_id).map(SharedString::from),
                strong: false,
                danger: false,
                description: None,
                help: menu_help_text(command_id, i18n),
                tooltip: None,
            })
        }
        MenuItem::Literal(lit) => {
            let LiteralMenuItem {
                command_id,
                label,
                shortcut,
                detail,
                icon,
                strong,
                danger,
                help,
                tooltip,
                description,
                hides_icon_and_shortcut,
                is_file_name,
                ..
            } = lit.as_ref();
            let shows_command = !hides_icon_and_shortcut && !command_id.is_empty();
            let parsed = parse_mnemonic(label);
            Some(RowContent {
                reason: None,
                label: SharedString::from(parsed.text.to_string()),
                is_file_name: *is_file_name,
                mnemonic: parsed.mnemonic_range,
                keys: shortcut.clone().or_else(|| {
                    shows_command
                        .then(|| painter.shortcut(command_id))
                        .flatten()
                }),
                detail: detail.clone(),
                icon: icon.clone().or_else(|| {
                    shows_command
                        .then(|| menu_icon_role(command_id).map(SharedString::from))
                        .flatten()
                }),
                strong: *strong,
                danger: *danger,
                description: description.clone(),
                help: help.clone().or_else(|| menu_help_text(command_id, i18n)),
                tooltip: tooltip.clone(),
            })
        }
        MenuItem::Submenu {
            label_ftl,
            icon,
            detail,
            ..
        } => {
            let (label, mnemonic) = label(i18n, label_ftl);
            Some(RowContent {
                reason: None,
                label,
                is_file_name: false,
                mnemonic,
                keys: None,
                detail: detail.clone(),
                icon: icon
                    .clone()
                    .or_else(|| menu_icon_role(label_ftl).map(SharedString::from)),
                strong: false,
                danger: false,
                description: None,
                help: menu_help_text(label_ftl, i18n),
                tooltip: None,
            })
        }
        MenuItem::LabelOnly { label_ftl } => {
            let (label, mnemonic) = label(i18n, label_ftl);
            Some(RowContent {
                reason: None,
                label,
                is_file_name: false,
                mnemonic,
                keys: None,
                detail: None,
                icon: menu_icon_role(label_ftl).map(SharedString::from),
                strong: false,
                danger: false,
                description: None,
                help: None,
                tooltip: None,
            })
        }
        MenuItem::Heading { .. } | MenuItem::Separator | MenuItem::View(_) => None,
    }
}

fn menu_row_extras(item: &MenuItem, cx: &App) -> Option<MenuRowExtras> {
    let id = match item {
        MenuItem::Command { command_id, .. } => command_id,
        MenuItem::Literal(row) => &row.command_id,
        _ => return None,
    };
    Some(cx.try_global::<CommandRegistry>()?.menu_row(id, cx))
}

#[allow(clippy::too_many_arguments)]
fn render_level<V: MenuPopupHost>(
    props: &MenuPopupProps<'_>,
    painter: &RowPainter<'_>,
    items: &[MenuItem],
    level: usize,
    largest: Size<Pixels>,
    nav: &MenuNav,
    rows_out: &mut Vec<RenderedMenuRow>,
    geometry: &Rc<RefCell<MenuGeometry>>,
    cx: &mut Context<V>,
) -> AnyElement {
    let colours = ControlColours::from_theme(&painter.theme);
    let a11y_name = if level == 0 {
        props.a11y_name.clone()
    } else {
        level_items(props.root, &nav.path[..level - 1])
            .and_then(|parent| parent.get(nav.path[level - 1]))
            .and_then(|item| row_content(item, painter, props.i18n.read(cx).runtime()))
            .map_or_else(|| props.a11y_name.clone(), |c| c.label)
    };
    let mut popup = div()
        .id((props.id_prefix, level))
        .a11y_menu(a11y_name)
        .when(level == 0 && nav.current_row().is_none(), |menu| {
            menu.aria_overlay_focus()
        })
        .occlude()
        .child(crate::covers_web_views())
        .flex()
        .flex_col()
        .p(px(POPUP_PADDING))
        .min_w(px(POPUP_MIN_WIDTH).min(largest.width))
        .max_w(largest.width)
        .max_h(largest.height)
        .bg(rgba(colours.panel))
        .border_1()
        .border_color(rgba(colours.popup_border()))
        .rounded(px(POPUP_RADIUS))
        .shadow(colours.popup_shadow())
        .text_color(rgba(colours.text))
        .type_role(TypeRole::BODY, cx)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
    let captured = geometry.clone();
    popup = popup.child(
        canvas(
            move |bounds, _, _| {
                if let Some(slot) = captured.borrow_mut().popups.get_mut(level) {
                    *slot = Some(bounds);
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    );

    let mut rows = div()
        .id((props.id_prefix, usize::MAX - 1 - level))
        .flex()
        .flex_col()
        .min_h_0()
        .overflow_y_scroll()
        .when_some(nav.levels.get(level), |rows, level| {
            rows.track_scroll(&level.scroll)
        });

    let any_arrow = items
        .iter()
        .any(|item| matches!(item, MenuItem::Submenu { .. }));
    enum Resolved {
        Separator,
        Heading(SharedString),
        View(AnyView),
        Row(MenuRowState, RowContent),
    }
    let resolved: Vec<(usize, Resolved)> = {
        let i18n = props.i18n.read(cx).runtime();
        let mut out: Vec<(usize, Resolved)> = Vec::new();
        for (idx, item) in items.iter().enumerate() {
            let state = row_state(item, cx);
            if !state.visible {
                continue;
            }
            match item {
                MenuItem::Separator => {
                    if out
                        .last()
                        .is_some_and(|(_, r)| !matches!(r, Resolved::Separator))
                    {
                        out.push((idx, Resolved::Separator));
                    }
                }
                MenuItem::Heading { label_ftl } => {
                    out.push((idx, Resolved::Heading(label(i18n, label_ftl).0)));
                }
                MenuItem::View(view) => out.push((idx, Resolved::View(view.0.clone()))),
                _ => {
                    if let Some(mut content) = row_content(item, painter, i18n) {
                        content.reason = state
                            .reason_ftl
                            .as_deref()
                            .and_then(|id| i18n.try_get(id))
                            .map(|text| SharedString::from(text.into_owned()));
                        if let Some(extras) = menu_row_extras(item, cx) {
                            content.reason = content.reason.or(extras.under);
                            content.detail = content.detail.or(extras.detail);
                            content.help = content.help.or(extras.help);
                        }
                        out.push((idx, Resolved::Row(state, content)));
                    }
                }
            }
        }
        if out
            .last()
            .is_some_and(|(_, r)| matches!(r, Resolved::Separator))
        {
            out.pop();
        }
        out
    };
    for (idx, entry) in resolved {
        match entry {
            Resolved::Separator => {
                rows = rows.child(
                    div()
                        .flex_none()
                        .on_mouse_move(leave_menu_rows)
                        .h(px(SEPARATOR_HEIGHT))
                        .flex()
                        .items_center()
                        .px(px(SEPARATOR_INSET))
                        .child(div().h(px(1.0)).w_full().bg(rgba(colours.separator()))),
                );
            }
            Resolved::Heading(label) => {
                rows = rows.child(
                    div()
                        .flex_none()
                        .on_mouse_move(leave_menu_rows)
                        .px(px(ITEM_PADDING_X))
                        .pt(px(6.0))
                        .pb(px(3.0))
                        .type_role(TypeRole::NOTE_BOLD, cx)
                        .text_color(rgba(colours.muted))
                        .whitespace_nowrap()
                        .child(label),
                );
            }
            Resolved::View(view) => {
                rows = rows.child(
                    div()
                        .flex_none()
                        .w_full()
                        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                            hover_row(this, level, idx, ev.position, cx);
                            show_menu_help(None, cx);
                        }))
                        .child(view),
                );
            }
            Resolved::Row(state, content) => {
                rows = rows.child(render_row(
                    props,
                    painter,
                    &items[idx],
                    &state,
                    content,
                    level,
                    idx,
                    nav,
                    any_arrow,
                    rows_out,
                    geometry,
                    cx,
                ));
            }
        }
    }
    popup.child(rows).into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn render_row<V: MenuPopupHost>(
    props: &MenuPopupProps<'_>,
    painter: &RowPainter<'_>,
    item: &MenuItem,
    state: &MenuRowState,
    content: RowContent,
    level: usize,
    idx: usize,
    nav: &MenuNav,
    any_arrow: bool,
    rows_out: &mut Vec<RenderedMenuRow>,
    geometry: &Rc<RefCell<MenuGeometry>>,
    cx: &mut Context<V>,
) -> AnyElement {
    let rtl = painter.direction.is_rtl();
    let is_submenu = matches!(item, MenuItem::Submenu { .. });
    let lit = state.enabled && nav.highlighted(level) == Some(idx);
    let expanded = is_submenu && nav.path.get(level) == Some(&idx);
    let base_colours = menu_row_colours(&painter.theme, state.enabled);
    let colours = ControlColours::from_theme(&painter.theme);
    let accent = rgba(colours.accent);
    let on_accent = rgba(colours.on_accent);
    let label_colour = if lit {
        on_accent
    } else if content.danger && state.enabled {
        rgba(colours.danger)
    } else {
        base_colours.label
    };
    let keys_colour = if lit {
        if colours.high_contrast {
            on_accent
        } else {
            rgba(with_opacity(colours.on_accent, 0.84))
        }
    } else {
        base_colours.shortcut
    };
    if !is_submenu {
        rows_out.push(RenderedMenuRow {
            label: match state.check {
                MenuCheck::Check(true) | MenuCheck::Radio(true) => {
                    SharedString::from(format!("✓ {}", content.label))
                }
                _ => content.label.clone(),
            },
            enabled: state.enabled,
            colours: MenuRowColours {
                label: base_colours.label,
                shortcut: base_colours.shortcut,
            },
        });
    }

    let row_id = (props.id_prefix, (level + 1) * 100_000 + idx);
    let mut row = div().id(row_id).flex_none();
    row = if is_submenu {
        row.a11y_menu_item(
            content.label.clone(),
            None,
            state.check.state(),
            !state.enabled,
        )
        .aria_expanded(expanded)
    } else {
        let mut a11y = row.a11y_menu_item(
            content.label.clone(),
            content.keys.clone(),
            state.check.state(),
            !state.enabled,
        );
        if matches!(state.check, MenuCheck::Radio(_)) {
            a11y = a11y.role(accesskit::Role::MenuItemRadio);
        }
        a11y
    };
    row = row
        .aria_selected(lit)
        .flex()
        .flex_col()
        .w_full()
        .rounded(px(RADIUS));
    if lit {
        row = row.bg(accent);
        if nav.current_row() == Some((level, idx)) {
            row = row.aria_overlay_focus();
        }
    }

    let text_height = f32::from(UiFont::current(cx).role_line_height(TypeRole::BODY));
    let text_or_icon = if content.icon.is_some() {
        ICON_SIZE.max(text_height)
    } else {
        text_height
    };
    let space = |width: f32| div().flex_none().w(px(width));
    let mut line = div()
        .h(px(text_or_icon))
        .flex()
        .items_center()
        .px(px(ITEM_PADDING_X));
    if rtl {
        line = line.flex_row_reverse();
    }
    line = line
        .child(space(INDICATOR + ITEM_SPACING))
        .child(icon_slot(
            content.icon.as_ref(),
            state.enabled,
            lit,
            painter,
        ))
        .child(space(ITEM_SPACING));
    let mut label = div()
        .whitespace_nowrap()
        .overflow_hidden()
        .text_ellipsis()
        .text_color(label_colour);
    if content.strong {
        label = label.font_weight(FontWeight::BOLD);
    }
    let label = match content.mnemonic.clone() {
        Some(range) => label.child(StyledText::new(content.label.clone()).with_highlights([(
            range,
            HighlightStyle {
                underline: Some(UnderlineStyle {
                    thickness: px(1.0),
                    color: None,
                    wavy: false,
                }),
                ..Default::default()
            },
        )])),
        None if content.is_file_name => label.text_ellipsis_middle().child(content.label.clone()),
        None => label.child(content.label.clone()),
    };
    let column = content
        .keys
        .clone()
        .map(|k| (k, false))
        .or_else(|| content.detail.clone().map(|d| (d, true)));
    line = line.child(label).child(div().flex_1());
    if let Some((column, italic)) = column {
        line = line.child(space(KEYS_GAP));
        let mut keys = div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .map(|k| if rtl { k.text_left() } else { k.text_right() })
            .text_color(keys_colour)
            .child(column);
        if italic {
            keys = keys.italic();
        }
        line = line.child(keys);
        if any_arrow && !is_submenu {
            line = line.child(space(ITEM_SPACING + ARROW_SLOT));
        }
    }
    if any_arrow && is_submenu {
        line = line.child(space(ITEM_SPACING)).child(submenu_arrow(
            rtl,
            if lit { on_accent } else { base_colours.label },
        ));
    }
    let mark = div().absolute().flex().items_center();
    let mark = if matches!(state.check, MenuCheck::Radio(_)) {
        mark.top(px(ITEM_PADDING_Y)).h(px(text_or_icon))
    } else {
        mark.top_0().bottom_0()
    };
    let mark = mark.child(indicator(state, lit, painter));
    row = row.py(px(ITEM_PADDING_Y)).child(line).child(if rtl {
        mark.right(px(ITEM_PADDING_X))
    } else {
        mark.left(px(ITEM_PADDING_X))
    });

    let keeps_popup_width = content.reason.is_some();
    if let Some(under) = content.reason.clone().or(content.description.clone()) {
        let lead = ITEM_PADDING_X + INDICATOR + ICON_SIZE + 2.0 * ITEM_SPACING;
        let trail = if is_submenu {
            ITEM_PADDING_X + ITEM_SPACING + ARROW_SLOT
        } else {
            ITEM_PADDING_X
        };
        let under = div()
            .when(keeps_popup_width, |under| under.w(px(0.0)).min_w_full())
            .type_role(TypeRole::NOTE, cx)
            .text_color(if lit { on_accent } else { rgba(colours.muted) })
            .child(under);
        row = row.child(if rtl {
            under.text_right().pl(px(trail)).pr(px(lead))
        } else {
            under.pl(px(lead)).pr(px(trail))
        });
    }

    let captured = geometry.clone();
    row = row.relative().child(
        canvas(
            move |bounds, _, _| {
                captured.borrow_mut().rows.insert((level, idx), bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full(),
    );

    let help = content.help.clone().unwrap_or_default();
    with_tooltip(row, content.tooltip)
        .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
            hover_row(this, level, idx, ev.position, cx);
            show_menu_help(Some(help.clone()), cx);
        }))
        .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
            click_row(this, level, idx, ev.modifiers(), window, cx);
        }))
        .into_any_element()
}

fn indicator(state: &MenuRowState, lit: bool, painter: &RowPainter<'_>) -> AnyElement {
    let slot = div().flex_none().size(px(INDICATOR));
    let accent = painter.colour(|r| r.accent());
    let on_accent = painter.colour(|r| r.on_accent());
    let disabled = painter.colour(|r| r.disabled());
    match state.check {
        MenuCheck::None => slot.into_any_element(),
        MenuCheck::Check(checked) => {
            let on = checked && state.enabled;
            let border = if !state.enabled {
                disabled
            } else if lit {
                on_accent
            } else if on {
                accent
            } else {
                painter.colour(|r| r.control())
            };
            let mark = if state.enabled { on_accent } else { disabled };
            let mut boxed = slot
                .relative()
                .rounded(px(RADIUS))
                .border_1()
                .border_color(border);
            if on {
                boxed = boxed.bg(accent);
            } else if !lit {
                boxed = boxed.bg(painter.colour(|r| r.field()));
            }
            if checked {
                boxed = boxed.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            paint_check_mark(window, bounds.origin, 1.0, mark);
                        },
                    )
                    .absolute()
                    .top(px(-1.0))
                    .left(px(-1.0))
                    .size(px(INDICATOR)),
                );
            }
            boxed.into_any_element()
        }
        MenuCheck::Radio(checked) => {
            let on = checked && state.enabled;
            let border = if !state.enabled {
                disabled
            } else if lit {
                on_accent
            } else if on {
                accent
            } else {
                painter.colour(|r| r.control())
            };
            let dot = if !state.enabled { disabled } else { on_accent };
            let mut ring = slot
                .rounded_full()
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center();
            if on && !lit {
                ring = ring.bg(accent);
            } else if !lit {
                ring = ring.bg(painter.colour(|r| r.field()));
            }
            if checked {
                ring = ring.child(div().size(px(6.0)).rounded_full().bg(dot));
            }
            ring.into_any_element()
        }
    }
}

fn icon_slot(
    role: Option<&SharedString>,
    enabled: bool,
    lit: bool,
    painter: &RowPainter<'_>,
) -> AnyElement {
    let slot = div().flex_none().size(px(ICON_SIZE));
    let Some(role) = role else {
        return slot.into_any_element();
    };
    let roles = &painter.theme.roles;
    let (fg, accent) = if !enabled {
        (roles.disabled(), roles.disabled())
    } else if lit {
        (roles.on_accent(), roles.on_accent())
    } else {
        (roles.text(), roles.accent())
    };
    let rtl = painter.direction.is_rtl();
    let role = role.clone();
    slot.child(
        canvas(
            |_, _, _| {},
            move |bounds, _, window, cx| {
                let Some(bridge) = IconBridge::try_global(cx) else {
                    return;
                };
                if let Some(image) =
                    bridge.render_image_for_window(&role, px(ICON_SIZE), fg, accent, rtl, window)
                {
                    let _ = window.paint_image(bounds, bounds, Default::default(), image, 0, false);
                }
            },
        )
        .size_full(),
    )
    .into_any_element()
}

fn submenu_arrow(rtl: bool, colour: Rgba) -> AnyElement {
    div()
        .flex_none()
        .opacity(ARROW_OPACITY)
        .w(px(ARROW_SLOT))
        .h_full()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let c = bounds.center();
                    let mut path = PathBuilder::fill();
                    let (tip, back) = if rtl { (-2.0, 2.0) } else { (2.0, -2.0) };
                    path.move_to(c + point(px(back), px(-3.5)));
                    path.line_to(c + point(px(tip), px(0.0)));
                    path.line_to(c + point(px(back), px(3.5)));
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

pub(crate) fn literal_args(item: &MenuItem) -> serde_json::Value {
    match item {
        MenuItem::Literal(lit) => lit.args.clone(),
        _ => serde_json::Value::Null,
    }
}

/// What a click, Enter or Space on a row does, as qt-final's `ShellMenuItem`.
pub(crate) enum RowAction {
    Capture,
    /// Checkable rows keep the menu open (qt-final `keepsMenuOpen: checkable`).
    Run {
        keep_open: bool,
    },
}

const CLOSING_CHECK_COMMANDS: &[&str] = &[
    "GLOBAL_FULL_SCREEN_TYPESETTING",
    "GLOBAL_SHOW_EXPLORER",
    "GLOBAL_SHOW_LOG",
    "GLOBAL_TOGGLE_LOCK_LAYOUT",
    "GLOBAL_VIDEO_ZOOM",
    "VIDEO_FULL_SCREEN",
    "source_control.show",
    "source_control.show_pull_requests",
];

const RADIO_COMMANDS: &[&str] = &[
    "GLOBAL_GRID_TAGS_HIDE",
    "GLOBAL_GRID_TAGS_REPLACE",
    "GLOBAL_GRID_TAGS_SHOW",
    "session.restore.0",
    "session.restore.1",
    "session.restore.2",
];

pub(crate) fn row_action(item: &MenuItem, modifiers: Modifiers, cx: &App) -> RowAction {
    let captures = match item {
        MenuItem::Command { .. } => modifiers.shift,
        MenuItem::Literal(lit) => lit
            .gesture
            .is_some_and(|(_, second)| modifiers.shift || (second && modifiers.control)),
        _ => false,
    };
    if captures {
        return RowAction::Capture;
    }
    let closes = match item {
        MenuItem::Command { command_id, .. } => CLOSING_CHECK_COMMANDS.contains(&&**command_id),
        MenuItem::Literal(lit) => lit.closes_menu,
        _ => false,
    };
    RowAction::Run {
        keep_open: !closes && matches!(row_state(item, cx).check, MenuCheck::Check(_)),
    }
}

/// Opens shortcut capture for the row's command after [`RowAction::Capture`].
pub(crate) fn capture_shortcut(
    item: &MenuItem,
    modifiers: Modifiers,
    window: &mut Window,
    cx: &mut App,
) {
    match item {
        MenuItem::Command { command_id, .. } => {
            open_shortcut_gesture(command_id, window, cx);
        }
        MenuItem::Literal(lit) => {
            if let Some((hotkey_window, _)) = lit.gesture {
                open_button_shortcut_gesture(
                    &lit.command_id,
                    hotkey_window,
                    !modifiers.shift,
                    window,
                    cx,
                );
            }
        }
        _ => {}
    }
}

/// Turns the clicked [`LiteralMenuItem::toggle`](crate::LiteralMenuItem::toggle) row on or off.
pub(crate) fn flip_toggle(items: &mut [MenuItem], clicked: &MenuItem) -> bool {
    items.iter_mut().any(|item| {
        if item == clicked {
            if let MenuItem::Literal(lit) = item
                && lit.toggles
            {
                lit.checked = lit.checked.map(|on| !on);
            }
            return true;
        }
        match item {
            MenuItem::Submenu { items, .. } => flip_toggle(items, clicked),
            _ => false,
        }
    })
}

pub(crate) fn command_id_of(item: &MenuItem) -> Option<&str> {
    match item {
        MenuItem::Command { command_id, .. } => Some(command_id),
        MenuItem::Literal(lit) => Some(&lit.command_id),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_hotkeys::HotkeyMap;

    use super::*;

    #[gpui::test]
    fn a_menu_row_drops_the_shortcut_its_command_lost(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::install_shell_globals(cx);
            let defaults = Keymap::with_defaults();
            let shown = |cx: &App| {
                RowPainter::new(&active_theme(cx), &defaults, LayoutDirection::Ltr, cx)
                    .shortcut("GLOBAL_SAVE_SUBS")
            };
            assert!(shown(cx).is_some());
            let live = cx.global::<KeymapHandle>().0.clone();
            live.update(cx, |keymap, cx| {
                keymap.apply_hotkey_map(HotkeyMap::new(), cx)
            });
            assert_eq!(shown(cx), None);
        });
    }
}
