use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, BorrowAppContext as _, Global};
use hikari_i18n::FluentArgs;
use hikari_seams::{SpellChecker, SpellWordTier};
use hikari_settings::WindowId;

use crate::app_log::{LogNoticeRequest, LogSeverity, post_notice};
use crate::file_dialog::translated;
use crate::seams_adapters::ServiceRegistryGlobal;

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
/// Tells the user when it can't be added.
pub fn add_spelling_word(window: WindowId, word: &str, tier: SpellWordTier, cx: &mut App) -> bool {
    let add_word = cx
        .try_global::<WindowSpelling>()
        .map(|s| s.add_word.clone());
    let added = match add_word {
        Some(add_word) => add_word(window, word, tier, cx),
        None => window_spell_checker(window, cx).add_word(word, tier),
    };
    if !added {
        let mut args = FluentArgs::new();
        args.set("arg1", word);
        let title = translated("editor-add-word-to-dictionary", &FluentArgs::new(), cx);
        let text = translated("editor-was-not-added-to-the", &args, cx);
        let notice = LogNoticeRequest::new(LogSeverity::Error, title, text);
        post_notice(cx, notice.window(window));
    }
    added
}

/// Tells the observers of [`WindowSpelling`] to check again.
pub fn spelling_changed(cx: &mut App) {
    if cx.has_global::<WindowSpelling>() {
        cx.update_global::<WindowSpelling, _>(|_, _| {});
    }
}
