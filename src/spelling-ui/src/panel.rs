use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Bounds, Context, Div,
    Entity, EventEmitter, FocusHandle, Focusable, FontFeatures, FontWeight, Global, HighlightStyle,
    InteractiveElement, IntoElement, MouseButton, ParentElement as _, Pixels, Render, RenderOnce,
    SharedString, Size, StatefulInteractiveElement as _, Styled as _, StyledText, Subscription,
    TextRun, WeakEntity, Window, accesskit, canvas, div, prelude::FluentBuilder as _, px, relative,
    size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::ControlA11yExt as _;
use hikari_dock::{
    BasePanel, DockPanelEntry, DockPlacement, DockToolbarRoom, Panel, PanelEvent, PanelState,
    workspace_for_window,
};
use hikari_document::CommandRefusal;
use hikari_grammar::project;
use hikari_i18n::FluentArgs;
use hikari_settings::{Tier, WindowId, ids};
use hikari_shell::controls::{
    Button, ButtonKind, CONTROL_HEIGHT, ComboPopupList, ControlColours, FieldLook, Segment,
    SegmentedButtons, TextField, TierSaveArrow, button_height, field_frame, over, paint_chevron,
    rgba, with_tooltip,
};
use hikari_shell::widgets::icon;
use hikari_shell::{
    CommandRegistry, CurrentMisspell, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, Need, PanelDescriptor, PanelRegistration, PanelRegistrationStore,
    SettingsChanged, SettingsHandle, SharedSessionHandle, ToastButton, ToastHandle, ToastLevel,
    WorkspaceHandle, active_theme, dictionary_tier, program_direction, register_panel_menu,
    remember_dictionary_tier, set_current_misspell, shell_window_of, show_line_in_grid,
    type_role_size,
};
use hikari_spelling::WordTier;
use hikari_theme::{Colour, UiFont};
use serde_json::json;

use crate::controller::{
    SPELL_CHECK_COMMAND_ID, SpellingServiceEntity, SpellingServiceHandle, SpellingUiEvent,
    SpellingWalkViewState, WalkOp, dictionary_display_name,
};
use crate::grammar::{
    GrammarProblem, GrammarServiceEntity, GrammarServiceHandle, GrammarUiEvent,
    GrammarWalkViewState,
};
use crate::panel_menu::{register_menu_commands, spellchecker_menu_rows};
use crate::windows::window_spelling_service;

pub const SPELLCHECKER_PANEL_NAME: &str = "spellchecker";

const LANGUAGE_WIDTH: f32 = 140.0;
const BODY_MARGIN: f32 = 8.0;
const COLUMN_GAP: f32 = 24.0;
const WORD_LEAST_WIDTH: f32 = 220.0;
const SUGGESTIONS_WIDTH: f32 = 220.0;
const SUGGESTIONS_LEAST_WIDTH: f32 = 160.0;
const SUGGESTION_HEIGHT: f32 = 22.0;
const ACTIONS_WIDTH: f32 = 260.0;
const ACTION_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
struct BodyLayout {
    stacked: bool,
    lookup_height: f32,
    least: Size<Pixels>,
}

impl BodyLayout {
    fn new(width: Option<f32>, word_height: f32, button_height: f32, widest_action: f32) -> Self {
        let beside = WORD_LEAST_WIDTH
            + SUGGESTIONS_WIDTH
            + ACTIONS_WIDTH
            + 2.0 * COLUMN_GAP
            + 2.0 * BODY_MARGIN;
        let stacked = width.is_some_and(|width| width < beside);
        let lookup_height = word_height.max(4.0 * SUGGESTION_HEIGHT + 2.0);
        let lookup_width = WORD_LEAST_WIDTH + COLUMN_GAP + SUGGESTIONS_LEAST_WIDTH;
        let columns = if stacked { 3.0 } else { 2.0 };
        let actions_width = columns * widest_action + (columns - 1.0) * ACTION_GAP;
        let height = if stacked {
            lookup_height + ACTION_GAP + 2.0 * button_height + ACTION_GAP
        } else {
            lookup_height.max(2.0 * (button_height + ACTION_GAP) + CONTROL_HEIGHT)
        };
        Self {
            stacked,
            lookup_height,
            least: size(
                px((lookup_width.max(actions_width) + 2.0 * BODY_MARGIN).ceil()),
                px((height + 2.0 * BODY_MARGIN).ceil()),
            ),
        }
    }
}

pub(crate) fn program_text(element: Div, cx: &App) -> Div {
    let font = UiFont::current(cx);
    element
        .font_family(font.family)
        .text_size(font.size)
        .line_height(relative(font.line_height / font.size))
}

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

fn text_width(
    text: &SharedString,
    size: Pixels,
    weight: FontWeight,
    window: &Window,
    cx: &App,
) -> f32 {
    let mut font = gpui::font(UiFont::current(cx).family);
    font.weight = weight;
    font.features = tabular_figures();
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    let shaped = window
        .text_system()
        .shape_line(text.clone(), size, &[run], None);
    f32::from(shaped.width).ceil()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ToolbarFit {
    language: bool,
    status: bool,
}

impl ToolbarFit {
    fn new(least: f32, language: Option<f32>, status: f32, room: f32) -> Self {
        let with_language = least + language.unwrap_or(0.0);
        Self {
            language: language.is_some() && room >= with_language,
            status: room >= with_language + status,
        }
    }
}

/// Active tab inside the Spellchecker dock panel (`Spelling` or `Grammar`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CheckPanelMode {
    #[default]
    Spelling,
    Grammar,
}

/// L3 GPUI Spellchecker & Grammar dock panel view.
pub struct SpellCheckerPanel {
    i18n: Entity<I18nEntity>,
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    mode: CheckPanelMode,
    grammar_walk: GrammarWalkViewState,
    replacement_text: String,
    selected_suggestion: Option<usize>,
    focus_handle: FocusHandle,
    checking: bool,
    details_shown: bool,
    walk: Option<SpellingWalkViewState>,
    context: (String, String),
    replacement: Option<Entity<InputState>>,
    language_open: bool,
    language_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
    body_width: Option<f32>,
    reported_least: Option<Size<Pixels>>,
    pending_replacement: Option<String>,
    focus_replacement: bool,
    action_pressed: bool,
    focus_in: Option<(AnyWindowHandle, Subscription)>,
    _subs: Vec<Subscription>,
}

impl SpellCheckerPanel {
    pub fn new(
        i18n: Entity<I18nEntity>,
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = vec![
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe(&spelling, |this, _, event: &SpellingUiEvent, cx| {
                if *event == SpellingUiEvent::DictionaryReady && this.needs_new_check(cx) {
                    this.run(WalkOp::Start, cx);
                }
                cx.notify();
            }),
            cx.subscribe(&grammar, Self::on_grammar_event),
            cx.on_release(|this, cx| {
                set_current_misspell(None, cx);
                let window = this.spelling.read(cx).window();
                this.grammar
                    .update(cx, |grammar, cx| grammar.close_walk(window, cx));
            }),
        ];
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe(&settings, |_, _, event: &SettingsChanged, cx| {
                    if event.full_reload || event.changed_ids.contains(&ids::WORKSPACE_SAVE_TIERS) {
                        cx.notify();
                    }
                }),
            );
        }
        Self {
            i18n,
            spelling,
            grammar,
            mode: CheckPanelMode::Spelling,
            grammar_walk: GrammarWalkViewState::default(),
            replacement_text: String::new(),
            selected_suggestion: None,
            focus_handle: cx.focus_handle(),
            checking: false,
            details_shown: false,
            walk: None,
            context: (String::new(), String::new()),
            replacement: None,
            language_open: false,
            language_anchor: Rc::default(),
            body_width: None,
            reported_least: None,
            pending_replacement: None,
            focus_replacement: false,
            action_pressed: false,
            focus_in: None,
            _subs: subs,
        }
    }

    pub fn mode(&self) -> CheckPanelMode {
        self.mode
    }

    /// Switches between Spelling and Grammar; a check under way goes on as the other kind.
    pub fn set_mode(&mut self, mode: CheckPanelMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        let was_checking = self.checking;
        self.stop(cx);
        self.mode = mode;
        if was_checking {
            self.start(cx);
        }
        cx.notify();
    }

    /// Ends the check, as when the panel closes.
    pub fn stop(&mut self, cx: &mut Context<Self>) {
        if !self.checking {
            return;
        }
        cx.notify();
        self.checking = false;
        self.walk = None;
        self.spelling.update(cx, |spelling, _| spelling.end_walk());
        self.grammar_walk = GrammarWalkViewState::default();
        set_current_misspell(None, cx);
        let window = self.window(cx);
        self.grammar
            .update(cx, |grammar, cx| grammar.close_walk(window, cx));
    }

    fn window(&self, cx: &App) -> WindowId {
        self.spelling.read(cx).window()
    }

    pub fn sync_replacement_from_walk(&mut self, walk: &SpellingWalkViewState) {
        if let Some(cur) = &walk.current {
            if let Some(first) = cur.suggestions.first() {
                self.replacement_text = first.clone();
                self.selected_suggestion = Some(0);
            } else {
                self.replacement_text = cur.word.clone();
                self.selected_suggestion = None;
            }
        } else {
            self.replacement_text.clear();
            self.selected_suggestion = None;
        }
    }

    pub fn replacement_text(&self) -> &str {
        &self.replacement_text
    }

    pub fn set_replacement_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.replacement_text = text.into();
        cx.notify();
    }

    pub fn selected_suggestion(&self) -> Option<usize> {
        self.selected_suggestion
    }
}

impl EventEmitter<PanelEvent> for SpellCheckerPanel {}

impl Focusable for SpellCheckerPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SpellCheckerPanel {
    fn panel_name(&self) -> &'static str {
        SPELLCHECKER_PANEL_NAME
    }

    fn dump(&self, _cx: &App) -> PanelState {
        PanelState::new(SPELLCHECKER_PANEL_NAME)
    }
}

impl Panel for SpellCheckerPanel {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get("spelling-spellchecker").into_owned())
    }

    fn title_suffix(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        Some(self.render_toolbar(window, cx))
    }
}

impl SpellCheckerPanel {
    pub fn is_checking(&self) -> bool {
        self.checking
    }

    /// Starts (or restarts) the check of the shown kind from the active line.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.checking = true;
        self.details_shown = false;
        self.focus_replacement = true;
        match self.mode {
            CheckPanelMode::Spelling => self.run(WalkOp::Start, cx),
            CheckPanelMode::Grammar => self.start_grammar(cx),
        }
    }

    fn start_grammar(&mut self, cx: &mut Context<Self>) {
        self.grammar_walk = GrammarWalkViewState::default();
        let window = self.window(cx);
        let open = cx.try_global::<WorkspaceHandle>().and_then(|workspace| {
            let workspace = workspace.0.read(cx);
            let document = workspace.active_in(window)?;
            Some((document, workspace.session_entity(document)?))
        });
        self.grammar.update(cx, |grammar, cx| match open {
            Some((document, session)) => grammar.start_walk(window, document, &session, cx),
            None => grammar.close_walk(window, cx),
        });
        self.show_grammar(cx);
    }

    fn on_grammar_event(
        &mut self,
        _: Entity<GrammarServiceEntity>,
        event: &GrammarUiEvent,
        cx: &mut Context<Self>,
    ) {
        let grammar_checking = self.checking && self.mode == CheckPanelMode::Grammar;
        match event {
            _ if !grammar_checking => {}
            GrammarUiEvent::WalkProblem(window, problem) if *window == self.window(cx) => {
                self.post_problem(problem, cx);
            }
            _ if self.grammar_walk.on != self.grammar.read(cx).grammar_on() => self.start(cx),
            _ => self.show_grammar(cx),
        }
        cx.notify();
    }

    fn show_grammar(&mut self, cx: &mut Context<Self>) {
        let window = self.window(cx);
        let grammar = self.grammar.read(cx);
        let next = grammar.walk_state(window, self.i18n.read(cx).runtime(), cx);
        let mark = grammar.walk_mark(window, cx);
        set_current_misspell(mark, cx);
        if next.finding.is_some() && next.finding != self.grammar_walk.finding {
            self.show_suggestions(next.finding.iter().flat_map(|found| &found.suggestions));
            self.focus_replacement = true;
            let document = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|workspace| workspace.0.read(cx).active_in(window));
            if let (Some(document), Some(mark)) = (document, mark) {
                show_line_in_grid(document, mark.line, cx);
            }
        }
        self.grammar_walk = next;
        cx.notify();
    }

    fn show_suggestions<'a>(&mut self, mut suggestions: impl Iterator<Item = &'a String>) {
        let first = suggestions.next();
        self.selected_suggestion = first.map(|_| 0);
        self.replacement_text = first.cloned().unwrap_or_default();
        self.pending_replacement = Some(self.replacement_text.clone());
    }

    fn post_problem(&self, problem: &GrammarProblem, cx: &mut Context<Self>) {
        let i18n = self.i18n.read(cx).runtime();
        let (title, text) = match problem {
            GrammarProblem::AnotherFileOpen => (
                "spelling-grammar-check",
                i18n.get("spelling-another-file-is-open-in").into_owned(),
            ),
            GrammarProblem::CheckerStopped => (
                "spelling-grammar-check",
                i18n.get("spelling-the-grammar-checker-stopped")
                    .into_owned(),
            ),
            GrammarProblem::LineChanged => (
                "spelling-replace",
                i18n.get("spelling-the-line-changed-since-it").into_owned(),
            ),
            GrammarProblem::TextProtected => (
                "spelling-replace",
                i18n.get("spelling-the-text-there-cannot-be").into_owned(),
            ),
            GrammarProblem::WordNotAdded(word) => {
                let mut args = FluentArgs::new();
                args.set("arg1", word.clone());
                (
                    "spelling-add-to-dictionary-756732e4",
                    i18n.format("spelling-was-not-added-to-the", &args),
                )
            }
        };
        let title = i18n.get(title).into_owned();
        post_toast(ToastLevel::Error, title, text, Vec::new(), cx);
    }

    fn post_refusal(&self, action: &str, refusal: CommandRefusal, cx: &mut Context<Self>) {
        let document_named_the_lines = refusal == CommandRefusal::LockedLines;
        if document_named_the_lines {
            return;
        }
        let i18n = self.i18n.read(cx).runtime();
        let title = i18n.get(action).into_owned();
        let text = i18n.get(refusal_text(refusal)).into_owned();
        post_toast(ToastLevel::Error, title, text, Vec::new(), cx);
    }

    fn replace(&mut self, cx: &mut Context<Self>) {
        let text = self.replacement_value(cx);
        match self.mode {
            CheckPanelMode::Spelling => self.run(WalkOp::Replace(&text), cx),
            CheckPanelMode::Grammar => {
                let window = self.window(cx);
                self.grammar
                    .update(cx, |grammar, cx| grammar.walk_replace(window, &text, cx));
            }
        }
    }

    fn ignore(&mut self, cx: &mut Context<Self>) {
        match self.mode {
            CheckPanelMode::Spelling => self.run(WalkOp::Ignore, cx),
            CheckPanelMode::Grammar => {
                let window = self.window(cx);
                self.grammar
                    .update(cx, |grammar, cx| grammar.walk_ignore(window, cx));
            }
        }
    }

    fn ignore_rule(&mut self, cx: &mut Context<Self>) {
        let window = self.window(cx);
        let group = self
            .grammar
            .update(cx, |grammar, cx| grammar.walk_ignore_rule(window, cx));
        if let Some(group) = group {
            post_rule_group_off(group, &self.grammar, cx);
        }
    }

    fn cancel_grammar(&mut self, cx: &mut Context<Self>) {
        let window = self.window(cx);
        self.grammar
            .update(cx, |grammar, cx| grammar.cancel_walk(window, cx));
    }

    /// Whether the check has nothing to lose by starting over with the dictionary just loaded.
    fn needs_new_check(&self, cx: &App) -> bool {
        let Some(walk) = self.walk.as_ref().filter(|_| self.checking) else {
            return false;
        };
        let language = self.spelling.read(cx).dictionary_language();
        self.mode == CheckPanelMode::Spelling
            && (walk.current.is_none() || walk.dictionary_language != language)
    }

    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown_in = window.window_handle();
        if !matches!(&self.focus_in, Some((followed, _)) if *followed == shown_in) {
            let focus_in = cx.on_focus_in(&self.focus_handle, window, |this, _, cx| {
                this.check_what_changed_elsewhere(cx);
            });
            self.focus_in = Some((shown_in, focus_in));
        }
    }

    /// Restarts the check if the line was edited or left meanwhile, but never under a pressed
    /// action, which would then act on another word.
    fn check_what_changed_elsewhere(&mut self, cx: &mut Context<Self>) {
        if self.checking && self.mode == CheckPanelMode::Spelling && !self.action_pressed {
            self.run(WalkOp::Activated, cx);
        }
    }

    fn holds_actions<E: InteractiveElement>(element: E, cx: &Context<Self>) -> E {
        element
            .capture_any_mouse_down(cx.listener(|this, _, _, _| this.action_pressed = true))
            .capture_any_mouse_up(cx.listener(|this, _, _, _| this.action_pressed = false))
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.action_pressed = false),
            )
    }

    fn dictionary_tier(&self, cx: &App) -> Option<Tier> {
        dictionary_tier(self.window(cx), cx)
    }

    fn add_word(&mut self, cx: &mut Context<Self>) {
        let tier = match self.dictionary_tier(cx) {
            Some(Tier::Project) => WordTier::Project,
            Some(Tier::Mine) | None => WordTier::Mine,
        };
        match self.mode {
            CheckPanelMode::Spelling => self.run(WalkOp::AddWord(tier), cx),
            CheckPanelMode::Grammar => {
                let window = self.window(cx);
                self.grammar
                    .update(cx, |grammar, cx| grammar.walk_add_word(window, tier, cx));
            }
        }
    }

    fn run(&mut self, op: WalkOp<'_>, cx: &mut Context<Self>) {
        let Some(shared) = cx.try_global::<SharedSessionHandle>().map(|h| h.0.clone()) else {
            return;
        };
        let (doc, session) = {
            let shared = shared.read(cx);
            (shared.active_document(), shared.active_session())
        };
        let (Some(doc), Some(session)) = (doc, session) else {
            set_current_misspell(None, cx);
            self.walk = Some(self.spelling.read(cx).walk_view_state(
                None,
                false,
                false,
                false,
                self.i18n.read(cx).runtime(),
            ));
            cx.notify();
            return;
        };
        let doc_id = doc.0;
        let words_of = match op {
            WalkOp::AddWord(tier) => Some(tier),
            _ => None,
        };
        let action = match op {
            WalkOp::ReplaceAll(_) => "spelling-replace-all",
            _ => "spelling-replace",
        };
        let (step, changed) = self.spelling.update(cx, |sp, sp_cx| {
            session.update(sp_cx, |entity, entity_cx| {
                entity.update_session(entity_cx, |s| sp.run_walk_op(doc_id, s, op))
            })
        });
        if changed {
            self.spelling.update(cx, |_, cx| {
                if let Some(tier) = words_of {
                    cx.emit(SpellingUiEvent::WordsChanged(tier));
                }
                cx.emit(SpellingUiEvent::SpellingChanged)
            });
        }
        let step = match step {
            Ok(step) => step,
            Err(refusal) => {
                self.post_refusal(action, refusal, cx);
                return;
            }
        };
        if step.unchanged {
            return;
        }
        let state = {
            let session = session.read(cx).session();
            self.spelling.read(cx).walk_view_state(
                Some(session),
                false,
                step.restarted,
                step.unchanged,
                self.i18n.read(cx).runtime(),
            )
        };
        let found = state.current.as_ref().and_then(|cur| {
            let doc = session.read(cx).session().document();
            let line = doc.line(cur.line)?;
            let raw = String::from_utf8_lossy(&line.text).into_owned();
            let before = raw.get(..cur.start).map(|t| project(t).text)?;
            let after = raw.get(cur.end..).map(|t| project(t).text)?;
            let mark = CurrentMisspell::from_utf8_range(cur.line, &raw, cur.start, cur.end);
            Some(((before, after), mark))
        });
        let (context, mark) = found.unwrap_or_default();
        self.context = context;
        set_current_misspell(mark, cx);
        if let Some(mark) = mark {
            show_line_in_grid(doc, mark.line, cx);
        }
        self.sync_replacement_from_walk(&state);
        self.pending_replacement = Some(self.replacement_text.clone());
        self.walk = Some(state);
        cx.notify();
    }

    fn replacement_value(&self, cx: &App) -> String {
        self.replacement
            .as_ref()
            .map(|r| r.read(cx).value().to_string())
            .unwrap_or_else(|| self.replacement_text.clone())
    }

    fn choose_language(&mut self, symbol: String, cx: &mut Context<Self>) {
        self.language_open = false;
        self.spelling
            .update(cx, |sp, cx| sp.set_dictionary_language(&symbol, cx));
        if self.checking && self.mode == CheckPanelMode::Spelling {
            self.run(WalkOp::Start, cx);
        }
        cx.notify();
    }

    fn dictionary_label(&self, symbol: &str, cx: &App) -> String {
        dictionary_display_name(symbol, self.i18n.read(cx).runtime())
    }

    fn render_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let i18n = self.i18n.read(cx).runtime();
        let labels = ["spelling-spelling", "spelling-grammar-e289ba5f"]
            .map(|id| SharedString::from(i18n.get(id).into_owned()));
        let check = i18n.get("spelling-check").into_owned();
        let cancel = SharedString::from(i18n.get("spelling-cancel").into_owned());
        let status = self.status_text(cx);
        let walking = self.grammar_walk.walking;
        let (small, body) = (type_role_size(12.0, cx), UiFont::current(cx).size);
        let label_width = |text: &SharedString, weight| text_width(text, body, weight, window, cx);
        let cell = labels
            .iter()
            .flat_map(|text| {
                [FontWeight::NORMAL, FontWeight::SEMIBOLD].map(|w| label_width(text, w))
            })
            .fold(0.0, f32::max)
            + 20.0;
        let cancel_width = if walking {
            8.0 + (label_width(&cancel, FontWeight::NORMAL) + 24.0).max(80.0)
        } else {
            0.0
        };
        let status_width = text_width(
            &self.longest_status(cx),
            small,
            FontWeight::NORMAL,
            window,
            cx,
        );
        let fits = ToolbarFit::new(
            cell * labels.len() as f32 + 2.0 + cancel_width,
            (self.mode == CheckPanelMode::Spelling).then_some(8.0 + LANGUAGE_WIDTH),
            8.0 + status_width,
            cx.try_global::<DockToolbarRoom>()
                .map_or(f32::INFINITY, |room| room.0),
        );
        let view = cx.entity().downgrade();
        let current = usize::from(self.mode == CheckPanelMode::Grammar);
        let modes = SegmentedButtons::new("spell-mode", labels.map(Segment::new).to_vec(), current)
            .aria_label(check)
            .on_activate(move |index, _, cx| {
                let mode = match index {
                    0 => CheckPanelMode::Spelling,
                    _ => CheckPanelMode::Grammar,
                };
                let _ = view.update(cx, |this, cx| this.set_mode(mode, cx));
            });
        let language = self.spelling.read(cx).dictionary_language().to_owned();
        let shown = self.dictionary_label(&language, cx);
        let symbols = self.spelling.read(cx).available_languages();
        let items: Vec<SharedString> = symbols
            .iter()
            .map(|s| self.dictionary_label(s, cx).into())
            .collect();
        let current = symbols.iter().position(|s| *s == language);
        let mut combo = div()
            .relative()
            .w(px(LANGUAGE_WIDTH))
            .text_size(small)
            .child(self.language_face(shown, &c, cx));
        if self.language_open
            && let Some(anchor) = self.language_anchor.get()
        {
            let pick = cx.entity().downgrade();
            let dismiss = cx.entity().downgrade();
            combo = combo.child(
                ComboPopupList::new("spell-language-popup", anchor, items, current)
                    .on_select(move |index, _, cx| {
                        let symbol = symbols[index].clone();
                        let _ = pick.update(cx, |this, cx| this.choose_language(symbol, cx));
                    })
                    .on_dismiss(move |_, cx| {
                        let _ = dismiss.update(cx, |this, cx| {
                            this.language_open = false;
                            cx.notify();
                        });
                    }),
            );
        }
        program_text(div(), cx)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .child(div().flex_none().child(modes))
            .when(fits.language, |el| el.child(combo))
            .when(fits.status, |el| {
                el.child(
                    div()
                        .w(px(status_width))
                        .text_size(small)
                        .font_features(tabular_figures())
                        .text_color(rgba(c.muted))
                        .truncate()
                        .child(status),
                )
            })
            .when(walking, |el| {
                el.child(
                    Button::new("grammar-cancel", cancel)
                        .flat()
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_grammar(cx))),
                )
            })
            .into_any_element()
    }

    fn longest_status(&self, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", 8888);
        args.set("arg2", 8888);
        args.set("count", 888);
        let i18n = self.i18n.read(cx).runtime();
        i18n.format("spelling-line-of-found-so-far", &args).into()
    }

    fn status_text(&self, cx: &App) -> String {
        let i18n = self.i18n.read(cx).runtime();
        let grammar = &self.grammar_walk;
        let mut args = FluentArgs::new();
        args.set("arg2", grammar.total as i64);
        if grammar.walking {
            args.set("arg1", grammar.checked as i64);
            return i18n.format("spelling-checking-line-of-1998db01", &args);
        }
        if let Some(found) = &grammar.finding {
            args.set("arg1", found.line as i64);
            args.set("count", grammar.count as i64);
            return i18n.format("spelling-line-of-found-so-far", &args);
        }
        self.walk
            .as_ref()
            .filter(|walk| self.checking && walk.current.is_some())
            .map(|walk| walk.status_line.clone())
            .unwrap_or_default()
    }

    fn language_face(
        &self,
        shown: String,
        c: &ControlColours,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let open = self.language_open;
        let name = self.i18n.read(cx).get("spelling-dictionary-language");
        let name = SharedString::from(name.into_owned());
        let anchor = self.language_anchor.clone();
        let chevron = rgba(c.muted);
        let look = FieldLook {
            editing: open,
            hover_fill: Some(over(c.hover, Some(c.raised))),
            ..FieldLook::default()
        };
        let down = over(c.pressed, Some(c.raised));
        field_frame(look, c)
            .id("spell-language")
            .a11y_combobox(name, shown.clone(), open)
            .bg(rgba(c.raised))
            .pl(px(8.0))
            .pr(px(26.0))
            .text_color(rgba(c.text))
            .active(move |s| s.bg(rgba(down)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.language_open = !this.language_open;
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(shown),
            )
            .child(
                canvas(
                    move |bounds, _, _| anchor.set(Some(bounds)),
                    move |bounds, _, window, _| {
                        let at = Bounds::new(
                            gpui::point(
                                bounds.origin.x + bounds.size.width - px(18.0),
                                bounds.origin.y + (bounds.size.height - px(5.0)) / 2.0,
                            ),
                            size(px(10.0), px(5.0)),
                        );
                        paint_chevron(window, at, false, chevron);
                    },
                )
                .absolute()
                .top(px(-1.0))
                .bottom(px(-1.0))
                .left(px(-1.0))
                .right(px(-1.0)),
            )
    }

    fn render_empty(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let walk = self.walk.clone().unwrap_or_else(|| {
            self.spelling.read(cx).walk_view_state(
                None,
                false,
                false,
                false,
                self.i18n.read(cx).runtime(),
            )
        });
        let checking = self.checking;
        let finished = checking && walk.spelling_on && walk.has_dictionary;
        let setting = match (checking, walk.has_dictionary, walk.spelling_on) {
            (true, _, false) => Some(ids::EDITOR_SPELLCHECKER),
            (true, false, true) => Some(ids::EDITOR_DICTIONARY_LANGUAGE),
            _ => None,
        };
        let no_dictionary = checking && walk.show_no_dictionary_mark;
        let action = Button::new("spell-empty-action", walk.empty_action.clone())
            .kind(if finished {
                ButtonKind::Flat
            } else {
                ButtonKind::Normal
            })
            .on_click(cx.listener(move |this, _, _, cx| match setting {
                Some(setting) => open_setting(setting, cx),
                None => this.start(cx),
            }));
        let details = no_dictionary.then(|| {
            let label = self.i18n.read(cx).get("spelling-details").into_owned();
            Button::new("spell-empty-details", label)
                .flat()
                .checked(self.details_shown)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.details_shown = !this.details_shown;
                    cx.notify();
                }))
        });
        let empty = EmptyState {
            heading: walk.empty_heading.into(),
            result: checking,
            warns: no_dictionary,
            detail: (finished || (no_dictionary && self.details_shown))
                .then(|| walk.empty_detail.into()),
            actions: [Some(action), details].into_iter().flatten().collect(),
        };
        div()
            .id("spell-empty")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(8.0))
            .child(Self::holds_actions(div(), cx).w_full().child(empty))
            .into_any_element()
    }

    fn found_view(&self, cx: &App) -> Option<FoundView> {
        let i18n = self.i18n.read(cx).runtime();
        let mut args = FluentArgs::new();
        if self.mode == CheckPanelMode::Grammar {
            let found = self.grammar_walk.finding.clone()?;
            args.set("arg1", found.line as i64);
            args.set("arg2", self.grammar_walk.group_name.clone());
            return Some(FoundView {
                line_label: (found.line > 0).then(|| i18n.format("spelling-line-84996e4e", &args)),
                message: Some(found.message),
                before: found.before,
                text: found.text,
                after: found.after,
                colour: active_theme(cx).content.grammar,
                suggestions: found.suggestions,
                word: found.word,
            });
        }
        let walk = self.walk.as_ref()?;
        let current = walk.current.clone()?;
        let (before, after) = self.context.clone();
        args.set("arg1", walk.line_number as i64);
        Some(FoundView {
            line_label: (walk.line_number > 0)
                .then(|| i18n.format("spelling-line-e9c0c363", &args)),
            message: None,
            before,
            text: current.word,
            after,
            colour: ControlColours::active(cx).text,
            suggestions: current.suggestions,
            word: true,
        })
    }

    fn render_found(
        &mut self,
        found: FoundView,
        layout: BodyLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let grammar = self.mode == CheckPanelMode::Grammar;
        let replacement = match self.replacement.clone() {
            Some(r) => r,
            None => {
                let initial = self.replacement_text.clone();
                let r = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                let sub = cx.subscribe(&r, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.replace(cx);
                    }
                });
                self._subs.push(sub);
                self.replacement = Some(r.clone());
                r
            }
        };
        if let Some(text) = self.pending_replacement.take() {
            replacement.update(cx, |state, cx| state.set_value(text, window, cx));
        }
        if std::mem::take(&mut self.focus_replacement)
            && (!grammar || self.focus_handle.contains_focused(window, cx))
        {
            let field = replacement.clone();
            window.defer(cx, move |window, cx| {
                field.update(cx, |state, cx| state.focus(window, cx));
            });
        }
        let i18n = self.i18n.read(cx).runtime();
        let replace_with = i18n.get("spelling-replace-with").into_owned();
        let no_suggestions = i18n.get("spelling-no-suggestions").into_owned();
        let suggestions_name = i18n.get("spelling-suggestions").into_owned();
        let word_name = if grammar {
            found.text.clone()
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", found.text.clone());
            i18n.format("spelling-misspelled-word", &args)
        };
        let labels = [
            i18n.get("spelling-replace").into_owned(),
            i18n.get("spelling-replace-all").into_owned(),
            i18n.get("spelling-ignore").into_owned(),
            i18n.get("spelling-ignore-all").into_owned(),
            i18n.get("spelling-ignore-this-rule").into_owned(),
        ];
        let to_project = i18n
            .get("spelling-add-to-project-dictionary-7eb3d606")
            .into_owned();
        let to_mine = i18n
            .get("spelling-add-to-my-dictionary-8484da3e")
            .into_owned();
        let where_to_add = i18n.get("spelling-where-to-add").into_owned();
        let tier = self.dictionary_tier(cx);
        let add = match tier {
            None => i18n.get("spelling-add-to-dictionary-756732e4").into_owned(),
            Some(Tier::Project) => to_project.clone(),
            Some(Tier::Mine) => to_mine.clone(),
        };
        let word_range = found.before.len()..found.before.len() + found.text.len();
        let word_colour = HighlightStyle::color(rgba(found.colour).into());
        let context = format!("{}{}{}", found.before, found.text, found.after);
        let word_size = type_role_size(20.0, cx);
        let small = type_role_size(12.0, cx);
        let word_column = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .flex_1()
            .min_w(px(WORD_LEAST_WIDTH))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(
                        div()
                            .id("spell-found-text")
                            .a11y_static_text(word_name)
                            .text_size(word_size)
                            .line_height(UiFont::current(cx).text_line_height(word_size, cx))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(found.text.clone()),
                    )
                    .children(found.line_label.map(|line| {
                        div()
                            .flex_shrink_0()
                            .text_size(small)
                            .font_features(tabular_figures())
                            .text_color(rgba(c.muted))
                            .child(line)
                    })),
            )
            .children(found.message.map(|message| {
                let message = SharedString::from(message);
                let line = div()
                    .id("grammar-message")
                    .truncate()
                    .child(message.clone());
                with_tooltip(line, Some(message))
            }))
            .child(
                div()
                    .text_color(rgba(c.muted))
                    .truncate()
                    .child(StyledText::new(context).with_highlights([(word_range, word_colour)])),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(small)
                            .text_color(rgba(c.muted))
                            .child(replace_with.clone()),
                    )
                    .child(
                        div().flex_1().child(
                            TextField::new("spell-replacement", &replacement)
                                .height(CONTROL_HEIGHT)
                                .aria_label(replace_with),
                        ),
                    ),
            );
        let mut list = div()
            .id("spell-suggestions")
            .role(accesskit::Role::List)
            .aria_label(suggestions_name)
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll();
        if found.suggestions.is_empty() {
            list = list.items_center().justify_center().child(
                div()
                    .text_size(small)
                    .text_color(rgba(c.muted))
                    .child(no_suggestions),
            );
        }
        for (i, suggestion) in found.suggestions.iter().enumerate() {
            let on = self.selected_suggestion == Some(i);
            let text = suggestion.clone();
            let click_text = suggestion.clone();
            list = list.child(
                div()
                    .id(("spell-suggestion", i))
                    .role(accesskit::Role::ListItem)
                    .aria_label(text.clone())
                    .aria_selected(on)
                    .relative()
                    .h(px(SUGGESTION_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px(px(8.0))
                    .when(on, |el| {
                        el.bg(rgba(c.select)).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.0))
                                .bg(rgba(c.accent)),
                        )
                    })
                    .hover(move |s| s.bg(rgba(c.hover)))
                    .cursor_pointer()
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            this.selected_suggestion = Some(i);
                            this.replacement_text = click_text.clone();
                            if let Some(r) = this.replacement.clone() {
                                let t = click_text.clone();
                                r.update(cx, |state, cx| state.set_value(t, window, cx));
                            }
                            if event.click_count() >= 2 {
                                this.replace(cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(text),
            );
        }
        let suggestions = Self::holds_actions(div(), cx)
            .w(px(if layout.stacked {
                SUGGESTIONS_LEAST_WIDTH
            } else {
                SUGGESTIONS_WIDTH
            }))
            .min_w(px(SUGGESTIONS_LEAST_WIDTH))
            .h_full()
            .p(px(1.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.field))
            .child(list);
        let [replace, replace_all, ignore, ignore_all, ignore_rule] = labels;
        let mut actions = vec![
            Button::new("spell-replace", replace)
                .primary()
                .on_click(cx.listener(|this, _, _, cx| this.replace(cx))),
        ];
        let ignore = Button::new("spell-ignore", ignore)
            .on_click(cx.listener(|this, _, _, cx| this.ignore(cx)));
        if grammar {
            actions.push(ignore);
        } else {
            actions.push(
                Button::new("spell-replace-all", replace_all).on_click(cx.listener(
                    |this, _, _, cx| {
                        let text = this.replacement_value(cx);
                        this.run(WalkOp::ReplaceAll(&text), cx);
                    },
                )),
            );
            actions.push(ignore);
            actions.push(
                Button::new("spell-ignore-all", ignore_all)
                    .on_click(cx.listener(|this, _, _, cx| this.run(WalkOp::IgnoreAll, cx))),
            );
        }
        let ignore_rule = grammar.then(|| {
            div().when(!layout.stacked, |cell| cell.col_span(2)).child(
                Button::new("grammar-ignore-rule", ignore_rule)
                    .on_click(cx.listener(|this, _, _, cx| this.ignore_rule(cx))),
            )
        });
        let add_word = div()
            .col_span(2)
            .flex()
            .flex_row_for(self.i18n.read(cx).direction())
            .gap(px(1.0))
            .child(
                div().flex_1().child(
                    Button::new("spell-add-word", add)
                        .icon("dictionary-add")
                        .height(CONTROL_HEIGHT)
                        .disabled(!found.word)
                        .on_click(cx.listener(|this, _, _, cx| this.add_word(cx))),
                ),
            )
            .children(tier.map(|tier| {
                TierSaveArrow::new("spell-add-word-arrow", &self.i18n, tier)
                    .texts(to_project, to_mine, where_to_add)
                    .disabled(!found.word)
                    .on_tier_change(|tier, _, cx| remember_dictionary_tier(tier, cx))
            }));
        let actions = Self::holds_actions(div(), cx)
            .grid()
            .grid_cols(if layout.stacked { 3 } else { 2 })
            .items_center()
            .gap(px(ACTION_GAP))
            .flex_shrink_0()
            .children(actions.into_iter().map(|button| div().child(button)))
            .children(ignore_rule)
            .child(add_word);
        let body = div().size_full().flex().p(px(BODY_MARGIN));
        if layout.stacked {
            let lookup = div()
                .flex()
                .flex_row()
                .gap(px(COLUMN_GAP))
                .flex_1()
                .min_h(px(layout.lookup_height))
                .child(word_column)
                .child(suggestions);
            return body
                .flex_col()
                .gap(px(ACTION_GAP))
                .child(lookup)
                .child(actions.w_full())
                .into_any_element();
        }
        body.flex_row()
            .gap(px(COLUMN_GAP))
            .child(word_column)
            .child(suggestions)
            .child(actions.self_start().w(px(ACTIONS_WIDTH)))
            .into_any_element()
    }

    fn body_layout(&self, window: &Window, cx: &App) -> BodyLayout {
        let font = UiFont::current(cx);
        let line = f32::from(font.line_height);
        let word = f32::from(font.text_line_height(type_role_size(20.0, cx), cx));
        let grammar = self.mode == CheckPanelMode::Grammar;
        let message = if grammar { line + 4.0 } else { 0.0 };
        let labels: &[&str] = if grammar {
            &[
                "spelling-replace",
                "spelling-ignore",
                "spelling-ignore-this-rule",
            ]
        } else {
            &[
                "spelling-replace",
                "spelling-replace-all",
                "spelling-ignore",
                "spelling-ignore-all",
            ]
        };
        let i18n = self.i18n.read(cx).runtime();
        let widest = labels
            .iter()
            .map(|id| {
                let label = SharedString::from(i18n.get(id).into_owned());
                text_width(&label, font.size, FontWeight::SEMIBOLD, window, cx) + 24.0
            })
            .fold(80.0, f32::max);
        BodyLayout::new(
            self.body_width,
            word + 4.0 + message + line + 4.0 + CONTROL_HEIGHT,
            button_height(window, cx),
            widest,
        )
    }

    fn report_least(&mut self, least: Size<Pixels>, window: &Window, cx: &mut App) {
        if self.reported_least.replace(least) == Some(least) {
            return;
        }
        let shown_in = window.window_handle().window_id();
        cx.defer(move |cx| {
            let Some(dock) = workspace_for_window(shown_in, cx) else {
                return;
            };
            let main = dock.read(cx).main_window();
            let _ = main.update(cx, |_, window, cx| {
                dock.update(cx, |dock, cx| {
                    dock.set_panel_min_size(SPELLCHECKER_PANEL_NAME, Some(least), window, cx);
                });
            });
        });
    }

    fn measure_body(&self, cx: &Context<Self>) -> impl IntoElement {
        let shown = self.body_width;
        let view = cx.entity().downgrade();
        canvas(
            move |bounds, _, cx| {
                let width = f32::from(bounds.size.width);
                if shown != Some(width) {
                    cx.defer(move |cx| {
                        let _ = view.update(cx, |this, cx| {
                            this.body_width = Some(width);
                            cx.notify();
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
}

fn open_setting(setting: &str, cx: &mut App) {
    let link = json!({ "link": format!("hikarisub://settings/{setting}") });
    let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &link, None, cx);
}

impl Render for SpellCheckerPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.follow_focus(window, cx);
        let c = ControlColours::active(cx);
        let dir = self.i18n.read(cx).direction();
        let found = self.checking.then(|| self.found_view(cx)).flatten();
        let walking = self.grammar_walk.walking;
        let layout = self.body_layout(window, cx);
        self.report_least(layout.least, window, cx);
        let body = match (found, self.mode) {
            (Some(found), _) => self.render_found(found, layout, window, cx),
            (None, CheckPanelMode::Spelling) => self.render_empty(cx),
            (None, CheckPanelMode::Grammar) => self.render_grammar_empty(window, cx),
        };
        let progress = self.grammar_walk.checked as f32 / self.grammar_walk.total.max(1) as f32;
        program_text(div(), cx)
            .id("spellchecker-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(c.field))
            .text_color(rgba(c.text))
            .text_align_for(dir)
            .relative()
            .when(walking, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h(px(2.0))
                        .w(relative(progress.min(1.0)))
                        .bg(rgba(c.accent)),
                )
            })
            .child(self.measure_body(cx))
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl SpellCheckerPanel {
    fn render_grammar_empty(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.checking && std::mem::take(&mut self.focus_replacement) {
            let panel = self.focus_handle.clone();
            window.defer(cx, move |window, cx| window.focus(&panel, cx));
            self.focus_replacement = self.grammar_walk.walking;
        }
        let holder = div()
            .id("grammar-empty")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .px(px(8.0));
        if self.grammar_walk.walking {
            return holder.into_any_element();
        }
        let on = self.grammar.read(cx).grammar_on();
        let i18n = self.i18n.read(cx).runtime();
        let (heading, action) = match (on, self.checking) {
            (false, _) => ("spelling-grammar-check-is-off", "spelling-grammar-settings"),
            (true, false) => (
                "spelling-checks-the-grammar-of-the",
                "spelling-check-grammar",
            ),
            (true, true) if self.grammar_walk.cancelled => {
                ("spelling-grammar-check-cancelled", "spelling-check-again")
            }
            (true, true) => ("spelling-no-more-grammar-findings", "spelling-check-again"),
        };
        let detail = if !on {
            Some(
                i18n.get("spelling-choose-an-english-in-settings")
                    .into_owned(),
            )
        } else if self.checking && self.grammar_walk.done {
            let mut args = FluentArgs::new();
            args.set("count", self.grammar_walk.checked as i64);
            Some(i18n.format("spelling-lines-checked-a4605f2d", &args))
        } else {
            None
        };
        let action = Button::new("grammar-empty-action", i18n.get(action).into_owned())
            .kind(if on && self.checking {
                ButtonKind::Flat
            } else {
                ButtonKind::Normal
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if on {
                    this.start(cx);
                } else {
                    open_setting(ids::GRAMMAR_LANGUAGE, cx);
                }
            }));
        let empty = EmptyState {
            heading: i18n.get(heading).into_owned().into(),
            result: self.checking || !on,
            warns: false,
            detail: detail.map(SharedString::from),
            actions: vec![action],
        };
        holder.child(empty).into_any_element()
    }
}

#[derive(IntoElement)]
struct EmptyState {
    heading: SharedString,
    result: bool,
    warns: bool,
    detail: Option<SharedString>,
    actions: Vec<Button>,
}

impl RenderOnce for EmptyState {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let mark = self
            .warns
            .then(|| icon("notice-warning", 16.0, c.danger, c.danger, window, cx))
            .flatten();
        let heading = div()
            .min_w_0()
            .map(|heading| {
                if self.result {
                    heading.font_weight(FontWeight::SEMIBOLD)
                } else {
                    heading.text_color(rgba(c.muted))
                }
            })
            .child(self.heading);
        let dir = program_direction(cx);
        let row = || {
            div()
                .flex()
                .flex_row_for(dir)
                .max_w_full()
                .justify_center()
                .gap(px(8.0))
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(px(8.0))
            .child(row().items_center().children(mark).child(heading))
            .children(self.detail.filter(|text| !text.is_empty()).map(|text| {
                div()
                    .max_w_full()
                    .text_size(type_role_size(12.0, cx))
                    .font_features(tabular_figures())
                    .text_color(rgba(c.muted))
                    .child(text)
            }))
            .child(row().children(self.actions))
    }
}

struct FoundView {
    line_label: Option<String>,
    message: Option<String>,
    before: String,
    text: String,
    after: String,
    colour: Colour,
    suggestions: Vec<String>,
    word: bool,
}

fn refusal_text(refusal: CommandRefusal) -> &'static str {
    match refusal {
        CommandRefusal::Protected => "documents-the-reference-is-protected-read",
        CommandRefusal::ReadOnly => "documents-a-macro-is-running-on",
        CommandRefusal::InvalidDraft => "documents-the-edited-line-cannot-be",
        _ => "documents-the-change-was-refused",
    }
}

fn post_toast(
    level: ToastLevel,
    title: String,
    text: String,
    actions: Vec<ToastButton>,
    cx: &mut App,
) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) {
        toasts.update(cx, |toasts, cx| {
            toasts.push_notice_with_actions(level, title, text, actions, cx);
        });
    }
}

/// Says that a grammar rule group was turned off, with Undo and a way to its settings.
pub(crate) fn post_rule_group_off(
    group: usize,
    grammar: &Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let runtime = i18n.read(cx).runtime();
    let Some(info) = grammar.read(cx).groups(runtime).into_iter().nth(group) else {
        return;
    };
    let mut title = FluentArgs::new();
    title.set("arg1", info.title);
    let mut text = FluentArgs::new();
    text.set("count", info.rule_count as i64);
    let title = runtime.format("spelling-turned-off", &title);
    let text = runtime.format("spelling-grammar-check-no-longer-uses", &text);
    let undo = ToastButton::new(
        "spelling-undo",
        Some(Arc::new(move |cx: &mut App| {
            if let Some(grammar) = cx.try_global::<GrammarServiceHandle>().map(|h| h.0.clone()) {
                grammar.update(cx, |grammar, cx| grammar.set_group(group, true, cx));
            }
        })),
    );
    let settings = ToastButton::new(
        "spelling-grammar-settings",
        Some(Arc::new(|cx: &mut App| {
            open_setting(ids::GRAMMAR_LANGUAGE, cx);
        })),
    );
    post_toast(ToastLevel::Info, title, text, vec![undo, settings], cx);
}

/// Registration adapter inserting [`SpellCheckerPanel`] into `hikari-shell` / `hikari-dock`.
pub struct SpellCheckerPanelRegistration {
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
}

impl SpellCheckerPanelRegistration {
    pub fn new(
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
    ) -> Self {
        Self { spelling, grammar }
    }
}

impl PanelRegistration for SpellCheckerPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(SPELLCHECKER_PANEL_NAME, "spelling-spellchecker");
        desc.icon = Some(Cow::Borrowed("spellcheck"));
        desc.preferred_placement = DockPlacement::Right;
        desc.minimum_body_hint = size(px(420.0), px(106.0));
        desc.toggle_command = Some(Cow::Borrowed(SPELL_CHECK_COMMAND_ID));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let i18n_entity = i18n.clone();
        let spelling = match shell_window_of(window.window_handle().window_id(), cx) {
            Some(shell) if cx.has_global::<SpellingServiceHandle>() => {
                window_spelling_service(shell, cx)
            }
            _ => self.spelling.clone(),
        };
        let grammar = self.grammar.clone();
        let view = cx.new(|cx| SpellCheckerPanel::new(i18n_entity, spelling, grammar, cx));
        cx.set_global(OpenSpellchecker {
            panel: Some(view.downgrade()),
        });
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        DockPanelEntry::new(meta, view)
    }
}

#[derive(Default)]
struct OpenSpellchecker {
    panel: Option<WeakEntity<SpellCheckerPanel>>,
}

impl Global for OpenSpellchecker {}

/// Starts the check when the panel is shown, unless one is under way.
pub fn check_shown_panel(panel: &Entity<SpellCheckerPanel>, cx: &mut App) {
    panel.update(cx, |panel, cx| {
        if !panel.checking {
            panel.start(cx);
        }
    });
}

/// Shows the Spellchecker panel (`GLOBAL_OPEN_SPELLCHECKER`); a check already under way restarts
/// from the active line.
pub fn open_spellchecker(cx: &mut App) {
    let checking = checking_panel(cx);
    hikari_shell::show_panel(SPELLCHECKER_PANEL_NAME, cx);
    if let Some(panel) = checking {
        panel.update(cx, |panel, cx| panel.start(cx));
    }
}

fn checking_panel(cx: &App) -> Option<Entity<SpellCheckerPanel>> {
    cx.try_global::<OpenSpellchecker>()
        .and_then(|open| open.panel.as_ref()?.upgrade())
        .filter(|panel| panel.read(cx).is_checking())
}

/// Whether the Spellchecker panel is in the middle of a check.
pub fn spellchecker_is_checking(cx: &App) -> bool {
    checking_panel(cx).is_some()
}

pub fn register_spellchecker_panel(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    if !cx.has_global::<PanelRegistrationStore>() {
        cx.set_global(PanelRegistrationStore::new());
    }
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        store.register(SpellCheckerPanelRegistration::new(spelling, grammar));
    });
    register_panel_menu(cx, SPELLCHECKER_PANEL_NAME, spellchecker_menu_rows);
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(SPELL_CHECK_COMMAND_ID, |_, _, cx| {
                open_spellchecker(cx);
                Ok(json!({ "panel": SPELLCHECKER_PANEL_NAME }))
            });
            registry.set_needs(SPELL_CHECK_COMMAND_ID, &[Need::Document]);
            register_menu_commands(registry);
        });
    }
}

pub fn build_spellchecker_panel_for_test(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) -> Entity<SpellCheckerPanel> {
    let i18n = cx.global::<I18nHandle>().0.clone();
    cx.new(|cx| SpellCheckerPanel::new(i18n, spelling, grammar, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_panel_puts_the_actions_under_the_word() {
        let layout = |width| BodyLayout::new(Some(width), 77.0, 24.0, 107.0);
        let (wide, narrow) = (layout(764.0), layout(763.0));
        assert!(!wide.stacked);
        assert!(narrow.stacked);
        assert_eq!(wide.least, size(px(420.0), px(106.0)));
        assert_eq!(narrow.least, size(px(420.0), px(170.0)));

        let long_labels = BodyLayout::new(Some(500.0), 122.0, 32.0, 160.0);
        assert_eq!(long_labels.least, size(px(512.0), px(218.0)));
    }
}
