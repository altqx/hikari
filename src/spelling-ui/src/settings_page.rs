use std::rc::Rc;

use gpui::{App, Entity};
use hikari_i18n::I18n;
use hikari_shell::{GrammarRuleGroup, I18nHandle, SpellingChoices, SpellingChoicesSource};

use crate::controller::SpellingServiceEntity;
use crate::grammar::GrammarServiceEntity;

pub const HARPER_VERSION: &str = "3.1.0";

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
