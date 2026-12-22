use gpui::{App, Entity};
use hikari_settings::WindowId;
use hikari_shell::{CommandRegistry, I18nHandle, MenuItem, command_window};
use hikari_spelling::WalkOptions;
use serde_json::Value;

use crate::added_words::open_added_words;
use crate::controller::SpellingServiceEntity;
use crate::windows::{active_walk_options, window_spelling_service};

const IGNORE_COMMENTS: &str = "SPELLCHECKER_IGNORE_COMMENTS";
const IGNORE_CAPITALS: &str = "SPELLCHECKER_IGNORE_CAPITALS";
const ADDED_WORDS: &str = "SPELLCHECKER_ADDED_WORDS";

fn active_service(cx: &mut App) -> Entity<SpellingServiceEntity> {
    let window = command_window(None, cx).unwrap_or(WindowId(0));
    window_spelling_service(window, cx)
}

/// The Spellchecker's own rows in its ⋯ menu.
pub(crate) fn spellchecker_menu_rows(cx: &mut App) -> Vec<MenuItem> {
    let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
    let row = |command, text| MenuItem::literal(command, i18n.get(text).into_owned());
    vec![
        row(IGNORE_COMMENTS, "spelling-ignore-comments").into(),
        row(IGNORE_CAPITALS, "spelling-ignore-words-in-capitals").into(),
        row(ADDED_WORDS, "spelling-words-added-to-dictionary-a359a959")
            .icon("dictionary")
            .into(),
    ]
}

fn change_options(change: fn(&mut WalkOptions), cx: &mut App) {
    active_service(cx).update(cx, |spelling, cx| {
        let mut options = spelling.walk_options();
        change(&mut options);
        spelling.set_walk_options(options, cx);
    });
}

pub(crate) fn register_menu_commands(registry: &mut CommandRegistry) {
    registry.register_handler(IGNORE_COMMENTS, |_, _, cx| {
        change_options(|o| o.ignore_comments = !o.ignore_comments, cx);
        Ok(Value::Null)
    });
    registry.set_checked(IGNORE_COMMENTS, |cx| {
        active_walk_options(cx).ignore_comments
    });
    registry.register_handler(IGNORE_CAPITALS, |_, _, cx| {
        change_options(|o| o.ignore_upper_case = !o.ignore_upper_case, cx);
        Ok(Value::Null)
    });
    registry.set_checked(IGNORE_CAPITALS, |cx| {
        active_walk_options(cx).ignore_upper_case
    });
    registry.register_handler(ADDED_WORDS, |_, _, cx| {
        open_added_words(active_service(cx), cx);
        Ok(Value::Null)
    });
}
