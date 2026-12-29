#![forbid(unsafe_code)]

pub mod added_words;
pub mod controller;
pub mod grammar;
mod grammar_walk;
pub mod panel;
pub mod panel_menu;
pub mod settings_page;
pub mod windows;

pub use controller::{
    SPELL_CHECK_COMMAND_ID, SpellingServiceAdapter, SpellingServiceEntity, SpellingServiceHandle,
    SpellingUiEvent, SpellingWalkViewState, WalkOp, WalkStep, dictionary_display_name,
};
pub use grammar::{
    GRAMMAR_MAX_LINE_UTF16, GrammarAnswer, GrammarBackend, GrammarCheck, GrammarDialect,
    GrammarGroupInfo, GrammarProblem, GrammarServiceEntity, GrammarServiceHandle, GrammarUiEvent,
    GrammarWalkViewState, HarperGrammarBackend, grammar_groups_metadata,
};
pub use grammar_walk::GrammarWalkFinding;
pub use panel::{
    CheckPanelMode, SPELLCHECKER_PANEL_NAME, SpellCheckerPanel, SpellCheckerPanelRegistration,
    check_shown_panel, open_spellchecker, register_spellchecker_panel, spellchecker_is_checking,
};
pub use settings_page::HARPER_VERSION;
pub use windows::{load_dictionaries, window_spelling_service};

use gpui::{App, Entity};

use crate::settings_page::install_spelling_choices;
use crate::windows::install_window_spelling;

/// Registers the Spellchecker dock panel and gives the Settings window its spelling choices.
pub fn register_spelling_ui(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    install_window_spelling(&spelling, &grammar, cx);
    register_spellchecker_panel(spelling.clone(), grammar.clone(), cx);
    install_spelling_choices(spelling, grammar, cx);
}
