use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClipboardItem, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, Global, IntoElement, KeyDownEvent, Render, ScrollHandle,
    SharedString, Subscription, Task, WeakEntity, Window, div, prelude::*, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::AnnouncementHostHandle;
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelState};
use hikari_document::{DocumentId, LineId, Selection};
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::{NoopRegexEngine, RegexEngine};
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, EditableComboBox, FieldError, ScrollBar, Segment,
    SegmentedButtons, ToolButton, rgba,
};
use hikari_shell::{
    ChooseStylesEvent, ChooseStylesPopover, CommandError, DocumentSessionEntity, I18nEntity,
    LocaleChanged, LocaleDirectionExt as _, LogNoticeRequest, LogSeverity, PanelDescriptor,
    PanelHost, PanelRegistration, ServiceRegistryGlobal, SettingsChanged, SettingsEntity,
    SettingsHandle, ShownLines, ToastAction, ToastButton, ToastHandle, ToastLevel, WorkspaceEntity,
    WorkspaceHandle, active_shell_window, document_settings_window, panel_padding_px, post_notice,
    program_direction, record_bounds, show_panel, shown_lines, undo_button,
};
use hikari_subtitle::LineVisibility;
use hikari_tools::case_fold::unicode_fold;
use hikari_tools::select_lines::{
    SelectAction, SelectField, SelectLinesResult, SelectLinesSettings, SelectMatch, SelectMode,
    add_recent_selection, preview_select_lines, select_lines, select_lines_from_options,
    select_lines_options, styles_pattern,
};

use crate::refused_edit_key;
use crate::shift_parts::{BoundsCell, count_text, document_styles, rule_line, text, text_with};
use crate::shift_times_panel::focus_grid;
use crate::timing_assistant::text_width;
use crate::timing_postprocessor_panel::settings_window;

pub const SELECT_LINES_PANEL_NAME: &str = "SelectLines";
pub const SELECT_LINES_COMMAND_ID: &str = "GLOBAL_OPEN_SELECT_LINES";
const REFRESH_DELAY: Duration = Duration::from_millis(150);
const GAP: f32 = 8.0;
const FIELDS: [(SelectField, &str); 7] = [
    (SelectField::Text, "select-lines-text"),
    (SelectField::Style, "select-lines-style"),
    (SelectField::Actor, "select-lines-actor"),
    (SelectField::Effect, "select-lines-effect"),
    (SelectField::Start, "select-lines-start-time"),
    (SelectField::End, "select-lines-end-time"),
    (SelectField::Overlaps, "select-lines-overlapping-lines"),
];
const ACTIONS: [(SelectAction, &str); 7] = [
    (SelectAction::None, "select-lines-do-nothing"),
    (SelectAction::Copy, "select-lines-copy"),
    (SelectAction::Cut, "select-lines-cut"),
    (
        SelectAction::MoveToBeginning,
        "select-lines-move-to-beginning",
    ),
    (SelectAction::MoveToEnd, "select-lines-move-to-end"),
    (SelectAction::SetAsComment, "select-lines-set-as-comment"),
    (SelectAction::Delete, "select-lines-delete"),
];
const MODES: [(SelectMode, &str); 4] = [
    (SelectMode::Select, "select-lines-select"),
    (SelectMode::AddToSelection, "select-lines-add-to-selection"),
    (SelectMode::Deselect, "select-lines-deselect"),
    (
        SelectMode::Intersect,
        "select-lines-intersect-with-selection",
    ),
];
const MATCHES: [(SelectMatch, &str); 3] = [
    (SelectMatch::Contains, "select-lines-contains"),
    (SelectMatch::Exact, "select-lines-exact-match"),
    (SelectMatch::Regex, "select-lines-regular-expressions"),
];

struct BeforeStyles {
    find: String,
    match_kind: SelectMatch,
    field: SelectField,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tabs {
    Active,
    All,
}

#[derive(Clone, Copy, Default)]
struct Counts {
    found: usize,
    changed: usize,
    acted: usize,
}

impl Counts {
    fn add(&mut self, result: &SelectLinesResult) {
        self.found += result.found;
        self.changed += result.count;
        self.acted += result.acted;
    }

    fn does_something(self, action: SelectAction) -> bool {
        match action {
            SelectAction::None => self.changed > 0,
            _ => self.acted > 0,
        }
    }
}

pub struct SelectLinesPanel {
    focus: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    opts: SelectLinesSettings,
    recent: Vec<String>,
    styles: Entity<ChooseStylesPopover>,
    styles_button: BoundsCell,
    before_styles: Option<BeforeStyles>,
    find_input: Entity<InputState>,
    here: Counts,
    in_all_tabs: Counts,
    pattern_error: Option<SharedString>,
    refusal: Option<SharedString>,
    stale: bool,
    refreshing: Option<Task<()>>,
    scroll: ScrollHandle,
    shown_in: Option<AnyWindowHandle>,
    sessions: Vec<Subscription>,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
struct SelectLinesPanels(HashMap<WindowId, WeakEntity<SelectLinesPanel>>);

impl Global for SelectLinesPanels {}

/// Shows the active window's Select lines panel and puts the caret in its search text.
pub fn open_select_lines(cx: &mut App) -> Result<(), CommandError> {
    let shell = active_shell_window(cx);
    if !show_panel(SELECT_LINES_PANEL_NAME, cx) {
        return Err(CommandError::Execution(
            "the Select lines panel is not here".into(),
        ));
    }
    cx.defer(move |cx| {
        let Some(panel) = cx
            .try_global::<SelectLinesPanels>()
            .and_then(|panels| panels.0.get(&shell)?.upgrade())
        else {
            return;
        };
        let window = panel
            .read(cx)
            .shown_in
            .filter(|window| cx.windows().contains(window))
            .or_else(|| cx.try_global::<PanelHost>()?.window(shell));
        if let Some(window) = window {
            let _ = window.update(cx, |_, window, cx| {
                panel.update(cx, |panel, cx| panel.open(window, cx));
            });
        }
    });
    Ok(())
}

fn without_removing(mut opts: SelectLinesSettings) -> SelectLinesSettings {
    if opts.action.removes_lines() {
        opts.action = SelectAction::None;
    }
    opts
}

impl SelectLinesPanel {
    pub fn new(
        window_id: WindowId,
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let stored = settings.read(cx);
        let options = stored.integer(ids::SELECT_LINES_OPTIONS, WindowId(0)) as i32;
        let recent = stored.list(ids::SELECT_LINES_RECENT_SELECTIONS, WindowId(0));
        let find = recent.first().cloned().unwrap_or_default();
        let mut opts = without_removing(select_lines_from_options(options));
        opts.find = find.clone().into_bytes();
        let overlaps = opts.field == SelectField::Overlaps;
        let find_input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(find, window, cx);
            input.set_disabled(overlaps, cx);
            input
        });
        let styles = cx.new(|cx| ChooseStylesPopover::new(i18n.clone(), window, cx));
        let subs = vec![
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe_in(&styles, window, |this, _, event, window, cx| {
                this.on_styles(event, window, cx)
            }),
            cx.subscribe(&find_input, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.opts.find = input.read(cx).value().as_bytes().to_vec();
                    this.schedule(cx);
                }
            }),
            cx.observe(&workspace, |this, _, cx| {
                this.watch_sessions(cx);
                this.schedule(cx);
            }),
            cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                if event.full_reload || event.changed_ids.contains(&ids::GRID_IGNORE_FILTERING) {
                    this.schedule(cx);
                }
            }),
            cx.observe_global::<ShownLines>(Self::schedule),
        ];
        let panel = cx.entity().downgrade();
        cx.default_global::<SelectLinesPanels>()
            .0
            .insert(window_id, panel);
        let mut this = Self {
            focus: cx.focus_handle(),
            workspace,
            settings,
            opts,
            recent,
            styles,
            styles_button: Rc::default(),
            before_styles: None,
            find_input,
            here: Counts::default(),
            in_all_tabs: Counts::default(),
            pattern_error: None,
            refusal: None,
            stale: true,
            refreshing: None,
            scroll: ScrollHandle::new(),
            shown_in: None,
            sessions: Vec::new(),
            _subs: subs,
        };
        this.watch_sessions(cx);
        this
    }

    /// Takes the keyboard to the search text. Cut and Delete are never still chosen from before.
    pub fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.opts = without_removing(std::mem::take(&mut self.opts));
        self.find_input.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.schedule(cx);
    }

    fn watch_sessions(&mut self, cx: &mut Context<Self>) {
        let workspace = self.workspace.read(cx);
        let open: Vec<_> = workspace
            .open_documents()
            .iter()
            .filter_map(|id| workspace.session_entity(*id))
            .collect();
        self.sessions = open
            .iter()
            .map(|session| cx.observe(session, |this, _, cx| this.schedule(cx)))
            .collect();
    }

    fn schedule(&mut self, cx: &mut Context<Self>) {
        self.stale = true;
        self.refreshing = None;
        cx.notify();
    }

    fn refresh_when_shown(&mut self, cx: &mut Context<Self>) {
        if !self.stale || self.refreshing.is_some() {
            return;
        }
        self.refreshing = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REFRESH_DELAY).await;
            let _ = this.update(cx, |this, cx| this.refresh(cx));
        }));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.stale = false;
        self.refreshing = None;
        let before = self.status(cx);
        self.here = Counts::default();
        self.in_all_tabs = Counts::default();
        self.pattern_error = None;
        self.refusal = None;
        let engine = regex_engine(cx);
        let active = self.workspace.read(cx).active_document();
        for (id, session) in self.sessions_in(Tabs::All, cx) {
            let refused = self.refuses_change(&session, cx);
            if refused.is_some() && active != Some(id) {
                continue;
            }
            let reachable = reachable_lines(id, cx);
            let reaches = reachable.map(|lines| move |id: LineId| lines.contains(&id));
            let result = preview_select_lines(
                session.read(cx).session(),
                &self.opts,
                engine.as_ref(),
                reaches.as_ref().map(|f| f as &dyn Fn(LineId) -> bool),
                Some(&unicode_fold),
            );
            if let Some((_, reason)) = result.invalid_expression {
                self.pattern_error = Some(reason.into());
                break;
            }
            if active == Some(id) {
                self.here.add(&result);
                self.refusal = refused.map(|key| text(key, cx));
            }
            if refused.is_none() {
                self.in_all_tabs.add(&result);
            }
        }
        let now = self.status(cx);
        if now != before
            && let Some(host) = cx.try_global::<AnnouncementHostHandle>()
        {
            let host = host.0.clone();
            host.update(cx, |host, cx| host.announce_polite(now, cx));
        }
        cx.notify();
    }

    fn refuses_change(
        &self,
        session: &Entity<DocumentSessionEntity>,
        cx: &App,
    ) -> Option<&'static str> {
        if !self.opts.action.changes_document() {
            return None;
        }
        refused_edit_key(session.read(cx).session())
    }

    fn sessions_in(
        &self,
        tabs: Tabs,
        cx: &App,
    ) -> Vec<(DocumentId, Entity<DocumentSessionEntity>)> {
        let workspace = self.workspace.read(cx);
        let documents = match tabs {
            Tabs::All => workspace.open_documents().to_vec(),
            Tabs::Active => workspace.active_document().into_iter().collect(),
        };
        documents
            .into_iter()
            .filter_map(|id| Some((id, workspace.session_entity(id)?)))
            .collect()
    }

    fn status(&self, cx: &App) -> SharedString {
        if self.pattern_error.is_some() {
            SharedString::default()
        } else {
            count_text("select-lines-line-s-match", self.here.found, cx)
        }
    }

    fn run_label(&self, counts: Counts, cx: &App) -> SharedString {
        let (key, count) = match (self.opts.action, self.opts.mode) {
            (SelectAction::None, SelectMode::Select) => {
                ("select-lines-select-line-s", counts.changed)
            }
            (SelectAction::None, SelectMode::AddToSelection) => {
                ("select-lines-add-line-s", counts.changed)
            }
            (SelectAction::None, SelectMode::Deselect) => {
                ("select-lines-deselect-line-s", counts.changed)
            }
            (SelectAction::None, SelectMode::Intersect) => {
                ("select-lines-keep-line-s-selected", counts.acted)
            }
            (SelectAction::Copy, _) => ("select-lines-copy-line-s", counts.acted),
            (SelectAction::Cut, _) => ("select-lines-cut-line-s", counts.acted),
            (SelectAction::MoveToBeginning, _) => {
                ("select-lines-move-line-s-to-beginning", counts.acted)
            }
            (SelectAction::MoveToEnd, _) => ("select-lines-move-line-s-to-end", counts.acted),
            (SelectAction::SetAsComment, _) => ("select-lines-comment-line-s", counts.acted),
            (SelectAction::Delete, _) => ("select-lines-delete-line-s", counts.acted),
        };
        count_text(key, count, cx)
    }

    fn can_run(&self, counts: Counts) -> bool {
        self.pattern_error.is_none() && counts.does_something(self.opts.action)
    }

    pub fn set_find_text(
        &mut self,
        text: impl Into<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.into();
        self.opts.find = text.as_bytes().to_vec();
        self.find_input.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.select_all(window, cx);
        });
        self.schedule(cx);
    }

    pub fn set_field(&mut self, field: SelectField, cx: &mut Context<Self>) {
        self.opts.field = field;
        let overlaps = field == SelectField::Overlaps;
        self.find_input
            .update(cx, |input, cx| input.set_disabled(overlaps, cx));
        self.schedule(cx);
    }

    pub fn set_match_kind(&mut self, match_kind: SelectMatch, cx: &mut Context<Self>) {
        self.opts.match_kind = match_kind;
        self.schedule(cx);
    }

    pub fn set_mode(&mut self, mode: SelectMode, cx: &mut Context<Self>) {
        self.opts.mode = mode;
        self.schedule(cx);
    }

    pub fn set_action(&mut self, action: SelectAction, cx: &mut Context<Self>) {
        self.opts.action = action;
        self.schedule(cx);
    }

    pub fn action(&self) -> SelectAction {
        self.opts.action
    }

    fn choose_styles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.before_styles = Some(BeforeStyles {
            find: String::from_utf8_lossy(&self.opts.find).into_owned(),
            match_kind: self.opts.match_kind,
            field: self.opts.field,
        });
        let anchor = self.styles_button.get();
        let (names, counts) = document_styles(cx);
        self.styles.update(cx, |styles, cx| {
            styles.open_for(anchor, names, Vec::new(), counts, None, window, cx);
        });
    }

    fn on_styles(
        &mut self,
        event: &ChooseStylesEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            ChooseStylesEvent::Reverted(_) => {
                if let Some(before) = self.before_styles.take() {
                    self.set_find_text(before.find, window, cx);
                    self.set_match_kind(before.match_kind, cx);
                    self.set_field(before.field, cx);
                }
            }
            ChooseStylesEvent::Changed(names) | ChooseStylesEvent::Acted(names) => {
                let names: Vec<Vec<u8>> = names.iter().map(|n| n.as_bytes().to_vec()).collect();
                let pattern = String::from_utf8_lossy(&styles_pattern(&names)).into_owned();
                self.set_find_text(pattern, window, cx);
                self.set_match_kind(SelectMatch::Regex, cx);
                self.set_field(SelectField::Style, cx);
            }
        }
    }

    fn save_settings(&self, cx: &mut Context<Self>) {
        let opts = without_removing(self.opts.clone());
        let bits = i64::from(select_lines_options(&opts));
        let recent = self.recent.clone();
        self.settings.update(cx, |s, cx| {
            let _ = s.set(ids::SELECT_LINES_OPTIONS, bits, cx);
            let _ = s.set(ids::SELECT_LINES_RECENT_SELECTIONS, recent, cx);
        });
    }

    pub fn run_in_all_tabs(&mut self, cx: &mut Context<Self>) -> Option<SelectLinesResult> {
        self.run_in(Tabs::All, cx)
    }

    pub fn run(&mut self, cx: &mut Context<Self>) -> Option<SelectLinesResult> {
        self.run_in(Tabs::Active, cx)
    }

    fn run_in(&mut self, tabs: Tabs, cx: &mut Context<Self>) -> Option<SelectLinesResult> {
        self.refresh(cx);
        let counts = match tabs {
            Tabs::Active => self.here,
            Tabs::All => self.in_all_tabs,
        };
        if !self.can_run(counts) || (tabs == Tabs::Active && self.refusal.is_some()) {
            return None;
        }
        let engine = regex_engine(cx);
        let mut total = SelectLinesResult::default();
        let mut undos = Vec::new();
        let mut refusal = None;
        for (id, session) in self.sessions_in(tabs, cx) {
            if self.refuses_change(&session, cx).is_some() {
                continue;
            }
            let reachable = reachable_lines(id, cx);
            let reaches = reachable.map(|lines| move |id: LineId| lines.contains(&id));
            let step = session.read(cx).session().history_cursor();
            let done = session.update(cx, |session, cx| {
                session.update_session(cx, |session| {
                    select_lines(
                        session,
                        &self.opts,
                        engine.as_ref(),
                        reaches.as_ref().map(|f| f as &dyn Fn(LineId) -> bool),
                        Some(&unicode_fold),
                    )
                })
            });
            if session.read(cx).session().history_cursor() != step {
                undos.push(undo_button(&session, cx));
            }
            match done {
                Ok(done) => {
                    total.found += done.found;
                    total.count += done.count;
                    total.acted += done.acted;
                    if let Some(rows) = done.clipboard {
                        total.clipboard.get_or_insert_default().extend(rows);
                    }
                    total.match_errors.extend(done.match_errors);
                }
                Err(_) => {
                    let key = refused_edit_key(session.read(cx).session());
                    refusal = key.map(|key| text(key, cx)).or(refusal);
                }
            }
        }
        if !self.opts.find.is_empty() {
            let recent = self.recent.iter().map(|s| s.as_bytes().to_vec()).collect();
            self.recent = add_recent_selection(recent, &self.opts.find)
                .into_iter()
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .collect();
        }
        self.save_settings(cx);
        if let Some(rows) = &total.clipboard {
            let rows = String::from_utf8_lossy(rows).into_owned();
            cx.write_to_clipboard(ClipboardItem::new_string(rows));
        }
        for notice in crate::with_app_i18n(cx, |i18n| match_error_notices(&total, i18n)) {
            post_notice(cx, notice);
        }
        if total.acted > 0 || total.count > 0 {
            self.say_done(&total, undos, cx);
        }
        self.refresh(cx);
        self.refusal = refusal.or(self.refusal.take());
        Some(total)
    }

    fn say_done(&self, done: &SelectLinesResult, undos: Vec<ToastButton>, cx: &mut Context<Self>) {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let title = text("select-lines-select-lines", cx);
        let said = done_text(&self.opts, done, cx);
        let undo = (!undos.is_empty()).then(|| {
            let each: Vec<ToastAction> = undos.into_iter().filter_map(|undo| undo.action).collect();
            let all: ToastAction = Arc::new(move |cx: &mut App| {
                for undo in &each {
                    undo(cx);
                }
            });
            ToastButton::new("main-window-undo-from-notice", Some(all))
        });
        let actions = undo.into_iter().collect();
        toasts.update(cx, |toasts, cx| {
            toasts.push_notice_with_actions(ToastLevel::Success, title, said, actions, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let held = &event.keystroke.modifiers;
        let in_search = self.find_input.read(cx).focus_handle(cx).is_focused(window);
        match event.keystroke.key.as_str() {
            "enter" if held.control && !held.shift && !held.alt => {
                self.run(cx);
            }
            "enter" if in_search && !held.modified() => {
                self.run(cx);
            }
            "escape" if !held.modified() => focus_grid(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn choice<T: Copy + PartialEq + 'static>(
        &self,
        id: &'static str,
        label: &str,
        choices: &'static [(T, &'static str)],
        current: T,
        set: fn(&mut Self, T, &mut Context<Self>),
        cx: &Context<Self>,
    ) -> AnyElement {
        let panel = cx.weak_entity();
        let names = choices.iter().map(|(_, key)| text(key, cx)).collect();
        ComboBox::new(id, names, Some(index_of(choices, current)))
            .aria_label(text(label, cx))
            .on_select(move |index, _, cx| {
                let _ = panel.update(cx, |this, cx| set(this, choices[index].0, cx));
            })
            .into_any_element()
    }

    fn check_box(
        &self,
        id: &'static str,
        label: &str,
        checked: bool,
        set: fn(&mut SelectLinesSettings, bool),
        cx: &Context<Self>,
    ) -> CheckBox {
        let panel = cx.weak_entity();
        CheckBox::new(id, text(label, cx))
            .checked(checked)
            .on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |this, cx| {
                    set(&mut this.opts, on);
                    this.schedule(cx);
                });
            })
    }

    fn search_row(&self, cx: &mut Context<Self>) -> Div {
        let overlaps = self.opts.field == SelectField::Overlaps;
        let panel = cx.weak_entity();
        let recent = self.recent.iter().cloned().map(Into::into).collect();
        let search = EditableComboBox::new("selectFind", &self.find_input, recent)
            .aria_label(text("select-lines-search-text", cx))
            .error(self.pattern_error.is_some())
            .disabled(overlaps)
            .on_select(move |_, _, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.opts.find = this.find_input.read(cx).value().as_bytes().to_vec();
                    this.schedule(cx);
                });
            });
        let styles = div()
            .relative()
            .flex_none()
            .child(
                ToolButton::new(
                    "selectChooseStyles",
                    "styles",
                    text("select-lines-choose-styles", cx),
                )
                .on_click(cx.listener(|this, _, window, cx| this.choose_styles(window, cx))),
            )
            .child(record_bounds(&self.styles_button))
            .child(self.styles.clone());
        div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(GAP))
            .child(div().flex_1().min_w_0().child(search))
            .child(styles)
    }

    fn form(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        const LABELS: [&str; 6] = [
            "select-lines-find",
            "select-lines-match",
            "select-lines-in",
            "select-lines-lines",
            "select-lines-selection",
            "select-lines-then",
        ];
        let label_width = LABELS
            .iter()
            .map(|key| f32::from(text_width(window, &text(key, cx), false, cx)))
            .fold(0.0, f32::max);
        let muted = rgba(ControlColours::active(cx).muted);
        let dir = program_direction(cx);
        let row = |label: Option<&str>, field: AnyElement, cx: &App| {
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(GAP))
                .child(
                    div()
                        .w(px(label_width))
                        .flex_shrink_0()
                        .text_color(muted)
                        .children(label.map(|key| text(key, cx))),
                )
                .child(div().flex_1().min_w_0().child(field))
        };
        let side_by_side = || {
            div()
                .flex()
                .flex_row_for(dir)
                .flex_wrap()
                .items_center()
                .gap(px(GAP))
        };
        let overlaps = self.opts.field == SelectField::Overlaps;
        let panel = cx.weak_entity();
        let with = SegmentedButtons::new(
            "selectWithChoice",
            ["select-lines-with", "select-lines-without"]
                .map(|key| Segment::new(text(key, cx)))
                .to_vec(),
            usize::from(!self.opts.with),
        )
        .aria_label(text("select-lines-lines-with-or-without-the", cx))
        .on_activate({
            let panel = panel.clone();
            move |index, _, cx| {
                let _ = panel.update(cx, |this, cx| {
                    this.opts.with = index == 0;
                    this.schedule(cx);
                });
            }
        });
        let match_kind = SegmentedButtons::new(
            "selectMatch",
            MATCHES
                .iter()
                .map(|(_, key)| Segment::new(text(key, cx)))
                .collect(),
            index_of(&MATCHES, self.opts.match_kind),
        )
        .aria_label(text("select-lines-match", cx))
        .wraps_labels()
        .disabled(overlaps)
        .on_activate(move |index, _, cx| {
            let _ = panel.update(cx, |this, cx| this.set_match_kind(MATCHES[index].0, cx));
        });
        let match_case = self
            .check_box(
                "selectMatchCase",
                "select-lines-match-case",
                self.opts.match_case,
                |opts, on| opts.match_case = on,
                cx,
            )
            .disabled(overlaps);
        let field = self.choice(
            "selectField",
            "select-lines-in-field",
            &FIELDS,
            self.opts.field,
            Self::set_field,
            cx,
        );
        let lines = side_by_side()
            .child(self.check_box(
                "selectDialogues",
                "select-lines-dialogue",
                self.opts.dialogues,
                |opts, on| opts.dialogues = on,
                cx,
            ))
            .child(self.check_box(
                "selectComments",
                "select-lines-comments",
                self.opts.comments,
                |opts, on| opts.comments = on,
                cx,
            ));
        let mode = self.choice(
            "selectMode",
            LABELS[4],
            &MODES,
            self.opts.mode,
            Self::set_mode,
            cx,
        );
        let action = self.choice(
            "selectAction",
            "select-lines-action",
            &ACTIONS,
            self.opts.action,
            Self::set_action,
            cx,
        );
        let error = self
            .pattern_error
            .clone()
            .map(|error| FieldError::new("selectPatternError", error).into_any_element());
        let search = self.search_row(cx).into_any_element();
        div()
            .p(panel_padding_px())
            .flex()
            .flex_col()
            .gap(px(GAP))
            .child(row(Some(LABELS[0]), search, cx))
            .children(error.map(|error| row(None, error, cx)))
            .child(row(None, side_by_side().child(with).into_any_element(), cx))
            .child(row(Some(LABELS[1]), match_kind.into_any_element(), cx))
            .child(row(
                None,
                side_by_side().child(match_case).into_any_element(),
                cx,
            ))
            .child(row(Some(LABELS[2]), field, cx))
            .child(row(Some(LABELS[3]), lines.into_any_element(), cx))
            .child(row(Some(LABELS[4]), mode, cx))
            .child(row(Some(LABELS[5]), action, cx))
    }

    fn footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let c = ControlColours::active(cx);
        let several_tabs = self.workspace.read(cx).open_documents().len() > 1;
        let all_tabs = several_tabs.then(|| {
            let label = self.run_label(self.in_all_tabs, cx).to_string();
            Button::new(
                "selectRunAllTabs",
                text_with("select-lines-all-tabs", label, cx),
            )
            .elide()
            .disabled(!self.can_run(self.in_all_tabs))
            .on_click(cx.listener(|this, _, _, cx| {
                this.run_in_all_tabs(cx);
            }))
        });
        let refusal = self
            .refusal
            .clone()
            .map(|refusal| FieldError::new("selectRefusal", refusal));
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .child(rule_line(cx))
            .child(
                div()
                    .p(panel_padding_px())
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .child(
                        div()
                            .id("selectCount")
                            .text_color(rgba(c.muted))
                            .child(self.status(cx)),
                    )
                    .children(refusal)
                    .child(
                        div()
                            .flex()
                            .flex_row_for(program_direction(cx))
                            .flex_wrap()
                            .justify_end()
                            .gap(px(GAP))
                            .children(all_tabs)
                            .child(
                                Button::new("selectRun", self.run_label(self.here, cx))
                                    .primary()
                                    .elide()
                                    .disabled(!self.can_run(self.here) || self.refusal.is_some())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.run(cx);
                                    })),
                            ),
                    ),
            )
    }
}

fn index_of<T: PartialEq>(choices: &[(T, &str)], value: T) -> usize {
    choices
        .iter()
        .position(|(choice, _)| *choice == value)
        .unwrap_or(0)
}

fn regex_engine(cx: &App) -> Arc<dyn RegexEngine> {
    cx.try_global::<ServiceRegistryGlobal>()
        .map(|services| services.regex_engine().clone())
        .unwrap_or_else(|| Arc::new(NoopRegexEngine))
}

fn reachable_lines(document: DocumentId, cx: &App) -> Option<HashSet<LineId>> {
    let window = document_settings_window(document, cx);
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    if settings.boolean(ids::GRID_IGNORE_FILTERING, window) {
        return None;
    }
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.session_entity(document)?;
    let shown = (workspace.active_document() == Some(document))
        .then(|| shown_lines(cx))
        .flatten();
    let lines = session.read(cx).document().lines();
    Some(
        lines
            .filter(|line| line.visibility != LineVisibility::Hidden)
            .map(|line| line.id)
            .filter(|id| shown.as_ref().is_none_or(|shown| shown.contains(id)))
            .collect(),
    )
}

/// Selects `document`'s lines with `style`, leaving out the ones the grid hides.
pub fn select_lines_with_style(document: DocumentId, style: &[u8], cx: &mut App) {
    let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).session_entity(document))
    else {
        return;
    };
    let reachable = reachable_lines(document, cx);
    session.update(cx, |session, cx| {
        let found: Vec<LineId> = session
            .document()
            .lines()
            .filter(|line| line.style == style)
            .map(|line| line.id)
            .filter(|id| reachable.as_ref().is_none_or(|lines| lines.contains(id)))
            .collect();
        let active = session
            .selection()
            .active
            .filter(|line| found.is_empty() || found.contains(line))
            .or(found.first().copied());
        let selection = Selection {
            active,
            selected: found.into_iter().collect(),
            anchor: active,
            extent: None,
        };
        session.set_selection(selection, cx);
    });
}

fn match_error_notices(result: &SelectLinesResult, i18n: &I18n) -> Vec<LogNoticeRequest> {
    let title = i18n.get("select-lines-select-lines");
    let reasons: BTreeSet<&String> = result.match_errors.iter().collect();
    reasons
        .into_iter()
        .map(|reason| {
            let mut args = FluentArgs::new();
            args.set("arg1", reason.as_str());
            let text = i18n.format("select-lines-failed-to-find-match-for", &args);
            LogNoticeRequest::new(LogSeverity::Warning, &*title, text)
        })
        .collect()
}

fn done_text(opts: &SelectLinesSettings, done: &SelectLinesResult, cx: &App) -> SharedString {
    let key = match opts.action {
        SelectAction::None => {
            let key = match opts.mode {
                SelectMode::Select => "select-lines-lines-selected",
                SelectMode::AddToSelection => "select-lines-lines-added-to-selection",
                SelectMode::Deselect => "select-lines-lines-deselected",
                SelectMode::Intersect => "select-lines-lines-removed-from-selection",
            };
            return text_with(key, done.count as i64, cx);
        }
        SelectAction::Copy => "select-lines-copied-line-s",
        SelectAction::Cut => "select-lines-cut-line-s-done",
        SelectAction::MoveToBeginning => "select-lines-moved-line-s-to-beginning",
        SelectAction::MoveToEnd => "select-lines-moved-line-s-to-end",
        SelectAction::SetAsComment => "select-lines-commented-line-s",
        SelectAction::Delete => "select-lines-deleted-line-s",
    };
    count_text(key, done.acted, cx)
}

impl EventEmitter<PanelEvent> for SelectLinesPanel {}

impl Focusable for SelectLinesPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for SelectLinesPanel {
    fn panel_name(&self) -> &'static str {
        SELECT_LINES_PANEL_NAME
    }

    fn dump(&self, _: &App) -> PanelState {
        PanelState::new(SELECT_LINES_PANEL_NAME)
    }
}

impl Panel for SelectLinesPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        text("select-lines-select-lines", cx)
    }
}

impl Render for SelectLinesPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.shown_in = Some(window.window_handle());
        self.refresh_when_shown(cx);
        let c = ControlColours::active(cx);
        let form = self.form(window, cx);
        div()
            .id("select-lines")
            .key_context("SelectLines")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .text_align_for(program_direction(cx))
            .text_color(rgba(c.text))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(
                        div()
                            .id("select-lines-form")
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.scroll)
                            .child(form),
                    )
                    .child(ScrollBar::vertical("select-lines-form-bar", &self.scroll).at_edge()),
            )
            .child(self.footer(cx))
    }
}

pub struct SelectLinesPanelRegistration;

impl PanelRegistration for SelectLinesPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("select-lines".into()),
            preferred_placement: DockPlacement::Right,
            minimum_body_hint: size(px(280.0), px(160.0)),
            ..PanelDescriptor::new(SELECT_LINES_PANEL_NAME, "select-lines-select-lines")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let id = settings_window(window, cx);
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let settings = cx.global::<SettingsHandle>().0.clone();
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let entity =
            cx.new(|cx| SelectLinesPanel::new(id, workspace, settings, i18n.clone(), window, cx));
        DockPanelEntry::new(meta, entity)
    }
}
