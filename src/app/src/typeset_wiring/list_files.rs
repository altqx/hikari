use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_settings::{FileProblem, WindowId, project_path_of};
use hikari_shell::{
    I18nHandle, LogNoticeRequest, LogSeverity, ProjectChanged, ProjectsHandle, SettingsHandle,
    log_line, post_notice,
};
use hikari_visual_overlay::{
    VisualToolsController, flush_list_files, set_project_list_files, set_user_list_files,
    windows_with_tools,
};
use hikari_workspace::list_files::{
    ConvertFn, ListFile, ListFormat, ListReport, SHAPES_FORMAT, TAGS_FORMAT, read_legacy_shapes,
    read_legacy_tags, shapes_to_toml, tags_to_toml,
};

enum FileEvent {
    Converted { legacy: PathBuf, file: PathBuf },
    AtDefaults(FileProblem),
    Replaced(FileProblem),
    Unsaved(PathBuf),
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn message(id: &'static str, args: &[String], cx: &App) -> String {
    const NAMES: [&str; 3] = ["arg1", "arg2", "arg3"];
    let mut named = FluentArgs::new();
    for (name, value) in NAMES.into_iter().zip(args) {
        named.set(name, value.clone());
    }
    cx.global::<I18nHandle>().0.read(cx).format(id, &named)
}

fn details(problem: &FileProblem, cx: &App) -> String {
    let failure = &problem.failure;
    let mut place = problem.file.display().to_string();
    if failure.line > 0 {
        let args = [place, failure.line.to_string(), failure.column.to_string()];
        place = message("main-window-line-column", &args, cx);
    }
    format!("{place}: {}", failure.message)
}

fn warn(id: &'static str, problem: &FileProblem, cx: &mut App) {
    let mut args = vec![file_name(&problem.file)];
    args.extend(problem.kept_as.as_deref().map(file_name));
    let title = message("main-window-settings", &[], cx);
    let request = LogNoticeRequest::new(LogSeverity::Warning, title, message(id, &args, cx))
        .details(details(problem, cx));
    post_notice(cx, request);
}

fn log_event(event: FileEvent, cx: &mut App) {
    match event {
        FileEvent::Converted { legacy, file } => {
            let old = file_name(&legacy);
            let args = [old.clone(), file_name(&file), format!("{old}.old")];
            let title = message("main-window-settings", &[], cx);
            let text = message("main-window-moved-to-the-old-file", &args, cx);
            log_line(cx, LogSeverity::Info, title, text);
        }
        FileEvent::AtDefaults(problem) if problem.kept_as.is_none() => {
            warn("main-window-could-not-be-read-so-c40a5a0d", &problem, cx);
        }
        FileEvent::AtDefaults(problem) => {
            warn("main-window-could-not-be-read-so-a8394731", &problem, cx);
        }
        FileEvent::Replaced(problem) => {
            warn("main-window-could-not-be-read-so-fb9e1bb3", &problem, cx);
        }
        FileEvent::Unsaved(path) => {
            let title = message("main-window-settings", &[], cx);
            let text = message(
                "documents-could-not-be-saved-d32f0e79",
                &[file_name(&path)],
                cx,
            );
            let request = LogNoticeRequest::new(LogSeverity::Warning, title, text)
                .details(path.display().to_string());
            post_notice(cx, request);
        }
    }
}

fn report_to(events: &UnboundedSender<FileEvent>) -> ListReport {
    let (converted, problem) = (events.clone(), events.clone());
    let (replaced, unsaved) = (events.clone(), events.clone());
    ListReport {
        converted: Some(Arc::new(move |legacy, file| {
            let _ = converted.unbounded_send(FileEvent::Converted {
                legacy: legacy.to_path_buf(),
                file: file.to_path_buf(),
            });
        })),
        problem: Some(Arc::new(move |p| {
            let _ = problem.unbounded_send(FileEvent::AtDefaults(p.clone()));
        })),
        replaced: Some(Arc::new(move |p| {
            let _ = replaced.unbounded_send(FileEvent::Replaced(p.clone()));
        })),
        unsaved: Some(Arc::new(move |path| {
            let _ = unsaved.unbounded_send(FileEvent::Unsaved(path.to_path_buf()));
        })),
    }
}

#[derive(Clone)]
struct FollowedProject {
    root: PathBuf,
    shapes: Option<Arc<ListFile>>,
    tags: Option<Arc<ListFile>>,
}

#[derive(Clone)]
struct ProjectLists {
    followed: Rc<RefCell<BTreeMap<WindowId, FollowedProject>>>,
    events: UnboundedSender<FileEvent>,
}

impl ProjectLists {
    fn follow(&self, cx: &mut App) {
        for shell in windows_with_tools(cx) {
            let projects = cx.global::<ProjectsHandle>().0.read(cx);
            let root = projects.project(shell).map(|project| project.root.clone());
            let known = self.followed.borrow().get(&shell).map(|p| p.root.clone());
            if known == root {
                continue;
            }
            let project = root.map(|root| self.lists_of(root));
            let (shapes, tags) = match project {
                Some(project) => {
                    self.followed.borrow_mut().insert(shell, project.clone());
                    (project.shapes, project.tags)
                }
                None => {
                    self.followed.borrow_mut().remove(&shell);
                    (None, None)
                }
            };
            set_project_list_files(shell, shapes, tags, cx);
        }
    }

    fn lists_of(&self, root: PathBuf) -> FollowedProject {
        let followed = self.followed.borrow();
        if let Some(open) = followed.values().find(|project| project.root == root) {
            return open.clone();
        }
        let file = |id: &str, format: &'static ListFormat| {
            let path = project_path_of(id, &root)?;
            Some(ListFile::new(
                path,
                None,
                format,
                None,
                report_to(&self.events),
            ))
        };
        FollowedProject {
            shapes: file("shapes", &SHAPES_FORMAT),
            tags: file("tags", &TAGS_FORMAT),
            root,
        }
    }

    fn follow_soon(&self, cx: &mut App) {
        let lists = self.clone();
        cx.defer(move |cx| lists.follow(cx));
    }

    fn install(self, cx: &mut App) {
        let projects = cx.global::<ProjectsHandle>().0.clone();
        let lists = self.clone();
        cx.subscribe(&projects, move |_, _: &ProjectChanged, cx| lists.follow(cx))
            .detach();
        cx.observe_new(move |_: &mut VisualToolsController, _, cx| self.follow_soon(cx))
            .detach();
    }
}

fn list_file(
    folder: &Path,
    name: &str,
    legacy: &str,
    format: &'static ListFormat,
    convert: ConvertFn,
    report: ListReport,
) -> Arc<ListFile> {
    let file = ListFile::new(
        folder.join(name),
        Some(folder.join(legacy)),
        format,
        Some(convert),
        report,
    );
    file.convert();
    file
}

pub(super) fn install(cx: &mut App) {
    let Some(folder) = cx.try_global::<SettingsHandle>().and_then(|h| {
        let settings = h.0.read(cx);
        Some(settings.file_store()?.files().folder().to_path_buf())
    }) else {
        return;
    };
    let (sender, mut events) = unbounded();
    let shapes = list_file(
        &folder,
        "shapes.toml",
        "ShapesSettings.txt",
        &SHAPES_FORMAT,
        Arc::new(|path| read_legacy_shapes(path).map(|items| shapes_to_toml(&items))),
        report_to(&sender),
    );
    let tags = list_file(
        &folder,
        "tags.toml",
        "AllTagsSettings.txt",
        &TAGS_FORMAT,
        Arc::new(|path| read_legacy_tags(path).map(|items| tags_to_toml(&items))),
        report_to(&sender),
    );
    set_user_list_files(shapes, tags, cx);
    ProjectLists {
        followed: Rc::default(),
        events: sender,
    }
    .install(cx);
    cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| log_event(event, cx));
        }
    })
    .detach();
    cx.on_app_quit(move |cx| {
        flush_list_files(cx);
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::AppContext as _;
    use hikari_settings::Defaults;
    use hikari_shell::{
        I18nEntity, OpenProject, SettingsEntity, WorkspaceEntity, WorkspaceHandle,
        install_shell_globals,
    };
    use hikari_visual_overlay::visual_tools;

    use super::*;

    fn shape_names(cx: &mut App) -> Vec<String> {
        let tools = visual_tools(WindowId(0), cx);
        let shapes = tools.read(cx).shape_presets();
        shapes.iter().map(|shape| shape.name.clone()).collect()
    }

    #[test]
    fn shapes_load_before_the_visual_tools_are_registered_and_follow_the_project() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            let folder =
                std::env::temp_dir().join(format!("hikari-list-files-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            let root = folder.join("project");
            std::fs::create_dir_all(root.join(".hikari")).expect("create folders");
            let old = folder.join("ShapesSettings.txt");
            std::fs::write(&old, "Shape: star; m 0 0 l 5 0 5 5; 1; 0\n").expect("old file");
            let open_project = |project: Option<OpenProject>, cx: &mut App| {
                let projects = cx.global::<ProjectsHandle>().0.clone();
                projects.update(cx, |projects, cx| {
                    projects.set_project(WindowId(0), project, cx);
                });
            };

            session.update(|cx| {
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                cx.set_global(I18nHandle(i18n));
                let settings =
                    cx.new(|_| SettingsEntity::open_folder(&folder, Defaults::default()));
                cx.set_global(SettingsHandle(settings));
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace));

                install(cx);

                assert_eq!(shape_names(cx), ["star"]);
                assert!(!old.exists());
                let converted =
                    std::fs::read_to_string(folder.join("shapes.toml")).expect("converted file");
                std::fs::write(
                    root.join(".hikari/shapes.toml"),
                    converted.replace("star", "moon"),
                )
                .expect("project file");
                let project = OpenProject {
                    root: root.clone(),
                    name: "project".into(),
                    trusted: false,
                };
                open_project(Some(project), cx);
            });
            session.update(|cx| {
                let mut names = shape_names(cx);
                names.sort();
                assert_eq!(names, ["moon", "star"]);
                open_project(None, cx);
            });
            session.update(|cx| assert_eq!(shape_names(cx), ["star"]));
            let _ = std::fs::remove_dir_all(&folder);
            Ok(())
        })
        .expect("headless test");
    }
}
