use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Bounds, Context,
    Entity, EventEmitter, FocusHandle, Focusable, FontWeight, Global, InteractiveElement,
    IntoElement, MouseButton, ParentElement as _, Pixels, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, canvas, div,
    prelude::FluentBuilder as _, px, size,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelState};
use hikari_grammar::project;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{Tier, WindowId, ids, remember_save_tier, remembered_save_tier};
use hikari_shell::controls::{
    Button, ComboPopupList, ControlColours, FieldLook, TextField, TierSaveArrow, field_frame, over,
    paint_chevron, rgba,
};
use hikari_shell::{
    CommandRegistry, CurrentMisspell, EmptyStateView, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, PanelRegistrationStore,
    SettingsChanged, SettingsHandle, SharedSessionHandle, panel_padding_px, set_current_misspell,
    shell_window_of,
};
use hikari_spelling::WordTier;
use serde_json::json;

use crate::controller::{
    SPELL_CHECK_COMMAND_ID, SpellingServiceEntity, SpellingServiceHandle, SpellingUiEvent,
    SpellingWalkViewState, WalkOp, dictionary_display_name,
};
use crate::grammar::{GrammarServiceEntity, GrammarUiEvent, GrammarWalkViewState};
use crate::windows::window_spelling_service;

pub const SPELLCHECKER_PANEL_NAME: &str = "spellchecker";

// MUST KILL: body text size duplicated until the typography UiFont reaches L3 crates.
const BODY_TEXT_PX: f32 = 13.33;

const DICTIONARY_TIER_LIST: &str = "dictionary";

/// Active tab inside the Spellchecker dock panel (`Spelling` or `Grammar`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CheckPanelMode {
    #[default]
    Spelling,
    Grammar,
}

/// View model for the "Words added to dictionary" management dialog.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AddedWordsDialogState {
    pub open: bool,
    pub filter: String,
    pub words: Vec<String>,
    pub selected: Vec<String>,
}

impl AddedWordsDialogState {
    pub fn open_with_words(&mut self, words: Vec<String>) {
        self.open = true;
        self.filter.clear();
        self.words = words;
        self.selected.clear();
    }

    pub fn filtered_words(&self) -> Vec<&str> {
        let query = self.filter.trim().to_lowercase();
        self.words
            .iter()
            .filter(|w| query.is_empty() || w.to_lowercase().contains(&query))
            .map(String::as_str)
            .collect()
    }

    pub fn empty_label(&self, i18n: &I18n) -> String {
        if self.words.is_empty() {
            i18n.get("spelling-no-words-added").into_owned()
        } else {
            i18n.get("spelling-no-matching-words").into_owned()
        }
    }

    pub fn remove_button_label(&self, i18n: &I18n) -> String {
        if self.selected.is_empty() {
            i18n.get("spelling-remove").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", self.selected.len() as i64);
            i18n.format("spelling-remove-word-s", &args)
        }
    }
}

/// L3 GPUI Spellchecker & Grammar dock panel view.
pub struct SpellCheckerPanel {
    i18n: Entity<I18nEntity>,
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    mode: CheckPanelMode,
    active_doc_id: u64,
    replacement_text: String,
    selected_suggestion: Option<usize>,
    added_words_dialog: AddedWordsDialogState,
    focus_handle: FocusHandle,
    checking: bool,
    walk: Option<SpellingWalkViewState>,
    context: (String, String),
    replacement: Option<Entity<InputState>>,
    language_open: bool,
    language_anchor: Rc<Cell<Option<Bounds<Pixels>>>>,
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
            cx.subscribe(&grammar, |_, _, _: &GrammarUiEvent, cx| cx.notify()),
            cx.on_release(|_, cx| set_current_misspell(None, cx)),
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
            active_doc_id: 0,
            replacement_text: String::new(),
            selected_suggestion: None,
            added_words_dialog: AddedWordsDialogState::default(),
            focus_handle: cx.focus_handle(),
            checking: false,
            walk: None,
            context: (String::new(), String::new()),
            replacement: None,
            language_open: false,
            language_anchor: Rc::default(),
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

    /// Switches between Spelling and Grammar modes; switching back to Spelling clears any active grammar walk.
    pub fn set_mode(&mut self, mode: CheckPanelMode, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        if mode == CheckPanelMode::Spelling {
            self.grammar.update(cx, |g, cx| g.clear_walk(cx));
        } else {
            set_current_misspell(None, cx);
        }
        cx.notify();
    }

    pub fn set_active_doc_id(&mut self, doc_id: u64, cx: &mut Context<Self>) {
        self.active_doc_id = doc_id;
        cx.notify();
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

    pub fn open_added_words(&mut self, cx: &mut Context<Self>) {
        let words = self.spelling.read(cx).added_words();
        self.added_words_dialog.open_with_words(words);
        cx.notify();
    }

    pub fn added_words_dialog(&self) -> &AddedWordsDialogState {
        &self.added_words_dialog
    }

    pub fn added_words_dialog_mut(&mut self) -> &mut AddedWordsDialogState {
        &mut self.added_words_dialog
    }

    pub fn show_replace_all(&self) -> bool {
        self.mode == CheckPanelMode::Spelling
    }

    pub fn show_grammar_ignore_rule(&self, state: &GrammarWalkViewState) -> bool {
        self.mode == CheckPanelMode::Grammar && state.found
    }

    pub fn show_grammar_cancel(&self, state: &GrammarWalkViewState) -> bool {
        self.mode == CheckPanelMode::Grammar && state.walking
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

    /// Starts (or restarts) the spelling walk from the active line.
    pub fn start(&mut self, cx: &mut Context<Self>) {
        self.checking = true;
        self.focus_replacement = true;
        self.run(WalkOp::Start, cx);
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

    /// Where "Add to dictionary" saves; `None` without a project, which leaves only the user's.
    fn dictionary_tier(&self, cx: &App) -> Option<Tier> {
        self.spelling.read(cx).project_root()?;
        let rows = cx
            .global::<SettingsHandle>()
            .0
            .read(cx)
            .list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
        Some(remembered_save_tier(&rows, DICTIONARY_TIER_LIST).unwrap_or(Tier::Project))
    }

    fn add_word(&mut self, cx: &mut Context<Self>) {
        let tier = match self.dictionary_tier(cx) {
            Some(Tier::Project) => WordTier::Project,
            Some(Tier::Mine) | None => WordTier::Mine,
        };
        self.run(WalkOp::AddWord(tier), cx);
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
        let step = step.unwrap_or_default();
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
        if self.checking {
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
        let labels = [
            i18n.get("spelling-spelling").into_owned(),
            i18n.get("spelling-grammar-e289ba5f").into_owned(),
        ];
        let status = self
            .walk
            .as_ref()
            .filter(|w| self.checking && w.current.is_some())
            .map(|w| w.status_line.clone())
            .unwrap_or_default();
        let mut seg = div()
            .flex()
            .flex_row()
            .h(px(24.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(rgba(c.control))
            .overflow_hidden();
        for (i, label) in labels.into_iter().enumerate() {
            let mode = if i == 0 {
                CheckPanelMode::Spelling
            } else {
                CheckPanelMode::Grammar
            };
            let on = self.mode == mode;
            seg = seg.child(
                div()
                    .id(("spell-mode", i))
                    .relative()
                    .flex()
                    .items_center()
                    .px(px(12.0))
                    .when(i > 0, |el| el.border_l_1().border_color(rgba(c.control)))
                    .when(on, |el| {
                        el.bg(rgba(c.select))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(
                                div()
                                    .absolute()
                                    .bottom_0()
                                    .left_0()
                                    .right_0()
                                    .h(px(2.0))
                                    .bg(rgba(c.accent)),
                            )
                    })
                    .when(!on, |el| {
                        el.cursor_pointer().hover(move |s| s.bg(rgba(c.hover)))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.set_mode(mode, cx)))
                    .child(label),
            );
        }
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
            .w(px(140.0))
            .text_size(px(12.0))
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
        let _ = window;
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(30.0))
            .text_size(px(BODY_TEXT_PX))
            .child(seg)
            .when(self.mode == CheckPanelMode::Spelling, |el| el.child(combo))
            .child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgba(c.muted))
                    .truncate()
                    .child(status),
            )
            .into_any_element()
    }

    fn language_face(
        &self,
        shown: String,
        c: &ControlColours,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let open = self.language_open;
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
        let panel = cx.entity().downgrade();
        let mut empty = EmptyStateView::new(walk.empty_heading.clone());
        if finished && !walk.empty_detail.is_empty() {
            empty = empty.with_detail(walk.empty_detail.clone());
        }
        if checking && walk.show_no_dictionary_mark {
            empty = empty.with_icon("notice-warning");
        }
        let empty = empty.with_action(walk.empty_action.clone(), move |cx| match setting {
            Some(setting) => open_setting(setting, cx),
            None => {
                let _ = panel.update(cx, |this, cx| this.start(cx));
            }
        });
        div()
            .id("spell-empty")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(panel_padding_px())
            .child(Self::holds_actions(div(), cx).child(empty))
            .into_any_element()
    }

    fn render_found(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let walk = self.walk.clone().unwrap_or_default();
        let Some(cur) = walk.current.clone() else {
            return div().into_any_element();
        };
        let replacement = match self.replacement.clone() {
            Some(r) => r,
            None => {
                let initial = self.replacement_text.clone();
                let r = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                let sub = cx.subscribe(&r, |this, _, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        let text = this.replacement_value(cx);
                        this.run(WalkOp::Replace(&text), cx);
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
        if std::mem::take(&mut self.focus_replacement) {
            replacement.update(cx, |state, cx| state.focus(window, cx));
        }
        let i18n = self.i18n.read(cx).runtime();
        let mut line_args = FluentArgs::new();
        line_args.set("arg1", walk.line_number as i64);
        let line_label = i18n.format("spelling-line-e9c0c363", &line_args);
        let replace_with = i18n.get("spelling-replace-with").into_owned();
        let no_suggestions = i18n.get("spelling-no-suggestions").into_owned();
        let labels = [
            i18n.get("spelling-replace").into_owned(),
            i18n.get("spelling-replace-all").into_owned(),
            i18n.get("spelling-ignore").into_owned(),
            i18n.get("spelling-ignore-all").into_owned(),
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
        let (before, after) = self.context.clone();
        let word_column = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .flex_1()
            .min_w(px(220.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(cur.word.clone()),
                    )
                    .when(walk.line_number > 0, |el| {
                        el.child(
                            div()
                                .text_size(px(12.0))
                                .text_color(rgba(c.muted))
                                .child(line_label),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .text_color(rgba(c.muted))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(before)
                    .child(div().text_color(rgba(c.text)).child(cur.word.clone()))
                    .child(after),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(rgba(c.muted))
                            .child(replace_with.clone()),
                    )
                    .child(div().flex_1().child(
                        TextField::new("spell-replacement", &replacement).aria_label(replace_with),
                    )),
            );
        let mut list = div()
            .id("spell-suggestions")
            .flex()
            .flex_col()
            .size_full()
            .overflow_y_scroll();
        if cur.suggestions.is_empty() {
            list = list.items_center().justify_center().child(
                div()
                    .text_size(px(12.0))
                    .text_color(rgba(c.muted))
                    .child(no_suggestions),
            );
        }
        for (i, suggestion) in cur.suggestions.iter().enumerate() {
            let on = self.selected_suggestion == Some(i);
            let text = suggestion.clone();
            let click_text = suggestion.clone();
            list = list.child(
                div()
                    .id(("spell-suggestion", i))
                    .relative()
                    .h(px(22.0))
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
                                let t = click_text.clone();
                                this.run(WalkOp::Replace(&t), cx);
                            }
                            cx.notify();
                        }),
                    )
                    .child(text),
            );
        }
        let suggestions = Self::holds_actions(div(), cx)
            .w(px(220.0))
            .min_w(px(160.0))
            .h_full()
            .p(px(1.0))
            .rounded(px(4.0))
            .border_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.field))
            .child(list);
        let [replace, replace_all, ignore, ignore_all] = labels;
        let action = |button: Button| div().flex_1().child(button);
        let actions = Self::holds_actions(div(), cx)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .w(px(260.0))
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(action(
                        Button::new("spell-replace", replace)
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let text = this.replacement_value(cx);
                                this.run(WalkOp::Replace(&text), cx);
                            })),
                    ))
                    .child(action(
                        Button::new("spell-replace-all", replace_all).on_click(cx.listener(
                            |this, _, _, cx| {
                                let text = this.replacement_value(cx);
                                this.run(WalkOp::ReplaceAll(&text), cx);
                            },
                        )),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(action(Button::new("spell-ignore", ignore).on_click(
                        cx.listener(|this, _, _, cx| this.run(WalkOp::Ignore, cx)),
                    )))
                    .child(action(
                        Button::new("spell-ignore-all", ignore_all).on_click(
                            cx.listener(|this, _, _, cx| this.run(WalkOp::IgnoreAll, cx)),
                        ),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(self.i18n.read(cx).direction())
                    .gap(px(1.0))
                    .child(action(
                        Button::new("spell-add-word", add)
                            .icon("dictionary-add")
                            .on_click(cx.listener(|this, _, _, cx| this.add_word(cx))),
                    ))
                    .children(tier.map(|tier| {
                        TierSaveArrow::new("spell-add-word-arrow", &self.i18n, tier)
                            .texts(to_project, to_mine, where_to_add)
                            .on_tier_change(|tier, _, cx| remember_dictionary_tier(tier, cx))
                    })),
            );
        div()
            .size_full()
            .flex()
            .flex_row()
            .gap(px(24.0))
            .p(panel_padding_px())
            .child(word_column)
            .child(suggestions)
            .child(actions)
            .into_any_element()
    }
}

fn remember_dictionary_tier(tier: Tier, cx: &mut App) {
    let settings = cx.global::<SettingsHandle>().0.clone();
    settings.update(cx, |settings, cx| {
        let rows = settings.list(ids::WORKSPACE_SAVE_TIERS, WindowId(0));
        let rows = remember_save_tier(rows, DICTIONARY_TIER_LIST, tier);
        let _ = settings.set(ids::WORKSPACE_SAVE_TIERS, rows, cx);
    });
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
        let found = self.checking
            && self.mode == CheckPanelMode::Spelling
            && self.walk.as_ref().is_some_and(|w| w.current.is_some());
        let body = match self.mode {
            CheckPanelMode::Spelling if found => self.render_found(window, cx),
            CheckPanelMode::Spelling => self.render_empty(cx),
            CheckPanelMode::Grammar => self.render_grammar(cx),
        };
        div()
            .id("spellchecker-panel")
            .track_focus(&self.focus_handle)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(c.field))
            .text_color(rgba(c.text))
            .font_family(gpui_component::Theme::global(cx).font_family.clone())
            .text_size(px(BODY_TEXT_PX))
            .text_align_for(dir)
            .child(div().flex_1().min_h_0().child(body))
    }
}

impl SpellCheckerPanel {
    fn render_grammar(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let i18n = self.i18n.read(cx).runtime();
        let state = self.grammar.read(cx).walk_state(self.active_doc_id, i18n);
        let heading = if !state.on {
            i18n.get("spelling-grammar-check-is-off").into_owned()
        } else if state.cancelled {
            i18n.get("spelling-grammar-check-cancelled").into_owned()
        } else if state.done {
            i18n.get("spelling-no-more-grammar-findings").into_owned()
        } else {
            i18n.get("spelling-checks-the-grammar-of-the").into_owned()
        };
        div()
            .id("grammar-empty")
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(panel_padding_px())
            .child(EmptyStateView::new(heading))
            .into_any_element()
    }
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
        desc.minimum_body_hint = size(px(300.0), px(220.0));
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

/// Shows the Spellchecker panel (`GLOBAL_OPEN_SPELLCHECKER`); a check already under way restarts
/// from the active line.
pub fn open_spellchecker(cx: &mut App) {
    hikari_shell::show_panel(SPELLCHECKER_PANEL_NAME, cx);
    if let Some(panel) = checking_panel(cx) {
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
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(SPELL_CHECK_COMMAND_ID, |_, _, cx| {
                open_spellchecker(cx);
                Ok(json!({ "panel": SPELLCHECKER_PANEL_NAME }))
            });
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
