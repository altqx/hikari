use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui::{
    AnyView, App, Bounds, Context, Entity, EventEmitter, HighlightStyle, Keystroke, Modifiers,
    MouseButton, MouseDownEvent, Pixels, Point, Render, Rgba, ScrollEvent, SharedString, Size,
    StyledText, Subscription, TextRun, UnderlineStyle, Window, WindowId, accesskit, canvas, div,
    prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::I18n;
use hikari_theme::{Colour, ResolvedTheme, ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};
use unicode_segmentation::UnicodeSegmentation as _;

use crate::adapters::{I18nEntity, LocaleChanged};
use crate::command_needs::Need;
use crate::commands::{CommandRegistry, CommandVia, note_command_use};
use crate::controls::{HkTooltip as _, icon_element};
use crate::dynamic_menu::fill_open_submenus;
use crate::i18n_layout::LocaleDirectionExt as _;
use crate::keymap::{HotkeyWindow, Keymap, KeymapHandle, open_shortcut_gesture};
use crate::menu_help::clear_menu_help;
use crate::menu_hosts::register_menu_bar;
use crate::menu_popup::{
    MENU_ROW_HEIGHT, MenuAnchor, MenuKeyOutcome, MenuNav, MenuPopupHost, MenuPopupProps, RowAction,
    capture_shortcut, command_id_of, literal_args, render_menu_popups, row_action,
};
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

/// A menu row's label and shortcut colours while it isn't highlighted.
pub fn menu_row_colours(theme: &ResolvedTheme, enabled: bool) -> MenuRowColours {
    let roles = &theme.roles;
    let (label, shortcut) = if enabled {
        (roles.text(), roles.muted())
    } else {
        (roles.disabled(), roles.disabled())
    };
    MenuRowColours {
        label: colour_to_rgba(label),
        shortcut: colour_to_rgba(shortcut),
    }
}

/// Label stripped of `&` mnemonic markers, plus the lowercase Alt-mnemonic key if present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLabel<'a> {
    pub text: Cow<'a, str>,
    pub mnemonic: Option<char>,
    /// Byte range of the underlined grapheme cluster inside `text`.
    pub mnemonic_range: Option<std::ops::Range<usize>>,
}

/// Parses a Fluent menu label with `&` mnemonic markers (`&File`, `Save &as…`, `A && B`).
pub fn parse_mnemonic(raw: &str) -> ParsedLabel<'_> {
    if !raw.contains('&') {
        return ParsedLabel {
            text: Cow::Borrowed(raw),
            mnemonic: None,
            mnemonic_range: None,
        };
    }
    let mut out = String::with_capacity(raw.len());
    let mut mnemonic = None;
    let mut mnemonic_start = None;
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '&' {
            match chars.next() {
                Some('&') => out.push('&'),
                Some(next) => {
                    if mnemonic.is_none() {
                        mnemonic = next.to_lowercase().next();
                        mnemonic_start = Some(out.len());
                    }
                    out.push(next);
                }
                None => {}
            }
        } else {
            out.push(ch);
        }
    }
    let mnemonic_range = mnemonic_start.and_then(|start| {
        out.grapheme_indices(true)
            .find(|&(idx, cluster)| idx <= start && start < idx + cluster.len())
            .map(|(idx, cluster)| idx..idx + cluster.len())
    });
    ParsedLabel {
        text: Cow::Owned(out),
        mnemonic,
        mnemonic_range,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuItem {
    Command {
        command_id: Cow<'static, str>,
        label_ftl: Cow<'static, str>,
    },
    /// A row with an already-localised label that dispatches `command_id` with JSON args.
    Literal(Box<LiteralMenuItem>),
    LabelOnly {
        label_ftl: Cow<'static, str>,
    },
    Heading {
        label_ftl: Cow<'static, str>,
    },
    /// `icon` overrides the label's icon role; `enabled: Some(false)` or an unmet `needs` greys the
    /// row and keeps it shut; `checked` draws a check like a checkable row. A submenu with no rows is
    /// always disabled.
    Submenu {
        id: Cow<'static, str>,
        label_ftl: Cow<'static, str>,
        items: Vec<MenuItem>,
        icon: Option<SharedString>,
        enabled: Option<bool>,
        needs: &'static [Need],
        checked: Option<bool>,
        detail: Option<SharedString>,
    },
    Separator,
    /// A row drawn by the caller's view (a slider, a note); never highlighted or activated, and
    /// it keeps the menu open. The view re-renders on its own while the menu is open.
    View(MenuView),
}

/// The view behind a [`MenuItem::View`] row; rows compare by entity.
#[derive(Clone)]
pub struct MenuView(pub AnyView);

impl std::fmt::Debug for MenuView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("MenuView")
            .field(&self.0.entity_id())
            .finish()
    }
}

impl PartialEq for MenuView {
    fn eq(&self, other: &Self) -> bool {
        self.0.entity_id() == other.0.entity_id()
    }
}

impl Eq for MenuView {}

impl MenuItem {
    pub fn view(view: impl Into<AnyView>) -> Self {
        Self::View(MenuView(view.into()))
    }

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

    pub fn heading(label_ftl: impl Into<Cow<'static, str>>) -> Self {
        Self::Heading {
            label_ftl: label_ftl.into(),
        }
    }

    pub fn literal(
        command_id: impl Into<Cow<'static, str>>,
        label: impl Into<SharedString>,
    ) -> LiteralMenuItem {
        LiteralMenuItem::new(command_id, label)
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
            icon: None,
            enabled: None,
            needs: &[],
            checked: None,
            detail: None,
        }
    }

    /// Sets a submenu row's right-hand detail text (qt-final `detailText`); other rows are returned unchanged.
    pub fn submenu_detail(mut self, text: impl Into<SharedString>) -> Self {
        if let Self::Submenu { detail, .. } = &mut self {
            *detail = Some(text.into());
        }
        self
    }

    /// Sets a submenu row's icon role; other rows are returned unchanged.
    pub fn submenu_icon(mut self, role: impl Into<SharedString>) -> Self {
        if let Self::Submenu { icon, .. } = &mut self {
            *icon = Some(role.into());
        }
        self
    }

    /// Sets whether a submenu row can open; other rows are returned unchanged.
    pub fn submenu_enabled(mut self, on: bool) -> Self {
        if let Self::Submenu { enabled, .. } = &mut self {
            *enabled = Some(on);
        }
        self
    }

    /// Sets what a submenu row needs before it can open; other rows are returned unchanged.
    pub fn submenu_needs(mut self, on: &'static [Need]) -> Self {
        if let Self::Submenu { needs, .. } = &mut self {
            *needs = on;
        }
        self
    }

    /// Shows a submenu row as a checkable row in state `on`; other rows are returned unchanged.
    pub fn submenu_checked(mut self, on: bool) -> Self {
        if let Self::Submenu { checked, .. } = &mut self {
            *checked = Some(on);
        }
        self
    }
}

/// A context-menu row with a literal label. `enabled` / `checked` override the command registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiteralMenuItem {
    pub command_id: Cow<'static, str>,
    pub label: SharedString,
    pub args: serde_json::Value,
    pub shortcut: Option<SharedString>,
    pub detail: Option<SharedString>,
    pub icon: Option<SharedString>,
    pub enabled: Option<bool>,
    pub checked: Option<bool>,
    pub radio: bool,
    pub strong: bool,
    pub danger: bool,
    pub help: Option<SharedString>,
    pub tooltip: Option<SharedString>,
    pub description: Option<SharedString>,
    /// Shift+click captures a shortcut in this hotkey window; `true` adds Ctrl+click for the second hotkey.
    pub gesture: Option<(HotkeyWindow, bool)>,
    pub closes_menu: bool,
    pub toggles: bool,
    pub hides_icon_and_shortcut: bool,
    pub is_file_name: bool,
}

impl LiteralMenuItem {
    pub fn new(command_id: impl Into<Cow<'static, str>>, label: impl Into<SharedString>) -> Self {
        Self {
            command_id: command_id.into(),
            label: label.into(),
            args: serde_json::Value::Null,
            shortcut: None,
            detail: None,
            icon: None,
            enabled: None,
            checked: None,
            radio: false,
            strong: false,
            danger: false,
            help: None,
            tooltip: None,
            description: None,
            gesture: None,
            closes_menu: false,
            toggles: false,
            hides_icon_and_shortcut: false,
            is_file_name: false,
        }
    }

    /// A label too long for the menu is shortened in the middle, so its extension stays readable.
    pub fn file_name(mut self) -> Self {
        self.is_file_name = true;
        self
    }

    pub fn without_icon_and_shortcut(mut self) -> Self {
        self.hides_icon_and_shortcut = true;
        self
    }

    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tooltip = Some(tip.into());
        self
    }

    pub fn args(mut self, args: serde_json::Value) -> Self {
        self.args = args;
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        let shortcut = shortcut.into();
        self.shortcut = (!shortcut.is_empty()).then_some(shortcut);
        self
    }

    pub fn detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn icon(mut self, role: impl Into<SharedString>) -> Self {
        self.icon = Some(role.into());
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = Some(enabled);
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    /// A check row whose own click turns it on or off while the context menu stays open.
    pub fn toggle(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self.toggles = true;
        self
    }

    pub fn radio(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self.radio = true;
        self
    }

    pub fn strong(mut self) -> Self {
        self.strong = true;
        self
    }

    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }

    /// Small text that wraps under the label.
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    /// Shift+click opens shortcut capture for the command in `window`, and Ctrl+click the
    /// command's second hotkey when `has_second`, as qt-final's mapped buttons do.
    pub fn gesture(mut self, window: HotkeyWindow, has_second: bool) -> Self {
        self.gesture = Some((window, has_second));
        self
    }

    /// Closes the menu although the row is checkable; checkable rows keep it open otherwise.
    pub fn closes_menu(mut self) -> Self {
        self.closes_menu = true;
        self
    }
}

impl From<LiteralMenuItem> for MenuItem {
    fn from(item: LiteralMenuItem) -> Self {
        Self::Literal(Box::new(item))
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
            MenuItem::Command { label_ftl, .. }
            | MenuItem::LabelOnly { label_ftl }
            | MenuItem::Heading { label_ftl } => {
                out.push(label_ftl.as_ref());
            }
            MenuItem::Literal(_) => {}
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                out.push(label_ftl.as_ref());
                collect_item_ids(items, out);
            }
            MenuItem::Separator | MenuItem::View(_) => {}
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuBarEvent {
    CommandTriggered(String),
    MenuOpened(usize),
    MenuClosed,
    /// Down, Up, Enter or Space on trailing keyboard stop `k` (see [`MenuBarHost::set_trailing_stops`]);
    /// the bar has already left keyboard mode.
    TrailingStopActivated(usize),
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

    /// The rows other crates append to `menu_id`, for a menu built when it opens.
    pub fn rows(menu_id: &str, cx: &App) -> Vec<MenuItem> {
        cx.try_global::<Self>()
            .map(|contributions| contributions.items(menu_id))
            .unwrap_or_default()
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

const TITLE_HEIGHT: f32 = 26.0;
const TITLE_PADDING_X: f32 = 9.0;
const TITLE_GAP: f32 = 2.0;
const MORE_WIDTH: f32 = 24.0;
const MORE_ICON_SIZE: f32 = 14.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MenuBarPalette {
    hover: Colour,
    open: Colour,
    open_border: Option<Colour>,
    focus: Colour,
    text: Colour,
}

impl MenuBarPalette {
    fn from_theme(theme: ResolvedTheme) -> Self {
        let roles = theme.roles;
        let high_contrast = theme.theme_type.is_high_contrast();
        Self {
            hover: roles.hover(),
            open: roles.pressed(),
            open_border: high_contrast.then(|| roles.line()),
            focus: roles.focus(),
            text: roles.text(),
        }
    }
}

/// How many leading titles stay in the bar. The More button needs room only once a title folds.
fn unfolded_titles(titles: &[f32], more: f32, gap: f32, room: f32) -> usize {
    let all_gaps = gap * titles.len().saturating_sub(1) as f32;
    if titles.iter().sum::<f32>() + all_gaps <= room {
        return titles.len();
    }
    titles
        .iter()
        .scan(more, |used, title| {
            *used += title + gap;
            Some(*used)
        })
        .take_while(|used| *used <= room)
        .count()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyboardStop {
    Title(usize),
    More,
    Trailing(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OpenMenu {
    /// `at_more`: opened at the More button on its own, so Left, Right and Up don't leave it.
    Title {
        index: usize,
        at_more: bool,
    },
    More(Vec<MenuItem>),
}

/// In-window GPUI menu bar host wired to [`I18nEntity`], [`CommandRegistry`], [`Keymap`], and [`hikari_theme::HikariTheme`].
pub struct MenuBarHost {
    model: MenuBarModel,
    contributed: Vec<usize>,
    i18n: Entity<I18nEntity>,
    keymap: Keymap,
    open: Option<OpenMenu>,
    nav: MenuNav,
    keyboard_stop: Option<KeyboardStop>,
    room: Option<Pixels>,
    unfolded: usize,
    trailing_stops: usize,
    show_mnemonics: bool,
    alt_used_with_mouse: bool,
    cached_i18n_gen: u64,
    cached_top_labels: Vec<SharedString>,
    cached_top_mnemonics: Vec<Option<std::ops::Range<usize>>>,
    title_bounds: Rc<RefCell<Vec<Option<Bounds<Pixels>>>>>,
    more_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
    _i18n_sub: Option<Subscription>,
    _activation_sub: Option<Subscription>,
    last_rendered_rows: Vec<RenderedMenuRow>,
}

impl EventEmitter<MenuBarEvent> for MenuBarHost {}

impl MenuBarHost {
    pub fn new(model: MenuBarModel, i18n: Entity<I18nEntity>, keymap: Keymap) -> Self {
        let unfolded = model.menus.len();
        Self {
            contributed: vec![0; model.menus.len()],
            model,
            i18n,
            keymap,
            open: None,
            nav: MenuNav::default(),
            keyboard_stop: None,
            room: None,
            unfolded,
            trailing_stops: 0,
            show_mnemonics: false,
            alt_used_with_mouse: false,
            cached_i18n_gen: 0,
            cached_top_labels: Vec::new(),
            cached_top_mnemonics: Vec::new(),
            title_bounds: Rc::default(),
            more_bounds: Rc::default(),
            window_id: None,
            occlusion_id: None,
            _i18n_sub: None,
            _activation_sub: None,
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
        match self.open {
            Some(OpenMenu::Title { index, .. }) => Some(index),
            _ => None,
        }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// `true` while the More button's list of folded menus is open.
    pub fn is_more_open(&self) -> bool {
        matches!(self.open, Some(OpenMenu::More(_)))
    }

    /// `true` while F10 or an Alt tap has put the bar in keyboard mode (a title is focused).
    pub fn is_keyboard_active(&self) -> bool {
        self.keyboard_stop.is_some()
    }

    pub fn nav(&self) -> &MenuNav {
        &self.nav
    }

    pub fn open_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        self.open_title(index, false, cx);
    }

    fn open_title(&mut self, index: usize, at_more: bool, cx: &mut Context<Self>) {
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
        let rows = self.model.menus[index].items.len();
        if self.keyboard_stop.is_some() {
            self.keyboard_stop = Some(KeyboardStop::Title(index));
        }
        self.show_popup(
            OpenMenu::Title { index, at_more },
            self.title_anchor(index),
            rows,
            cx,
        );
        cx.emit(MenuBarEvent::MenuOpened(index));
    }

    fn open_more(&mut self, cx: &mut Context<Self>) {
        self.dismiss(cx);
        let i18n = self.i18n.read(cx).runtime();
        let rows: Vec<MenuItem> = self
            .model
            .menus
            .iter()
            .enumerate()
            .skip(self.unfolded)
            .map(|(index, menu)| {
                MenuItem::literal("", i18n.get(menu.label_ftl.as_ref()).into_owned())
                    .args(index.into())
                    .enabled(true)
                    .into()
            })
            .collect();
        let count = rows.len();
        self.show_popup(OpenMenu::More(rows), self.more_bounds.get(), count, cx);
    }

    fn open_folded(&mut self, index: usize, cx: &mut Context<Self>) {
        self.dismiss(cx);
        self.open_title(index, true, cx);
    }

    fn show_popup(
        &mut self,
        menu: OpenMenu,
        anchor: Option<Bounds<Pixels>>,
        rows: usize,
        cx: &mut Context<Self>,
    ) {
        let switching = self.open.replace(menu).is_some();
        self.nav = MenuNav::opened();
        if switching {
            clear_menu_help(cx);
            self.nav.skip_hover_guard();
        }
        let region = OcclusionRegion::Rect(estimated_dropdown_bounds(anchor, rows));
        if self.occlusion_id.is_some() {
            update_global_occlusion(self.occlusion_id, region, cx);
        } else {
            self.occlusion_id = acquire_global_occlusion(self.window_id, region, cx);
        }
        cx.notify();
    }

    fn open_menu_from_keyboard(&mut self, index: usize, cx: &mut Context<Self>) {
        self.keyboard_stop = Some(KeyboardStop::Title(index));
        self.open_menu(index, cx);
    }

    pub fn toggle_menu(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.open_menu_index() == Some(index) {
            self.close(cx);
        } else {
            self.open_menu(index, cx);
        }
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        if self.open.take().is_some() {
            self.nav = MenuNav::default();
            release_global_occlusion(&mut self.occlusion_id, cx);
            clear_menu_help(cx);
            cx.emit(MenuBarEvent::MenuClosed);
            cx.notify();
        }
    }

    /// Closes any open menu and leaves keyboard mode.
    pub fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.keyboard_stop = None;
        self.show_mnemonics = false;
        self.close(cx);
        cx.notify();
    }

    fn leave_keyboard_mode(&mut self, cx: &mut Context<Self>) {
        if self.keyboard_stop.is_some() && self.open.is_none() {
            self.dismiss(cx);
        }
    }

    /// F10 / Alt tap: focus the first title (or leave keyboard mode when already there).
    pub fn toggle_keyboard_focus(&mut self, cx: &mut Context<Self>) {
        if self.keyboard_stop.is_some() || self.open.is_some() {
            self.dismiss(cx);
        } else if let Some(first) = self.keyboard_stops().first() {
            self.keyboard_stop = Some(*first);
            self.show_mnemonics = true;
            cx.notify();
        }
    }

    pub(crate) fn alt_tapped(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.alt_used_with_mouse) {
            self.toggle_keyboard_focus(cx);
        }
    }

    pub(crate) fn alt_changed(&mut self, only_alt: bool, cx: &mut Context<Self>) {
        self.alt_used_with_mouse &= !only_alt;
        self.set_show_mnemonics(only_alt, cx);
    }

    pub fn set_show_mnemonics(&mut self, show: bool, cx: &mut Context<Self>) {
        let show = show || self.keyboard_stop.is_some();
        if self.show_mnemonics != show {
            self.show_mnemonics = show;
            cx.notify();
        }
    }

    fn title_anchor(&self, index: usize) -> Option<Bounds<Pixels>> {
        if index < self.unfolded {
            self.title_bounds.borrow().get(index).copied().flatten()
        } else {
            self.more_bounds.get()
        }
    }

    pub fn activate_mnemonic(&mut self, ch: char, cx: &mut Context<Self>) -> bool {
        let idx = self
            .i18n
            .read(cx)
            .runtime()
            .pipe(|i18n| self.model.find_by_mnemonic(ch, i18n));
        let Some(index) = idx else {
            return false;
        };
        if index < self.unfolded {
            self.open_menu_from_keyboard(index, cx);
        } else {
            self.open_folded(index, cx);
        }
        true
    }

    /// Sets how many keyboard stops follow the menu titles in keyboard mode (title-row buttons
    /// drawn by the host). Arrow keys, Home and End walk over them; activating one emits
    /// [`MenuBarEvent::TrailingStopActivated`].
    pub fn set_trailing_stops(&mut self, count: usize, cx: &mut Context<Self>) {
        if self.trailing_stops == count {
            return;
        }
        self.trailing_stops = count;
        if matches!(self.keyboard_stop, Some(KeyboardStop::Trailing(stop)) if stop >= count) {
            self.keyboard_stop = self.keyboard_stops().last().copied();
        }
        cx.notify();
    }

    /// Sets the room for the titles and the More button; the last menus that don't fit fold into
    /// More. With `None`, the default, every title shows.
    pub fn set_room(&mut self, room: Option<Pixels>, cx: &mut Context<Self>) {
        if self.room != room {
            self.room = room;
            cx.notify();
        }
    }

    /// The trailing stop that has keyboard focus, counted from 0 after the menu titles.
    pub fn keyboard_trailing_stop(&self) -> Option<usize> {
        match self.keyboard_stop {
            Some(KeyboardStop::Trailing(stop)) if self.open.is_none() => Some(stop),
            _ => None,
        }
    }

    fn keyboard_stops(&self) -> Vec<KeyboardStop> {
        (0..self.unfolded)
            .map(KeyboardStop::Title)
            .chain((self.unfolded < self.model.menus.len()).then_some(KeyboardStop::More))
            .chain((0..self.trailing_stops).map(KeyboardStop::Trailing))
            .collect()
    }

    pub fn move_menu(&mut self, delta: isize, cx: &mut Context<Self>) {
        let step = |at: usize, len: usize| (at as isize + delta).rem_euclid(len as isize) as usize;
        match self.open {
            Some(OpenMenu::Title {
                index,
                at_more: false,
            }) => self.open_menu_from_keyboard(step(index, self.model.menus.len()), cx),
            Some(_) => {}
            None => {
                let stops = self.keyboard_stops();
                if stops.is_empty() {
                    return;
                }
                let at = stops
                    .iter()
                    .position(|stop| Some(*stop) == self.keyboard_stop)
                    .unwrap_or(0);
                self.keyboard_stop = Some(stops[step(at, stops.len())]);
                cx.notify();
            }
        }
    }

    /// Routes a key press while the bar is in keyboard mode or a menu is open. Returns `true` when consumed.
    pub fn handle_key(
        &mut self,
        keystroke: &Keystroke,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let rtl = self.i18n.read(cx).direction().is_rtl();
        if let Some(open) = &self.open {
            let stays_open = !matches!(open, OpenMenu::Title { at_more: false, .. });
            let Some(items) = self.open_items().map(<[MenuItem]>::to_vec) else {
                return false;
            };
            let outcome =
                self.nav
                    .handle_key(&items, keystroke, self.i18n.read(cx).runtime(), rtl, cx);
            match outcome {
                MenuKeyOutcome::Handled => cx.notify(),
                MenuKeyOutcome::Activate(item) => {
                    self.activate_item(item, Modifiers::default(), window, cx)
                }
                MenuKeyOutcome::PastFirstRow if stays_open => {}
                MenuKeyOutcome::Dismiss | MenuKeyOutcome::PastFirstRow => self.dismiss(cx),
                MenuKeyOutcome::NextMenu => self.move_menu(1, cx),
                MenuKeyOutcome::PreviousMenu => self.move_menu(-1, cx),
                MenuKeyOutcome::Unhandled => return false,
            }
            return true;
        }
        let Some(stop) = self.keyboard_stop else {
            return false;
        };
        let m = keystroke.modifiers;
        if m.control || m.platform {
            self.dismiss(cx);
            return false;
        }
        let (forward, back) = if rtl {
            ("left", "right")
        } else {
            ("right", "left")
        };
        match keystroke.key.as_str() {
            key if key == forward => self.move_menu(1, cx),
            key if key == back => self.move_menu(-1, cx),
            "down" | "up" | "enter" | "space" => match stop {
                KeyboardStop::Title(index) => self.open_menu_from_keyboard(index, cx),
                KeyboardStop::More => self.open_more(cx),
                KeyboardStop::Trailing(stop) => {
                    self.dismiss(cx);
                    cx.emit(MenuBarEvent::TrailingStopActivated(stop));
                }
            },
            "home" | "end" => {
                let stops = self.keyboard_stops();
                self.keyboard_stop = if keystroke.key == "home" {
                    stops.first().copied()
                } else {
                    stops.last().copied()
                };
                cx.notify();
            }
            "escape" | "f10" => self.dismiss(cx),
            key => {
                let opened = key.chars().count() == 1
                    && key
                        .chars()
                        .next()
                        .is_some_and(|ch| self.activate_mnemonic(ch, cx));
                if !opened {
                    self.dismiss(cx);
                    return false;
                }
            }
        }
        true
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
            self.dismiss(cx);
            let _ = open_shortcut_gesture(&command_id, window, cx);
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
        self.trigger_with_args(command_id, serde_json::Value::Null, window, cx);
    }

    fn trigger_with_args(
        &mut self,
        command_id: String,
        args: serde_json::Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.dismiss(cx);
        cx.emit(MenuBarEvent::CommandTriggered(command_id.clone()));
        note_command_use(&command_id, CommandVia::Pointer, cx);
        let _ = CommandRegistry::dispatch_global(&command_id, &args, Some(window), cx);
    }

    fn activate_item(
        &mut self,
        item: MenuItem,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_more_open() {
            if let Some(index) = literal_args(&item).as_u64() {
                self.open_folded(index as usize, cx);
            }
            return;
        }
        let Some(command_id) = command_id_of(&item).map(str::to_owned) else {
            return;
        };
        match row_action(&item, modifiers, cx) {
            RowAction::Capture => {
                self.dismiss(cx);
                capture_shortcut(&item, modifiers, window, cx);
            }
            RowAction::Run { keep_open: true } => {
                cx.emit(MenuBarEvent::CommandTriggered(command_id.clone()));
                note_command_use(&command_id, CommandVia::Pointer, cx);
                let _ = CommandRegistry::dispatch_global(
                    &command_id,
                    &literal_args(&item),
                    Some(window),
                    cx,
                );
                cx.notify();
            }
            RowAction::Run { keep_open: false } => {
                self.trigger_with_args(command_id, literal_args(&item), window, cx)
            }
        }
    }

    fn title_at(&self, position: Point<Pixels>) -> Option<usize> {
        self.title_bounds
            .borrow()
            .iter()
            .position(|b| b.is_some_and(|b| b.contains(&position)))
    }

    fn open_items(&self) -> Option<&[MenuItem]> {
        match self.open.as_ref()? {
            OpenMenu::Title { index, .. } => Some(&self.model.menus.get(*index)?.items),
            OpenMenu::More(rows) => Some(rows),
        }
    }

    fn fold_titles(&mut self, window: &Window, cx: &mut Context<Self>) {
        let count = self.cached_top_labels.len();
        self.unfolded = self.room.map_or(count, |room| {
            let role = TypeRole::BODY;
            let size = UiFont::current(cx).role_size(role);
            let mut font = window.text_style().font();
            font.weight = role.weight;
            let widths: Vec<f32> = self
                .cached_top_labels
                .iter()
                .map(|label| {
                    let run = TextRun {
                        len: label.len(),
                        font: font.clone(),
                        ..Default::default()
                    };
                    let line = window
                        .text_system()
                        .shape_line(label.clone(), size, &[run], None);
                    f32::from(line.width) + 2.0 * TITLE_PADDING_X
                })
                .collect();
            unfolded_titles(&widths, MORE_WIDTH, TITLE_GAP, f32::from(room))
        });
        let folds = self.unfolded < count;
        match self.keyboard_stop {
            Some(KeyboardStop::Title(index)) if index >= self.unfolded && self.open.is_none() => {
                self.keyboard_stop = Some(KeyboardStop::More);
            }
            Some(KeyboardStop::More) if !folds => {
                self.keyboard_stop = self.unfolded.checked_sub(1).map(KeyboardStop::Title);
            }
            _ => {}
        }
        if !folds && self.is_more_open() {
            self.close(cx);
        }
    }

    fn refresh_labels(&mut self, cx: &mut Context<Self>) {
        let i18n_gen = self.i18n.read(cx).generation();
        if self.cached_i18n_gen == i18n_gen
            && self.cached_top_labels.len() == self.model.menus.len()
        {
            return;
        }
        let i18n = self.i18n.read(cx).runtime();
        self.cached_top_labels.clear();
        self.cached_top_mnemonics.clear();
        for menu in &self.model.menus {
            let raw = i18n.get(menu.label_ftl.as_ref());
            let parsed = parse_mnemonic(&raw);
            self.cached_top_labels
                .push(SharedString::from(parsed.text.into_owned()));
            self.cached_top_mnemonics.push(parsed.mnemonic_range);
        }
        self.cached_i18n_gen = i18n_gen;
    }
}

impl MenuBarHost {
    fn more_label(&self, cx: &App) -> SharedString {
        let label = self.i18n.read(cx).get("main-window-more-menus");
        label.into_owned().into()
    }

    fn render_more_button(
        &self,
        palette: MenuBarPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hover_bg = colour_to_rgba(palette.hover);
        let open_bg = colour_to_rgba(palette.open);
        let radius = px(ThemeMetrics::RADIUS);
        let is_open = self.is_more_open();
        let keyboard_current =
            self.keyboard_stop == Some(KeyboardStop::More) && self.open.is_none();
        let label = self.more_label(cx);
        let captured = self.more_bounds.clone();
        let mut button = div()
            .id("hikari-more-menus")
            .role(accesskit::Role::Button)
            .aria_label(label.clone())
            .aria_expanded(is_open)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .w(px(MORE_WIDTH))
            .h(px(TITLE_HEIGHT))
            .rounded(radius)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    this.open_more(cx);
                }),
            )
            .children(icon_element(
                "menu-more",
                MORE_ICON_SIZE,
                palette.text,
                false,
                window,
                cx,
            ))
            .child(
                canvas(
                    move |bounds, _, _| captured.set(Some(bounds)),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        if is_open {
            button = button.bg(open_bg).when_some(palette.open_border, |d, b| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .border_1()
                        .border_color(colour_to_rgba(b)),
                )
            });
        } else if keyboard_current {
            button = button.bg(hover_bg).aria_overlay_focus().child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .border_1()
                    .border_color(colour_to_rgba(palette.focus)),
            );
        } else {
            button = button
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(open_bg));
        }
        if is_open {
            button
        } else {
            button.hk_tooltip(label)
        }
    }
}

fn estimated_dropdown_bounds(anchor: Option<Bounds<Pixels>>, rows: usize) -> Bounds<Pixels> {
    let origin = anchor.map_or(
        Point {
            x: px(0.0),
            y: px(ThemeMetrics::HEADER_HEIGHT),
        },
        |b| b.bottom_left(),
    );
    Bounds {
        origin,
        size: Size {
            width: px(240.0),
            height: px(rows.max(1) as f32 * MENU_ROW_HEIGHT + 2.0),
        },
    }
}

impl MenuPopupHost for MenuBarHost {
    fn menu_parts(&mut self) -> Option<(&[MenuItem], &mut MenuNav)> {
        let items = match self.open.as_ref()? {
            OpenMenu::Title { index, .. } => &self.model.menus.get(*index)?.items,
            OpenMenu::More(rows) => rows,
        };
        Some((items, &mut self.nav))
    }

    fn menu_activate(
        &mut self,
        item: MenuItem,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.activate_item(item, modifiers, window, cx);
    }

    fn menu_dismiss(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss(cx);
    }

    fn menu_backdrop_press(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let on_more = self
            .more_bounds
            .get()
            .is_some_and(|b| b.contains(&position));
        match self.title_at(position) {
            Some(idx) if Some(idx) != self.open_menu_index() => {
                self.open_menu(idx, cx);
                true
            }
            None if on_more && !self.is_more_open() => {
                self.open_more(cx);
                true
            }
            _ => false,
        }
    }

    fn menu_backdrop_move(
        &mut self,
        position: Point<Pixels>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if matches!(self.open, Some(OpenMenu::Title { at_more: false, .. }))
            && let Some(idx) = self.title_at(position)
            && Some(idx) != self.open_menu_index()
        {
            self.open_menu(idx, cx);
        }
    }
}

trait Pipe: Sized {
    fn pipe<R>(self, f: impl FnOnce(Self) -> R) -> R {
        f(self)
    }
}

impl<T> Pipe for T {}

fn watch_mouse(bar: &Entity<MenuBarHost>) -> impl IntoElement + use<> {
    let bar = bar.downgrade();
    canvas(
        |_, _, _| {},
        move |_, (), window, _| {
            let wheel_bar = bar.clone();
            window.on_mouse_event(move |_: &MouseDownEvent, _, window, cx| {
                let _ = bar.update(cx, |bar, cx| {
                    bar.alt_used_with_mouse |= window.modifiers().alt;
                    bar.leave_keyboard_mode(cx);
                });
            });
            window.on_mouse_event(move |_: &ScrollEvent, _, window, cx| {
                let _ = wheel_bar.update(cx, |bar, _| {
                    bar.alt_used_with_mouse |= window.modifiers().alt
                });
            });
        },
    )
    .absolute()
    .size_0()
}

impl Render for MenuBarHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        register_menu_bar(win_id, cx.entity().downgrade(), cx);
        if self._i18n_sub.is_none() {
            self._i18n_sub = Some(cx.subscribe(&self.i18n, |_, _, _: &LocaleChanged, cx| {
                cx.notify();
            }));
        }
        if self._activation_sub.is_none() {
            self._activation_sub = Some(cx.observe_window_activation(window, |bar, window, cx| {
                if !window.is_window_active() {
                    bar.leave_keyboard_mode(cx);
                }
            }));
        }
        self.refresh_labels(cx);
        self.fold_titles(window, cx);
        let theme = active_theme(cx);
        let palette = MenuBarPalette::from_theme(theme);
        let hover_bg = colour_to_rgba(palette.hover);
        let open_bg = colour_to_rgba(palette.open);
        let focus = colour_to_rgba(palette.focus);
        let text = colour_to_rgba(palette.text);
        let radius = px(ThemeMetrics::RADIUS);
        let dir = self.i18n.read(cx).direction();

        let menu_bar_name = SharedString::from(
            self.i18n
                .read(cx)
                .get("main-window-application-menu")
                .into_owned(),
        );
        let mut bar = div()
            .id("hikari-menu-bar")
            .a11y_menu_bar(menu_bar_name)
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(TITLE_GAP))
            .h(px(ThemeMetrics::HEADER_HEIGHT))
            .w_full()
            .type_role(TypeRole::BODY, cx)
            .text_color(text);

        bar = bar.child(watch_mouse(&cx.entity()));

        {
            let mut bounds = self.title_bounds.borrow_mut();
            bounds.truncate(self.unfolded);
            bounds.resize(self.unfolded, None);
        }
        let titles = self.cached_top_labels.iter().take(self.unfolded);
        for (idx, label) in titles.cloned().enumerate() {
            let is_open = self.open_menu_index() == Some(idx);
            let keyboard_current =
                self.keyboard_stop == Some(KeyboardStop::Title(idx)) && self.open.is_none();
            let title_text = match self
                .cached_top_mnemonics
                .get(idx)
                .cloned()
                .flatten()
                .filter(|_| self.show_mnemonics)
            {
                Some(range) => StyledText::new(label.clone())
                    .with_highlights([(
                        range,
                        HighlightStyle {
                            underline: Some(UnderlineStyle {
                                thickness: px(1.0),
                                color: None,
                                wavy: false,
                            }),
                            ..Default::default()
                        },
                    )])
                    .into_any_element(),
                None => label.clone().into_any_element(),
            };
            let captured = self.title_bounds.clone();
            let mut btn = div()
                .id(("hikari-top-menu", idx))
                .role(accesskit::Role::MenuItem)
                .aria_label(label.clone())
                .aria_expanded(is_open)
                .relative()
                .flex()
                .items_center()
                .h(px(TITLE_HEIGHT))
                .px(px(TITLE_PADDING_X))
                .rounded(px(ThemeMetrics::RADIUS))
                .whitespace_nowrap()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        this.keyboard_stop = None;
                        this.toggle_menu(idx, cx);
                    }),
                )
                .child(title_text)
                .child(
                    canvas(
                        move |bounds, _, _| {
                            if let Some(slot) = captured.borrow_mut().get_mut(idx) {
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
            if is_open {
                btn = btn.bg(open_bg).when_some(palette.open_border, |d, b| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(radius)
                            .border_1()
                            .border_color(colour_to_rgba(b)),
                    )
                });
            } else if keyboard_current {
                btn = btn.bg(hover_bg).aria_overlay_focus().child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .border_1()
                        .border_color(focus),
                );
            } else {
                btn = btn
                    .hover(move |s| s.bg(hover_bg))
                    .active(move |s| s.bg(open_bg));
            }
            bar = bar.child(btn);
        }
        if self.unfolded < self.cached_top_labels.len() {
            bar = bar.child(self.render_more_button(palette, window, cx));
        } else {
            self.more_bounds.set(None);
        }

        let mut rendered_rows = Vec::new();
        if let Some(open_idx) = self.open_menu_index()
            && let Some(menu) = self.model.menus.get_mut(open_idx)
        {
            fill_open_submenus(&mut menu.items, &mut self.nav, cx);
        }
        if let Some(items) = self.open_items().map(<[MenuItem]>::to_vec) {
            let (anchor, a11y_name) = match self.open_menu_index() {
                Some(index) => (
                    self.title_anchor(index),
                    self.cached_top_labels.get(index).cloned(),
                ),
                None => (self.more_bounds.get(), Some(self.more_label(cx))),
            };
            let hangs_from_title = self
                .open_menu_index()
                .is_some_and(|index| index < self.unfolded);
            let anchor = anchor.unwrap_or(Bounds {
                origin: Point {
                    x: px(0.0),
                    y: px(2.0),
                },
                size: Size {
                    width: px(40.0),
                    height: px(TITLE_HEIGHT),
                },
            });
            let keymap = self.keymap.clone();
            let mut nav = std::mem::take(&mut self.nav);
            let popups = render_menu_popups(
                MenuPopupProps {
                    root: &items,
                    anchor: if dir.is_rtl() && hangs_from_title {
                        MenuAnchor::BelowRight(anchor)
                    } else {
                        MenuAnchor::Below(anchor)
                    },
                    a11y_name: a11y_name.unwrap_or_default(),
                    id_prefix: "hikari-menu",
                    keymap: &keymap,
                    i18n: self.i18n.clone(),
                    direction: dir,
                },
                &mut nav,
                &mut rendered_rows,
                window,
                cx,
            );
            self.nav = nav;
            if let Some(bounds) = self.nav.popup_bounds() {
                update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(bounds), cx);
            }
            bar = bar.child(popups);
        }

        self.last_rendered_rows = rendered_rows;
        bar
    }
}

#[cfg(test)]
mod tests {
    use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};

    use super::{MenuBarPalette, TITLE_GAP, parse_mnemonic, unfolded_titles};

    #[test]
    fn the_last_menus_fold_once_the_titles_do_not_fit() {
        let titles = [40.0, 50.0, 60.0];
        for (room, shown) in [
            (150.0, 3),
            (149.0, 2),
            (114.0, 2),
            (113.0, 1),
            (63.0, 0),
            (-20.0, 0),
        ] {
            assert_eq!(
                unfolded_titles(&titles, 24.0, 0.0, room),
                shown,
                "gap=0 room {room}"
            );
        }
        for (room, shown) in [
            (154.0, 3),
            (153.0, 2),
            (118.0, 2),
            (117.0, 1),
            (66.0, 1),
            (65.0, 0),
        ] {
            assert_eq!(
                unfolded_titles(&titles, 24.0, TITLE_GAP, room),
                shown,
                "gap={TITLE_GAP} room {room}"
            );
        }
    }

    #[test]
    fn top_menu_pills_distinguish_hover_and_open_with_aa_contrast_across_all_builtin_themes() {
        for builtin in BuiltinTheme::ALL {
            let theme = builtin_resolved(builtin, &ThemePicks::default());
            let palette = MenuBarPalette::from_theme(theme);
            let bar_bg = theme.roles.background();
            let hover_surface = palette.hover.composite(bar_bg);
            let open_surface = palette.open.composite(bar_bg);
            assert_ne!(hover_surface, bar_bg, "{builtin:?} hover must stand out");
            assert_ne!(open_surface, hover_surface, "{builtin:?} open vs hover");
            assert!(
                palette.text.contrast_ratio(hover_surface) >= 4.5,
                "{builtin:?} hover text contrast"
            );
            assert!(
                palette.text.contrast_ratio(open_surface) >= 4.5,
                "{builtin:?} open text contrast"
            );
            assert_eq!(
                palette.open_border.is_some(),
                theme.theme_type.is_high_contrast(),
                "{builtin:?} high-contrast open border"
            );
        }
    }

    #[test]
    fn mnemonic_range_spans_full_grapheme_cluster() {
        let cases = [
            ("&บันทึก", "บันทึก", Some('บ'), Some("บั")),
            ("บันทึก&ทั้งหมด", "บันทึกทั้งหมด", Some('ท'), Some("ทั้")),
            ("&ส่งออกเป็น…", "ส่งออกเป็น…", Some('ส'), Some("ส่")),
            ("&ปิดแท็บ", "ปิดแท็บ", Some('ป'), Some("ปิ")),
            ("ปิดหน้า&ต่าง", "ปิดหน้าต่าง", Some('ต'), Some("ต่")),
            ("&คำ", "คำ", Some('ค'), Some("คำ")),
            ("บ&ันทึก", "บันทึก", Some('\u{0E31}'), Some("บั")),
            ("&திருத்து", "திருத்து", Some('த'), Some("தி")),
            ("&தமிழ்", "தமிழ்", Some('த'), Some("த")),
            (
                "&e\u{0301}dit",
                "e\u{0301}dit",
                Some('e'),
                Some("e\u{0301}"),
            ),
            ("Save &as…", "Save as…", Some('a'), Some("a")),
            (
                "Search && &Replace",
                "Search & Replace",
                Some('r'),
                Some("R"),
            ),
            ("Plain", "Plain", None, None),
            ("A && B", "A & B", None, None),
        ];
        for (raw, expected_text, expected_key, expected_slice) in cases {
            let parsed = parse_mnemonic(raw);
            assert_eq!(parsed.text.as_ref(), expected_text, "raw={raw:?}");
            assert_eq!(parsed.mnemonic, expected_key, "raw={raw:?}");
            let slice = parsed.mnemonic_range.map(|range| &parsed.text[range]);
            assert_eq!(slice, expected_slice, "raw={raw:?}");
        }
    }
}
