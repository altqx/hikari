use gpui::{
    AnyElement, App, Context, FontWeight, HighlightStyle, InteractiveText, IntoElement,
    ParentElement as _, SharedString, Styled as _, StyledText, UnderlineStyle, Window, div,
    prelude::FluentBuilder as _, px,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::controls::{CheckBox, ControlColours, rgba};
use hikari_shell::{
    CommandRegistry, GrammarRuleGroup, LocaleDirectionExt as _, SpellingChoices, program_direction,
    project_overrides, spelling_choices,
};
use hikari_theme::UiFont;
use serde_json::Value;

use crate::own_rows::muted_note;
use crate::panel::{SettingsPanelView, VisibleSettingRow};
use crate::qt_page::{NOTE_TEXT, ROW_PAD_X, ROW_PAD_Y, card_note_block, line_of};

const CREDITS_COMMAND: &str = "GLOBAL_HELPERS";
const GROUP_COLUMNS: usize = 2;

impl SettingsPanelView {
    fn grammar_is_on(&self, cx: &App) -> bool {
        let language = self
            .settings
            .read(cx)
            .integer(ids::GRAMMAR_LANGUAGE, WindowId::YOURS);
        language > 0
    }

    pub(crate) fn no_dictionary_text(&self, none_installed: bool, cx: &App) -> SharedString {
        let text = if none_installed {
            "options-no-dictionaries-found"
        } else {
            "options-none-chosen"
        };
        self.tr(text, cx)
    }

    pub(crate) fn grammar_section(
        &mut self,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let checks_spelling = self
            .settings
            .read(cx)
            .boolean(ids::EDITOR_SPELLCHECKER, WindowId::YOURS);
        let note = (checks_spelling && self.grammar_is_on(cx)).then(|| {
            card_note_block(muted_note(
                self.tr("options-while-spelling-is-checked-harper", cx),
                cx,
            ))
        });
        self.rows_with(rows, None, note.into_iter().collect(), window, cx)
    }

    pub(crate) fn rule_groups_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let SpellingChoices {
            grammar_groups,
            grammar_version,
            ..
        } = spelling_choices(cx);
        let enabled = self.grammar_is_on(cx);
        let overridden = project_overrides(self.shell_window, cx);
        let dir = program_direction(cx);
        let mut grid = div().flex().flex_col().gap(px(10.0));
        for groups in grammar_groups.chunks(GROUP_COLUMNS) {
            let boxes = groups.iter().map(|group| {
                let in_project = overridden.contains(&group.setting);
                self.rule_group(group, enabled, in_project, cx)
            });
            let boxes: Vec<_> = boxes.collect();
            let empty = GROUP_COLUMNS - boxes.len();
            grid = grid.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_start()
                    .gap(px(24.0))
                    .children(boxes)
                    .children((0..empty).map(|_| div().flex_1())),
            );
        }
        let choose_first = (!enabled).then(|| {
            muted_note(self.tr("options-choose-an-english-above-to", cx), cx).into_any_element()
        });
        div()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .px(px(ROW_PAD_X))
            .py(px(ROW_PAD_Y))
            .children(choose_first)
            .child(grid)
            .child(self.grammar_licence(grammar_version, cx))
            .into_any_element()
    }

    fn rule_group(
        &self,
        group: &GrammarRuleGroup,
        enabled: bool,
        in_project: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let setting = group.setting;
        let on = self.settings.read(cx).boolean(setting, WindowId::YOURS);
        let mut args = FluentArgs::new();
        args.set("count", group.rules as i64);
        let rules = self.i18n.read(cx).format("options-rules", &args);
        let title = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgba(if enabled { c.text } else { c.muted }))
                    .child(group.title.clone()),
            )
            .child(
                div()
                    .text_size(px(NOTE_TEXT))
                    .line_height(line_of(NOTE_TEXT, cx))
                    .text_color(rgba(c.muted))
                    .child(rules),
            );
        let texts = div()
            .flex()
            .flex_col()
            .gap(px(1.0))
            .line_height(UiFont::label_height(cx))
            .text_color(rgba(c.muted))
            .child(title)
            .child(group.description.clone())
            .when(in_project, |el| {
                el.child(self.tr("project-overridden-in-this-project", cx))
            });
        let panel = cx.weak_entity();
        let check = CheckBox::new(format!("setting-{setting}"), group.title.clone())
            .aria_description(group.description.clone())
            .checked(on)
            .disabled(!enabled)
            .inset(1.0, 9.0)
            .wrap()
            .content(texts)
            .on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |this, cx| {
                    let _ = this.set_setting(setting, SettingValue::Bool(on), cx);
                });
            });
        div().flex_1().min_w_0().child(check).into_any_element()
    }

    fn grammar_licence(&self, version: &'static str, cx: &App) -> AnyElement {
        let c = ControlColours::active(cx);
        let link = self.text("options-licence-notice", cx);
        let mut args = FluentArgs::new();
        args.set("arg1", version);
        args.set("arg2", link.clone());
        let text = self
            .i18n
            .read(cx)
            .format("options-harper-by-automattic-apache-license", &args);
        let linked = text.find(&link).map(|start| start..start + link.len());
        let look = HighlightStyle {
            color: Some(rgba(c.accent).into()),
            underline: Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(rgba(c.accent).into()),
                wavy: false,
            }),
            ..HighlightStyle::default()
        };
        let styled =
            StyledText::new(text).with_highlights(linked.clone().map(|range| (range, look)));
        let licence = InteractiveText::new("settings-grammar-licence", styled).on_click(
            linked.into_iter().collect(),
            |_, window, cx| {
                let _ = CommandRegistry::dispatch_global(
                    CREDITS_COMMAND,
                    &Value::Null,
                    Some(window),
                    cx,
                );
            },
        );
        div()
            .mt(px(4.0))
            .text_size(px(NOTE_TEXT))
            .line_height(line_of(NOTE_TEXT, cx))
            .text_color(rgba(c.muted))
            .child(licence)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity};

    use super::*;

    #[gpui::test]
    fn the_page_and_its_search_reach_the_rule_groups(cx: &mut TestAppContext) {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| SettingsPanelView::new(settings, i18n, cx));
        let sections = |search: &str, cx: &mut TestAppContext| {
            panel.update(cx, |panel, cx| {
                panel.set_search_query(search, cx);
                let sections = panel.page_sections("spelling", cx);
                sections.into_iter().map(|(id, _)| id).collect::<Vec<_>>()
            })
        };
        let all = [
            "spelling.spelling",
            "spelling.grammar",
            "spelling.ruleGroups",
        ];
        assert_eq!(sections("", cx), all);
        assert_eq!(sections("rule groups", cx), all[2..]);
        assert_eq!(sections("double click", cx), all[..1]);
    }
}
