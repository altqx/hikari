#![forbid(unsafe_code)]

pub mod controller;
pub mod grammar;
mod grammar_walk;
pub mod panel;
pub mod settings_page;
pub mod windows;

pub use controller::{
    AddedWordAction, EditorCheckMenuSpec, EditorSpellContext, SPELL_CHECK_COMMAND_ID,
    SpellingServiceAdapter, SpellingServiceEntity, SpellingServiceHandle, SpellingUiEvent,
    SpellingWalkViewState, WalkOp, WalkStep, dictionary_display_name,
};
pub use grammar::{
    GRAMMAR_MAX_LINE_UTF16, GrammarAnswer, GrammarBackend, GrammarCheck, GrammarDialect,
    GrammarFindingView, GrammarGroupInfo, GrammarProblem, GrammarServiceEntity,
    GrammarServiceHandle, GrammarUiEvent, GrammarWalkViewState, HarperGrammarBackend,
    grammar_groups_metadata,
};
pub use grammar_walk::GrammarWalkFinding;
pub use panel::{
    AddedWordsDialogState, CheckPanelMode, SPELLCHECKER_PANEL_NAME, SpellCheckerPanel,
    SpellCheckerPanelRegistration, open_spellchecker, register_spellchecker_panel,
};
pub use settings_page::{
    GettingStartedGrammarControl, HARPER_VERSION, SPELLING_SETTINGS_PAGE_ID,
    SpellingSettingsPageRegistration, SpellingSettingsPageView, credits_entries,
    register_spelling_settings_page,
};
pub use windows::{load_dictionaries, window_spelling_service};

use gpui::{App, Entity};
use hikari_shell::{PanelRegistrationStore, SettingsPageRegistry};

use crate::windows::install_window_spelling;

/// Registers the Spellchecker dock panel and the Spelling & Grammar settings page in `hikari-shell`.
pub fn register_spelling_ui(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    install_window_spelling(&spelling, &grammar, cx);
    register_spellchecker_panel(spelling.clone(), grammar.clone(), cx);
    register_spelling_settings_page(spelling, grammar, cx);
}

/// Returns `true` when both the Spellchecker dock panel and Spelling settings page are registered.
pub fn is_spelling_ui_registered(cx: &App) -> bool {
    let panel_ok = cx
        .try_global::<PanelRegistrationStore>()
        .is_some_and(|store| store.get(SPELLCHECKER_PANEL_NAME).is_some());
    let page_ok = cx.try_global::<SettingsPageRegistry>().is_some_and(|reg| {
        reg.get(&hikari_shell::SettingsPageId::new(
            SPELLING_SETTINGS_PAGE_ID,
        ))
        .is_some()
    });
    panel_ok && page_ok
}
