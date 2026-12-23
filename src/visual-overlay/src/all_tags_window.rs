use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, CursorStyle, Div, Entity, EntityId, FocusHandle,
    Focusable, FontWeight, Global, HighlightStyle, IntoElement, KeyDownEvent, MouseButton, Pixels,
    Point, Render, ScrollHandle, SharedString, Stateful, StyledText, Subscription, WeakEntity,
    Window, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_shell::{
    CommandRegistry, DialogContent, DialogWindowHandle, DialogWindowSpec, I18nHandle, Modality,
    WorkspaceHandle, open_dialog_window,
};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{
    AllTagsCheck, AllTagsEdition, AllTagsNumber, Tier, all_tags_names, all_tags_sections,
    all_tags_set_preview, all_tags_value_names, default_all_tags, line_text, num_ctrl_text,
};

use crate::controller::VisualToolsHandle;
use crate::dialog_kit::{DialogHandle, combo_box, push_button};
use crate::dialogs::AllTagsEditorState;
use crate::host::editable_session_entity;
use crate::views::{entry_text, translate, translate_count};
use crate::widgets::{
    BoundsCell, MenuEntry, Palette, below, bounds_probe, icon, popup_menu, tip_builder, tool_button,
};

pub(crate) fn register(_reg: &mut CommandRegistry) {}

struct OpenAllTagsEditor(DialogWindowHandle);

impl Global for OpenAllTagsEditor {}

struct LiveEditor(WeakEntity<AllTagsWindow>);

impl Global for LiveEditor {}

pub(crate) fn open_editor(cx: &App) -> Option<Entity<AllTagsWindow>> {
    let editor = cx.try_global::<LiveEditor>()?.0.upgrade()?;
    let view = editor.read(cx);
    let open = match view.host {
        Host::Window => view.handle.borrow().as_ref().is_some_and(|h| h.is_open(cx)),
        Host::Inspector => true,
    };
    open.then_some(editor)
}

pub(crate) fn close_all_tags_editor(cx: &mut App) {
    if let Some(editor) = open_editor(cx) {
        editor.update(cx, |editor, cx| editor.leave(cx));
    }
    if let Some(open) = cx
        .try_global::<OpenAllTagsEditor>()
        .map(|open| open.0.clone())
    {
        open.reject(cx);
    }
}

fn current_state(cx: &mut App) -> Option<AllTagsEditorState> {
    let tools = cx.try_global::<VisualToolsHandle>().cloned()?;
    let row = tools.0.update(cx, |ctrl, cx| ctrl.tags_editor_row(cx));
    let mut state = AllTagsEditorState::open(cx);
    state.edition_mut().select(row);
    Some(state)
}

pub(crate) fn new_inspector_tags(cx: &mut App) -> Option<Entity<AllTagsWindow>> {
    let state = current_state(cx)?;
    Some(cx.new(|cx| AllTagsWindow::new_with_host(state, Host::Inspector, Rc::default(), cx)))
}

/// Opens qt-final's "Edit tags" window for the All tags tool, or raises it when it is open.
pub fn open_all_tags_editor(window: &mut Window, cx: &mut App) -> bool {
    if crate::fullscreen_typesetting::is_active(cx) {
        return crate::fullscreen_typesetting::open_tool(
            crate::fullscreen_typesetting::FullscreenToolKind::Tags,
            cx,
        );
    }
    crate::fullscreen_typesetting::clear_tool(cx);
    if let Some(open) = cx
        .try_global::<OpenAllTagsEditor>()
        .map(|open| open.0.clone())
        && open.is_open(cx)
    {
        open.raise(cx);
        return true;
    }
    let Some(state) = current_state(cx) else {
        return false;
    };
    let handle: DialogHandle = Rc::default();
    let view = cx.new(|cx| AllTagsWindow::new(state, handle.clone(), cx));
    let enter_view = view.downgrade();
    let enter_handle = handle.clone();
    let reject_view = view.downgrade();
    let mut spec = DialogWindowSpec::titled("allTagsEdition", "visual-tools-edit-tags-57277e64");
    spec.modality = Modality::None;
    spec.resizable = true;
    spec.smallest_width = Some(px(918.0));
    spec.smallest_height = Some(px(776.0));
    spec.initial_focus = Some(view.read(cx).focus.clone());
    spec.default_button = Some(view.read(cx).close_focus.clone());
    spec.on_enter = Some(Rc::new(move |_, cx| {
        if let Some(view) = enter_view.upgrade() {
            view.update(cx, |this, cx| this.leave(cx));
        }
        if let Some(handle) = enter_handle.borrow().clone() {
            handle.accept(cx);
        }
    }));
    spec.on_reject = Some(Rc::new(move |_, cx| {
        if let Some(view) = reject_view.upgrade() {
            view.update(cx, |this, cx| this.leave(cx));
        }
    }));
    let Some(opened) = open_dialog_window(window, cx, view, spec) else {
        return false;
    };
    *handle.borrow_mut() = Some(opened.clone());
    cx.set_global(OpenAllTagsEditor(opened));
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Field {
    Search,
    Name,
    Tag,
    Value(usize),
    Min,
    Max,
    Step,
    Digits,
}

impl Field {
    fn number(self) -> Option<AllTagsNumber> {
        Some(match self {
            Field::Min => AllTagsNumber::Min,
            Field::Max => AllTagsNumber::Max,
            Field::Step => AllTagsNumber::Step,
            Field::Digits => AllTagsNumber::Digits,
            Field::Value(0) => AllTagsNumber::Value0,
            Field::Value(1) => AllTagsNumber::Value1,
            Field::Value(2) => AllTagsNumber::Value2,
            Field::Value(_) => AllTagsNumber::Value3,
            _ => return None,
        })
    }
}

struct Typing {
    field: Field,
    text: String,
    caret: usize,
    all: bool,
}

enum Ask {
    Replace { name: String, taken: String },
    Restore,
}

enum Row {
    Header {
        section: i32,
        count: usize,
        folded: bool,
    },
    Item(usize),
}

type Pick = Rc<dyn Fn(usize, &mut AllTagsWindow, &mut Context<AllTagsWindow>)>;

const STEP_IDS: [&str; 17] = [
    "visual-tools-rename-tag",
    "visual-tools-edit-tag",
    "visual-tools-edit-range",
    "visual-tools-edit-step",
    "visual-tools-edit-decimal-places",
    "visual-tools-change-count",
    "visual-tools-edit-starting-value",
    "visual-tools-change-change-option",
    "visual-tools-change-placing",
    "visual-tools-new-tag",
    "visual-tools-duplicate-tag",
    "visual-tools-delete-tag",
    "visual-tools-replace-tag",
    "visual-tools-restore-default-tags-f59101a1",
    "visual-tools-undo-all-changes",
    "visual-tools-copy-tag",
    "visual-tools-move-tag",
];

const CHANGE_IDS: [&str; 4] = [
    "visual-tools-set",
    "visual-tools-add",
    "visual-tools-multiply",
    "visual-tools-gradient",
];

const PLACING: [&str; 3] = [
    "At the cursor",
    "At the start of the text",
    "Clip rectangle with \\t animation",
];
const MULTIPLY: [&str; 2] = ["Set by line number", "Add by line number"];
const GRADIENT: [&str; 4] = [
    "Across characters, increasing",
    "Across characters, decreasing",
    "Across lines, increasing",
    "Across lines, decreasing",
];

fn change_of(option: i32) -> usize {
    match option {
        1 => 0,
        0 => 1,
        2 | 3 => 2,
        _ => 3,
    }
}

fn variants_of(change: usize) -> &'static [&'static str] {
    match change {
        0 => &PLACING,
        2 => &MULTIPLY,
        3 => &GRADIENT,
        _ => &[],
    }
}

fn with_arg(cx: &App, id: &'static str, arg: &str) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", arg.to_owned());
    cx.try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).format(id, &args))
        .unwrap_or_else(|| id.to_owned())
}

fn section_name(cx: &App, section: i32) -> SharedString {
    translate(
        cx,
        match section {
            0 => "visual-tools-common",
            1 => "visual-tools-more",
            2 => "visual-tools-your-tags",
            _ => "visual-tools-this-project",
        },
    )
}

fn active_line_text(cx: &App) -> String {
    let Some(entity) = editable_session_entity(cx) else {
        return String::new();
    };
    let session = entity.read(cx).session();
    let document = session.document();
    let line = match session.selection().active {
        Some(id) => document.line(id),
        None => document.lines().next(),
    };
    line.map(|l| line_text(l)).unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Host {
    Window,
    Inspector,
}

/// qt-final `AllTagsEditionDialog`: edits the All tags tool's list of tags, ranges and steps.
pub struct AllTagsWindow {
    host: Host,
    handle: DialogHandle,
    focus: FocusHandle,
    close_focus: FocusHandle,
    state: AllTagsEditorState,
    typing: Option<Typing>,
    search: String,
    errors: HashMap<Field, String>,
    taken: String,
    limit: String,
    more_open: bool,
    advanced_open: bool,
    ask: Option<Ask>,
    more_menu: Option<Point<Pixels>>,
    variant_menu: Option<Point<Pixels>>,
    more_cell: BoundsCell,
    variant_cell: BoundsCell,
    list_scroll: ScrollHandle,
    scroll_pending: bool,
    session: Option<(EntityId, Subscription)>,
    _subs: Vec<Subscription>,
}

impl Focusable for AllTagsWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl AllTagsWindow {
    fn new(state: AllTagsEditorState, handle: DialogHandle, cx: &mut Context<Self>) -> Self {
        Self::new_with_host(state, Host::Window, handle, cx)
    }

    fn new_with_host(
        state: AllTagsEditorState,
        host: Host,
        handle: DialogHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = Vec::new();
        if let Some(tools) = cx.try_global::<VisualToolsHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&tools, |_, _, cx| cx.notify()));
        }
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
        }
        let mut this = Self {
            host,
            handle,
            focus: cx.focus_handle(),
            close_focus: cx.focus_handle().tab_stop(true),
            state,
            typing: None,
            search: String::new(),
            errors: HashMap::new(),
            taken: String::new(),
            limit: String::new(),
            more_open: false,
            advanced_open: false,
            ask: None,
            more_menu: None,
            variant_menu: None,
            more_cell: BoundsCell::default(),
            variant_cell: BoundsCell::default(),
            list_scroll: ScrollHandle::new(),
            scroll_pending: true,
            session: None,
            _subs: subs,
        };
        this.open_more_for_selection();
        cx.set_global(LiveEditor(cx.weak_entity()));
        this
    }

    pub(crate) fn set_placing_of(&mut self, name: &str, placing: i32, cx: &mut Context<Self>) {
        let Some(at) = self.edition().tags().iter().position(|t| t.name == name) else {
            return;
        };
        let was = self.edition().selection();
        self.mutate(cx, |edition| {
            edition.select(at as i32);
            edition.set_placing(placing);
            edition.select(was);
        });
        cx.notify();
    }

    pub(crate) fn first_focus(&self) -> FocusHandle {
        self.focus.clone()
    }

    fn is_column(&self) -> bool {
        self.host == Host::Inspector
    }

    fn close_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.host {
            Host::Window => {
                if let Some(handle) = self.handle.borrow().clone() {
                    handle.accept(cx);
                }
            }
            Host::Inspector => crate::fullscreen_typesetting::close_tool(window, cx),
        }
    }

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

    fn edition(&self) -> &AllTagsEdition {
        self.state.edition()
    }

    fn mutate<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut AllTagsEdition) -> R) -> R {
        let before = self.edition().tags().to_vec();
        let out = f(self.state.edition_mut());
        if self.edition().tags() != before.as_slice() {
            self.state.sync_to_controller(cx);
        }
        out
    }

    fn show_fields(&mut self) {
        self.errors.clear();
    }

    fn open_more_for_selection(&mut self) {
        let sel = self.edition().selection();
        if sel < 0 || !self.search.is_empty() {
            return;
        }
        let sections = all_tags_sections(self.edition().tags());
        if sections.get(sel as usize) == Some(&1) {
            self.more_open = true;
        }
    }

    fn model_text(&self, field: Field) -> String {
        let t = self.edition().current();
        match field {
            Field::Search => self.search.clone(),
            Field::Name => t.name.clone(),
            Field::Tag => t.tag.clone(),
            Field::Value(i) => num_ctrl_text(f64::from(t.values[i.min(3)])),
            Field::Min => num_ctrl_text(f64::from(t.range_min)),
            Field::Max => num_ctrl_text(f64::from(t.range_max)),
            Field::Step => num_ctrl_text(f64::from(t.step)),
            Field::Digits => t.digits_after_dot.to_string(),
        }
    }

    fn check_text(&self, check: AllTagsCheck, field: Field, cx: &App) -> String {
        let t = |id: &'static str| translate(cx, id).to_string();
        match check {
            AllTagsCheck::Ok => String::new(),
            AllTagsCheck::Empty if field == Field::Tag => {
                t("visual-tools-type-the-tag-without-the")
            }
            AllTagsCheck::Empty => t("visual-tools-type-a-name"),
            AllTagsCheck::Taken => {
                with_arg(cx, "visual-tools-another-tag-is-named-press", &self.taken)
            }
            AllTagsCheck::TakenLastUsable => {
                with_arg(cx, "visual-tools-another-tag-is-named-fill", &self.taken)
            }
            AllTagsCheck::Separator if field == Field::Tag => t("visual-tools-a-tag-can-t-contain"),
            AllTagsCheck::Separator => t("visual-tools-a-name-can-t-contain-7a7ed758"),
            AllTagsCheck::NotANumber => t("visual-tools-type-a-number"),
            AllTagsCheck::OutOfRange if field == Field::Digits => {
                t("visual-tools-type-a-whole-number-from")
            }
            AllTagsCheck::OutOfRange => t("visual-tools-type-a-number-from-10000"),
            AllTagsCheck::MaxNotAboveMin => {
                with_arg(cx, "visual-tools-the-maximum-must-be-greater", &self.limit)
            }
            AllTagsCheck::MinNotBelowMax => {
                with_arg(cx, "visual-tools-the-minimum-must-be-less", &self.limit)
            }
            AllTagsCheck::StepNotPositive => t("visual-tools-the-step-must-be-greater"),
            AllTagsCheck::StepTooLarge => {
                with_arg(cx, "visual-tools-the-step-must-be-at", &self.limit)
            }
        }
    }

    fn apply_text(&mut self, field: Field, text: &str, cx: &mut Context<Self>) -> AllTagsCheck {
        match field {
            Field::Search => AllTagsCheck::Ok,
            Field::Name => {
                if text == self.edition().current().name {
                    return AllTagsCheck::Ok;
                }
                let mut taken = String::new();
                let check = self.mutate(cx, |e| e.set_name(text, Some(&mut taken)));
                self.taken = taken;
                check
            }
            Field::Tag => {
                if text.trim_start_matches('\\') == self.edition().current().tag {
                    return AllTagsCheck::Ok;
                }
                self.mutate(cx, |e| e.set_tag(text))
            }
            _ => {
                let Some(number) = field.number() else {
                    return AllTagsCheck::NotANumber;
                };
                if text == self.model_text(field) {
                    return AllTagsCheck::Ok;
                }
                let mut limit = 0.0f32;
                let check = self.mutate(cx, |e| e.set_number(number, text, Some(&mut limit)));
                self.limit = num_ctrl_text(f64::from(limit));
                check
            }
        }
    }

    fn edited(&mut self, cx: &mut Context<Self>) {
        let Some(typing) = &self.typing else {
            return;
        };
        let (field, text) = (typing.field, typing.text.clone());
        if field == Field::Search {
            self.search = text;
            self.scroll_pending = true;
            return;
        }
        let check = self.apply_text(field, &text, cx);
        let message = self.check_text(check, field, cx);
        if message.is_empty() {
            self.errors.remove(&field);
        } else {
            self.errors.insert(field, message);
        }
    }

    fn begin(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        if self.typing.as_ref().is_some_and(|t| t.field == field) {
            return;
        }
        self.leave(cx);
        if self.ask.is_some() {
            cx.notify();
            return;
        }
        let text = self.model_text(field);
        self.typing = Some(Typing {
            field,
            caret: text.len(),
            text,
            all: false,
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn leave(&mut self, cx: &mut Context<Self>) {
        let Some(typing) = self.typing.take() else {
            return;
        };
        match typing.field {
            Field::Search => {}
            Field::Name => self.name_left(typing.text, cx),
            field => {
                self.mutate(cx, AllTagsEdition::end_typing);
                self.errors.remove(&field);
            }
        }
    }

    fn name_left(&mut self, text: String, cx: &mut Context<Self>) {
        if !self.errors.contains_key(&Field::Name) {
            self.mutate(cx, AllTagsEdition::end_typing);
            return;
        }
        let mut taken = String::new();
        let check = self.mutate(cx, |e| e.set_name(&text, Some(&mut taken)));
        if check != AllTagsCheck::Taken {
            self.show_fields();
            return;
        }
        self.ask = Some(Ask::Replace { name: text, taken });
    }

    fn answer(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.ask.take() else {
            return;
        };
        match ask {
            Ask::Replace { name, .. } if accept => {
                self.mutate(cx, |e| e.replace_named(&name));
                self.show_fields();
            }
            Ask::Replace { name, .. } => {
                self.typing = Some(Typing {
                    field: Field::Name,
                    caret: name.len(),
                    text: name,
                    all: true,
                });
                window.focus(&self.focus, cx);
            }
            Ask::Restore if accept => {
                self.mutate(cx, AllTagsEdition::restore_defaults);
                self.show_fields();
            }
            Ask::Restore => {}
        }
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index as i32 == self.edition().selection() {
            return;
        }
        self.state.edition_mut().select(index as i32);
        self.show_fields();
        self.open_more_for_selection();
        self.scroll_pending = true;
        cx.notify();
    }

    fn undo(&mut self, cx: &mut Context<Self>) {
        self.leave(cx);
        self.state.undo(cx);
        self.show_fields();
        cx.notify();
    }

    fn redo(&mut self, cx: &mut Context<Self>) {
        self.leave(cx);
        self.state.redo(cx);
        self.show_fields();
        cx.notify();
    }

    fn add_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
        self.search.clear();
        self.mutate(cx, |e| e.add_tag(Tier::Mine));
        self.show_fields();
        self.scroll_pending = true;
        self.begin(Field::Tag, window, cx);
    }

    fn rows(&self) -> Vec<Row> {
        let tags = self.edition().tags();
        let query = self.search.trim().to_lowercase();
        if !query.is_empty() {
            return tags
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    t.name.to_lowercase().contains(&query) || t.tag.to_lowercase().contains(&query)
                })
                .map(|(i, _)| Row::Item(i))
                .collect();
        }
        let sections = all_tags_sections(tags);
        let mut rows = Vec::new();
        for section in [0, 1, 2] {
            let inside: Vec<usize> = (0..tags.len())
                .filter(|&i| sections[i] == section && tags[i].mark.tier == Tier::Mine)
                .collect();
            if inside.is_empty() {
                continue;
            }
            let folded = section == 1 && !self.more_open;
            rows.push(Row::Header {
                section,
                count: inside.len(),
                folded,
            });
            if !folded {
                rows.extend(inside.into_iter().map(Row::Item));
            }
        }
        rows
    }

    fn step_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let rows = self.rows();
        let sel = self.edition().selection();
        let at = rows
            .iter()
            .position(|r| matches!(r, Row::Item(i) if *i as i32 == sel))
            .map_or(-1, |r| r as isize);
        let mut r = at + step;
        while r >= 0 && (r as usize) < rows.len() {
            if let Row::Item(i) = rows[r as usize] {
                self.select(i, cx);
                return;
            }
            r += step;
        }
    }

    fn select_first_found(&mut self, cx: &mut Context<Self>) {
        if let Some(i) = self.rows().iter().find_map(|r| match r {
            Row::Item(i) => Some(*i),
            Row::Header { .. } => None,
        }) {
            self.select(i, cx);
        }
    }

    fn field_order(&self) -> Vec<Field> {
        let mut order = vec![Field::Search, Field::Name, Field::Tag];
        let count = usize::from(self.edition().current().num_of_values).clamp(1, 4);
        order.extend((0..count).map(Field::Value));
        if self.advanced_open {
            order.extend([Field::Min, Field::Max, Field::Step, Field::Digits]);
        }
        order
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        let ctrl = m.control || m.platform;
        let key = ks.key.as_str();
        if self.ask.is_some() {
            if matches!(key, "escape" | "enter") {
                self.answer(false, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        if self.more_menu.is_some() || self.variant_menu.is_some() {
            if key == "escape" {
                self.more_menu = None;
                self.variant_menu = None;
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if ctrl && (key == "z" || key == "y") {
            if key == "y" || m.shift {
                self.redo(cx);
            } else {
                self.undo(cx);
            }
            cx.stop_propagation();
            return;
        }
        if key == "escape" {
            if self.is_column() {
                self.leave(cx);
                self.close_editor(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if key == "tab" {
            let order = self.field_order();
            let at = self
                .typing
                .as_ref()
                .and_then(|t| order.iter().position(|f| *f == t.field));
            let next = match (at, m.shift) {
                (Some(i), false) => order[(i + 1) % order.len()],
                (Some(i), true) => order[(i + order.len() - 1) % order.len()],
                (None, _) => order[0],
            };
            self.begin(next, window, cx);
            cx.stop_propagation();
            return;
        }
        let Some(typing) = self.typing.as_mut() else {
            match key {
                "up" => self.step_selection(-1, cx),
                "down" => self.step_selection(1, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        };
        let field = typing.field;
        let mut changed = false;
        match key {
            "enter" => {
                if field == Field::Search {
                    self.select_first_found(cx);
                } else {
                    self.leave(cx);
                }
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "down" if field == Field::Search => {
                self.typing = None;
                cx.notify();
                cx.stop_propagation();
                return;
            }
            "backspace" | "delete" if typing.all => {
                typing.text.clear();
                typing.caret = 0;
                typing.all = false;
                changed = true;
            }
            "backspace" => {
                if let Some(c) = typing.text[..typing.caret].chars().next_back() {
                    typing.caret -= c.len_utf8();
                    typing.text.remove(typing.caret);
                    changed = true;
                }
            }
            "delete" => {
                if typing.caret < typing.text.len() {
                    typing.text.remove(typing.caret);
                    changed = true;
                }
            }
            "left" => {
                typing.all = false;
                if let Some(c) = typing.text[..typing.caret].chars().next_back() {
                    typing.caret -= c.len_utf8();
                }
            }
            "right" => {
                typing.all = false;
                if let Some(c) = typing.text[typing.caret..].chars().next() {
                    typing.caret += c.len_utf8();
                }
            }
            "home" => {
                typing.all = false;
                typing.caret = 0;
            }
            "end" => {
                typing.all = false;
                typing.caret = typing.text.len();
            }
            "a" if ctrl => {
                typing.all = true;
                typing.caret = typing.text.len();
            }
            _ => {
                let Some(ch) = ks.key_char.as_deref().filter(|c| !ctrl && !c.is_empty()) else {
                    return;
                };
                if ch.chars().any(char::is_control) {
                    return;
                }
                if typing.all {
                    typing.text.clear();
                    typing.caret = 0;
                    typing.all = false;
                }
                typing.text.insert_str(typing.caret, ch);
                typing.caret += ch.len();
                changed = true;
            }
        }
        if changed {
            self.edited(cx);
        }
        cx.notify();
        cx.stop_propagation();
    }
}

fn field_error(text: &str, p: &Palette, window: &Window, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .child(
            div()
                .pt(px(1.0))
                .children(icon("notice-error", 14.0, p.roles.danger(), window, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(p.danger)
                .child(SharedString::from(text.to_owned())),
        )
}

fn row_label(text: SharedString, p: &Palette) -> Div {
    div()
        .w(px(80.0))
        .flex_shrink_0()
        .flex()
        .justify_end()
        .text_color(p.muted)
        .child(text)
}

fn form_row(label: Option<SharedString>, content: impl IntoElement, p: &Palette) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(match label {
            Some(text) => row_label(text, p),
            None => div().w(px(80.0)).flex_shrink_0(),
        })
        .child(content)
}

fn icon_text_button(
    id: &'static str,
    role: &str,
    text: SharedString,
    enabled: bool,
    p: &Palette,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let hover = p.hover;
    let tint = if enabled {
        p.roles.text()
    } else {
        p.roles.disabled()
    };
    div()
        .id(id)
        .h(px(24.0))
        .px(px(12.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if enabled { p.control } else { p.line })
        .bg(p.raised)
        .text_color(if enabled { p.text } else { p.disabled })
        .when(enabled, move |d| d.hover(move |s| s.bg(hover)))
        .a11y_button(text.clone())
        .children(icon(role, 16.0, tint, window, cx))
        .child(text)
}

impl AllTagsWindow {
    fn text_field(
        &self,
        id: &'static str,
        field: Field,
        width: Option<f32>,
        mono: bool,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let p = &Palette::of(cx);
        let active = self.typing.as_ref().filter(|t| t.field == field);
        let border = if active.is_some() {
            p.accent
        } else if enabled {
            p.control
        } else {
            p.line
        };
        let mut el = div()
            .id(id)
            .h(px(24.0))
            .px(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(border)
            .bg(p.field)
            .text_color(if enabled { p.text } else { p.disabled });
        el = match width {
            Some(w) => el.w(px(w)).flex_shrink_0(),
            None => el.w_full(),
        };
        if mono {
            el = el.font_family("monospace");
        }
        match active {
            Some(t) if t.all && !t.text.is_empty() => {
                el = el.child(div().bg(p.select).child(SharedString::from(t.text.clone())));
            }
            Some(t) => {
                el = el
                    .child(SharedString::from(t.text[..t.caret].to_owned()))
                    .child(div().w(px(1.0)).h(px(16.0)).flex_shrink_0().bg(p.text))
                    .child(SharedString::from(t.text[t.caret..].to_owned()));
            }
            None => {
                let text = self.model_text(field);
                if text.is_empty() && field == Field::Search {
                    el = el.child(
                        div()
                            .text_color(p.muted)
                            .child(translate(cx, "visual-tools-search-tags")),
                    );
                } else {
                    el = el.child(SharedString::from(text));
                }
            }
        }
        if enabled {
            el = el.cursor(CursorStyle::IBeam).on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.begin(field, window, cx);
                }),
            );
        }
        el
    }

    fn segmented(
        &self,
        id: &'static str,
        cells: Vec<(SharedString, Option<SharedString>)>,
        current: usize,
        fill_and_wrap: bool,
        on_pick: Pick,
        cx: &mut Context<Self>,
    ) -> Div {
        let p = &Palette::of(cx);
        let enabled = !self.edition().read_only();
        let widest = cells
            .iter()
            .map(|(l, _)| l.chars().count())
            .max()
            .unwrap_or(1);
        let cell_w = (widest as f32 * 7.2 + 20.0).ceil();
        let mut group = div()
            .when(fill_and_wrap, |d| {
                d.w_full()
                    .min_h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .items_stretch()
            })
            .when(!fill_and_wrap, |d| {
                d.h(px(ThemeMetrics::CONTROL_HEIGHT)).flex_shrink_0()
            })
            .flex()
            .flex_row()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if enabled { p.control } else { p.line })
            .overflow_hidden();
        for (i, (label, tip)) in cells.into_iter().enumerate() {
            let checked = i == current;
            let raised = p.raised;
            let mut cell = div()
                .id((id, i))
                .flex()
                .items_center()
                .justify_center()
                .text_color(if enabled { p.text } else { p.disabled })
                .when(fill_and_wrap, |d| {
                    d.flex_1()
                        .min_w_0()
                        .px(px(4.0))
                        .py(px(3.0))
                        .text_center()
                        .child(
                            div()
                                .w_full()
                                .text_center()
                                .line_clamp(2)
                                .child(label.clone()),
                        )
                })
                .when(!fill_and_wrap, |d| {
                    d.w(px(cell_w)).h_full().child(label.clone())
                })
                .when(i > 0, |d| d.border_l_1().border_color(p.line))
                .when(checked, |d| {
                    d.bg(p.select).font_weight(FontWeight::SEMIBOLD)
                })
                .a11y_button(label);
            if enabled && !checked {
                let pick = on_pick.clone();
                cell = cell.hover(move |s| s.bg(raised)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        pick(i, this, cx);
                        cx.notify();
                    },
                ));
            }
            if let Some(tip) = tip {
                cell = cell.tooltip(tip_builder(tip));
            }
            group = group.child(cell);
        }
        group
    }

    fn render_list(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let rows = self.rows();
        let selected = self.edition().selection();
        let raised = p.raised;
        let mut list = div()
            .id("tags-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll)
            .flex()
            .flex_col();
        let mut current_row = None;
        for (r, row) in rows.iter().enumerate() {
            match *row {
                Row::Header {
                    section,
                    count,
                    folded,
                } => {
                    let mut head = div()
                        .id(("tags-section", r))
                        .h(px(28.0))
                        .flex_shrink_0()
                        .px(px(12.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .a11y_button(section_name(cx, section))
                        .children(icon(
                            if folded {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            14.0,
                            p.roles.text(),
                            window,
                            cx,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.muted)
                                .child(section_name(cx, section)),
                        );
                    if section == 1 {
                        head = head
                            .child(
                                div()
                                    .text_color(p.muted)
                                    .child(SharedString::from(count.to_string())),
                            )
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.more_open = !this.more_open;
                                cx.notify();
                            }));
                    }
                    list = list.child(head);
                }
                Row::Item(index) => {
                    let tag = &self.edition().tags()[index];
                    let lit = index as i32 == selected;
                    if lit {
                        current_row = Some(r);
                    }
                    let tag_text = if tag.tag.is_empty() {
                        String::new()
                    } else {
                        format!("\\{}", tag.tag)
                    };
                    list = list.child(
                        div()
                            .id(("tags-row", index))
                            .relative()
                            .h(px(30.0))
                            .flex_shrink_0()
                            .pl(px(6.0))
                            .pr(px(7.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .when(lit, |d| {
                                d.bg(p.select).child(
                                    div()
                                        .absolute()
                                        .left_0()
                                        .top_0()
                                        .bottom_0()
                                        .w(px(3.0))
                                        .bg(p.accent),
                                )
                            })
                            .when(!lit, move |d| d.hover(move |s| s.bg(raised)))
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .when(lit, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    .text_color(if tag.mark.hidden { p.muted } else { p.text })
                                    .child(SharedString::from(tag.name.clone())),
                            )
                            .child(
                                div()
                                    .text_color(p.muted)
                                    .font_family("monospace")
                                    .child(SharedString::from(tag_text)),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| this.select(index, cx))),
                    );
                }
            }
        }
        if self.scroll_pending {
            self.scroll_pending = false;
            if let Some(r) = current_row {
                self.list_scroll.scroll_to_item(r);
            }
        }
        let can_remove = self.edition().can_remove();
        let new_tag = translate(cx, "visual-tools-new-tag");
        let duplicate = translate(cx, "visual-tools-duplicate");
        let delete_tip = if can_remove {
            translate(cx, "visual-tools-delete")
        } else {
            translate(cx, "visual-tools-the-list-keeps-at-least-b760863c")
        };
        let more = translate(cx, "visual-tools-more-options");
        let more_cell = self.more_cell.clone();
        let footer = div()
            .m(px(4.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(2.0))
            .child(
                tool_button("tags-add", "add", 24.0, false, true, window, cx)
                    .a11y_button(new_tag.clone())
                    .tooltip(tip_builder(new_tag))
                    .on_click(cx.listener(|this, _, window, cx| this.add_tag(window, cx))),
            )
            .child(
                tool_button("tags-duplicate", "duplicate", 24.0, false, true, window, cx)
                    .a11y_button(duplicate.clone())
                    .tooltip(tip_builder(duplicate))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.mutate(cx, AllTagsEdition::duplicate);
                        this.show_fields();
                        this.scroll_pending = true;
                        cx.notify();
                    })),
            )
            .child({
                let button =
                    tool_button("tags-delete", "delete", 24.0, false, can_remove, window, cx)
                        .a11y_button(translate(cx, "visual-tools-delete"))
                        .tooltip(tip_builder(delete_tip));
                if can_remove {
                    button.on_click(cx.listener(|this, _, _, cx| {
                        this.mutate(cx, AllTagsEdition::remove);
                        this.show_fields();
                        this.scroll_pending = true;
                        cx.notify();
                    }))
                } else {
                    button
                }
            })
            .child(div().flex_1())
            .child(
                tool_button(
                    "tags-more",
                    "panel-menu",
                    24.0,
                    self.more_menu.is_some(),
                    true,
                    window,
                    cx,
                )
                .relative()
                .child(bounds_probe(self.more_cell.clone(), None))
                .a11y_button(more.clone())
                .tooltip(tip_builder(more))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.more_menu = Some(below(more_cell.get()));
                    cx.notify();
                })),
            );
        let box_el = if self.is_column() {
            div().w_full().h(px(240.0))
        } else {
            div().w(px(250.0)).h_full()
        };
        box_el
            .flex_shrink_0()
            .bg(p.field)
            .border_1()
            .border_color(p.line)
            .flex()
            .flex_col()
            .child(div().m(px(6.0)).child(self.text_field(
                "tags-search",
                Field::Search,
                None,
                false,
                true,
                cx,
            )))
            .child(list)
            .child(div().h(px(1.0)).bg(p.line))
            .child(footer)
    }

    fn render_detail(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let column_mode = self.is_column();
        let current = self.edition().current().clone();
        let enabled = !self.edition().read_only();
        let count = usize::from(current.num_of_values).clamp(1, 4);
        let value_names = all_tags_value_names(&current);
        let error =
            |f: &[Field]| -> Option<String> { f.iter().find_map(|f| self.errors.get(f).cloned()) };

        let mut col = div()
            .w_full()
            .when(!column_mode, |d| d.px(px(20.0)))
            .flex()
            .flex_col()
            .gap(px(8.0));
        if !enabled {
            col = col.child(div().text_color(p.muted).child(translate(
                cx,
                "visual-tools-hidden-by-the-project-s-f9cf3edb",
            )));
        }

        let mut grid = div().flex().flex_col().gap(px(8.0));
        let name_field = if column_mode {
            div().flex_1().min_w_0().child(self.text_field(
                "tags-name",
                Field::Name,
                None,
                false,
                enabled,
                cx,
            ))
        } else {
            div().child(self.text_field("tags-name", Field::Name, Some(220.0), false, enabled, cx))
        };
        grid = grid.child(form_row(
            Some(translate(cx, "visual-tools-name")),
            name_field,
            p,
        ));
        if let Some(e) = error(&[Field::Name]) {
            grid = grid.child(form_row(None, field_error(&e, p, window, cx), p));
        }
        let tag_field = if column_mode {
            div()
                .flex_1()
                .min_w_0()
                .max_w(px(160.0))
                .child(self.text_field("tags-code", Field::Tag, None, true, enabled, cx))
        } else {
            div().child(self.text_field("tags-code", Field::Tag, Some(160.0), true, enabled, cx))
        };
        grid = grid.child(form_row(
            Some(translate(cx, "visual-tools-tag")),
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .child(
                    div()
                        .mr(px(2.0))
                        .text_color(p.muted)
                        .font_family("monospace")
                        .child("\\"),
                )
                .child(tag_field),
            p,
        ));
        if let Some(e) = error(&[Field::Tag]) {
            grid = grid.child(form_row(None, field_error(&e, p, window, cx), p));
        }
        let mut values = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(8.0));
        for (i, name) in value_names.iter().enumerate().take(count) {
            values = values.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(SharedString::from(name.clone())),
                    )
                    .child(self.text_field(
                        ["tags-value0", "tags-value1", "tags-value2", "tags-value3"][i],
                        Field::Value(i),
                        Some(70.0),
                        true,
                        enabled,
                        cx,
                    )),
            );
        }
        grid = grid.child(form_row(
            Some(translate(cx, "visual-tools-default")),
            values,
            p,
        ));
        if let Some(e) = error(&[
            Field::Value(0),
            Field::Value(1),
            Field::Value(2),
            Field::Value(3),
        ]) {
            grid = grid.child(form_row(None, field_error(&e, p, window, cx), p));
        }
        col = col.child(grid);

        let open = self.advanced_open;
        col = col
            .child(div().mt(px(6.0)).h(px(1.0)).mb(px(4.0)).bg(p.line))
            .child(
                div()
                    .id("tags-advanced")
                    .h(px(20.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .a11y_button(translate(cx, "visual-tools-advanced"))
                    .children(icon(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        16.0,
                        p.roles.text(),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .font_weight(FontWeight::BOLD)
                            .child(translate(cx, "visual-tools-advanced")),
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced_open = !this.advanced_open;
                        cx.notify();
                    })),
            );
        if open {
            let mut adv = div().flex().flex_col().gap(px(8.0));
            adv = adv.child(form_row(
                Some(translate(cx, "visual-tools-range")),
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.text_field("tags-min", Field::Min, Some(80.0), true, enabled, cx))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(translate(cx, "visual-tools-to-1c55753d")),
                    )
                    .child(self.text_field("tags-max", Field::Max, Some(80.0), true, enabled, cx)),
                p,
            ));
            if let Some(e) = error(&[Field::Min, Field::Max]) {
                adv = adv.child(form_row(None, field_error(&e, p, window, cx), p));
            }
            adv = adv.child(form_row(
                Some(translate(cx, "visual-tools-step")),
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.text_field("tags-step", Field::Step, Some(80.0), true, enabled, cx))
                    .child(
                        div()
                            .when(!column_mode, |d| d.ml(px(10.0)))
                            .text_color(p.muted)
                            .child(translate(cx, "visual-tools-decimal-places")),
                    )
                    .child(self.text_field(
                        "tags-digits",
                        Field::Digits,
                        Some(52.0),
                        true,
                        enabled,
                        cx,
                    )),
                p,
            ));
            if let Some(e) = error(&[Field::Step, Field::Digits]) {
                adv = adv.child(form_row(None, field_error(&e, p, window, cx), p));
            }
            let count_cells: Vec<(SharedString, Option<SharedString>)> = (1..=4usize)
                .map(|n| {
                    (
                        SharedString::from(n.to_string()),
                        Some(SharedString::from(translate_count(
                            cx,
                            "visual-tools-the-tag-takes-value-s",
                            n,
                        ))),
                    )
                })
                .collect();
            adv = adv.child(form_row(
                Some(translate(cx, "visual-tools-count")),
                self.segmented(
                    "tags-count",
                    count_cells,
                    count - 1,
                    false,
                    Rc::new(
                        |i: usize, this: &mut AllTagsWindow, cx: &mut Context<AllTagsWindow>| {
                            this.mutate(cx, |e| e.set_count(i as i32 + 1));
                        },
                    ),
                    cx,
                ),
                p,
            ));
            let change = change_of(current.tag_mode);
            let variants = variants_of(change);
            let variant = match change {
                0 => i32::from(current.mode),
                2 => current.tag_mode - 2,
                3 => current.tag_mode - 4,
                _ => -1,
            };
            let mut starts = div()
                .when(column_mode, |d| d.flex_1().min_w_0())
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    self.segmented(
                        "tags-change",
                        CHANGE_IDS
                            .iter()
                            .map(|id| (translate(cx, id), None))
                            .collect(),
                        change,
                        column_mode,
                        Rc::new(
                            |i: usize,
                             this: &mut AllTagsWindow,
                             cx: &mut Context<AllTagsWindow>| {
                                let option = [1, 0, 2, 4][i.min(3)];
                                this.mutate(cx, |e| e.set_change_option(option));
                            },
                        ),
                        cx,
                    ),
                );
            if !variants.is_empty() {
                let text = variants
                    .get(variant.max(0) as usize)
                    .map(|v| entry_text(v, cx))
                    .unwrap_or_default();
                let cell = self.variant_cell.clone();
                let mut combo = combo_box(
                    "tags-variant",
                    SharedString::from(text),
                    280.0,
                    self.variant_menu.is_some(),
                    p,
                )
                .when(column_mode, |d| d.w_full())
                .relative()
                .child(bounds_probe(self.variant_cell.clone(), None));
                if enabled {
                    combo = combo.on_click(cx.listener(move |this, _, _, cx| {
                        this.variant_menu = Some(below(cell.get()));
                        cx.notify();
                    }));
                }
                starts = starts.child(combo);
            }
            adv = adv.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(12.0))
                    .child(
                        div()
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .flex()
                            .items_center()
                            .child(row_label(translate(cx, "visual-tools-starts-on"), p)),
                    )
                    .child(starts),
            );
            col = col.child(adv);
        }

        col = col
            .child(div().mt(px(6.0)).h(px(1.0)).bg(p.line))
            .child(
                div()
                    .mt(px(6.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(translate(cx, "visual-tools-preview")),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .child(translate(cx, "visual-tools-in-the-inspector-bar")),
            );

        let change = change_of(current.tag_mode);
        let variants = variants_of(change);
        let variant = match change {
            0 => i32::from(current.mode),
            2 => current.tag_mode - 2,
            3 => current.tag_mode - 4,
            _ => -1,
        };
        let mut summary = translate(cx, CHANGE_IDS[change]).to_string();
        if variant >= 0
            && let Some(v) = variants.get(variant as usize)
        {
            summary.push_str(" · ");
            summary.push_str(&entry_text(v, cx));
        }
        let mut strip =
            div()
                .w_full()
                .py(px(6.0))
                .px(px(10.0))
                .bg(p.raised)
                .border_1()
                .border_color(p.line)
                .overflow_hidden()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .children(icon("tool-all-tags", 16.0, p.roles.text(), window, cx))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(SharedString::from(current.name.clone())),
                )
                .child(div().text_color(p.muted).font_family("monospace").child(
                    SharedString::from(if current.tag.is_empty() {
                        String::new()
                    } else {
                        format!("\\{}", current.tag)
                    }),
                ));
        for i in 0..count {
            strip = strip.child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(4.0))
                    .child(div().text_color(p.muted).child(SharedString::from(
                        value_names.get(i).cloned().unwrap_or_default(),
                    )))
                    .child(
                        div()
                            .font_family("monospace")
                            .child(SharedString::from(self.model_text(Field::Value(i)))),
                    ),
            );
        }
        strip = strip.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(p.muted)
                .child(SharedString::from(summary)),
        );

        let line = active_line_text(cx);
        let (before, tag, after) = if current.tag.is_empty() {
            ("{".to_owned(), String::new(), format!("}}{line}"))
        } else {
            let preview = all_tags_set_preview(&current, &line);
            (preview.before, preview.tag, preview.after)
        };
        let start = before.len();
        let end = start + tag.len();
        let writes = StyledText::new(SharedString::from(format!("{before}{tag}{after}")))
            .with_highlights(vec![(
                start..end,
                HighlightStyle {
                    color: Some(p.accent.into()),
                    font_weight: Some(FontWeight::BOLD),
                    ..Default::default()
                },
            )]);

        col.child(strip)
            .child(
                div()
                    .mt(px(4.0))
                    .text_color(p.muted)
                    .child(translate(cx, "visual-tools-set-writes-on-the-active")),
            )
            .child(
                div()
                    .w_full()
                    .px(px(8.0))
                    .py(px(5.0))
                    .bg(p.field)
                    .border_1()
                    .border_color(p.line)
                    .font_family("monospace")
                    .line_clamp(3)
                    .child(writes),
            )
            .child(div().h(px(8.0)))
    }

    fn render_ask(
        &self,
        ask: &Ask,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = |id: &'static str| translate(cx, id);
        let (text, detail, accept, reject) = match ask {
            Ask::Replace { name, taken } => (
                with_arg(cx, "visual-tools-replace-the-tag", taken),
                with_arg(cx, "visual-tools-takes-its-name-and-its", name),
                t("visual-tools-replace"),
                t("visual-tools-keep-editing"),
            ),
            Ask::Restore => {
                let defaults = all_tags_names(&default_all_tags());
                let own = self
                    .edition()
                    .tags()
                    .iter()
                    .filter(|t| !defaults.contains(&t.name))
                    .count();
                let first = if own > 0 {
                    translate_count(cx, "visual-tools-your-tag-s-are-removed", own)
                } else {
                    t("visual-tools-the-22-default-tags-come").to_string()
                };
                (
                    t("visual-tools-restore-the-default-tags").to_string(),
                    format!("{first} {}", t("visual-tools-undo-brings-yours-back-while")),
                    t("visual-tools-restore-defaults"),
                    t("visual-tools-cancel"),
                )
            }
        };
        let danger = p.danger;
        let raised = p.raised;
        let card = div()
            .w(px(440.0))
            .p(px(20.0))
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .bg(p.panel)
            .border_1()
            .border_color(p.line)
            .shadow_md()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(10.0))
                    .children(icon("notice-warning", 20.0, p.roles.text(), window, cx))
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(SharedString::from(text)),
                    ),
            )
            .child(div().text_color(p.muted).child(SharedString::from(detail)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("tags-ask-accept")
                            .h(px(28.0))
                            .min_w(px(80.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .border_1()
                            .border_color(danger)
                            .bg(raised)
                            .text_color(danger)
                            .a11y_button(accept.clone())
                            .child(accept)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.answer(true, window, cx)),
                            ),
                    )
                    .child(
                        push_button("tags-ask-reject", reject, true, true, p).on_click(
                            cx.listener(|this, _, window, cx| this.answer(false, window, cx)),
                        ),
                    ),
            );
        if self.is_column() {
            let viewport = window.viewport_size();
            return gpui::deferred(
                gpui::anchored()
                    .position_mode(gpui::AnchoredPositionMode::Window)
                    .position(gpui::point(px(0.0), px(0.0)))
                    .child(
                        div()
                            .id("tags-ask")
                            .occlude()
                            .w(viewport.width)
                            .h(viewport.height)
                            .bg(gpui::rgba(0x0000_0059))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(card),
                    ),
            )
            .with_priority(3)
            .into_any_element();
        }
        div()
            .id("tags-ask")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::rgba(0x0000_0059))
            .flex()
            .items_center()
            .justify_center()
            .child(card)
            .into_any_element()
    }
    fn undo_redo_buttons(
        &self,
        p: &Palette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let edition = self.edition();
        let step_text = |step: i32| -> String {
            usize::try_from(step)
                .ok()
                .and_then(|s| STEP_IDS.get(s))
                .map(|id| translate(cx, id).to_string())
                .unwrap_or_default()
        };
        let (can_undo, can_redo) = (edition.can_undo(), edition.can_redo());
        let (undo_step, redo_step) = (
            step_text(edition.undo_step()),
            step_text(edition.redo_step()),
        );
        let mut undo = icon_text_button(
            "tags-undo",
            "undo",
            translate(cx, "visual-tools-undo-cab41851"),
            can_undo,
            p,
            window,
            cx,
        );
        if can_undo {
            undo = undo
                .tooltip(tip_builder(with_arg(
                    cx,
                    "visual-tools-undo-b8788a30",
                    &undo_step,
                )))
                .on_click(cx.listener(|this, _, _, cx| this.undo(cx)));
        }
        let mut redo = icon_text_button(
            "tags-redo",
            "redo",
            translate(cx, "visual-tools-redo-f18ba330"),
            can_redo,
            p,
            window,
            cx,
        );
        if can_redo {
            redo = redo
                .tooltip(tip_builder(with_arg(
                    cx,
                    "visual-tools-redo-35cf688a",
                    &redo_step,
                )))
                .on_click(cx.listener(|this, _, _, cx| this.redo(cx)));
        }
        vec![undo.into_any_element(), redo.into_any_element()]
    }
}

impl Render for AllTagsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_session(cx);
        let p = Palette::of(cx);
        let column_mode = self.is_column();
        let list = self.render_list(&p, window, cx);
        let detail = self.render_detail(&p, window, cx);

        let content = if column_mode {
            let foot = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .children(self.undo_redo_buttons(&p, window, cx));
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(16.0))
                .child(list)
                .child(detail)
                .child(foot)
        } else {
            div()
                .w_full()
                .flex_grow_1()
                .min_h(px(680.0))
                .flex()
                .flex_row()
                .child(list)
                .child(
                    div()
                        .id("tags-detail")
                        .flex_1()
                        .min_w(px(620.0))
                        .h_full()
                        .overflow_y_scroll()
                        .child(detail),
                )
        };

        let mut root = div()
            .id("tags-edition")
            .relative()
            .w_full()
            .when(!self.is_column(), |d| {
                d.flex_grow_1().min_h_0().flex().flex_col()
            })
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.ask.is_none() && this.typing.is_some() {
                        this.leave(cx);
                        cx.notify();
                    }
                }),
            )
            .child(content);

        if let Some(at) = self.more_menu {
            let mut restore =
                MenuEntry::new(translate(cx, "visual-tools-restore-default-tags-8c46aaa2"));
            restore.icon = Some("restore-default".into());
            let mut undo_all = MenuEntry::new(translate(cx, "visual-tools-undo-all-changes"));
            undo_all.icon = Some("undo".into());
            undo_all.separator_before = true;
            let this = cx.entity().downgrade();
            let close = this.clone();
            root = root.child(popup_menu(
                "tags-more-menu",
                at,
                vec![restore, undo_all],
                Rc::new(move |ix, _, cx| {
                    let _ = this.update(cx, |w, cx| {
                        if ix == 0 {
                            w.leave(cx);
                            w.ask = Some(Ask::Restore);
                        } else {
                            w.leave(cx);
                            w.mutate(cx, AllTagsEdition::undo_all);
                            w.show_fields();
                        }
                        cx.notify();
                    });
                }),
                None,
                Rc::new(move |_, cx| {
                    let _ = close.update(cx, |w, cx| {
                        w.more_menu = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }

        if let Some(at) = self.variant_menu {
            let current = self.edition().current();
            let change = change_of(current.tag_mode);
            let variant = match change {
                0 => i32::from(current.mode),
                2 => current.tag_mode - 2,
                3 => current.tag_mode - 4,
                _ => -1,
            };
            let entries = variants_of(change)
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let mut e = MenuEntry::new(entry_text(v, cx));
                    e.checked = Some(i as i32 == variant);
                    e
                })
                .collect();
            let this = cx.entity().downgrade();
            let close = this.clone();
            root = root.child(popup_menu(
                "tags-variant-menu",
                at,
                entries,
                Rc::new(move |ix, _, cx| {
                    let _ = this.update(cx, |w, cx| {
                        let change = change_of(w.edition().current().tag_mode);
                        let ix = ix as i32;
                        if change == 0 {
                            w.mutate(cx, |e| e.set_placing(ix));
                        } else {
                            let base = if change == 2 { 2 } else { 4 };
                            w.mutate(cx, |e| e.set_change_option(base + ix));
                        }
                        cx.notify();
                    });
                }),
                None,
                Rc::new(move |_, cx| {
                    let _ = close.update(cx, |w, cx| {
                        w.variant_menu = None;
                        cx.notify();
                    });
                }),
                window,
                cx,
            ));
        }

        if let Some(ask) = &self.ask {
            root = root.child(self.render_ask(ask, &p, window, cx));
        }
        root
    }
}

impl DialogContent for AllTagsWindow {
    fn leading_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        self.undo_redo_buttons(&p, window, cx)
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = Palette::of(cx);
        let close = push_button(
            "tags-close",
            translate(cx, "visual-tools-close"),
            true,
            true,
            &p,
        )
        .track_focus(&self.close_focus)
        .on_click(cx.listener(|this, _, window, cx| {
            this.leave(cx);
            this.close_editor(window, cx);
        }));
        vec![close.into_any_element()]
    }
}
