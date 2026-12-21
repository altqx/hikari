use std::path::Path;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_settings::FileProblem;
use hikari_shell::{I18nHandle, SettingsHandle, ToastHandle, ToastLevel};
use hikari_visual_overlay::VisualToolsHandle;
use hikari_workspace::list_files::{
    ConvertFn, ListFile, ListFormat, ListReport, SHAPES_FORMAT, TAGS_FORMAT, read_legacy_shapes,
    read_legacy_tags, shapes_to_toml, tags_to_toml,
};

enum Trouble {
    AtDefaults(FileProblem),
    Replaced(FileProblem),
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn tell(trouble: Trouble, cx: &mut App) {
    let (id, problem) = match trouble {
        Trouble::AtDefaults(p) if p.kept_as.is_none() => {
            ("main-window-could-not-be-read-so-c40a5a0d", p)
        }
        Trouble::AtDefaults(p) => ("main-window-could-not-be-read-so-a8394731", p),
        Trouble::Replaced(p) => ("main-window-could-not-be-read-so-fb9e1bb3", p),
    };
    let (Some(toasts), Some(i18n)) = (
        cx.try_global::<ToastHandle>().map(|h| h.0.clone()),
        cx.try_global::<I18nHandle>().map(|h| h.0.clone()),
    ) else {
        return;
    };
    let mut args = FluentArgs::new();
    args.set("arg1", file_name(&problem.file));
    if let Some(kept) = &problem.kept_as {
        args.set("arg2", file_name(kept));
    }
    let i18n = i18n.read(cx);
    let title = i18n.get("main-window-settings").into_owned();
    let text = i18n.format(id, &args);
    toasts.update(cx, |host, cx| {
        host.push_notice(ToastLevel::Warning, title, text, cx);
    });
}

fn report_to(tell: &UnboundedSender<Trouble>) -> ListReport {
    let (problem, replaced) = (tell.clone(), tell.clone());
    ListReport {
        problem: Some(Arc::new(move |p| {
            let _ = problem.unbounded_send(Trouble::AtDefaults(p.clone()));
        })),
        replaced: Some(Arc::new(move |p| {
            let _ = replaced.unbounded_send(Trouble::Replaced(p.clone()));
        })),
        ..ListReport::default()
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
    let Some(tools) = cx.try_global::<VisualToolsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let Some(folder) = cx.try_global::<SettingsHandle>().and_then(|h| {
        let settings = h.0.read(cx);
        Some(settings.file_store()?.files().folder().to_path_buf())
    }) else {
        return;
    };
    let (sender, mut troubles) = unbounded();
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
        while let Some(trouble) = troubles.next().await {
            cx.update(|cx| tell(trouble, cx));
        }
    })
    .detach();
    cx.on_app_quit(move |cx| {
        tools.read(cx).flush_list_files();
        async {}
    })
    .detach();
}
