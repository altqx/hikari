use std::path::PathBuf;

use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_settings::{MoveReport, OldAppFolders, UserFolder, UserFolderEnv};
use hikari_shell::{I18nHandle, LogNoticeRequest, LogSeverity, post_notice};

/// Moves the first betas' folders into the user folder, unless `HIKARISUB_USER_DIR` names another one.
pub(crate) fn move_in() -> MoveReport {
    let env = UserFolderEnv::current();
    if env.user_dir_override.is_some() {
        return MoveReport::default();
    }
    UserFolder::locate(&env).move_in(&OldAppFolders::of(&env), env.portable)
}

fn listed(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Tells the user what moved, what stayed and why.
pub(crate) fn report(moved: &MoveReport, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) else {
        return;
    };
    let i18n = i18n.read(cx);
    let tr = |id: &str, values: &[String]| {
        let mut args = FluentArgs::new();
        for (index, value) in values.iter().enumerate() {
            args.set(format!("arg{}", index + 1), value.clone());
        }
        i18n.format(id, &args)
    };
    let folder = UserFolder::current().root().display().to_string();
    let title = tr("main-window-user-folder", &[]);
    let mut notices = Vec::new();
    let mut text = Vec::new();
    let mut details = Vec::new();
    if moved.any_moved {
        text.push(tr(
            "main-window-your-settings-and-files-moved",
            std::slice::from_ref(&folder),
        ));
        details.push(tr("main-window-moved-from", &[listed(&moved.from)]));
    }
    if moved.settings_unused {
        text.push(tr(
            "main-window-earlier-settings-came-late",
            std::slice::from_ref(&folder),
        ));
    }
    for (id, stayed) in [
        ("main-window-item-s-stayed-where-they", &moved.left_over),
        ("main-window-items-could-not-be-moved", &moved.failed),
        ("main-window-linked-scripts-stayed", &moved.linked_scripts),
    ] {
        if !stayed.is_empty() {
            let mut args = FluentArgs::new();
            args.set("count", stayed.len() as i64);
            text.push(i18n.format(id, &args));
            details.push(tr("main-window-not-moved", &[listed(stayed)]));
        }
    }
    if !moved.kept_back.is_empty() {
        text.push(tr(
            "main-window-the-old-dependencycontrol-stayed-behind",
            &[],
        ));
        details.push(tr("main-window-left-behind", &[listed(&moved.kept_back)]));
    }
    if !text.is_empty() {
        let severity = if moved.failed.is_empty() && !moved.settings_unused {
            LogSeverity::Info
        } else {
            LogSeverity::Warning
        };
        notices.push(
            LogNoticeRequest::new(severity, title.clone(), text.join(" "))
                .details(details.join("\n")),
        );
    }
    if let Some(earlier) = &moved.earlier_settings {
        let id = if UserFolderEnv::current().portable {
            "main-window-this-portable-copy-keeps-its"
        } else {
            "main-window-earlier-settings-not-moved"
        };
        let text = tr(id, &[folder.clone(), earlier.display().to_string()]);
        notices.push(LogNoticeRequest::new(
            LogSeverity::Info,
            title.clone(),
            text,
        ));
    }
    if let Some(profile) = &moved.normal_profile {
        let text = tr(
            "main-window-this-portable-copy-found-others",
            &[folder, profile.display().to_string()],
        );
        notices.push(LogNoticeRequest::new(LogSeverity::Info, title, text));
    }
    for notice in notices {
        post_notice(cx, notice);
    }
}
