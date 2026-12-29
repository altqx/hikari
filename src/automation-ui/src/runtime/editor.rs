use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use gpui::App;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, OpenFileRequest,
    SettingsHandle, ToastHandle, ToastLevel,
};

use super::tr;

const EDITOR_PROMPT: &str = "automation-select-a-script-editor";
const EDITOR_ROLE: FileDialogRole = FileDialogRole::Custom("scriptEditor");

/// Opens `path` in the editor named by `automation.scriptEditor`. Asks for the editor when none is
/// set, or when `choose` is on.
pub fn edit_script(path: &str, choose: bool, cx: &mut App) {
    match script_editor(cx).filter(|_| !choose) {
        Some(editor) => start_editor(&editor, path, cx),
        None => choose_editor(path.to_owned(), cx),
    }
}

/// Shows a file that isn't approved: the system's default app could run it.
pub(crate) fn show_unapproved(path: &str, cx: &mut App) {
    match script_editor(cx) {
        Some(editor) => start_editor(&editor, path, cx),
        None => cx.reveal_path(Path::new(path)),
    }
}

fn script_editor(cx: &App) -> Option<String> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let editor = settings.text(ids::AUTOMATION_SCRIPT_EDITOR, WindowId(0));
    let editor = editor.trim();
    (!editor.is_empty()).then(|| editor.to_owned())
}

/// Opens `path` in the editor that is set, or gives it back when there is none to open it in.
pub(crate) fn edit_in_set_editor(path: String, cx: &mut App) -> Option<String> {
    match script_editor(cx) {
        Some(editor) => {
            start_editor(&editor, &path, cx);
            None
        }
        None => Some(path),
    }
}

fn start_editor(editor: &str, path: &str, cx: &mut App) {
    if let Ok(mut child) = Command::new(editor).arg(path).spawn() {
        std::thread::spawn(move || child.wait());
        return;
    }
    let text = format!(
        "{}\n{}",
        tr(cx, "automation-edit-script"),
        tr(cx, "automation-cannot-start-editor")
    );
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push(ToastLevel::Error, text, None, cx);
        });
    }
}

fn choose_editor(path: String, cx: &mut App) {
    let Some(dialogs) = cx
        .try_global::<FileDialogService>()
        .map(|service| Arc::clone(service.backend()))
    else {
        return;
    };
    let initial_dir = if cfg!(windows) {
        PathBuf::from("C:\\Windows")
    } else {
        PathBuf::new()
    };
    let mut filters = vec![FileFilter::new("automation-all-files-247137aa", ["*"])];
    if cfg!(windows) {
        filters.insert(0, FileFilter::new("automation-programs-exe", ["exe"]));
    }
    let request = OpenFileRequest {
        role: EDITOR_ROLE,
        prompt_ftl: Cow::Borrowed(EDITOR_PROMPT),
        filters,
        multiple: false,
        initial_dir: None,
    };
    let prompt = tr(cx, EDITOR_PROMPT).into();
    let chosen = move |outcome, cx: &mut App| {
        let FileDialogOutcome::Selected(files) = outcome else {
            return;
        };
        let Some(editor) = files.into_iter().next().filter(|file| file.is_file()) else {
            return;
        };
        let editor = editor.to_string_lossy().into_owned();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::AUTOMATION_SCRIPT_EDITOR, editor.clone(), cx);
            });
        }
        start_editor(&editor, &path, cx);
    };
    dialogs.open_files(request, initial_dir, prompt, cx, Box::new(chosen));
}
