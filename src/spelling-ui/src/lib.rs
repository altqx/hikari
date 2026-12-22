#![forbid(unsafe_code)]

pub mod controller;
pub mod grammar;
pub mod panel;
pub mod settings_page;

pub use controller::{
    AddedWordAction, EditorCheckMenuSpec, EditorSpellContext, SPELL_CHECK_COMMAND_ID,
    SpellingServiceAdapter, SpellingServiceEntity, SpellingServiceHandle, SpellingUiEvent,
    SpellingWalkViewState, WalkOp, WalkStep, dictionary_display_name,
};
pub use grammar::{
    GRAMMAR_MAX_LINE_UTF16, GrammarBackend, GrammarDialect, GrammarFindingView, GrammarGroupInfo,
    GrammarRuleToast, GrammarServiceEntity, GrammarServiceHandle, GrammarUiEvent,
    GrammarWalkViewState, HarperGrammarBackend, grammar_groups_metadata,
};
pub use panel::{
    AddedWordsDialogState, CheckPanelMode, SPELLCHECKER_PANEL_NAME, SpellCheckerPanel,
    SpellCheckerPanelRegistration, open_spellchecker, register_spellchecker_panel,
};
pub use settings_page::{
    GettingStartedGrammarControl, HARPER_VERSION, SPELLING_SETTINGS_PAGE_ID,
    SpellingSettingsPageRegistration, SpellingSettingsPageView, credits_entries,
    register_spelling_settings_page,
};

use std::path::Path;

use gpui::{App, Entity};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveDocumentChanged, PanelRegistrationStore, ProjectChanged, ProjectsHandle,
    SettingsPageRegistry, WorkspaceHandle,
};

/// Registers the Spellchecker dock panel and the Spelling & Grammar settings page in `hikari-shell`.
pub fn register_spelling_ui(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    follow_active_project(&spelling, &grammar, cx);
    register_spellchecker_panel(spelling.clone(), grammar.clone(), cx);
    register_spelling_settings_page(spelling, grammar, cx);
}

/// Checks with the settings and dictionary of the project the active document is in.
fn follow_active_project(
    spelling: &Entity<SpellingServiceEntity>,
    grammar: &Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    let (Some(workspace), Some(projects)) = (
        cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()),
        cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()),
    ) else {
        return;
    };
    let follow = {
        let (spelling, grammar) = (spelling.downgrade(), grammar.downgrade());
        let (workspace, projects) = (workspace.downgrade(), projects.downgrade());
        move |changed: Option<WindowId>, cx: &mut App| {
            let (Some(workspace), Some(projects)) = (workspace.upgrade(), projects.upgrade())
            else {
                return;
            };
            let window = workspace
                .read(cx)
                .active_document()
                .map_or(WindowId(0), |doc| projects.read(cx).document_window(doc));
            let root = projects.read(cx).root(window).map(Path::to_path_buf);
            let _ = spelling.update(cx, |s, cx| s.set_active_window(window, cx));
            let followed = spelling
                .upgrade()
                .is_some_and(|s| s.read(cx).project_root() == root.as_deref());
            if followed && changed != Some(window) {
                return;
            }
            let _ = spelling.update(cx, |s, cx| s.set_project_root(root.clone(), cx));
            let _ = grammar.update(cx, |g, cx| g.set_project_root(root, cx));
        }
    };
    follow(None, cx);
    let on_project = follow.clone();
    cx.subscribe(&projects, move |_, event: &ProjectChanged, cx| {
        on_project(Some(event.window), cx)
    })
    .detach();
    // MUST KILL: a new document has no shell window until after this event
    cx.subscribe(&workspace, move |_, _: &ActiveDocumentChanged, cx| {
        let follow = follow.clone();
        cx.defer(move |cx| follow(None, cx));
    })
    .detach();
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
