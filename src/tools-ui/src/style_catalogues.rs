use std::path::PathBuf;

use gpui::{App, Context};
use hikari_document::document_files::NewFileStyles;
use hikari_settings::{WindowId, ids};
use hikari_shell::{ProjectsHandle, SettingsHandle, document_settings_window};
use hikari_tools::style_manager::StyleCatalogs;

use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::StyleCatalogDir;

const NAMED_BY_EVERY_NEW_FILE: &[u8] = b"Default";

pub(crate) fn project_root(window: WindowId, cx: &App) -> PathBuf {
    cx.try_global::<ProjectsHandle>()
        .and_then(|projects| projects.0.read(cx).root(window))
        .map_or_else(PathBuf::new, PathBuf::from)
}

/// The styles of the catalogue chosen for new files, for a file made in `window`.
pub(crate) fn new_file_styles(window: WindowId, cx: &App) -> Option<NewFileStyles> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let catalog = settings.text(ids::NEW_STYLE_CATALOG, window).into_bytes();
    if catalog.is_empty() {
        return None;
    }
    let mut catalogs = StyleCatalogs::new(cx.try_global::<StyleCatalogDir>()?.0.clone());
    catalogs.set_project_root(project_root(window, cx));
    let styles = catalogs.list(&catalog)?;
    Some(NewFileStyles { catalog, styles })
}

impl StyleManagerView {
    /// The catalogue the shown file names, when another one is chosen here.
    pub(crate) fn followed_catalogue(&self, cx: &App) -> Option<Vec<u8>> {
        if self.catalogs.in_cloud() {
            return None;
        }
        let session = self.workspace.read(cx).active_session_entity()?;
        let named = session
            .read(cx)
            .document()
            .script_info(b"Last Style Storage")?
            .to_vec();
        let follows = !named.is_empty()
            && named != NAMED_BY_EVERY_NEW_FILE
            && named != self.catalogs.current()
            && self.catalogs.names().contains(&named);
        follows.then_some(named)
    }

    /// Lists the catalogues of the shown file's project and chooses the one the file names.
    /// Returns whether another catalogue is shown now.
    pub(crate) fn follow_catalogue(&mut self, cx: &mut Context<Self>) -> bool {
        self.show_project_catalogues(cx);
        let Some(name) = self.followed_catalogue(cx) else {
            return false;
        };
        let name = String::from_utf8_lossy(&name).into_owned();
        self.choose_catalog_in_any_tier(&name, cx)
    }

    pub(crate) fn show_project_catalogues(&mut self, cx: &mut Context<Self>) {
        let root = project_root(self.shell_window(cx), cx);
        if root != self.catalogs.project_root() {
            self.catalogs.set_project_root(root);
            cx.notify();
        }
    }

    pub(crate) fn shell_window(&self, cx: &App) -> WindowId {
        self.workspace
            .read(cx)
            .active_document()
            .map_or(WindowId(0), |id| document_settings_window(id, cx))
    }
}
