use gpui::{AnyElement, App, Context, Window};
use hikari_settings::{CATALOGUE_SECTIONS, section_shows_in_yours};

use crate::panel::{SettingsPanelView, VisibleSettingRow};
use crate::sidebar::parent_page_of;

/// Sections [`SettingsPanelView::section_view`] draws, also when they have no setting rows.
const OWN_SECTIONS: &[&str] = &[];

impl SettingsPanelView {
    /// The section's own controls under its title, or `None` for one row per setting.
    pub(crate) fn section_view(
        &mut self,
        _section: &str,
        _rows: &[VisibleSettingRow],
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        None
    }

    /// Whether the page leaves the section out, title included; the page list still shows it.
    fn section_hidden(&self, _section: &str, _cx: &App) -> bool {
        false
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
