use std::collections::BTreeMap;

use gpui::{AnyElement, App, Context, IntoElement as _, Window};
use hikari_settings::{
    CATALOGUE_ROWS, CATALOGUE_SECTIONS, CatalogueSearchResult, WindowId, ids,
    section_shows_in_yours,
};
use hikari_shell::{SettingsPageRegistry, SettingsTab};

use crate::appearance_page::has_icon_themes;
use crate::panel::{SettingsPanelView, VisibleSettingRow};
use crate::sidebar::parent_page_of;

/// Sections [`SettingsPanelView::section_view`] draws, also when they have no setting rows.
const OWN_SECTIONS: &[&str] = &[
    "appearance.theme",
    "appearance.accentColour",
    "appearance.uiColours",
    "appearance.font",
    "appearance.window",
    "updates.discord",
    "general.trustedFolders",
    "general.legacy",
    "automation.keptAnswersAndPresets",
    "editing.cycleValues",
    "updates.installing",
    "spelling.ruleGroups",
];

fn take_hits(found: &mut CatalogueSearchResult, section: &str, hits: usize) {
    let take = |counts: &mut BTreeMap<String, usize>, id: &str| {
        if let Some(count) = counts.get_mut(id) {
            *count = count.saturating_sub(hits);
            if *count == 0 {
                counts.remove(id);
            }
        }
    };
    take(&mut found.sections, section);
    take(&mut found.pages, parent_page_of(section));
    found.count = found.count.saturating_sub(hits);
}

const AI_SWITCH_SECTION: &str = "ai.aiFeatures";

pub(crate) fn has_own_view(section: &str, cx: &App) -> bool {
    OWN_SECTIONS.contains(&section)
        || cx
            .try_global::<SettingsPageRegistry>()
            .is_some_and(|registry| registry.has_section(section))
}

/// Whether `section` is its page's first, which has no line above its title.
pub(crate) fn opens_page(section: &str) -> bool {
    let page = parent_page_of(section);
    CATALOGUE_SECTIONS
        .iter()
        .find(|other| parent_page_of(other.id) == page)
        .is_some_and(|first| first.id == section)
}

impl SettingsPanelView {
    /// The section's own controls under its title, or `None` for one row per setting.
    pub(crate) fn section_view(
        &mut self,
        section: &str,
        rows: &[VisibleSettingRow],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        Some(match section {
            "appearance.theme" => self.theme_section(window, cx),
            "appearance.accentColour" => self.accent_section(window, cx),
            "appearance.uiColours" => self.ui_colours_section(window, cx),
            "appearance.font" => self.font_section(window, cx),
            "appearance.window" => self.window_section(window, cx),
            "updates.discord" => self.discord_section(window, cx),
            "general.notices" => self.notices_section(rows, window, cx),
            "general.folders" => self.folders_section(rows, window, cx),
            "general.trustedFolders" => self.trusted_folders_section(cx),
            "general.legacy" => self.legacy_section(window, cx),
            "video.view" => self.video_view_section(rows, window, cx),
            "video.scriptResolution" => self.script_resolution_section(rows, window, cx),
            "audio.playback" => self.playback_section(rows, window, cx),
            "conversion.timing" => self.conversion_timing_section(rows, window, cx),
            "conversion.ass" => self.conversion_ass_section(rows, window, cx),
            "subtitleProperties.credits" => self.credits_section(rows, window, cx),
            "automation.keptAnswersAndPresets" => self.kept_answers_section(window, cx),
            "updates.checking" => self.update_checks_section(rows, window, cx),
            "updates.installing" => self.update_installs_section(rows, window, cx),
            "updates.privacy" => self.privacy_section(rows, window, cx),
            "editing.cycleValues" => self.cycle_values_section(window, cx),
            "spelling.grammar" => self.grammar_section(rows, window, cx),
            "spelling.ruleGroups" => self.rule_groups_section(cx),
            _ => return self.registered_section(section, window, cx),
        })
    }

    /// Whether the page leaves the section out, title included.
    pub(crate) fn section_hidden(&self, section: &str, cx: &App) -> bool {
        if self.tab(cx) == SettingsTab::Project {
            return false;
        }
        match section {
            "appearance.accentColour" => self.shown_theme(cx).file.accents.is_empty(),
            "appearance.uiColours" => self.shown_theme(cx).file.user_colours.is_empty(),
            "appearance.icons" => !has_icon_themes(cx),
            AI_SWITCH_SECTION => false,
            _ => parent_page_of(section) == "ai" && self.ai_is_off(cx),
        }
    }

    fn ai_is_off(&self, cx: &App) -> bool {
        let settings = self.settings.read(cx);
        settings.boolean(ids::AI_OFF, WindowId::YOURS)
    }

    /// Takes the hidden rows and sections out of `found`. What was found in the sections of AI that is off leads to its switch.
    pub(crate) fn leave_out_hidden(&self, found: &mut CatalogueSearchResult, cx: &App) {
        for row in CATALOGUE_ROWS {
            if !self.row_offered(row.setting, cx) && found.settings.remove(row.setting) {
                take_hits(found, row.section, 1);
            }
        }
        let hidden: Vec<String> = found
            .sections
            .keys()
            .filter(|section| self.section_hidden(section, cx))
            .cloned()
            .collect();
        for section in &hidden {
            let hits = found.sections.get(section).copied().unwrap_or(0);
            take_hits(found, section, hits);
        }
        let needs_ai = hidden.iter().any(|section| parent_page_of(section) == "ai");
        if needs_ai && !found.modified && !found.sections.contains_key(AI_SWITCH_SECTION) {
            found.settings.insert(ids::AI_OFF.to_owned());
            found.sections.insert(AI_SWITCH_SECTION.to_owned(), 1);
            *found.pages.entry("ai".to_owned()).or_insert(0) += 1;
            found.count += 1;
        }
    }

    fn registered_section(
        &mut self,
        section: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.section_views.contains_key(section) {
            let view = SettingsPageRegistry::build_section_global(section, window, cx)?;
            self.section_views.insert(section.to_owned(), view);
        }
        let view = self.section_views.get(section)?.clone();
        Some(view.into_any_element())
    }

    /// The sections drawn on `page_id` for the current search, each with its setting rows.
    pub(crate) fn page_sections(
        &self,
        page_id: &str,
        cx: &App,
    ) -> Vec<(&'static str, Vec<VisibleSettingRow>)> {
        let mut rows = self.rows_of_page(page_id, &self.modified, cx);
        CATALOGUE_SECTIONS
            .iter()
            .map(|section| section.id)
            .filter(|id| parent_page_of(id) == page_id && section_shows_in_yours(id))
            .filter_map(|id| {
                let own: Vec<_> = rows.extract_if(.., |row| row.section == id).collect();
                let found = self
                    .search_result()
                    .is_none_or(|found| found.sections.contains_key(id));
                let drawn = !own.is_empty() || (found && has_own_view(id, cx));
                (drawn && !self.section_hidden(id, cx)).then_some((id, own))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn sections_the_page_leaves_out_are_neither_listed_nor_found(cx: &mut TestAppContext) {
        cx.update(ensure_theme_initialized);
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let panel = cx.new(|cx| SettingsPanelView::new(settings.clone(), i18n, cx));
        let listed = |page: &str, search: &str, cx: &mut TestAppContext| {
            panel.update(cx, |panel, cx| {
                panel.select_page(page, cx);
                panel.set_search_query(search, cx);
                let entries = panel.sidebar_entries(cx).into_iter();
                let entries = entries.filter(|entry| entry.id.starts_with(page));
                let found = panel.search_result().map(|found| found.count);
                let entries: Vec<_> = entries.map(|e| (e.id, e.match_count)).collect();
                (entries, found)
            })
        };
        let has = |entries: &[(String, Option<usize>)], id: &str| {
            entries.iter().any(|(entry, _)| entry == id)
        };

        let (appearance, _) = listed("appearance", "", cx);
        assert!(has(&appearance, "appearance.theme"));
        assert!(!has(&appearance, "appearance.icons"));

        let (_, count) = listed("video", "subtitles provider", cx);
        assert_eq!(count, Some(0), "one renderer leaves no choice");

        let page = "ai".to_owned();
        for (off, found) in [(true, "ai.aiFeatures"), (false, "ai.providers")] {
            let found = found.to_owned();
            settings.update(cx, |settings, cx| {
                settings.set(ids::AI_OFF, off, cx).expect("it is a setting");
            });
            let (ai, _) = listed("ai", "", cx);
            assert!(has(&ai, "ai.aiFeatures"));
            assert_eq!(has(&ai, "ai.providers"), !off);
            let (ai, count) = listed("ai", "providers", cx);
            assert_eq!(
                (ai, count),
                (vec![(page.clone(), Some(1)), (found, Some(1))], Some(1))
            );
        }
    }
}
