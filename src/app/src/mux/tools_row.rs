use std::borrow::Cow;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{App, SharedString};
use hikari_matroska::mux::{MkvToolNixTools, MuxError};
use hikari_settings::ids;
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, OpenFolderRequest, SettingRowExtra, SettingsHandle,
    register_setting_row_extra,
};

use super::window::dialogs;
use super::{chosen_folder, find_tools, on_own_thread, text};
use crate::lifecycle::dialog_window::{tr, tr_args};

/// What the chosen folder has, looked for when Settings first shows it.
#[derive(Default)]
struct Found {
    folder: Option<PathBuf>,
    is_asked: bool,
    tools: Option<Result<MkvToolNixTools, MuxError>>,
}

pub(super) fn register(cx: &mut App) {
    let found = Rc::new(RefCell::new(Found::default()));
    let row = move |cx: &App| {
        look(&found, cx);
        SettingRowExtra {
            note: note(&found.borrow(), cx),
            button: tr(cx, "options-choose-f13a012b"),
            on_click: Rc::new(|_, cx| browse(cx)),
        }
    };
    register_setting_row_extra(ids::MUX_MKVTOOLNIX_FOLDER, row, cx);
}

fn look(found: &Rc<RefCell<Found>>, cx: &App) {
    let folder = chosen_folder(cx);
    if found.borrow().is_asked && found.borrow().folder == folder {
        return;
    }
    *found.borrow_mut() = Found {
        folder: folder.clone(),
        is_asked: true,
        tools: None,
    };
    let asked = folder.clone();
    let tools = on_own_thread(move || find_tools(asked.as_deref()));
    let found = Rc::clone(found);
    cx.spawn(async move |cx| {
        let Ok(tools) = tools.await else { return };
        if found.borrow().folder == folder {
            found.borrow_mut().tools = Some(tools);
            cx.update(|cx| cx.refresh_windows());
        }
    })
    .detach();
}

fn install_command() -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    {
        Some("brew install mkvtoolnix")
    }
    #[cfg(windows)]
    {
        Some("winget install MoritzBunkus.MKVToolNix")
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        const MANAGERS: [(&str, &str); 4] = [
            ("apt", "sudo apt install mkvtoolnix"),
            ("dnf", "sudo dnf install mkvtoolnix"),
            ("pacman", "sudo pacman -S mkvtoolnix-cli"),
            ("zypper", "sudo zypper install mkvtoolnix"),
        ];
        let path = std::env::var_os("PATH").unwrap_or_default();
        let has =
            |program: &str| std::env::split_paths(&path).any(|dir| dir.join(program).is_file());
        MANAGERS
            .into_iter()
            .find_map(|(program, command)| has(program).then_some(command))
    }
}

pub(super) fn install_line(cx: &App) -> SharedString {
    match install_command() {
        Some(command) => tr_args(
            cx,
            "matroska-mux-install-command",
            &[("command", command.to_owned())],
        ),
        None => tr(cx, "matroska-mux-install-website"),
    }
}

fn note(found: &Found, cx: &App) -> SharedString {
    match &found.tools {
        None => SharedString::default(),
        Some(Err(why @ (MuxError::ToolMissing | MuxError::ToolTooOld { .. }))) => {
            format!("{} {}", text::error(why, cx), install_line(cx)).into()
        }
        Some(Err(why)) => text::error(why, cx),
        Some(Ok(tools)) => {
            let folder = tools.mkvmerge.parent().unwrap_or(Path::new(""));
            let args = [
                ("version", tools.version.to_string()),
                ("folder", folder.display().to_string()),
            ];
            tr_args(cx, "matroska-mux-tools-found", &args)
        }
    }
}

pub(super) fn folder_request() -> OpenFolderRequest {
    OpenFolderRequest {
        role: FileDialogRole::Custom("mkvToolNix"),
        prompt_ftl: Cow::Borrowed("matroska-mux-choose-mkvtoolnix"),
        multiple: false,
        initial_dir: None,
    }
}

pub(super) fn choose_folder(folder: &Path, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        let folder = folder.to_string_lossy().into_owned();
        settings.update(cx, |settings, cx| {
            let _ = settings.set(ids::MUX_MKVTOOLNIX_FOLDER, folder, cx);
        });
    }
}

fn browse(cx: &mut App) {
    let request = folder_request();
    let prompt = tr(cx, &request.prompt_ftl);
    let start = chosen_folder(cx).unwrap_or_default();
    let Some(dialogs) = dialogs(cx) else { return };
    let done = Box::new(|outcome: FileDialogOutcome, cx: &mut App| {
        if let FileDialogOutcome::Selected(folders) = outcome
            && let Some(folder) = folders.first()
        {
            choose_folder(folder, cx);
        }
    });
    dialogs.open_folders(request, start, prompt, cx, done);
}
