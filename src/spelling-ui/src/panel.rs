use std::borrow::Cow;

use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, EventEmitter, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    Styled as _, Subscription, Window, div, px, size,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent, PanelState};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LocaleChanged, LocaleDirectionExt as _,
    PanelDescriptor, PanelRegistration, PanelRegistrationStore, active_theme, colour_to_rgba,
    panel_padding_px,
};

use crate::controller::{
    SPELL_CHECK_COMMAND_ID, SpellingServiceEntity, SpellingUiEvent, SpellingWalkViewState,
};
use crate::grammar::{GrammarServiceEntity, GrammarUiEvent, GrammarWalkViewState};

pub const SPELLCHECKER_PANEL_NAME: &str = "spellchecker";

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
    _subs: Vec<Subscription>,
}

impl SpellCheckerPanel {
    pub fn new(
        i18n: Entity<I18nEntity>,
        spelling: Entity<SpellingServiceEntity>,
        grammar: Entity<GrammarServiceEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = vec![
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
            cx.subscribe(&spelling, |_, _, _: &SpellingUiEvent, cx| cx.notify()),
            cx.subscribe(&grammar, |_, _, _: &GrammarUiEvent, cx| cx.notify()),
        ];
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
}

impl Render for SpellCheckerPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let dir = self.i18n.read(cx).direction();
        let i18n = self.i18n.read(cx).runtime();

        let spelling_tab = SharedString::from(i18n.get("spelling-spelling").into_owned());
        let grammar_tab = SharedString::from(i18n.get("spelling-grammar-e289ba5f").into_owned());

        let body = match self.mode {
            CheckPanelMode::Spelling => {
                let state = self
                    .spelling
                    .read(cx)
                    .walk_view_state(None, true, false, false, i18n);
                if let Some(cur) = &state.current {
                    let mut args = FluentArgs::new();
                    args.set("arg1", cur.word.clone());
                    let heading =
                        SharedString::from(i18n.format("spelling-misspelled-word", &args));
                    let replace_lbl = SharedString::from(i18n.get("spelling-replace").into_owned());
                    let replace_all_lbl =
                        SharedString::from(i18n.get("spelling-replace-all").into_owned());
                    let ignore_lbl = SharedString::from(i18n.get("spelling-ignore").into_owned());
                    div()
                        .id("spell-active-body")
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_color(colour_to_rgba(roles.text()))
                                .child(heading),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_row_for(dir)
                                .gap(px(6.0))
                                .child(div().id("spell-replace").child(replace_lbl))
                                .child(div().id("spell-replace-all").child(replace_all_lbl))
                                .child(div().id("spell-ignore").child(ignore_lbl)),
                        )
                } else {
                    let empty = EmptyStateView::new(state.empty_heading.clone());
                    div().id("spell-empty").size_full().child(empty)
                }
            }
            CheckPanelMode::Grammar => {
                let state = self.grammar.read(cx).walk_state(self.active_doc_id, i18n);
                if state.walking {
                    let mut args = FluentArgs::new();
                    args.set("arg1", state.checked as i64);
                    args.set("arg2", state.total as i64);
                    let progress = SharedString::from(
                        i18n.format("spelling-checking-line-of-1998db01", &args),
                    );
                    let cancel = SharedString::from(i18n.get("spelling-cancel").into_owned());
                    div()
                        .id("grammar-walking")
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(div().child(progress))
                        .child(div().id("grammar-cancel").child(cancel))
                } else if state.found {
                    let message = SharedString::from(state.message.clone());
                    let ignore_rule =
                        SharedString::from(i18n.get("spelling-ignore-this-rule").into_owned());
                    div()
                        .id("grammar-finding")
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(div().id("grammar-message").child(message))
                        .child(div().id("grammar-ignore-rule").child(ignore_rule))
                } else {
                    let heading = if !state.on {
                        i18n.get("spelling-grammar-check-is-off").into_owned()
                    } else if state.cancelled {
                        i18n.get("spelling-grammar-check-cancelled").into_owned()
                    } else if state.done {
                        i18n.get("spelling-no-more-grammar-findings").into_owned()
                    } else {
                        i18n.get("spelling-checks-the-grammar-of-the").into_owned()
                    };
                    let empty = EmptyStateView::new(heading);
                    div().id("grammar-empty").size_full().child(empty)
                }
            }
        };

        div()
            .id("spellchecker-panel")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir)
            .child(
                div()
                    .id("spellchecker-mode-bar")
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(8.0))
                    .child(div().id("spell-mode-spelling").child(spelling_tab))
                    .child(div().id("spell-mode-grammar").child(grammar_tab)),
            )
            .child(body)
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
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let i18n_entity = i18n.clone();
        let spelling = self.spelling.clone();
        let grammar = self.grammar.clone();
        let view = cx.new(|cx| SpellCheckerPanel::new(i18n_entity, spelling, grammar, cx));
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        DockPanelEntry::new(meta, view)
    }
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
}

pub fn build_spellchecker_panel_for_test(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) -> Entity<SpellCheckerPanel> {
    let i18n = cx.global::<I18nHandle>().0.clone();
    cx.new(|cx| SpellCheckerPanel::new(i18n, spelling, grammar, cx))
}
