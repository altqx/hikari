use std::rc::Rc;

use gpui::{App, Entity};
use hikari_i18n::I18n;
use hikari_settings::ids;
use hikari_shell::{
    GrammarRuleGroup, I18nHandle, SettingsEntity, SpellingChoices, SpellingChoicesSource,
};

use crate::controller::SpellingServiceEntity;
use crate::grammar::{GrammarDialect, GrammarServiceEntity};

pub const HARPER_VERSION: &str = "3.1.0";

/// Third-party credits entries contributed by the spelling and grammar subsystem.
pub fn credits_entries() -> Vec<(&'static str, &'static str, &'static str)> {
    vec![
        (
            "Hunspell",
            "MPL 1.1 / GPL 2.0 / LGPL 2.1",
            "https://hunspell.github.io/",
        ),
        (
            "Harper",
            "Apache License 2.0",
            "https://writewithharper.com/",
        ),
    ]
}

/// Staged grammar dialect control for the Getting Started dialog (writes `grammar.language` only on Finish).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GettingStartedGrammarControl {
    staged_dialect: GrammarDialect,
}

impl GettingStartedGrammarControl {
    pub fn new(initial: GrammarDialect) -> Self {
        Self {
            staged_dialect: initial,
        }
    }

    pub const fn option_count(&self) -> usize {
        5
    }

    pub fn current_index(&self) -> usize {
        self.staged_dialect.as_setting() as usize
    }

    pub fn select_index(&mut self, index: usize) {
        self.staged_dialect = GrammarDialect::from_setting(index as i64);
    }

    pub fn staged_dialect(&self) -> GrammarDialect {
        self.staged_dialect
    }

    /// Commits the staged dialect into [`SettingsEntity`] when the user finishes Getting Started.
    pub fn finish(&self, settings: &Entity<SettingsEntity>, cx: &mut App) {
        let value = self.staged_dialect.as_setting();
        let _ = settings.update(cx, |s, cx| s.set(ids::GRAMMAR_LANGUAGE, value, cx));
    }
}

/// Gives the Settings window its dictionaries and grammar rule groups.
pub(crate) fn install_spelling_choices(
    spelling: Entity<SpellingServiceEntity>,
    grammar: Entity<GrammarServiceEntity>,
    cx: &mut App,
) {
    let choices = SpellingChoicesSource(Rc::new(move |cx: &App| {
        let bundled;
        let i18n = match cx.try_global::<I18nHandle>() {
            Some(handle) => handle.0.read(cx).runtime(),
            None => {
                bundled = I18n::bundled();
                &bundled
            }
        };
        SpellingChoices {
            dictionaries: spelling.read(cx).dictionary_choices(i18n),
            grammar_groups: grammar
                .read(cx)
                .groups(i18n)
                .into_iter()
                .map(|group| GrammarRuleGroup {
                    setting: group.setting_id,
                    title: group.title,
                    description: group.description,
                    rules: group.rule_count,
                })
                .collect(),
            grammar_version: HARPER_VERSION,
        }
    }));
    cx.set_global(choices);
}
