use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, Context, EventEmitter, Subscription, Task};
use hikari_fonts::memory_fonts;
use hikari_seams::{MemoryFont, MemoryFontSource};
use hikari_settings::WindowId;
use hikari_shell::{
    LogNoticeRequest, LogSeverity, ProjectChanged, ProjectsHandle, post_notice, window_project,
};
use hikari_workspace::project_file::ProjectFile;

use crate::catalogs::FolderFonts;
use crate::collector_view::{tr, tr_args};
use crate::folder_watch::FolderWatch;

/// Emitted when the fonts of `window`'s Project have been loaded, replaced or dropped.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ProjectFontsChanged {
    pub(crate) window: WindowId,
}

#[derive(Default)]
struct WindowFonts {
    folders: Vec<PathBuf>,
    listed: Arc<FolderFonts>,
    session: Arc<[MemoryFont]>,
    unreadable: Vec<PathBuf>,
    loading: Option<Task<()>>,
    watch: Option<FolderWatch>,
}

/// The fonts in the font folders of the Project each shell window has open.
pub(crate) struct ProjectFontsEntity {
    windows: HashMap<WindowId, WindowFonts>,
    _projects: Option<Subscription>,
}

impl EventEmitter<ProjectFontsChanged> for ProjectFontsEntity {}

impl ProjectFontsEntity {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        let projects = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone());
        Self {
            windows: HashMap::new(),
            _projects: projects.map(|projects| {
                cx.subscribe(&projects, |this, _, event: &ProjectChanged, cx| {
                    let folders = font_folders(event.window, cx);
                    if folders != this.folders(event.window) {
                        this.load(event.window, folders, cx);
                    }
                })
            }),
        }
    }

    pub(crate) fn listed(&self, window: WindowId) -> Arc<FolderFonts> {
        self.windows
            .get(&window)
            .map(|w| Arc::clone(&w.listed))
            .unwrap_or_default()
    }

    pub(crate) fn for_session(&self, window: WindowId) -> Arc<[MemoryFont]> {
        self.windows
            .get(&window)
            .map(|w| Arc::clone(&w.session))
            .unwrap_or_default()
    }

    /// Reads every Project's font folders again.
    pub(crate) fn reload(&mut self, cx: &mut Context<Self>) {
        let windows: Vec<WindowId> = self.windows.keys().copied().collect();
        for window in windows {
            self.load(window, font_folders(window, cx), cx);
        }
    }

    fn folders(&self, window: WindowId) -> &[PathBuf] {
        self.windows.get(&window).map_or(&[], |w| &w.folders)
    }

    fn load(&mut self, window: WindowId, folders: Vec<PathBuf>, cx: &mut Context<Self>) {
        if folders.is_empty() {
            if self.windows.remove(&window).is_some() {
                cx.emit(ProjectFontsChanged { window });
            }
            return;
        }
        let read = folders.clone();
        let loading = cx.spawn(async move |this, cx| {
            let (listed, session, unreadable) = cx
                .background_executor()
                .spawn(async move {
                    let unreadable: Vec<PathBuf> = read
                        .iter()
                        .filter(|folder| std::fs::read_dir(folder).is_err())
                        .cloned()
                        .collect();
                    let listed = FolderFonts::load(read);
                    let session =
                        memory_fonts(listed.fonts.clone(), MemoryFontSource::ProjectFolder);
                    (listed, session, unreadable)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let Some(fonts) = this.windows.get_mut(&window) else {
                    return;
                };
                let same = fonts
                    .session
                    .iter()
                    .map(|font| (&font.name, font.sha256))
                    .eq(session.iter().map(|font| (&font.name, font.sha256)));
                if !same {
                    fonts.listed = Arc::new(listed);
                    fonts.session = session.into();
                    cx.emit(ProjectFontsChanged { window });
                }
                let known = std::mem::replace(&mut fonts.unreadable, unreadable);
                let new = fonts.unreadable.iter().filter(|f| !known.contains(f));
                warn_unreadable(window, new, cx);
            });
        });
        let watched = FolderWatch::covers(&self.windows.entry(window).or_default().watch, &folders);
        let watch = (!watched).then(|| {
            FolderWatch::new(folders.clone(), cx, move |this: &mut Self, cx| {
                this.load(window, font_folders(window, cx), cx);
            })
        });
        let fonts = self.windows.entry(window).or_default();
        fonts.folders = folders;
        fonts.loading = Some(loading);
        if let Some(watch) = watch {
            fonts.watch = watch;
        }
    }
}

fn font_folders(window: WindowId, cx: &App) -> Vec<PathBuf> {
    window_project(window, cx)
        .map(|project| ProjectFile::open(project.root).font_folders())
        .unwrap_or_default()
}

fn warn_unreadable<'a>(window: WindowId, folders: impl Iterator<Item = &'a PathBuf>, cx: &mut App) {
    for folder in folders {
        let folder = folder.to_string_lossy().into_owned();
        let notice = LogNoticeRequest::new(
            LogSeverity::Warning,
            tr(cx, "project-project-settings-e7549066"),
            tr_args(
                cx,
                "project-the-project-font-folder-can",
                &[("arg1", folder)],
            ),
        );
        post_notice(cx, notice.window(window));
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::path::Path;
    use std::rc::Rc;

    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_seams::NoopFontResolver;
    use hikari_shell::{OpenProject, WorkspaceEntity, WorkspaceHandle};

    use super::*;
    use crate::{FallbackFontService, FontCatalogsEvent, FontCatalogsHandle, register_fonts_ui};

    fn project(root: &Path, font: &str) -> OpenProject {
        fs::create_dir_all(root.join("fonts")).unwrap();
        fs::create_dir_all(root.join(".hikari")).unwrap();
        let settings = "version = 1\nfonts = [\"fonts\"]\n";
        fs::write(root.join(".hikari/project.toml"), settings).unwrap();
        fs::write(root.join("fonts").join(font), font).unwrap();
        OpenProject {
            root: root.to_path_buf(),
            name: font.to_owned(),
            trusted: false,
        }
    }

    /// The fonts each of the two windows draws with, and those known for the active one.
    fn fonts(cx: &mut TestAppContext) -> [String; 3] {
        cx.run_until_parked();
        cx.update(|cx| {
            let catalogs = cx.global::<FontCatalogsHandle>().0.read(cx);
            [
                catalogs.folder_font_leases(WindowId(0), cx),
                catalogs.folder_font_leases(WindowId(1), cx),
                catalogs.environment().attachments,
            ]
            .map(|fonts| {
                let names = fonts
                    .iter()
                    .filter_map(|font| Path::new(&font.name).file_name());
                let names: Vec<_> = names.map(|name| name.to_string_lossy()).collect();
                names.join(" ")
            })
        })
    }

    #[gpui::test]
    fn each_window_draws_with_its_own_projects_fonts(cx: &mut TestAppContext) {
        let root =
            std::env::temp_dir().join(format!("hikari-project-fonts-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let [first, second, third] =
            ["one", "two", "three"].map(|name| project(&root.join(name), &format!("{name}.ttf")));
        let (projects, workspace): (_, Entity<WorkspaceEntity>) = cx.update(|cx| {
            let projects = cx.new(|_| hikari_shell::ProjectsEntity::new());
            cx.set_global(ProjectsHandle(projects.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let service = FallbackFontService::new(Arc::new(NoopFontResolver));
            register_fonts_ui(cx, Some(Arc::new(service)), Some(root.join("catalogs")));
            projects.update(cx, |p, cx| {
                p.set_project(WindowId(0), Some(first), cx);
                p.set_project(WindowId(1), Some(second), cx);
            });
            workspace.update(cx, |ws, cx| {
                ws.create_new_in(WindowId(0), cx);
                ws.create_new_in(WindowId(1), cx);
            });
            (projects, workspace)
        });
        assert_eq!(fonts(cx), ["one.ttf", "two.ttf", "one.ttf"]);

        workspace.update(cx, |ws, cx| ws.activate_window(WindowId(1), cx));
        assert_eq!(fonts(cx), ["one.ttf", "two.ttf", "two.ttf"]);

        let announced = Rc::new(Cell::new(0));
        let _watch = cx.update(|cx| {
            let catalogs = cx.global::<FontCatalogsHandle>().0.clone();
            let announced = Rc::clone(&announced);
            cx.subscribe(&catalogs, move |_, event: &FontCatalogsEvent, _| {
                if matches!(event, FontCatalogsEvent::FontsChanged(_)) {
                    announced.set(announced.get() + 1);
                }
            })
        });
        projects.update(cx, |p, cx| p.set_project(WindowId(0), Some(third), cx));
        assert_eq!(fonts(cx), ["three.ttf", "two.ttf", "two.ttf"]);
        assert_eq!(announced.get(), 1);

        projects.update(cx, |p, cx| {
            p.set_project(WindowId(0), None, cx);
            p.set_project(WindowId(1), None, cx);
        });
        assert_eq!(fonts(cx), ["", "", ""]);
        let _ = fs::remove_dir_all(&root);
    }
}
