use std::borrow::Cow;

use gpui::{
    App, Bounds, Context, Entity, EventEmitter, MouseButton, MouseDownEvent, MouseMoveEvent, Point,
    Render, Rgba, SharedString, Size, Subscription, Window, WindowId, accesskit, deferred, div,
    prelude::*, px, relative,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::I18n;
use hikari_theme::{ResolvedTheme, ThemeMetrics};

use crate::adapters::{I18nEntity, LocaleChanged};
use crate::commands::{CommandAvailability, CommandRegistry};
use crate::hotkey_capture::HotkeyCaptureMode;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::keymap::{Keymap, KeymapHandle, open_shortcut_gesture};
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Foreground colours used to paint a single menu row's label and optional shortcut.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MenuRowColours {
    pub label: Rgba,
    pub shortcut: Rgba,
}

/// Snapshot of one rendered menu row's label, enabled state, and foreground colours.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderedMenuRow {
    pub label: SharedString,
    pub enabled: bool,
    pub colours: MenuRowColours,
}

/// Resolves the foreground colours for an enabled or disabled menu row from the active theme.
pub fn menu_row_colours(theme: &ResolvedTheme, enabled: bool) -> MenuRowColours {
    if enabled {
        MenuRowColours {
            label: colour_to_rgba(theme.roles.text()),
            shortcut: colour_to_rgba(theme.roles.muted()),
        }
    } else {
        let disabled = colour_to_rgba(theme.roles.disabled());
        MenuRowColours {
            label: disabled,
            shortcut: disabled,
        }
    }
}

/// Label stripped of `&` mnemonic markers, plus the lowercase Alt-mnemonic key if present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLabel<'a> {
    pub text: Cow<'a, str>,
    pub mnemonic: Option<char>,
}

/// Parses a Fluent menu label with `&` mnemonic markers (`&File`, `Save &as…`, `A && B`).
pub fn parse_mnemonic(raw: &str) -> ParsedLabel<'_> {
    if !raw.contains('&') {
        return ParsedLabel {
            text: Cow::Borrowed(raw),
            mnemonic: None,
        };
    }
    let mut out = String::with_capacity(raw.len());
    let mut mnemonic = None;
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            match chars.next() {
                Some('&') => out.push('&'),
                Some(next) => {
                    if mnemonic.is_none() {
                        mnemonic = next.to_lowercase().next();
                    }
                    out.push(next);
                }
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    ParsedLabel {
        text: Cow::Owned(out),
        mnemonic,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    Command {
        command_id: Cow<'static, str>,
        label_ftl: Cow<'static, str>,
    },
    LabelOnly {
        label_ftl: Cow<'static, str>,
    },
    Submenu {
        id: Cow<'static, str>,
        label_ftl: Cow<'static, str>,
        items: Vec<MenuItem>,
    },
    Separator,
}

impl MenuItem {
    pub fn command(
        command_id: impl Into<Cow<'static, str>>,
        label_ftl: impl Into<Cow<'static, str>>,
    ) -> Self {
        Self::Command {
            command_id: command_id.into(),
            label_ftl: label_ftl.into(),
        }
    }

    pub fn label_only(label_ftl: impl Into<Cow<'static, str>>) -> Self {
        Self::LabelOnly {
            label_ftl: label_ftl.into(),
        }
    }

    pub fn submenu(
        id: impl Into<Cow<'static, str>>,
        label_ftl: impl Into<Cow<'static, str>>,
        items: Vec<MenuItem>,
    ) -> Self {
        Self::Submenu {
            id: id.into(),
            label_ftl: label_ftl.into(),
            items,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TopMenu {
    pub id: Cow<'static, str>,
    pub label_ftl: Cow<'static, str>,
    pub items: Vec<MenuItem>,
}

impl TopMenu {
    pub fn new(
        id: impl Into<Cow<'static, str>>,
        label_ftl: impl Into<Cow<'static, str>>,
        items: Vec<MenuItem>,
    ) -> Self {
        Self {
            id: id.into(),
            label_ftl: label_ftl.into(),
            items,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuBarModel {
    pub menus: Vec<TopMenu>,
}

impl MenuBarModel {
    pub fn new(menus: Vec<TopMenu>) -> Self {
        Self { menus }
    }

    pub fn find_menu(&self, id: &str) -> Option<&TopMenu> {
        self.menus.iter().find(|m| m.id == id)
    }

    pub fn find_menu_mut(&mut self, id: &str) -> Option<&mut TopMenu> {
        self.menus.iter_mut().find(|m| m.id == id)
    }

    /// Collects all Fluent IDs referenced by this menu tree (useful for verifying localization coverage).
    pub fn collect_fluent_ids<'a>(&'a self, out: &mut Vec<&'a str>) {
        for top in &self.menus {
            out.push(top.label_ftl.as_ref());
            collect_item_ids(&top.items, out);
        }
    }

    /// Finds the index of the top-level menu whose localized label matches `mnemonic`.
    pub fn find_by_mnemonic(&self, mnemonic: char, i18n: &I18n) -> Option<usize> {
        let needle = mnemonic.to_lowercase().next()?;
        self.menus.iter().position(|top| {
            let localized = i18n.get(top.label_ftl.as_ref());
            parse_mnemonic(&localized).mnemonic == Some(needle)
        })
    }
}

fn collect_item_ids<'a>(items: &'a [MenuItem], out: &mut Vec<&'a str>) {
    for item in items {
        match item {
            MenuItem::Command { label_ftl, .. } | MenuItem::LabelOnly { label_ftl } => {
                out.push(label_ftl.as_ref());
            }
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                out.push(label_ftl.as_ref());
                collect_item_ids(items, out);
            }
            MenuItem::Separator => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuBarEvent {
    CommandTriggered(String),
    MenuOpened(usize),
    MenuClosed,
}

/// Items other crates append to a top menu, read each time that menu opens; sections sort by key.
#[derive(Debug, Clone, Default)]
pub struct MenuContributions {
    by_menu: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<MenuItem>>>,
}

impl gpui::Global for MenuContributions {}

impl MenuContributions {
    pub fn set(cx: &mut App, menu_id: &str, section: &str, items: Vec<MenuItem>) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.global_mut::<Self>()
            .by_menu
            .entry(menu_id.to_owned())
            .or_default()
            .insert(section.to_owned(), items);
    }

    pub fn items(&self, menu_id: &str) -> Vec<MenuItem> {
        self.by_menu
            .get(menu_id)
            .map(|sections| sections.values().flatten().cloned().collect())
            .unwrap_or_default()
    }
}

pub type MenuOpenHook = std::sync::Arc<dyn Fn(&mut App) + Send + Sync>;

/// Callbacks run when a top menu opens, such as Automation's macro checks.
#[derive(Clone, Default)]
pub struct MenuOpenHooks {
    by_menu: std::collections::BTreeMap<String, Vec<MenuOpenHook>>,
}

impl gpui::Global for MenuOpenHooks {}

impl MenuOpenHooks {
    pub fn add(cx: &mut App, menu_id: &str, hook: impl Fn(&mut App) + Send + Sync + 'static) {
        if !cx.has_global::<Self>() {
            cx.set_global(Self::default());
        }
        cx.global_mut::<Self>()
            .by_menu
            .entry(menu_id.to_owned())
            .or_default()
            .push(std::sync::Arc::new(hook));
    }

    fn of(&self, menu_id: &str) -> Vec<MenuOpenHook> {
        self.by_menu.get(menu_id).cloned().unwrap_or_default()
    }
}

/// In-window GPUI menu bar host wired to [`I18nEntity`], [`CommandRegistry`], [`Keymap`], and [`hikari_theme::HikariTheme`].
pub struct MenuBarHost {
    model: MenuBarModel,
    contributed: Vec<usize>,
    i18n: Entity<I18nEntity>,
    keymap: Keymap,
    open_menu: Option<usize>,
    open_submenu: Option<usize>,
    open_nested: Vec<usize>,
    highlighted_item: Option<usize>,
    cached_i18n_gen: u64,
    cached_top_labels: Vec<SharedString>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
    _i18n_sub: Option<Subscription>,
    last_rendered_rows: Vec<RenderedMenuRow>,
}

impl EventEmitter<MenuBarEvent> for MenuBarHost {}

impl MenuBarHost {
    pub fn new(model: MenuBarModel, i18n: Entity<I18nEntity>, keymap: Keymap) -> Self {
        Self {
            contributed: vec![0; model.menus.len()],
            model,
            i18n,
            keymap,
            open_menu: None,
            open_submenu: None,
            open_nested: Vec::new(),
            highlighted_item: None,
            cached_i18n_gen: 0,
            cached_top_labels: Vec::new(),
            window_id: None,
            occlusion_id: None,
            _i18n_sub: None,
            last_rendered_rows: Vec::new(),
        }
    }

    pub fn cached_top_labels(&self) -> &[SharedString] {
        &self.cached_top_labels
    }

    pub fn last_rendered_rows(&self) -> &[RenderedMenuRow] {
        &self.last_rendered_rows
    }

    pub fn bind_window(&mut self, window_id: WindowId) {
        self.window_id = Some(window_id);
    }

    pub fn model(&self) -> &MenuBarModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut MenuBarModel {
        self.cached_i18n_gen = 0;
        &mut self.model
    }

    pub fn set_keymap(&mut self, keymap: Keymap, cx: &mut Context<Self>) {
        self.keymap = keymap;
        cx.notify();
    }

    pub fn open_menu_index(&self) -> Option<usize> {
        self.open_menu
    }

    pub fn is_open(&self) -> bool {
        self.open_menu.is_some()
    }

    pub fn open_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.model.menus.len() {
            return;
        }
        if let Some(extra) = cx.try_global::<MenuContributions>() {
            self.contributed.resize(self.model.menus.len(), 0);
            let menu = &mut self.model.menus[index];
            let base = menu.items.len().saturating_sub(self.contributed[index]);
            menu.items.truncate(base);
            let added = extra.items(&menu.id);
            self.contributed[index] = added.len();
            menu.items.extend(added);
        }
        let hooks = cx
            .try_global::<MenuOpenHooks>()
            .map(|h| h.of(&self.model.menus[index].id))
            .unwrap_or_default();
        for hook in hooks {
            cx.defer(move |cx| hook(cx));
        }
        self.open_menu = Some(index);
        self.open_submenu = None;
        self.open_nested.clear();
        self.highlighted_item = first_interactive_index(&self.model.menus[index].items);
        let region = OcclusionRegion::Rect(self.dropdown_bounds(index));
        if self.occlusion_id.is_some() {
            update_global_occlusion(self.occlusion_id, region, cx);
        } else {
            self.occlusion_id = acquire_global_occlusion(self.window_id, region, cx);
        }
        cx.emit(MenuBarEvent::MenuOpened(index));
        cx.notify();
    }

    pub fn toggle_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.open_menu == Some(index) {
            self.close(cx);
        } else {
            self.open_menu(index, cx);
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open_menu.is_some() {
            self.open_menu = None;
            self.open_submenu = None;
            self.open_nested.clear();
            self.highlighted_item = None;
            release_global_occlusion(&mut self.occlusion_id, cx);
            cx.emit(MenuBarEvent::MenuClosed);
            cx.notify();
        }
    }

    fn dropdown_bounds(&self, index: usize) -> Bounds<gpui::Pixels> {
        let item_count = self
            .model
            .menus
            .get(index)
            .map_or(1, |m| m.items.len().max(1));
        Bounds {
            origin: Point {
                x: px(ThemeMetrics::SPACING[1] + (index as f32) * 56.0),
                y: px(ThemeMetrics::HEADER_HEIGHT),
            },
            size: Size {
                width: px(220.0),
                height: px(item_count as f32 * ThemeMetrics::CONTROL_HEIGHT + 8.0),
            },
        }
    }

    pub fn activate_mnemonic(&mut self, ch: char, cx: &mut Context<Self>) -> bool {
        let idx = self
            .i18n
            .read(cx)
            .runtime()
            .pipe(|i18n| self.model.find_by_mnemonic(ch, i18n));
        if let Some(index) = idx {
            self.open_menu(index, cx);
            true
        } else {
            false
        }
    }

    pub fn move_menu(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.model.menus.len();
        if len == 0 {
            return;
        }
        let current = self.open_menu.unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(len as isize) as usize;
        self.open_menu(next, cx);
    }

    pub fn move_item(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(menu_idx) = self.open_menu else {
            return;
        };
        let items = &self.model.menus[menu_idx].items;
        let interactive: Vec<usize> = items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| (!matches!(item, MenuItem::Separator)).then_some(i))
            .collect();
        if interactive.is_empty() {
            return;
        }
        let pos = self
            .highlighted_item
            .and_then(|cur| interactive.iter().position(|&i| i == cur))
            .unwrap_or(0) as isize;
        let next = interactive[(pos + delta).rem_euclid(interactive.len() as isize) as usize];
        self.highlighted_item = Some(next);
        self.open_nested.clear();
        self.open_submenu =
            matches!(items.get(next), Some(MenuItem::Submenu { .. })).then_some(next);
        cx.notify();
    }

    pub fn display_shortcut_for_command(&self, command_id: &str, cx: &App) -> Option<String> {
        cx.try_global::<KeymapHandle>()
            .and_then(|h| h.0.read(cx).display_shortcut_for(command_id, None))
            .or_else(|| self.keymap.display_shortcut_for(command_id, None))
    }

    pub fn click_command_item(
        &mut self,
        command_id: String,
        shift_held: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if shift_held {
            self.close(cx);
            let _ = open_shortcut_gesture(
                &command_id,
                None,
                true,
                HotkeyCaptureMode::Compact,
                Some(window),
                cx,
            );
            return;
        }
        self.trigger_command(command_id, window, cx);
    }

    pub fn trigger_command(
        &mut self,
        command_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close(cx);
        cx.emit(MenuBarEvent::CommandTriggered(command_id.clone()));
        let _ = CommandRegistry::dispatch_global(
            &command_id,
            &serde_json::Value::Null,
            Some(window),
            cx,
        );
    }

    fn item_availability(item: &MenuItem, cx: &App) -> (CommandAvailability, bool) {
        match item {
            MenuItem::Command { command_id, .. } => {
                if let Some(reg) = cx.try_global::<CommandRegistry>() {
                    (
                        reg.availability(command_id, cx),
                        reg.is_checked(command_id, cx),
                    )
                } else {
                    (CommandAvailability::Enabled, false)
                }
            }
            MenuItem::LabelOnly { .. } => (CommandAvailability::Disabled(None), false),
            MenuItem::Submenu { .. } | MenuItem::Separator => (CommandAvailability::Enabled, false),
        }
    }
}

impl MenuBarHost {
    fn render_menu_items(
        &mut self,
        items: &[MenuItem],
        depth: usize,
        id_base: usize,
        rendered_rows: &mut Vec<RenderedMenuRow>,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let muted = colour_to_rgba(roles.muted());
        let hover_bg = colour_to_rgba(roles.hover());
        let popup_radius = px(ThemeMetrics::POPUP_RADIUS);
        let dir = self.i18n.read(cx).direction();
        let mut rendered_items = Vec::new();
        for (item_idx, item) in items.iter().enumerate() {
            let (avail, checked) = Self::item_availability(item, cx);
            if !avail.is_visible() {
                continue;
            }
            match item {
                MenuItem::Separator => {
                    rendered_items.push(
                        div()
                            .h(px(1.0))
                            .my(px(ThemeMetrics::SPACING[0]))
                            .mx(px(ThemeMetrics::SPACING[1]))
                            .bg(border)
                            .into_any_element(),
                    );
                }
                MenuItem::Command {
                    command_id,
                    label_ftl,
                } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    let shortcut: Option<SharedString> = self
                        .display_shortcut_for_command(command_id, cx)
                        .map(SharedString::from);
                    let enabled = avail.is_enabled();
                    let note = cx
                        .try_global::<CommandRegistry>()
                        .and_then(|reg| reg.note(command_id, cx));
                    let row_colours = menu_row_colours(&theme, enabled);
                    let highlighted = depth == 0 && self.highlighted_item == Some(item_idx);
                    let cmd_owned = command_id.as_ref().to_owned();
                    let mut row = div()
                        .id(("hikari-menu-item", id_base + item_idx))
                        .a11y_menu_item(
                            label_text.clone(),
                            shortcut.clone(),
                            checked.then_some(true),
                            !enabled,
                        )
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .justify_between()
                        .min_h(px(ThemeMetrics::CONTROL_HEIGHT))
                        .px(px(ThemeMetrics::SPACING[2]))
                        .gap(px(ThemeMetrics::SPACING[3]))
                        .text_align_for(dir)
                        .text_color(row_colours.label);
                    if highlighted && enabled {
                        row = row.bg(hover_bg);
                    }
                    row = row.on_mouse_move(cx.listener(
                        move |this, _: &MouseMoveEvent, _window, cx| {
                            if this.set_open_submenu_at(depth, None) {
                                cx.notify();
                            }
                        },
                    ));
                    if enabled {
                        row = row
                            .cursor_pointer()
                            .hover(move |s| s.bg(hover_bg))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                                    this.click_command_item(
                                        cmd_owned.clone(),
                                        event.modifiers.shift,
                                        window,
                                        cx,
                                    );
                                }),
                            );
                    }
                    let display_label = if checked {
                        SharedString::from(format!("✓ {label_text}"))
                    } else {
                        label_text
                    };
                    if depth == 0 {
                        rendered_rows.push(RenderedMenuRow {
                            label: display_label.clone(),
                            enabled,
                            colours: row_colours,
                        });
                    }
                    row = match note {
                        Some(note) => row.py(px(ThemeMetrics::SPACING[0])).child(
                            div().flex().flex_col().child(display_label).child(
                                div().text_sm().text_color(row_colours.shortcut).child(note),
                            ),
                        ),
                        None => row.child(display_label),
                    };
                    if let Some(sc) = shortcut {
                        row = row.child(div().text_color(row_colours.shortcut).child(sc));
                    }
                    rendered_items.push(row.into_any_element());
                }
                MenuItem::LabelOnly { label_ftl } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    let row_colours = menu_row_colours(&theme, false);
                    if depth == 0 {
                        rendered_rows.push(RenderedMenuRow {
                            label: label_text.clone(),
                            enabled: false,
                            colours: row_colours,
                        });
                    }
                    rendered_items.push(
                        div()
                            .id(("hikari-menu-label", id_base + item_idx))
                            .a11y_menu_item(label_text.clone(), None, None, true)
                            .flex()
                            .flex_row_for(dir)
                            .items_center()
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .px(px(ThemeMetrics::SPACING[2]))
                            .text_align_for(dir)
                            .text_color(row_colours.label)
                            .child(label_text)
                            .into_any_element(),
                    );
                }
                MenuItem::Submenu {
                    label_ftl,
                    items: children,
                    ..
                } => {
                    let label_text: SharedString = {
                        let i18n = self.i18n.read(cx).runtime();
                        let raw = i18n.get(label_ftl.as_ref());
                        SharedString::from(parse_mnemonic(&raw).text.into_owned())
                    };
                    let highlighted = self.open_submenu_at(depth) == Some(item_idx);
                    let mut row = div()
                        .id(("hikari-menu-sub", id_base + item_idx))
                        .role(accesskit::Role::MenuItem)
                        .aria_label(label_text.clone())
                        .aria_expanded(highlighted)
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .justify_between()
                        .h(px(ThemeMetrics::CONTROL_HEIGHT))
                        .px(px(ThemeMetrics::SPACING[2]))
                        .gap(px(ThemeMetrics::SPACING[3]))
                        .text_align_for(dir)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _window, cx| {
                            if this.set_open_submenu_at(depth, Some(item_idx)) {
                                if depth == 0 {
                                    this.highlighted_item = Some(item_idx);
                                }
                                cx.notify();
                            }
                        }))
                        .child(label_text)
                        .child(div().text_color(muted).child(dir.chevron_forward()));
                    if highlighted {
                        let flyout_items = self.render_menu_items(
                            children,
                            depth + 1,
                            (id_base + item_idx + 1) * 256,
                            rendered_rows,
                            cx,
                        );
                        let flyout_empty = flyout_items.is_empty();
                        let flyout = div()
                            .absolute()
                            .top(px(-ThemeMetrics::SPACING[0] - 1.0))
                            .min_w(px(220.0))
                            .py(px(ThemeMetrics::SPACING[0]))
                            .bg(raised)
                            .border_1()
                            .border_color(border)
                            .rounded(popup_radius)
                            .flex()
                            .flex_col()
                            .children(flyout_items);
                        let flyout = if dir.is_rtl() {
                            flyout.right(relative(1.0))
                        } else {
                            flyout.left(relative(1.0))
                        };
                        row = row.relative().bg(hover_bg);
                        if !flyout_empty {
                            row = row.child(flyout);
                        }
                    }
                    rendered_items.push(row.into_any_element());
                }
            }
        }
        rendered_items
    }

    fn open_submenu_at(&self, depth: usize) -> Option<usize> {
        match depth {
            0 => self.open_submenu,
            _ => self.open_nested.get(depth - 1).copied(),
        }
    }

    fn set_open_submenu_at(&mut self, depth: usize, item: Option<usize>) -> bool {
        if self.open_submenu_at(depth) == item {
            return false;
        }
        if depth == 0 {
            self.open_submenu = item;
            self.open_nested.clear();
        } else {
            self.open_nested.truncate(depth - 1);
            self.open_nested.extend(item);
        }
        true
    }
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}

impl<T> Pipe for T {}

fn first_interactive_index(items: &[MenuItem]) -> Option<usize> {
    items
        .iter()
        .position(|item| !matches!(item, MenuItem::Separator))
}

impl Render for MenuBarHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        if let Some(open_idx) = self.open_menu
            && self.occlusion_id.is_none()
        {
            self.occlusion_id = acquire_global_occlusion(
                Some(win_id),
                OcclusionRegion::Rect(self.dropdown_bounds(open_idx)),
                cx,
            );
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let hover_bg = colour_to_rgba(roles.hover());
        let select_bg = colour_to_rgba(roles.select());
        let radius = px(ThemeMetrics::RADIUS);
        let popup_radius = px(ThemeMetrics::POPUP_RADIUS);

        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        let dir = self.i18n.read(cx).direction();
        let i18n_gen = self.i18n.read(cx).generation();
        if self.cached_i18n_gen != i18n_gen
            || self.cached_top_labels.len() != self.model.menus.len()
        {
            let i18n = self.i18n.read(cx).runtime();
            self.cached_top_labels.clear();
            self.cached_top_labels
                .extend(self.model.menus.iter().map(|m| {
                    let raw = i18n.get(m.label_ftl.as_ref());
                    SharedString::from(parse_mnemonic(&raw).text.into_owned())
                }));
            self.cached_i18n_gen = i18n_gen;
        }

        let menu_bar_name =
            SharedString::from(self.i18n.read(cx).get("main-window-menu-bar").into_owned());
        let mut bar = div()
            .id("hikari-menu-bar")
            .a11y_menu_bar(menu_bar_name)
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .h(px(ThemeMetrics::HEADER_HEIGHT))
            .w_full()
            .px(px(ThemeMetrics::SPACING[1]))
            .gap(px(ThemeMetrics::SPACING[0]))
            .bg(bg)
            .border_b_1()
            .border_color(border)
            .text_color(text);

        for (idx, label) in self.cached_top_labels.iter().cloned().enumerate() {
            let is_open = self.open_menu == Some(idx);
            let mut btn = div()
                .id(("hikari-top-menu", idx))
                .role(accesskit::Role::MenuItem)
                .aria_label(label.clone())
                .aria_expanded(is_open)
                .flex()
                .items_center()
                .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                .px(px(ThemeMetrics::SPACING[1]))
                .rounded(radius)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.toggle_menu(idx, cx);
                    }),
                )
                .on_mouse_move(cx.listener(move |this, _: &MouseMoveEvent, _window, cx| {
                    if this.open_menu.is_some() && this.open_menu != Some(idx) {
                        this.open_menu(idx, cx);
                    }
                }))
                .child(label);
            if is_open {
                btn = btn.bg(select_bg);
            } else {
                btn = btn.hover(move |s| s.bg(hover_bg));
            }
            bar = bar.child(btn);
        }

        let mut rendered_rows = Vec::new();
        if let Some(open_idx) = self.open_menu
            && let Some(top_menu) = self.model.menus.get(open_idx)
        {
            let top_label = self
                .cached_top_labels
                .get(open_idx)
                .cloned()
                .unwrap_or_else(|| SharedString::from(top_menu.id.as_ref()));
            let popup_offset = px(ThemeMetrics::SPACING[1] + (open_idx as f32) * 56.0);
            let mut popup = div()
                .id(("hikari-menu-popup", open_idx))
                .a11y_menu(top_label)
                .absolute()
                .top(px(ThemeMetrics::HEADER_HEIGHT))
                .min_w(px(220.0))
                .py(px(ThemeMetrics::SPACING[0]))
                .bg(raised)
                .border_1()
                .border_color(border)
                .rounded(popup_radius)
                .flex()
                .flex_col();
            popup = if dir.is_rtl() {
                popup.right(popup_offset)
            } else {
                popup.left(popup_offset)
            };

            let items = top_menu.items.clone();
            let rendered_items =
                self.render_menu_items(&items, 0, open_idx * 256, &mut rendered_rows, cx);
            popup = popup.children(rendered_items);
            bar = bar.child(deferred(popup).with_priority(1));
        }

        self.last_rendered_rows = rendered_rows;
        bar
    }
}
