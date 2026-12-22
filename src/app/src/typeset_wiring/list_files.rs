use std::path::{Path, PathBuf};
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_settings::FileProblem;
use hikari_shell::{
    I18nHandle, LogNoticeRequest, LogSeverity, SettingsHandle, log_line, post_notice,
};
use hikari_visual_overlay::visual_tools;
use hikari_workspace::list_files::{
    ConvertFn, ListFile, ListFormat, ListReport, SHAPES_FORMAT, TAGS_FORMAT, read_legacy_shapes,
    read_legacy_tags, shapes_to_toml, tags_to_toml,
};

enum FileEvent {
    Converted { legacy: PathBuf, file: PathBuf },
    AtDefaults(FileProblem),
    Replaced(FileProblem),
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
    }
}

fn report_to(events: &UnboundedSender<FileEvent>) -> ListReport {
    let (converted, problem, replaced) = (events.clone(), events.clone(), events.clone());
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
    let tools = visual_tools(cx);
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
    tools.update(cx, |tools, cx| {
        tools.set_shapes_file(shapes, cx);
        tools.set_all_tags_file(tags, cx);
    });
    cx.spawn(async move |cx| {
        while let Some(event) = events.next().await {
            cx.update(|cx| log_event(event, cx));
        }
    })
    .detach();
    cx.on_app_quit(move |cx| {
        tools.read(cx).flush_list_files();
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::AppContext as _;
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, SettingsEntity, install_shell_globals};

    use super::*;

    #[test]
    fn old_shapes_convert_and_load_before_the_visual_tools_are_registered() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let folder =
                    std::env::temp_dir().join(format!("hikari-list-files-{}", std::process::id()));
                let _ = std::fs::remove_dir_all(&folder);
                std::fs::create_dir_all(&folder).expect("create folder");
                let old = folder.join("ShapesSettings.txt");
                std::fs::write(&old, "Shape: star; m 0 0 l 5 0 5 5; 1; 0\n").expect("old file");
                install_shell_globals(cx);
                let i18n = cx.new(|_| I18nEntity::bundled());
                cx.set_global(I18nHandle(i18n));
                let settings =
                    cx.new(|_| SettingsEntity::open_folder(&folder, Defaults::default()));
                cx.set_global(SettingsHandle(settings));

                install(cx);

                let tools = visual_tools(cx);
                let names: Vec<_> = tools
                    .read(cx)
                    .shape_presets()
                    .iter()
                    .map(|shape| shape.name.clone())
                    .collect();
                assert_eq!(names, ["star"]);
                assert!(folder.join("shapes.toml").exists() && !old.exists());
                let _ = std::fs::remove_dir_all(&folder);
            });
            Ok(())
        })
        .expect("headless test");
    }
}
