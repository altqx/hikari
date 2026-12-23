use gpui::{App, Entity, Window};
use hikari_dock::DockWorkspace;
use hikari_settings::WindowId;
use hikari_shell::{WorkspaceHandle, follows_pointer};
use hikari_spelling_ui::{CheckPanelMode, SpellCheckerPanel};

use super::saved::qt_panel_name;
use super::{dock, ids, shell_of};

const GRAMMAR_PAGE: &str = "Spellchecker.grammar";

pub(crate) fn focused_guide_page(window: &Window, cx: &App) -> Option<String> {
    let shell = shell_of(window, cx)?;
    let dock = dock(shell, cx)?;
    let dock = dock.read(cx);
    let hovered = follows_pointer(cx)
        .then(|| dock.hovered_panel(cx))
        .flatten();
    let panel = match hovered {
        Some(panel) => panel.to_owned(),
        None => match dock.focused_panel_or_header(window, cx) {
            Some(panel) => panel,
            None => view_tab_panel(shell, cx)?.to_owned(),
        },
    };
    Some(guide_page_id(&panel, checks_grammar(dock, cx)).to_owned())
}

fn view_tab_panel(shell: WindowId, cx: &App) -> Option<&'static str> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let tab = workspace.current_tab(shell)?.view()?;
    workspace.view_state(tab)?.guide_panel
}

fn guide_page_id(panel: &str, checks_grammar: bool) -> &str {
    if panel == ids::SPELLCHECKER && checks_grammar {
        GRAMMAR_PAGE
    } else {
        qt_panel_name(panel)
    }
}

pub(super) fn spellchecker(dock: &DockWorkspace, name: &str) -> Option<Entity<SpellCheckerPanel>> {
    let entry = dock.catalog().get(name)?;
    entry.any_view().downcast::<SpellCheckerPanel>().ok()
}

fn checks_grammar(dock: &DockWorkspace, cx: &App) -> bool {
    spellchecker(dock, ids::SPELLCHECKER)
        .is_some_and(|panel| panel.read(cx).mode() == CheckPanelMode::Grammar)
}

#[cfg(test)]
mod tests {
    use super::super::PANEL_ORDER;
    use super::*;
    use hikari_shell::{GuideSurface, guide_links};

    #[test]
    fn every_panel_page_of_the_guide_opens_from_its_panel() {
        let reachable: Vec<&str> = PANEL_ORDER
            .iter()
            .map(|panel| guide_page_id(panel, false))
            .chain([guide_page_id(ids::SPELLCHECKER, true)])
            .collect();
        let unreachable: Vec<&str> = guide_links()
            .iter()
            .filter(|link| link.kind == GuideSurface::Panel && !link.id.starts_with("Video."))
            .map(|link| link.id)
            .filter(|id| !reachable.contains(id))
            .collect();
        assert_eq!(unreachable, Vec::<&str>::new());
        assert_eq!(guide_page_id(ids::GRID, true), "Grid");
    }
}
