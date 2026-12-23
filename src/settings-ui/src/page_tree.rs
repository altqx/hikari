use gpui::Context;

use crate::panel::SettingsPanelView;
use crate::sidebar::{SidebarEntry, SidebarEntryKind};

impl SettingsPanelView {
    pub(crate) fn is_current_node(&self, node: &SidebarEntryKind) -> bool {
        match node {
            SidebarEntryKind::Page { page_id, .. } => {
                self.active_section.is_none() && self.active_page == *page_id
            }
            SidebarEntryKind::Section { section_id, .. } => {
                self.active_section.as_deref() == Some(section_id)
            }
        }
    }

    pub(crate) fn keep_current_node_in_view(&mut self, entries: &[SidebarEntry]) {
        let current = entries
            .iter()
            .position(|entry| self.is_current_node(&entry.kind));
        if current == self.tree_node_in_view {
            return;
        }
        self.tree_node_in_view = current;
        if let Some(index) = current {
            self.tree_scroll.scroll_to_item(index);
        }
    }

    pub(crate) fn open_node(&mut self, node: &SidebarEntryKind, cx: &mut Context<Self>) {
        match node {
            SidebarEntryKind::Page { page_id, .. } => self.select_page(page_id, cx),
            SidebarEntryKind::Section { section_id, .. } => self.select_section(section_id, cx),
        }
    }

    /// Moves in the page list with the arrow keys, and shows the marked page or section on Enter.
    pub(crate) fn press_tree_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let entries = self.sidebar_entries(cx);
        let Some(at) = entries
            .iter()
            .position(|entry| self.is_current_node(&entry.kind))
        else {
            return false;
        };
        match (key, &entries[at].kind) {
            ("down", _) => self.mark_node(&entries[(at + 1).min(entries.len() - 1)].kind),
            ("up", _) => self.mark_node(&entries[at.saturating_sub(1)].kind),
            (
                "right",
                SidebarEntryKind::Page {
                    page_id,
                    expanded: false,
                    ..
                },
            )
            | (
                "left",
                SidebarEntryKind::Page {
                    page_id,
                    expanded: true,
                    ..
                },
            ) => self.toggle_page_expanded(page_id, cx),
            ("left", SidebarEntryKind::Section { .. }) => self.active_section = None,
            ("enter", node) => self.open_node(node, cx),
            _ => return false,
        }
        cx.notify();
        true
    }

    fn mark_node(&mut self, node: &SidebarEntryKind) {
        match node {
            SidebarEntryKind::Page { page_id, .. } => {
                self.active_page.clone_from(page_id);
                self.active_section = None;
            }
            SidebarEntryKind::Section {
                page_id,
                section_id,
                ..
            } => {
                self.active_page.clone_from(page_id);
                self.active_section = Some(section_id.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Focusable as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity, ensure_theme_initialized};

    use super::*;

    #[gpui::test]
    fn the_page_list_works_from_the_keyboard(cx: &mut TestAppContext) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let i18n = cx.new(|_| I18nEntity::bundled());
        let (panel, cx) =
            cx.add_window_view(move |_, cx| SettingsPanelView::new(settings, i18n, cx));
        cx.update(|window, cx| {
            window.activate_window();
            let focus = panel.focus_handle(cx);
            window.focus(&focus, cx);
        });
        let current = |cx: &gpui::App| {
            let panel = panel.read(cx);
            (panel.active_page.clone(), panel.active_section.clone())
        };
        let first_page = cx.update(|_, cx| current(cx).0);

        cx.simulate_keystrokes("down");
        let (page, section) = cx.update(|_, cx| current(cx));
        assert_eq!(page, first_page);
        assert!(section.is_some());

        cx.simulate_keystrokes("left left down");
        let (page, section) = cx.update(|_, cx| current(cx));
        assert_ne!(page, first_page);
        assert_eq!(section, None);

        cx.simulate_keystrokes("right down enter");
        assert_eq!(cx.update(|_, cx| current(cx).0), page);
        assert!(cx.update(|_, cx| current(cx).1).is_some());
    }
}
