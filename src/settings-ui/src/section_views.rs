use gpui::{AnyElement, App, Context, Window};
use hikari_settings::{CATALOGUE_SECTIONS, section_shows_in_yours};

use crate::appearance_page::{has_accents, has_icon_themes, has_user_colours};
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
    "automation.keptAnswersAndPresets",
    "updates.installing",
];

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
            "video.view" => self.video_view_section(rows, window, cx),
            "video.scriptResolution" => self.script_resolution_section(rows, window, cx),
            "audio.playback" => self.playback_section(rows, window, cx),
            "conversion.timing" => self.conversion_timing_section(rows, window, cx),
            "conversion.ass" => self.conversion_ass_section(rows, window, cx),
            "subtitleProperties.credits" => self.credits_section(rows, window, cx),
            "automation.keptAnswersAndPresets" => self.kept_answers_section(cx),
            "updates.checking" => self.update_checks_section(rows, window, cx),
            "updates.installing" => self.update_installs_section(rows, window, cx),
            "updates.privacy" => self.privacy_section(rows, window, cx),
            _ => return None,
        })
    }

    /// Whether the page leaves the section out, title included; the page list still shows it.
    fn section_hidden(&self, section: &str, cx: &App) -> bool {
        match section {
            "appearance.accentColour" => !has_accents(self.shown_theme(cx)),
            "appearance.uiColours" => !has_user_colours(self.shown_theme(cx)),
            "appearance.icons" => !has_icon_themes(cx),
            _ => false,
        }
    }

    /// The sections drawn on `page_id` for the current search, each with its setting rows.
    pub(crate) fn page_sections(
        &self,
        page_id: &str,
        cx: &App,
    ) -> Vec<(&'static str, Vec<VisibleSettingRow>)> {
        let mut rows = self.visible_rows_for_page(page_id, cx);
        CATALOGUE_SECTIONS
            .iter()
            .map(|section| section.id)
            .filter(|id| parent_page_of(id) == page_id && section_shows_in_yours(id))
            .filter_map(|id| {
                let own: Vec<_> = rows.extract_if(.., |row| row.section == id).collect();
                let found = self
                    .search_result()
                    .is_none_or(|found| found.sections.contains_key(id));
                let drawn = !own.is_empty() || (found && OWN_SECTIONS.contains(&id));
                (drawn && !self.section_hidden(id, cx)).then_some((id, own))
            })
            .collect()
    }
}
