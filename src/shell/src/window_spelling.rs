use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_seams::{SpellChecker, SpellWordTier};
use hikari_settings::{Tier, WindowId};

use crate::projects::window_project;
use crate::save_tiers::{remember_tier, remembered_tier};
use crate::seams_adapters::ServiceRegistryGlobal;

const DICTIONARY_TIER_LIST: &str = "dictionary";

pub type WindowSpellCheckerFn = Rc<dyn Fn(WindowId, &mut App) -> Arc<dyn SpellChecker>>;
pub type AddSpellingWordFn = Rc<dyn Fn(WindowId, &str, SpellWordTier, &mut App) -> bool>;

/// Spelling per shell window, each with the dictionaries of its own project. Views that show
/// spelling marks observe this global: it changes whenever marks may have changed.
pub struct WindowSpelling {
    checker: WindowSpellCheckerFn,
    add_word: AddSpellingWordFn,
}

impl Global for WindowSpelling {}

impl WindowSpelling {
    pub fn new(checker: WindowSpellCheckerFn, add_word: AddSpellingWordFn) -> Self {
        Self { checker, add_word }
    }
}

/// The checker `window` checks its documents with.
pub fn window_spell_checker(window: WindowId, cx: &mut App) -> Arc<dyn SpellChecker> {
    match cx.try_global::<WindowSpelling>().map(|s| s.checker.clone()) {
        Some(checker) => checker(window, cx),
        None => Arc::clone(cx.global::<ServiceRegistryGlobal>().spell_checker()),
    }
}

/// Adds `word` to the user's dictionary or to that of `window`'s project, for every window using it.
pub fn add_spelling_word(window: WindowId, word: &str, tier: SpellWordTier, cx: &mut App) -> bool {
    match cx
        .try_global::<WindowSpelling>()
        .map(|s| s.add_word.clone())
    {
        Some(add_word) => add_word(window, word, tier, cx),
        None => window_spell_checker(window, cx).add_word(word, tier),
    }
}

/// Where "Add to dictionary" saves in `window`; `None` without a project, which leaves only the
/// user's dictionary.
pub fn dictionary_tier(window: WindowId, cx: &App) -> Option<Tier> {
    window_project(window, cx)?;
    Some(remembered_tier(DICTIONARY_TIER_LIST, cx))
}

pub fn remember_dictionary_tier(tier: Tier, cx: &mut App) {
    remember_tier(DICTIONARY_TIER_LIST, tier, cx);
}

/// Tells the observers of [`WindowSpelling`] to check again.
pub fn spelling_changed(cx: &mut App) {
    if cx.has_global::<WindowSpelling>() {
        cx.update_global::<WindowSpelling, _>(|_, _| {});
    }
}
