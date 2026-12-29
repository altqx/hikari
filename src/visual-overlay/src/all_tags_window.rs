use std::collections::HashMap;
use std::rc::Rc;

use gpui::accesskit;
use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, EntityId, FocusHandle, Focusable,
    FontWeight, HighlightStyle, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, Pixels,
    Point, Render, ScrollHandle, SharedString, StyledText, Subscription, Window, div, prelude::*,
    px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::ControlA11yExt;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    BODY_TEXT, Button, ComboBox, ControlColours, Segment, SegmentedButtons, TextField, TierChip,
    TierTransfer, ToolButton, focus_outline, tab_focused,
};
use hikari_shell::{
    CommandRegistry, DialogButtonRole, DialogContent, DialogSpec, DialogWindowSpec, I18nHandle,
    LayoutDirection, LocaleDirectionExt as _, Modality, WorkspaceHandle, open_dialog_window,
};
use hikari_theme::ThemeMetrics;
use hikari_visual_tools::{
    AllTagsCheck, AllTagsEdition, AllTagsNumber, AllTagsSetting, ClashChoice, Tier, all_tags_names,
    all_tags_sections, all_tags_set_preview, all_tags_value_names, default_all_tags, line_text,
    num_ctrl_text,
};

use crate::dialog_kit::{DialogHandle, InputsHome, ask, history_buttons, question_button};
use crate::dialogs::AllTagsEditorState;
use crate::host::{editable_session_entity, session_entity};
use crate::tiered_editor::{
    EditorWords, TieredEditor, is_menu_key, more_button, new_item_button, open_tier_menu,
    settings_tier,
};
use crate::views::{entry_text, translate, translate_count};
use crate::widgets::{BoundsCell, MenuButton, Palette, icon};
use crate::window_tools::{
    ToolDialog, dialog_opened, open_dialog, set_view_in, shell_of, view_in, visual_tools,
};

pub(crate) fn register(_reg: &mut CommandRegistry) {}

pub(crate) fn open_editor(shell: WindowId, cx: &App) -> Option<Entity<AllTagsWindow>> {
    let editor = view_in::<AllTagsWindow>(shell, cx)?;
    let view = editor.read(cx);
    let open = match view.host {
        Host::Window => view.handle.borrow().as_ref().is_some_and(|h| h.is_open(cx)),
        Host::Inspector => true,
    };
    open.then_some(editor)
}

pub(crate) fn close_all_tags_editor(shell: WindowId, cx: &mut App) {
    if let Some(editor) = open_editor(shell, cx) {
        editor.update(cx, |editor, cx| editor.leave(cx));
    }
    if let Some(open) = open_dialog(shell, ToolDialog::AllTags, cx) {
        open.reject(cx);
    }
}

fn current_state(shell: WindowId, cx: &mut App) -> AllTagsEditorState {
    let tools = visual_tools(shell, cx);
    let row = tools.update(cx, |tools, cx| tools.tags_editor_row(cx));
    let mut state = AllTagsEditorState::open(tools, cx);
    state.edition_mut().select(row);
    state
}

pub(crate) fn new_inspector_tags(shell: WindowId, cx: &mut App) -> Entity<AllTagsWindow> {
    let state = current_state(shell, cx);
    cx.new(|cx| AllTagsWindow::new_with_host(state, Host::Inspector, Rc::default(), cx))
}

/// Opens qt-final's "Edit tags" window for the All tags tool, or raises it when it is open.
pub fn open_all_tags_editor(window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    if crate::fullscreen_typesetting::is_active(shell, cx) {
        return crate::fullscreen_typesetting::open_tool(
            shell,
            crate::fullscreen_typesetting::FullscreenToolKind::Tags,
            cx,
        );
    }
    crate::fullscreen_typesetting::clear_tool(shell, cx);
    if let Some(open) = open_dialog(shell, ToolDialog::AllTags, cx) {
        open.raise(cx);
        return true;
    }
    let state = current_state(shell, cx);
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
    dialog_opened(shell, ToolDialog::AllTags, opened, cx);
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

const FIELDS: [Field; 11] = [
    Field::Search,
    Field::Name,
    Field::Tag,
    Field::Value(0),
    Field::Value(1),
    Field::Value(2),
    Field::Value(3),
    Field::Min,
    Field::Max,
    Field::Step,
    Field::Digits,
];

const PROJECT_SECTION: i32 = 3;

type Inputs = HashMap<Field, Entity<InputState>>;

#[derive(Debug, PartialEq, Eq)]
enum Row {
    Header {
        section: i32,
        count: usize,
        folded: bool,
    },
    Item(usize),
}

fn list_rows(tags: &[AllTagsSetting], query: &str, more_open: bool, has_project: bool) -> Vec<Row> {
    if !query.is_empty() {
        let found = |t: &AllTagsSetting| {
            t.name.to_lowercase().contains(query) || t.tag.to_lowercase().contains(query)
        };
        return (0..tags.len())
            .filter(|&i| found(&tags[i]))
            .map(Row::Item)
            .collect();
    }
    let sections = all_tags_sections(tags);
    let project = has_project.then_some(PROJECT_SECTION);
    let mut rows = Vec::new();
    for section in project.into_iter().chain([0, 1, 2]) {
        let inside: Vec<usize> = (0..tags.len())
            .filter(|&i| match tags[i].mark.tier {
                Tier::Project => section == PROJECT_SECTION,
                Tier::Mine => section == sections[i],
            })
            .collect();
        if inside.is_empty() {
            continue;
        }
        let folded = section == 1 && !more_open;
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

const TITLE: &str = "visual-tools-edit-tags-57277e64";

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

fn active_line_text(shell: WindowId, cx: &App) -> String {
    let Some(entity) = editable_session_entity(shell, cx) else {
        return String::new();
    };
    let session = entity.read(cx).session();
    let document = session.document();
    let line = match session.selection().active {
        Some(id) => document.line(id),
        None => document.lines().next(),
    };
    line.map(|l| line_text(Some(document), l))
        .unwrap_or_default()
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
    advanced_focus: FocusHandle,
    state: AllTagsEditorState,
    home: InputsHome,
    inputs: Inputs,
    _typed: Vec<Subscription>,
    typing: Option<Field>,
    asking: bool,
    search: String,
    errors: HashMap<Field, String>,
    taken: String,
    limit: String,
    fields_stale: bool,
    more_open: bool,
    advanced_open: bool,
    more_menu: MenuButton,
    more_cell: BoundsCell,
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

impl TieredEditor for AllTagsWindow {
    type Item = AllTagsSetting;
    const WORDS: EditorWords = EditorWords {
        clash_dialog: "tagClashes",
        save_list: "tags",
        copy_title: "visual-tools-copy-tag",
        move_title: "visual-tools-move-tag",
        project_has_it: "visual-tools-the-project-already-has-a-987af792",
        you_have_it: "visual-tools-you-already-have-a-tag",
        restore: "visual-tools-restore-default-tags-8c46aaa2",
    };

    fn items(&self) -> &[AllTagsSetting] {
        self.edition().tags()
    }

    fn selection(&self) -> i32 {
        self.edition().selection()
    }

    fn more_menu(&mut self) -> &mut MenuButton {
        &mut self.more_menu
    }

    fn name_settled(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.leave_field(Field::Name, window, cx);
        !self.asking
    }

    fn add_to(&mut self, tier: Tier, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        self.leave(cx);
        self.search.clear();
        self.mutate(cx, |e| e.add_tag(tier));
        self.show_fields();
        self.scroll_pending = true;
        let tag = self.inputs[&Field::Tag].clone();
        tag.update(cx, |tag, cx| tag.focus(window, cx));
        cx.notify();
    }

    fn send(&mut self, transfer: TierTransfer, clash: &ClashChoice, cx: &mut Context<Self>) {
        self.leave(cx);
        let moves = transfer == TierTransfer::Move;
        self.mutate(cx, |e| e.send_to_other_tier(moves, clash, &clash.new_name));
        self.show_fields();
        self.open_more_for_selection();
        self.scroll_pending = true;
        cx.notify();
    }

    fn ask_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave(cx);
        let defaults = all_tags_names(&default_all_tags());
        let tags = self.edition().tags();
        let own = tags.iter().filter(|t| !defaults.contains(&t.name)).count();
        let first = if own > 0 {
            translate_count(cx, "visual-tools-your-tag-s-are-removed", own)
        } else {
            translate(cx, "visual-tools-the-22-default-tags-come").to_string()
        };
        let undo = translate(cx, "visual-tools-undo-brings-yours-back-while");
        let spec = DialogSpec::new("tagsRestore", TITLE)
            .message(translate(cx, "visual-tools-restore-the-default-tags"))
            .detail(format!("{first} {undo}"))
            .buttons(vec![
                question_button(
                    "restore",
                    "visual-tools-restore-defaults",
                    DialogButtonRole::Danger,
                ),
                question_button("cancel", "visual-tools-cancel", DialogButtonRole::Cancel),
            ]);
        ask(spec, window, cx, |this, accepted, _, cx| {
            if accepted {
                this.mutate(cx, AllTagsEdition::restore_defaults);
                this.show_fields();
            }
        });
    }

    fn undo_all(&mut self, cx: &mut Context<Self>) {
        self.leave(cx);
        self.mutate(cx, AllTagsEdition::undo_all);
        self.show_fields();
        cx.notify();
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
        subs.push(cx.observe(state.tools(), |_, _, cx| cx.notify()));
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            subs.push(cx.observe(&ws, |_, _, cx| cx.notify()));
        }
        let mut this = Self {
            host,
            handle,
            focus: cx.focus_handle().tab_stop(true),
            close_focus: cx.focus_handle().tab_stop(true),
            advanced_focus: cx.focus_handle().tab_stop(true),
            state,
            home: InputsHome::default(),
            inputs: Inputs::new(),
            _typed: Vec::new(),
            typing: None,
            asking: false,
            search: String::new(),
            errors: HashMap::new(),
            taken: String::new(),
            limit: String::new(),
            fields_stale: true,
            more_open: false,
            advanced_open: false,
            more_menu: MenuButton::default(),
            more_cell: BoundsCell::default(),
            list_scroll: ScrollHandle::new(),
            scroll_pending: true,
            session: None,
            _subs: subs,
        };
        this.open_more_for_selection();
        set_view_in(this.shell(cx), cx.weak_entity(), cx);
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
            Host::Inspector => {
                crate::fullscreen_typesetting::close_tool(self.shell(cx), window, cx)
            }
        }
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

    fn shell(&self, cx: &App) -> WindowId {
        self.state.tools().read(cx).shell()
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
        self.fields_stale = true;
    }

    fn make_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = translate(cx, "visual-tools-search-tags");
        for field in FIELDS {
            let placeholder = if field == Field::Search {
                search.clone()
            } else {
                SharedString::default()
            };
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let changed = cx.subscribe_in(
                &input,
                window,
                move |this, input, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Focus => this.typing = Some(field),
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            this.edited(field, text, cx);
                        }
                        InputEvent::PressEnter { .. } if field == Field::Search => {
                            this.select_first_found(cx);
                        }
                        InputEvent::PressEnter { .. } | InputEvent::Blur => {
                            this.leave_field(field, window, cx);
                        }
                    }
                    cx.notify();
                },
            );
            self._typed.push(changed);
            self.inputs.insert(field, input);
        }
    }

    fn sync_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.home.moves_to(window) {
            self._typed.clear();
            self.fields_stale = true;
            self.make_inputs(window, cx);
        }
        let stale = std::mem::take(&mut self.fields_stale);
        for (field, input) in &self.inputs {
            let keeps_typed_text = self.typing == Some(*field) || self.errors.contains_key(field);
            if keeps_typed_text && !stale {
                continue;
            }
            let text = self.model_text(*field);
            if *input.read(cx).value() != *text {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
    }

    fn focused_field(&self, window: &Window, cx: &App) -> Option<Field> {
        let focused =
            |input: &Entity<InputState>| input.read(cx).focus_handle(cx).is_focused(window);
        self.inputs
            .iter()
            .find_map(|(field, input)| focused(input).then_some(*field))
    }

    fn has_project(&self, cx: &App) -> bool {
        self.state.tools().read(cx).has_project_tags()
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

    fn edited(&mut self, field: Field, text: String, cx: &mut Context<Self>) {
        self.typing = Some(field);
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

    /// Ends typing without a question, as when the window closes: a refused text is dropped.
    fn leave(&mut self, cx: &mut Context<Self>) {
        if self
            .typing
            .take()
            .is_none_or(|field| field == Field::Search)
        {
            return;
        }
        self.mutate(cx, AllTagsEdition::end_typing);
        self.show_fields();
    }

    fn leave_field(&mut self, field: Field, window: &mut Window, cx: &mut Context<Self>) {
        let name_refused = field == Field::Name && self.errors.contains_key(&Field::Name);
        if name_refused && !self.asking {
            self.ask_about_name(window, cx);
        } else if !name_refused && self.typing == Some(field) {
            self.typing = None;
            if field != Field::Search {
                self.mutate(cx, AllTagsEdition::end_typing);
                self.errors.remove(&field);
            }
        }
    }

    fn ask_about_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.inputs[&Field::Name].read(cx).value().to_string();
        let mut taken = String::new();
        let check = self.mutate(cx, |e| e.set_name(&name, Some(&mut taken)));
        if check != AllTagsCheck::Taken {
            self.typing = None;
            self.show_fields();
            return;
        }
        let spec = DialogSpec::new("tagsReplace", TITLE)
            .message(with_arg(cx, "visual-tools-replace-the-tag", &taken))
            .detail(with_arg(cx, "visual-tools-takes-its-name-and-its", &name))
            .buttons(vec![
                question_button("replace", "visual-tools-replace", DialogButtonRole::Danger),
                question_button(
                    "keep",
                    "visual-tools-keep-editing",
                    DialogButtonRole::Cancel,
                ),
            ]);
        self.asking = ask(spec, window, cx, move |this, accepted, window, cx| {
            this.asking = false;
            if accepted {
                this.mutate(cx, |e| e.replace_named(&name));
                this.typing = None;
                this.show_fields();
                return;
            }
            let input = this.inputs[&Field::Name].clone();
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        });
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

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        self.leave(cx);
        self.state.undo(cx);
        self.show_fields();
        cx.notify();
    }

    fn redo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.name_settled(window, cx) {
            return;
        }
        self.leave(cx);
        self.state.redo(cx);
        self.show_fields();
        cx.notify();
    }

    fn rows(&self, has_project: bool) -> Vec<Row> {
        let query = self.search.trim().to_lowercase();
        list_rows(self.edition().tags(), &query, self.more_open, has_project)
    }

    fn selected_row_corner(&self, cx: &App) -> Option<Point<Pixels>> {
        let selected = self.edition().selection();
        let row = self
            .rows(self.has_project(cx))
            .iter()
            .position(|row| matches!(row, Row::Item(i) if *i as i32 == selected))?;
        let row = self.list_scroll.bounds_for_item(row)?;
        Some(row.bottom_left() + self.list_scroll.offset())
    }

    fn step_selection(&mut self, step: isize, cx: &mut Context<Self>) {
        let rows = self.rows(self.has_project(cx));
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
        if let Some(i) = self
            .rows(self.has_project(cx))
            .iter()
            .find_map(|r| match r {
                Row::Item(i) => Some(*i),
                Row::Header { .. } => None,
            })
        {
            self.select(i, cx);
        }
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &ev.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let typing = self.focused_field(window, cx);
        let in_list = self.focus.is_focused(window);
        match ks.key.as_str() {
            "escape" if self.is_column() => {
                self.leave(cx);
                self.close_editor(window, cx);
            }
            "z" | "y" if ctrl && typing.is_some() => {}
            "z" if ctrl && !ks.modifiers.shift => self.undo(window, cx),
            "z" | "y" if ctrl => self.redo(window, cx),
            "enter" if typing.is_some() || self.advanced_focus.is_focused(window) => {}
            "down" if typing == Some(Field::Search) => window.focus(&self.focus, cx),
            "up" if in_list => self.step_selection(-1, cx),
            "down" if in_list => self.step_selection(1, cx),
            _ if in_list && is_menu_key(ev) && self.has_project(cx) => {
                if let Some(at) = self.selected_row_corner(cx) {
                    open_tier_menu(self, at, window, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }
}

fn field_error(text: &str, p: &Palette, window: &Window, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_row_for(p.dir)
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
        .flex_row_for(p.dir)
        .justify_end()
        .text_color(p.muted)
        .child(text)
}

fn form_row(label: Option<SharedString>, content: impl IntoElement, p: &Palette) -> Div {
    div()
        .flex()
        .flex_row_for(p.dir)
        .items_center()
        .gap(px(12.0))
        .child(match label {
            Some(text) => row_label(text, p),
            None => div().w(px(80.0)).flex_shrink_0(),
        })
        .child(content)
}

impl AllTagsWindow {
    fn text_field(
        &self,
        id: &'static str,
        field: Field,
        label: impl Into<SharedString>,
        width: Option<f32>,
    ) -> Div {
        let mut edit = TextField::new(id, &self.inputs[&field]).aria_label(label);
        if !matches!(field, Field::Search | Field::Name) {
            edit = edit.font(hikari_theme::DEFAULT_MONO_FONT_FAMILY, BODY_TEXT);
        }
        if field != Field::Search {
            edit = edit.disabled(self.edition().read_only());
        }
        if let Some(error) = self.errors.get(&field) {
            edit = edit.aria_description(error.clone());
        }
        match width {
            Some(width) => div().flex_none().w(px(width)).child(edit),
            None => div().w_full().child(edit),
        }
    }

    fn row_name(&self, index: usize, cx: &App) -> SharedString {
        let tag = &self.edition().tags()[index];
        if tag.mark.hidden {
            with_arg(
                cx,
                "visual-tools-hidden-by-the-project-s-d69aeb14",
                &tag.name,
            )
            .into()
        } else {
            tag.name.clone().into()
        }
    }

    fn render_list(&mut self, p: &Palette, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let has_project = self.has_project(cx);
        let rows = self.rows(has_project);
        let selected = self.edition().selection();
        let raised = p.raised;
        let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.clone());
        let i18n = i18n.filter(|_| has_project);
        let mut list = div()
            .id("tags-list")
            .track_focus(&self.focus)
            .role(accesskit::Role::List)
            .aria_label(translate(cx, "visual-tools-tags"))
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
                        .ps_for(p.dir, px(6.0))
                        .pe_for(p.dir, px(7.0))
                        .flex()
                        .flex_row_for(p.dir)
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
                            .role(accesskit::Role::ListItem)
                            .aria_label(self.row_name(index, cx))
                            .aria_selected(lit)
                            .relative()
                            .h(px(30.0))
                            .flex_shrink_0()
                            .ps_for(p.dir, px(6.0))
                            .pe_for(p.dir, px(7.0))
                            .flex()
                            .flex_row_for(p.dir)
                            .items_center()
                            .gap(px(8.0))
                            .when(lit, |d| {
                                d.bg(p.select).child(
                                    div()
                                        .absolute()
                                        .end_for(p.dir.flipped(), px(0.0))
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
                            .children(i18n.as_ref().map(|i18n| {
                                TierChip::new(
                                    ("tags-row-tier", index),
                                    i18n,
                                    settings_tier(tag.mark.tier),
                                )
                                .disabled(tag.mark.hidden)
                            }))
                            .child(
                                div()
                                    .text_color(p.muted)
                                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                                    .child(SharedString::from(tag_text)),
                            )
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .when(has_project, |row| {
                                row.on_mouse_down(
                                    MouseButton::Right,
                                    cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        window.prevent_default();
                                        if !this.asking {
                                            this.select(index, cx);
                                            open_tier_menu(this, ev.position, window, cx);
                                        }
                                    }),
                                )
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.asking {
                                    this.select(index, cx);
                                }
                            })),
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
        let delete_tip = if can_remove {
            translate(cx, "visual-tools-delete")
        } else {
            translate(cx, "visual-tools-the-list-keeps-at-least-b760863c")
        };
        let footer = div()
            .m(px(4.0))
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(2.0))
            .children(new_item_button(
                "tags-add",
                translate(cx, "visual-tools-new-tag"),
                has_project,
                cx,
            ))
            .child(
                ToolButton::new(
                    "tags-duplicate",
                    "duplicate",
                    translate(cx, "visual-tools-duplicate"),
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.name_settled(window, cx) {
                        return;
                    }
                    this.mutate(cx, AllTagsEdition::duplicate);
                    this.show_fields();
                    this.scroll_pending = true;
                    cx.notify();
                })),
            )
            .child(
                ToolButton::new(
                    "tags-delete",
                    "delete",
                    translate(cx, "visual-tools-delete"),
                )
                .tip(delete_tip)
                .disabled(!can_remove)
                .on_click(cx.listener(|this, _, window, cx| {
                    if !this.name_settled(window, cx) {
                        return;
                    }
                    this.mutate(cx, AllTagsEdition::remove);
                    this.show_fields();
                    this.scroll_pending = true;
                    cx.notify();
                })),
            )
            .child(div().flex_1())
            .child(more_button(
                "tags-more",
                self,
                &self.more_cell.clone(),
                has_project,
                cx,
            ));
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
                translate(cx, "visual-tools-search-tags"),
                None,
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
        let name = translate(cx, "visual-tools-name");
        let name_width = (!column_mode).then_some(220.0);
        let name_field = self.text_field("tags-name", Field::Name, name, name_width);
        grid = grid.child(form_row(
            Some(translate(cx, "visual-tools-name")),
            div().flex_1().min_w_0().child(name_field),
            p,
        ));
        if let Some(e) = error(&[Field::Name]) {
            grid = grid.child(form_row(None, field_error(&e, p, window, cx), p));
        }
        let tag = translate(cx, "visual-tools-tag");
        let tag_field = self.text_field("tags-code", Field::Tag, tag, Some(160.0));
        grid = grid.child(form_row(
            Some(translate(cx, "visual-tools-tag")),
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row_for(p.dir)
                .items_center()
                .child(
                    div()
                        .ms_for(p.dir.flipped(), px(2.0))
                        .text_color(p.muted)
                        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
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
            .flex_row_for(p.dir)
            .flex_wrap()
            .gap(px(8.0));
        for (i, name) in value_names.iter().enumerate().take(count) {
            values = values.child(
                div()
                    .flex()
                    .flex_row_for(p.dir)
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
                        name.clone(),
                        Some(70.0),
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
                    .track_focus(&self.advanced_focus)
                    .relative()
                    .when(tab_focused(&self.advanced_focus, window, cx), |header| {
                        header.child(focus_outline(0.0, 0.0, &ControlColours::active(cx)))
                    })
                    .h(px(20.0))
                    .flex()
                    .flex_row_for(p.dir)
                    .items_center()
                    .gap(px(4.0))
                    .cursor_pointer()
                    .a11y_checkbox(translate(cx, "visual-tools-advanced"), open)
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
                    .flex_row_for(p.dir)
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.text_field(
                        "tags-min",
                        Field::Min,
                        translate(cx, "visual-tools-minimum"),
                        Some(80.0),
                    ))
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(translate(cx, "visual-tools-to-1c55753d")),
                    )
                    .child(self.text_field(
                        "tags-max",
                        Field::Max,
                        translate(cx, "visual-tools-maximum"),
                        Some(80.0),
                    )),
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
                    .flex_row_for(p.dir)
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(self.text_field(
                        "tags-step",
                        Field::Step,
                        translate(cx, "visual-tools-step"),
                        Some(80.0),
                    ))
                    .child(
                        div()
                            .when(!column_mode, |d| d.ms_for(p.dir, px(10.0)))
                            .text_color(p.muted)
                            .child(translate(cx, "visual-tools-decimal-places")),
                    )
                    .child(self.text_field(
                        "tags-digits",
                        Field::Digits,
                        translate(cx, "visual-tools-decimal-places"),
                        Some(52.0),
                    )),
                p,
            ));
            if let Some(e) = error(&[Field::Step, Field::Digits]) {
                adv = adv.child(form_row(None, field_error(&e, p, window, cx), p));
            }
            let counts = (1..=4)
                .map(|n| {
                    let tip = translate_count(cx, "visual-tools-the-tag-takes-value-s", n);
                    Segment::new(n.to_string()).tip(tip)
                })
                .collect();
            let count_buttons = SegmentedButtons::new("tags-count", counts, count - 1)
                .aria_label(translate(cx, "visual-tools-count"))
                .disabled(!enabled)
                .on_activate(cx.processor(|this, i: usize, _, cx| {
                    this.mutate(cx, |e| e.set_count(i as i32 + 1));
                    cx.notify();
                }));
            adv = adv.child(form_row(
                Some(translate(cx, "visual-tools-count")),
                div().flex_none().child(count_buttons),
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
                    div()
                        .flex()
                        .flex_col()
                        .when(!column_mode, |d| match p.dir {
                            LayoutDirection::Ltr => d.items_start(),
                            LayoutDirection::Rtl => d.items_end(),
                        })
                        .child(
                            SegmentedButtons::new(
                                "tags-change",
                                CHANGE_IDS
                                    .iter()
                                    .map(|id| Segment::new(translate(cx, id)))
                                    .collect(),
                                change,
                            )
                            .when(column_mode, SegmentedButtons::wraps_labels)
                            .aria_label(translate(cx, "visual-tools-starts-on"))
                            .disabled(!enabled)
                            .on_activate(cx.processor(
                                |this, i: usize, _, cx| {
                                    let option = [1, 0, 2, 4][i.min(3)];
                                    this.mutate(cx, |e| e.set_change_option(option));
                                    cx.notify();
                                },
                            )),
                        ),
                );
            if !variants.is_empty() {
                let label = match change {
                    0 => "visual-tools-where-the-tag-goes-in",
                    2 => "visual-tools-how-each-line-s-number",
                    _ => "visual-tools-what-the-gradient-runs-across",
                };
                let items = variants.iter().map(|v| entry_text(v, cx).into()).collect();
                let combo = ComboBox::new("tags-variant", items, usize::try_from(variant).ok())
                    .aria_label(translate(cx, label))
                    .min_width(if column_mode { 0.0 } else { 280.0 })
                    .disabled(!enabled)
                    .on_select(cx.processor(move |this, i: usize, _, cx| {
                        let i = i as i32;
                        if change == 0 {
                            this.mutate(cx, |e| e.set_placing(i));
                        } else {
                            let base = if change == 2 { 2 } else { 4 };
                            this.mutate(cx, |e| e.set_change_option(base + i));
                        }
                        cx.notify();
                    }));
                starts = starts.child(div().when(!column_mode, |d| d.w(px(280.0))).child(combo));
            }
            adv = adv.child(
                div()
                    .flex()
                    .flex_row_for(p.dir)
                    .gap(px(12.0))
                    .child(
                        div()
                            .h(px(ThemeMetrics::CONTROL_HEIGHT))
                            .flex()
                            .flex_row_for(p.dir)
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
        let mut strip = div()
            .w_full()
            .py(px(6.0))
            .px(px(10.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .overflow_hidden()
            .flex()
            .flex_row_for(p.dir)
            .items_center()
            .gap(px(8.0))
            .children(icon("tool-all-tags", 16.0, p.roles.text(), window, cx))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(SharedString::from(current.name.clone())),
            )
            .child(
                div()
                    .text_color(p.muted)
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .child(SharedString::from(if current.tag.is_empty() {
                        String::new()
                    } else {
                        format!("\\{}", current.tag)
                    })),
            );
        for i in 0..count {
            strip = strip.child(
                div()
                    .flex()
                    .flex_row_for(p.dir)
                    .gap(px(4.0))
                    .child(div().text_color(p.muted).child(SharedString::from(
                        value_names.get(i).cloned().unwrap_or_default(),
                    )))
                    .child(
                        div()
                            .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                            .child(SharedString::from(self.model_text(Field::Value(i)))),
                    ),
            );
        }
        strip = strip.child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_row_for(p.dir)
                .justify_end()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(p.muted)
                .child(SharedString::from(summary)),
        );

        let line = active_line_text(self.shell(cx), cx);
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
                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                    .text_align_by(&line)
                    .line_clamp(3)
                    .child(writes),
            )
            .child(div().h(px(8.0)))
    }

    fn undo_redo_buttons(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let edition = self.edition();
        let step = |allowed: bool, step: i32| {
            let id = STEP_IDS.get(usize::try_from(step).ok()?)?;
            allowed.then(|| translate(cx, id))
        };
        let undo = step(edition.can_undo(), edition.undo_step());
        let redo = step(edition.can_redo(), edition.redo_step());
        history_buttons("tags", undo, redo, Self::undo, Self::redo, cx)
    }
}

impl Render for AllTagsWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.observe_session(cx);
        self.sync_inputs(window, cx);
        let p = Palette::of(cx);
        let column_mode = self.is_column();
        let list = self.render_list(&p, window, cx);
        let detail = self.render_detail(&p, window, cx);

        let content = if column_mode {
            let foot = div()
                .flex()
                .flex_row_for(p.dir)
                .items_center()
                .gap(px(8.0))
                .children(self.undo_redo_buttons(cx));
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
                .flex_row_for(p.dir)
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

        div()
            .id("tags-edition")
            .text_align_for(p.dir)
            .relative()
            .w_full()
            .when(!self.is_column(), |d| {
                d.flex_grow_1().min_h_0().flex().flex_col()
            })
            .on_key_down(cx.listener(Self::on_key))
            .child(content)
    }
}

impl DialogContent for AllTagsWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        self.undo_redo_buttons(cx)
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let close = Button::new("tags-close", translate(cx, "visual-tools-close"))
            .primary()
            .track_focus(&self.close_focus)
            .on_click(cx.listener(|this, _, window, cx| {
                if this.name_settled(window, cx) {
                    this.leave(cx);
                    this.close_editor(window, cx);
                }
            }));
        vec![close.into_any_element()]
    }
}

#[cfg(test)]
mod tests {
    use hikari_visual_tools::{combine_tiers, same_name_ignoring_case};

    use super::*;

    #[test]
    fn the_project_s_tags_are_listed_first_and_your_hidden_copy_stays() {
        let project = AllTagsSetting::named("Glow".to_owned());
        let mine = AllTagsSetting::named("glow".to_owned());
        let tags = combine_tiers(vec![project], vec![mine], same_name_ignoring_case);
        let header = |section| Row::Header {
            section,
            count: 1,
            folded: false,
        };
        assert_eq!(
            list_rows(&tags, "", false, true),
            [
                header(PROJECT_SECTION),
                Row::Item(0),
                header(2),
                Row::Item(1)
            ]
        );
    }
}
