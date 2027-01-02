use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId, Entity,
    FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Pixels, Render, ScrollStrategy, SharedString, Size, Stateful,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, accesskit, div, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{VirtualListScrollHandle, v_virtual_list};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, ScrollBar, TextField, icon_element, rgba,
    with_tooltip,
};
use hikari_shell::keymap_data::{
    FIRST_SCRIPT_HOTKEY_ID, HiddenBlockState, Hotkey, HotkeyAnswer, HotkeyFilterMode, HotkeyKey,
    HotkeyMap, HotkeySourceFilter, MacroProblem, PLUGIN_COMMAND_PREFIX, default_hotkeys,
    hotkey_names, is_plugin_command,
};
use hikari_shell::{
    HotkeyCaptureConflict, HotkeyCaptureMode, HotkeyCapturePopup, HotkeyCaptureRequest,
    HotkeyWindow, I18nEntity, KeymapChanged, KeymapHandle, LayoutDirection,
    LocaleDirectionExt as _, SettingsChanged, SettingsHandle, TypeRole, UiFont, UiFontStyled as _,
    alias_of_legacy_name, command_label, default_menu_bar, hotkey_window_label, legacy_name_of,
};

use crate::shortcuts::{
    ScriptName, ShortcutEditorRow, ShortcutGroups, ShortcutNames, ShortcutsEditor,
};

const FILTER_MODES: [(HotkeyFilterMode, &str); 9] = [
    (HotkeyFilterMode::All, "options-all"),
    (HotkeyFilterMode::Global, "options-global-shortcuts"),
    (HotkeyFilterMode::Grid, "options-grid-shortcuts"),
    (HotkeyFilterMode::Editor, "options-line-editor-shortcuts"),
    (HotkeyFilterMode::Video, "options-video-shortcuts"),
    (HotkeyFilterMode::Audio, "options-audio-shortcuts"),
    (HotkeyFilterMode::NodeGraph, "options-node-graph-shortcuts"),
    (HotkeyFilterMode::Automation, "options-automation-shortcuts"),
    (HotkeyFilterMode::Plugins, "options-plugin-shortcuts"),
];

const SOURCES: [(HotkeySourceFilter, &str); 5] = [
    (HotkeySourceFilter::All, "options-all"),
    (HotkeySourceFilter::BuiltIn, "options-built-in-7aca0fbd"),
    (HotkeySourceFilter::Yours, "options-yours"),
    (HotkeySourceFilter::Plugins, "options-plugin"),
    (HotkeySourceFilter::Macros, "options-macro"),
];

const COLUMNS_HEIGHT: f32 = 26.0;
const AREA_TOP: f32 = 6.0;
const HEADING_BOTTOM: f32 = 2.0;
const GROUP_TOP: f32 = 4.0;
const ROW_PADDING: f32 = 6.0;
const ROW_LEFT: f32 = 22.0;
const HEADING_LEFT: f32 = 10.0;
const GUTTER: f32 = 13.0;
const COLUMN_GAP: f32 = 5.0;
const PAGE_X: f32 = 0.0;
const PAGE_Y: f32 = 8.0;
const FUNCTION_SHARE: f32 = 0.65;

const fn area_ftl(window: HotkeyWindow) -> &'static str {
    match window {
        HotkeyWindow::Global => "options-global",
        HotkeyWindow::Grid => "options-grid",
        HotkeyWindow::Editor => "options-line-editor",
        HotkeyWindow::Video => "options-video",
        HotkeyWindow::Audio => "options-audio",
        HotkeyWindow::NodeGraph => "options-node-graph",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutArea {
    Window(HotkeyWindow),
    Automation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShortcutItem {
    Columns,
    Area(ShortcutArea),
    Group(usize),
    Row(usize),
    Clash(usize),
}

fn is_script(row: &ShortcutEditorRow) -> bool {
    row.key.id >= FIRST_SCRIPT_HOTKEY_ID
}

fn area_of(row: &ShortcutEditorRow) -> ShortcutArea {
    if is_script(row) {
        ShortcutArea::Automation
    } else {
        ShortcutArea::Window(row.key.window)
    }
}

fn list_items(
    rows: &[ShortcutEditorRow],
    groups: &ShortcutGroups,
    names: &ShortcutNames,
) -> Vec<ShortcutItem> {
    let mut items = vec![ShortcutItem::Columns];
    let mut area = None;
    let mut group = None;
    for (position, row) in rows.iter().enumerate() {
        let row_area = area_of(row);
        if area != Some(row_area) {
            area = Some(row_area);
            group = None;
            items.push(ShortcutItem::Area(row_area));
        }
        let row_group = groups.group_of(row.key).filter(|_| !is_script(row));
        if row_group != group {
            group = row_group;
            let repeats_area = |group: usize| {
                names.areas.get(&row.key.window).map(String::as_str) == Some(groups.title(group))
            };
            if let Some(group) = row_group.filter(|&group| !repeats_area(group)) {
                items.push(ShortcutItem::Group(group));
            }
        }
        items.push(ShortcutItem::Row(position));
        if !row.clashes.is_empty() {
            items.push(ShortcutItem::Clash(position));
        }
    }
    items
}

#[derive(Debug, Default, PartialEq, Eq)]
struct LiveShortcuts {
    map: HotkeyMap,
    scripts: HashMap<String, ScriptName>,
}

impl LiveShortcuts {
    fn read(i18n: &I18nEntity, cx: &App) -> Self {
        let Some(keymap) = cx.try_global::<KeymapHandle>() else {
            return Self {
                map: default_hotkeys(),
                scripts: HashMap::new(),
            };
        };
        let keymap = keymap.0.read(cx);
        let mut live = Self {
            map: keymap.hotkey_map().clone(),
            scripts: HashMap::new(),
        };
        let registry = keymap.script_registry();
        for entry in registry.entries() {
            let name = if entry.missing {
                if entry.accel.is_empty() {
                    continue;
                }
                let command = entry
                    .id
                    .strip_prefix(PLUGIN_COMMAND_PREFIX)
                    .unwrap_or(&entry.id);
                ScriptName {
                    script: command
                        .rsplit_once('.')
                        .map_or(command, |(plugin, _)| plugin)
                        .to_owned(),
                    title: String::new(),
                    problem: i18n.get("plugins-the-plugin-isn-t-installed").into_owned(),
                    id: entry.id,
                }
            } else {
                ScriptName {
                    id: entry.id,
                    script: entry.group_label,
                    title: entry.title,
                    problem: entry.taken_default.map_or_else(String::new, |taken| {
                        let mut args = FluentArgs::new();
                        args.set("arg1", taken.keys);
                        args.set("arg2", taken.owner);
                        i18n.runtime().format("plugins-is-taken-by", &args)
                    }),
                }
            };
            live.add(name, entry.window, entry.accel);
        }
        let saved_titles: HashMap<String, String> = cx
            .try_global::<SettingsHandle>()
            .map(|settings| settings.0.read(cx).automation_hotkeys())
            .unwrap_or_default()
            .into_iter()
            .map(|saved| (saved.id, saved.name))
            .collect();
        for saved in registry.saved_bindings() {
            let row_name = script_row_name(&saved.id);
            if is_plugin_command(&saved.id)
                || saved.shortcut.is_empty()
                || live.scripts.contains_key(&row_name)
            {
                continue;
            }
            let script = alias_of_legacy_name(&row_name)
                .and_then(|alias| alias.rsplit_once(':').map(|(file, _)| file.to_owned()))
                .unwrap_or_else(|| saved.id.clone());
            let name = ScriptName {
                script,
                title: saved_titles.get(&saved.id).cloned().unwrap_or_default(),
                problem: i18n
                    .get(
                        registry
                            .macro_problem(&saved.id)
                            .map_or("automation-no-loaded-script-has-this", MacroProblem::ftl_id),
                    )
                    .into_owned(),
                id: saved.id,
            };
            live.add(name, saved.window, saved.shortcut);
        }
        live
    }

    fn add(&mut self, name: ScriptName, window: HotkeyWindow, accel: String) {
        let row_name = script_row_name(&name.id);
        let key = HotkeyKey {
            id: FIRST_SCRIPT_HOTKEY_ID + self.scripts.len() as i32,
            window,
        };
        self.map.insert(
            key,
            Hotkey {
                name: row_name.clone(),
                accel,
            },
        );
        self.scripts.insert(row_name, name);
    }
}

fn script_row_name(id: &str) -> String {
    let alias = id
        .rsplit_once(':')
        .and_then(|(file, ordinal)| Some((file, ordinal.parse::<i32>().ok()?)));
    match alias {
        Some((file, ordinal)) if !is_plugin_command(id) => legacy_name_of(file, ordinal),
        _ => id.to_owned(),
    }
}

/// Settings › Shortcuts: filters, the grouped list and its buttons. Every edit is saved at once.
///
/// The host gives it a height with [`ShortcutsPageView::set_height`]; only the list scrolls inside.
pub struct ShortcutsPageView {
    i18n: Entity<I18nEntity>,
    focus: FocusHandle,
    height: Pixels,
    editor: ShortcutsEditor,
    live: LiveShortcuts,
    names: Rc<ShortcutNames>,
    groups: ShortcutGroups,
    rows: Vec<ShortcutEditorRow>,
    items: Rc<Vec<ShortcutItem>>,
    scroll: VirtualListScrollHandle,
    search: Entity<InputState>,
    capture: Entity<HotkeyCapturePopup>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for ShortcutsPageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ShortcutsPageView {
    pub const MIN_HEIGHT: Pixels = px(360.0);

    pub fn new(i18n: Entity<I18nEntity>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let capture = cx.new(|cx| HotkeyCapturePopup::new(i18n.clone(), cx));
        let mut subscriptions = vec![
            cx.subscribe_in(&search, window, |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let query = state.read(cx).value().to_string();
                    this.set_search(&query, cx);
                }
            }),
            cx.observe_in(&i18n, window, |this, _, window, cx| {
                this.name_search_field(window, cx);
                this.restart(cx);
            }),
        ];
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            subscriptions.push(cx.subscribe(&keymap, |this, _, _: &KeymapChanged, cx| {
                if LiveShortcuts::read(this.i18n.read(cx), cx) != this.live {
                    this.restart(cx);
                }
            }));
        }
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subscriptions.push(
                cx.subscribe(&settings, |this, _, change: &SettingsChanged, cx| {
                    if change.touches_tag_buttons() {
                        this.restart(cx);
                    }
                }),
            );
        }
        let mut page = Self {
            i18n,
            focus: cx.focus_handle().tab_stop(true),
            height: Self::MIN_HEIGHT,
            editor: ShortcutsEditor::new(),
            live: LiveShortcuts::default(),
            names: Rc::default(),
            groups: ShortcutGroups::default(),
            rows: Vec::new(),
            items: Rc::default(),
            scroll: VirtualListScrollHandle::new(),
            search,
            capture,
            _subscriptions: subscriptions,
        };
        page.name_search_field(window, cx);
        page.restart(cx);
        page
    }

    fn name_search_field(&self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = self.text("options-search-shortcuts", cx);
        self.search.update(cx, |search, cx| {
            search.set_placeholder(placeholder, window, cx)
        });
    }

    pub fn set_height(&mut self, height: Pixels) {
        self.height = height.max(Self::MIN_HEIGHT);
    }

    pub fn editor(&self) -> &ShortcutsEditor {
        &self.editor
    }

    pub fn rows(&self) -> &[ShortcutEditorRow] {
        &self.rows
    }

    pub fn items(&self) -> &[ShortcutItem] {
        &self.items
    }

    pub fn row_title(&self, row: &ShortcutEditorRow) -> String {
        self.names.shown(row.key, &row.name)
    }

    /// Starts editing the live shortcuts again, keeping the filters, the search and the selected row.
    pub fn restart(&mut self, cx: &mut Context<Self>) {
        let selected = self
            .editor
            .selected_row()
            .map(|row| (row.key.window, row.name));
        let filters = (
            self.editor.filter_mode(),
            self.editor.source_filter(),
            self.editor.conflicts_only(),
            self.editor.search_text().to_owned(),
        );
        let menu_bar = default_menu_bar();
        let i18n = self.i18n.read(cx);
        self.live = LiveShortcuts::read(i18n, cx);
        self.groups = ShortcutGroups::build(&menu_bar, |id| i18n.get(id).into_owned());
        self.names = Rc::new(ShortcutNames {
            commands: hotkey_names()
                .keys()
                .filter_map(|&id| Some((id, command_label(id, i18n.runtime(), cx)?)))
                .collect(),
            areas: HotkeyWindow::ALL
                .into_iter()
                .map(|window| (window, i18n.get(area_ftl(window)).into_owned()))
                .collect(),
            windows: HotkeyWindow::ALL
                .into_iter()
                .map(|window| {
                    (
                        window,
                        hotkey_window_label(window, i18n.runtime()).into_owned(),
                    )
                })
                .collect(),
            scripts: self.live.scripts.clone(),
            missing_macro: i18n.get("options-missing-macro").into_owned(),
        });
        self.editor.begin_options(&self.live.map, &menu_bar);
        let (mode, source, conflicts, search) = filters;
        self.editor.filter(mode);
        self.editor.filter_source(source);
        self.editor.filter_conflicts(conflicts);
        self.editor.search(search, Rc::clone(&self.names));
        if let Some((window, name)) = selected {
            let position = self
                .editor
                .rows()
                .iter()
                .position(|row| row.key.window == window && row.name == name);
            self.editor.select(position.or(Some(0)));
        }
        self.refresh(cx);
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.rows = self.editor.rows();
        self.items = Rc::new(list_items(&self.rows, &self.groups, &self.names));
        cx.notify();
    }

    pub fn set_filter(&mut self, mode: HotkeyFilterMode, cx: &mut Context<Self>) {
        self.editor.filter(mode);
        self.refresh(cx);
    }

    pub fn set_source(&mut self, source: HotkeySourceFilter, cx: &mut Context<Self>) {
        self.editor.filter_source(source);
        self.refresh(cx);
    }

    pub fn set_conflicts_only(&mut self, on: bool, cx: &mut Context<Self>) {
        self.editor.filter_conflicts(on);
        self.refresh(cx);
    }

    pub fn set_search(&mut self, query: &str, cx: &mut Context<Self>) {
        self.editor.search(query, Rc::clone(&self.names));
        self.refresh(cx);
    }

    /// Searches for `query` and shows it in the search field, leaving the other filters as they are.
    pub fn show_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |search, cx| {
            search.set_value(query.to_owned(), window, cx);
        });
        self.set_search(query, cx);
    }

    /// The name and key of every command whose name holds each word of `text`, ignoring the page's filters.
    pub fn matching(&self, text: &str) -> Vec<(String, Option<String>)> {
        let text = text.to_lowercase();
        let words: Vec<&str> = text.split_whitespace().collect();
        if words.is_empty() {
            return Vec::new();
        }
        self.editor
            .list_rows()
            .map(|row| (self.names.shown_with_window(row), &row.accel))
            .filter(|(name, _)| {
                let name = name.to_lowercase();
                words.iter().all(|word| name.contains(word))
            })
            .map(|(name, accel)| (name, (!accel.is_empty()).then(|| accel.clone())))
            .collect()
    }

    pub fn toggle_block(&mut self, position: isize, cx: &mut Context<Self>) {
        self.editor.toggle_block(position);
        self.refresh(cx);
    }

    pub fn select(&mut self, position: usize, cx: &mut Context<Self>) {
        if position < self.rows.len() {
            self.editor.select(Some(position));
            self.reveal_selected();
            cx.notify();
        }
    }

    fn step_selection(&mut self, by: isize, cx: &mut Context<Self>) {
        let next = match self.editor.selected() {
            Some(position) => position.saturating_add_signed(by),
            None => 0,
        };
        self.select(next, cx);
    }

    fn select_first_clash(&mut self, position: usize, cx: &mut Context<Self>) {
        let other = self.rows[position].clashes.first().copied();
        if let Some(at) = self
            .rows
            .iter()
            .position(|row| Some(row.raw_index) == other)
        {
            self.select(at, cx);
        }
    }

    fn selected_item(&self) -> Option<usize> {
        let position = self.editor.selected()?;
        self.items
            .iter()
            .position(|item| *item == ShortcutItem::Row(position))
    }

    fn reveal_selected(&self) {
        if let Some(item) = self.selected_item() {
            self.scroll.scroll_to_item(item, ScrollStrategy::Top);
        }
    }

    pub fn map_selected(
        &mut self,
        accel: &str,
        window: HotkeyWindow,
        answer: HotkeyAnswer,
        cx: &mut Context<Self>,
    ) {
        if self.editor.map(accel, window, answer) {
            self.save(cx);
        }
    }

    pub fn restore_selected(&mut self, cx: &mut Context<Self>) {
        if self.editor.restore_selected() {
            self.save(cx);
        }
    }

    pub fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.editor.remove_selected() {
            self.save(cx);
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        if self.editor.undo() {
            self.save(cx);
        }
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        if self.editor.redo() {
            self.save(cx);
        }
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        self.editor.commit();
        let (scripts, built_ins): (HotkeyMap, HotkeyMap) = self
            .editor
            .snapshot_current_map()
            .into_iter()
            .partition(|(key, _)| key.id >= FIRST_SCRIPT_HOTKEY_ID);
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            let before = &self.live;
            keymap.update(cx, |keymap, cx| {
                for (name, script) in &before.scripts {
                    let bound = |map: &HotkeyMap| {
                        map.iter()
                            .find(|(key, hotkey)| {
                                key.id >= FIRST_SCRIPT_HOTKEY_ID
                                    && hotkey.name == *name
                                    && !hotkey.accel.is_empty()
                            })
                            .map(|(key, hotkey)| (key.window, hotkey.accel.clone()))
                    };
                    match (bound(&before.map), bound(&scripts)) {
                        (old, new) if old == new => {}
                        (_, Some((window, accel))) => {
                            keymap.set_script_binding(&script.id, window, &accel, cx);
                        }
                        (_, None) => keymap.clear_script_binding(&script.id, cx),
                    }
                }
                keymap.apply_hotkey_map(built_ins, cx);
            });
            self.live = LiveShortcuts::read(self.i18n.read(cx), cx);
        }
        self.refresh(cx);
    }

    pub fn open_map(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.editor.selected_row() else {
            return;
        };
        let request = HotkeyCaptureRequest {
            action_name: self.row_title(&row),
            default_window: row.key.window,
            offer_windows: self.editor.selected_offers_windows(),
            command_id: (!is_script(&row)).then_some(row.key.id),
            mode: HotkeyCaptureMode::Anchored(self.selected_bounds(cx)),
            on_capture: Some(Box::new({
                let page = cx.weak_entity();
                move |accel, chosen, popup, cx| {
                    let conflict = page
                        .update(cx, |page, _| page.editor.map_conflict(&accel, chosen))
                        .ok()
                        .flatten();
                    let page = page.clone();
                    let map = move |answer, cx: &mut App| {
                        page.update(cx, |page, cx| page.map_selected(&accel, chosen, answer, cx))
                            .ok();
                    };
                    match conflict {
                        Some(conflict) => {
                            popup.ask(HotkeyCaptureConflict::from(&conflict), Box::new(map), cx);
                        }
                        None => map(HotkeyAnswer::Cancel, cx),
                    }
                }
            })),
            on_clear: Some(Box::new({
                let page = cx.weak_entity();
                move |cx| {
                    page.update(cx, |page, cx| page.delete_selected(cx)).ok();
                }
            })),
        };
        self.capture
            .update(cx, |popup, cx| popup.open(request, Some(window), cx));
    }

    fn selected_bounds(&self, cx: &App) -> Bounds<Pixels> {
        let list = self.scroll.bounds();
        let Some(selected) = self.selected_item() else {
            return list;
        };
        let line = UiFont::label_height(cx);
        let above: Pixels = self.items[..selected]
            .iter()
            .fold(px(0.0), |top, item| top + item_height(*item, line));
        let height = item_height(ShortcutItem::Row(0), line);
        let top = (list.top() + self.scroll.offset().y + above)
            .min(list.bottom() - height)
            .max(list.top());
        Bounds::new(point(list.left(), top), size(list.size.width, height))
    }

    fn text(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn text_with(&self, id: &str, value: String, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", value);
        SharedString::from(self.i18n.read(cx).format(id, &args))
    }

    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let held = keystroke.modifiers;
        let control_only = held.control && !held.shift && !held.alt && !held.platform;
        match keystroke.key.as_str() {
            "z" if control_only => self.undo(cx),
            "y" if control_only => self.redo(cx),
            "up" if !held.modified() => self.step_selection(-1, cx),
            "down" if !held.modified() => self.step_selection(1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn filters(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let page = cx.weak_entity();
        let labels = |ids: &[&str]| ids.iter().map(|id| self.text(id, cx)).collect::<Vec<_>>();
        let mode = ComboBox::new(
            "hotkeyFilter",
            labels(&FILTER_MODES.map(|(_, id)| id)),
            FILTER_MODES
                .iter()
                .position(|(mode, _)| *mode == self.editor.filter_mode()),
        )
        .min_width(200.0)
        .aria_label(self.text("options-choose-filtering", cx))
        .on_select({
            let page = page.clone();
            move |index, _, cx| {
                page.update(cx, |page, cx| page.set_filter(FILTER_MODES[index].0, cx))
                    .ok();
            }
        });
        let source = ComboBox::new(
            "hotkeySource",
            labels(&SOURCES.map(|(_, id)| id)),
            SOURCES
                .iter()
                .position(|(source, _)| *source == self.editor.source_filter()),
        )
        .min_width(140.0)
        .aria_label(self.text("options-source", cx))
        .on_select({
            let page = page.clone();
            move |index, _, cx| {
                page.update(cx, |page, cx| page.set_source(SOURCES[index].0, cx))
                    .ok();
            }
        });
        let conflicts = CheckBox::new("hotkeyConflicts", self.text("options-conflicts", cx))
            .checked(self.editor.conflicts_only())
            .on_toggle(move |on, _, cx| {
                page.update(cx, |page, cx| page.set_conflicts_only(on, cx))
                    .ok();
            });
        let mut search = TextField::new("hotkeySearch", &self.search)
            .aria_label(self.text("options-search-shortcuts", cx));
        if let Some(icon) = icon_element("search", 16.0, c.muted, false, window, cx) {
            search = if self.i18n.read(cx).direction().is_rtl() {
                search.trailing(div().pl(px(6.0)).child(icon), 30.0)
            } else {
                search.leading(icon, 8.0, 30.0)
            };
        }
        div()
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .items_center()
            .gap(px(8.0))
            .child(with_tooltip(
                div().id("hotkeyFilterTip").w(px(200.0)).child(mode),
                Some(self.text("options-filtering-mode", cx)),
            ))
            .child(with_tooltip(
                div().id("hotkeySourceTip").w(px(140.0)).child(source),
                Some(self.text("options-source", cx)),
            ))
            .child(conflicts)
            .child(div().flex_1().min_w_0().child(search))
    }

    fn list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let line = UiFont::label_height(cx);
        let sizes: Vec<Size<Pixels>> = self
            .items
            .iter()
            .map(|item| size(px(0.0), item_height(*item, line)))
            .collect();
        div()
            .id("hotkeyList")
            .track_focus(&self.focus)
            .role(accesskit::Role::ListBox)
            .aria_label(self.text("options-shortcuts", cx))
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .rounded(px(8.0))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.on_key(event, cx)))
            .child(
                v_virtual_list(
                    cx.entity(),
                    "hotkeyRows",
                    Rc::new(sizes),
                    |this, range: Range<usize>, window, cx| {
                        range
                            .map(|index| this.item_under_blocks(index, window, cx))
                            .collect()
                    },
                )
                .track_scroll(&self.scroll),
            )
            .child(ScrollBar::vertical("hotkeyScroll", self.scroll.base_handle()).at_edge())
    }

    /// The "+" of a row lies across its lower edge, so the next item draws it and stays below it.
    fn item_under_blocks(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> Div {
        let line = UiFont::label_height(cx);
        let last = index + 1 == self.items.len();
        let above = index.checked_sub(1).map(|above| (above, px(0.0)));
        let own = last.then(|| (index, item_height(self.items[index], line)));
        let blocks: Vec<_> = above
            .into_iter()
            .chain(own)
            .filter_map(|(index, edge)| {
                let ShortcutItem::Row(position) = self.items[index] else {
                    return None;
                };
                let block = self.rows[position].block;
                let block =
                    self.block_box(("hotkeyBlock", position), block, position as isize, cx)?;
                let block = block.absolute().top(edge - line / 2.0);
                Some(if self.rtl(cx) {
                    block.right_0()
                } else {
                    block.left_0()
                })
            })
            .collect();
        div()
            .relative()
            .size_full()
            .child(self.item(self.items[index], window, cx))
            .children(blocks)
    }

    fn item(&self, item: ShortcutItem, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        match item {
            ShortcutItem::Columns => self.columns(cx).into_any_element(),
            ShortcutItem::Area(area) => {
                let title = self.text(
                    match area {
                        ShortcutArea::Window(window) => area_ftl(window),
                        ShortcutArea::Automation => "options-automation",
                    },
                    cx,
                );
                self.heading(title, AREA_TOP, cx)
                    .font_weight(FontWeight::BOLD)
                    .into_any_element()
            }
            ShortcutItem::Group(group) => {
                let title = SharedString::from(self.groups.title(group).to_owned());
                self.heading(title, GROUP_TOP, cx).into_any_element()
            }
            ShortcutItem::Row(position) => self.row(position, window, cx).into_any_element(),
            ShortcutItem::Clash(position) => self.clash(position, cx).into_any_element(),
        }
    }

    fn shows_gutter(&self) -> bool {
        self.editor.list_filtered() && self.editor.search_text().is_empty()
    }

    fn block_box(
        &self,
        id: impl Into<ElementId>,
        block: HiddenBlockState,
        position: isize,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let (sign, label) = match block {
            HiddenBlockState::None => return None,
            HiddenBlockState::Hidden => ("+", "options-show-hidden-rows"),
            HiddenBlockState::Shown => ("−", "options-hide-the-rows-shown"),
        };
        self.shows_gutter().then(|| {
            div()
                .id(id)
                .role(accesskit::Role::Button)
                .aria_label(self.text(label, cx))
                .flex()
                .justify_center()
                .w(px(GUTTER))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.toggle_block(position, cx);
                    cx.stop_propagation();
                }))
                .child(sign)
        })
    }

    fn columns(&self, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let top_block = self.block_box("hotkeyTopBlock", self.editor.top_block(), -1, cx);
        self.two_columns(
            HEADING_LEFT,
            div().text_color(rgba(c.text)).children(top_block),
            div().child(self.text("options-function", cx)),
            div().child(self.text("options-shortcut", cx)),
            cx,
        )
        .bg(rgba(c.raised))
        .border_b_1()
        .border_color(rgba(c.line))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgba(c.muted))
    }

    fn two_columns(&self, left: f32, gutter: Div, function: Div, keys: Div, cx: &App) -> Div {
        let gutter = self.shows_gutter().then_some(gutter);
        let indent = gutter.as_ref().map_or(0.0, |_| GUTTER + COLUMN_GAP);
        div()
            .relative()
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .items_center()
            .size_full()
            .child(
                self.inset(function, left + indent, cx)
                    .w(relative(FUNCTION_SHARE))
                    .flex_shrink_0()
                    .truncate(),
            )
            .child(
                self.inset(
                    div().flex_1().min_w_0(),
                    HEADING_LEFT + COLUMN_GAP + indent,
                    cx,
                )
                .child(keys.truncate()),
            )
            .children(gutter.map(|gutter| {
                let gutter = gutter
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .w(px(GUTTER))
                    .flex()
                    .items_center()
                    .justify_center();
                if self.rtl(cx) {
                    gutter.right(px(left))
                } else {
                    gutter.left(px(left))
                }
            }))
    }

    fn rtl(&self, cx: &App) -> bool {
        self.i18n.read(cx).direction() == LayoutDirection::Rtl
    }

    fn inset(&self, el: Div, side: f32, cx: &App) -> Div {
        if self.rtl(cx) {
            el.pr(px(side))
        } else {
            el.pl(px(side))
        }
    }

    fn heading(&self, title: SharedString, top: f32, cx: &App) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        div()
            .id(ElementId::Name(title.clone()))
            .role(accesskit::Role::Heading)
            .aria_label(title.clone())
            .size_full()
            .px(px(HEADING_LEFT))
            .pt(px(top))
            .pb(px(HEADING_BOTTOM))
            .text_color(rgba(c.muted))
            .child(title)
    }

    /// Why a macro or plugin command does not run on its keys, if it does not.
    pub fn row_note(&self, row: &ShortcutEditorRow, cx: &App) -> Option<SharedString> {
        let script = self.names.scripts.get(&row.name)?;
        if !script.problem.is_empty() {
            return Some(SharedString::from(script.problem.clone()));
        }
        if row.accel.is_empty() {
            return None;
        }
        let taker = self.editor.taker_of(&row.accel)?;
        let name = self.names.shown(taker.key, &taker.name);
        Some(self.text_with("hotkeys-takes-it", name, cx))
    }

    fn row(&self, position: usize, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let row = &self.rows[position];
        let selected = self.editor.selected() == Some(position);
        let title = SharedString::from(self.row_title(row));
        let note = self.row_note(row, cx);
        let keys_colour = if row.key_modified || note.is_some() {
            c.warning
        } else {
            c.muted
        };
        let title_colour = if row.text_modified && !is_script(row) {
            c.warning
        } else {
            c.text
        };
        let keys = match note {
            Some(note) if row.accel.is_empty() => note,
            Some(note) => SharedString::from(format!("{} · {note}", row.accel)),
            None => SharedString::from(row.accel.clone()),
        };
        let rtl = self.rtl(cx);
        let block_line = row
            .in_block
            .then(|| div().w(px(1.0)).h_full().bg(rgba(c.text)));
        let line = self.two_columns(
            ROW_LEFT,
            div().children(block_line),
            div().text_color(rgba(title_colour)).child(title.clone()),
            div().text_color(rgba(keys_colour)).child(keys.clone()),
            cx,
        );
        div()
            .id(("hotkeyRow", position))
            .role(accesskit::Role::ListBoxOption)
            .aria_label(SharedString::from(format!("{title} {keys}")))
            .aria_selected(selected)
            .when(selected && self.focus.is_focused(window), |el| {
                el.aria_active_descendant()
            })
            .relative()
            .size_full()
            .when(selected, |el| {
                let bar = div()
                    .absolute()
                    .top(px(4.0))
                    .bottom(px(4.0))
                    .w(px(3.0))
                    .rounded(px(1.5))
                    .bg(rgba(c.accent));
                el.bg(rgba(c.select))
                    .font_weight(FontWeight::MEDIUM)
                    .child(if rtl { bar.right_0() } else { bar.left_0() })
            })
            .when(!selected, |el| el.hover(move |s| s.bg(rgba(c.hover))))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                window.focus(&this.focus, cx);
                this.select(position, cx);
                if event.click_count() == 2 {
                    this.open_map(window, cx);
                }
            }))
            .child(line)
    }

    fn clash(&self, position: usize, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let others: Vec<String> = self.rows[position]
            .clashes
            .iter()
            .map(|&raw| {
                let other = self.editor.list_row(raw);
                self.names.shown(other.key, &other.name)
            })
            .collect();
        let text = self.text_with("hotkeys-also-on", others.join(", "), cx);
        div()
            .id(("hotkeyClash", position))
            .role(accesskit::Role::Link)
            .aria_label(text.clone())
            .size_full()
            .px(px(ROW_LEFT))
            .truncate()
            .underline()
            .cursor_pointer()
            .text_color(rgba(c.muted))
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.select_first_clash(position, cx);
            }))
            .child(text)
    }

    fn buttons(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .gap(px(8.0))
            .child(
                Button::new("hotkeyMap", self.text("options-map-shortcut", cx))
                    .icon("hotkeys")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.open_map(window, cx);
                    })),
            )
            .child(
                Button::new("hotkeyRestore", self.text("options-restore-default", cx))
                    .icon("restore-default")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.restore_selected(cx))),
            )
            .child(
                Button::new("hotkeyRemove", self.text("options-delete", cx))
                    .icon("delete")
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.delete_selected(cx))),
            )
    }
}

fn item_height(item: ShortcutItem, line: Pixels) -> Pixels {
    match item {
        ShortcutItem::Columns => px(COLUMNS_HEIGHT),
        ShortcutItem::Area(_) => line + px(AREA_TOP + HEADING_BOTTOM),
        ShortcutItem::Group(_) => line + px(GROUP_TOP + HEADING_BOTTOM),
        ShortcutItem::Row(_) => line + px(2.0 * ROW_PADDING),
        ShortcutItem::Clash(_) => line,
    }
}

impl Render for ShortcutsPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .h(self.height)
            .px(px(PAGE_X))
            .py(px(PAGE_Y))
            .gap(px(10.0))
            .type_role(TypeRole::BODY, cx)
            .text_align_for(self.i18n.read(cx).direction())
            .child(self.filters(window, cx))
            .child(self.list(cx))
            .child(self.buttons(cx))
            .child(self.capture.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_i18n::I18n;

    fn row(id: i32, window: HotkeyWindow) -> ShortcutEditorRow {
        ShortcutEditorRow {
            raw_index: 0,
            text: String::new(),
            name: String::new(),
            accel: String::new(),
            key: HotkeyKey { id, window },
            key_modified: false,
            text_modified: false,
            block: HiddenBlockState::None,
            in_block: false,
            clashes: Vec::new(),
        }
    }

    #[test]
    fn headings_appear_once_per_area_and_group_and_never_repeat_the_area() {
        use ShortcutItem::{Area, Columns, Group, Row};
        let i18n = I18n::bundled();
        let groups = ShortcutGroups::build(&default_menu_bar(), |id| i18n.get(id).into_owned());
        let names = ShortcutNames {
            areas: [(HotkeyWindow::NodeGraph, "Node graph".to_owned())].into(),
            ..ShortcutNames::default()
        };
        let insert = row(4514, HotkeyWindow::Grid);
        let insert_group = groups.group_of(insert.key).unwrap();
        let rows = [
            insert,
            row(4515, HotkeyWindow::Grid),
            row(6001, HotkeyWindow::NodeGraph),
            row(FIRST_SCRIPT_HOTKEY_ID, HotkeyWindow::Global),
        ];
        assert_eq!(
            list_items(&rows, &groups, &names),
            [
                Columns,
                Area(ShortcutArea::Window(HotkeyWindow::Grid)),
                Group(insert_group),
                Row(0),
                Row(1),
                Area(ShortcutArea::Window(HotkeyWindow::NodeGraph)),
                Row(2),
                Area(ShortcutArea::Automation),
                Row(3),
            ]
        );
    }
}
