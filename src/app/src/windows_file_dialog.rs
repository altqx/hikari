use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, BorrowAppContext, SharedString};
use hikari_i18n::I18n;
use hikari_os_hooks::file_dialog::{self, NativeDialogKind, NativeFileDialog};
use hikari_shell::{
    FileDialogBackend, FileDialogCallback, FileDialogOutcome, FileDialogRole, FileDialogService,
    FileFilter, I18nHandle, LastDirMemory, OpenFileRequest, OpenFolderRequest, SaveFileRequest,
    ensure_default_extension, filter_matching_paths,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// Puts the system dialog's own title, file types and folder on every file chooser, as Qt's dialogs had.
pub fn install(cx: &mut App) {
    cx.set_global(FileDialogService::new(Arc::new(WindowsFileDialogBackend)));
}

struct WindowsFileDialogBackend;

fn owner(cx: &mut App) -> Option<isize> {
    let window = cx.active_window()?;
    window
        .update(cx, |_, window, _| {
            match window.window_handle().ok()?.as_raw() {
                RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
                _ => None,
            }
        })
        .ok()
        .flatten()
}

fn file_types(filters: &[FileFilter], cx: &App) -> Vec<(String, String)> {
    let bundled;
    let i18n = match cx.try_global::<I18nHandle>() {
        Some(handle) => handle.0.read(cx).runtime(),
        None => {
            bundled = I18n::bundled();
            &bundled
        }
    };
    filters
        .iter()
        .map(|filter| {
            let spec = if filter.is_wildcard() {
                "*.*".to_owned()
            } else {
                filter
                    .extensions
                    .iter()
                    .map(|ext| format!("*.{ext}"))
                    .collect::<Vec<_>>()
                    .join(";")
            };
            (filter.formatted_name_filter(i18n), spec)
        })
        .collect()
}

fn folder(initial_dir: PathBuf) -> Option<PathBuf> {
    (!initial_dir.as_os_str().is_empty()).then_some(initial_dir)
}

fn show(
    dialog: NativeFileDialog,
    cx: &mut App,
    finish: impl FnOnce(io::Result<Option<Vec<PathBuf>>>, &mut App) + 'static,
) {
    let (sender, receiver) = oneshot::channel();
    let started = std::thread::Builder::new()
        .name("file-dialog".into())
        .spawn(move || {
            let _ = sender.send(file_dialog::show(&dialog));
        });
    if let Err(error) = started {
        finish(Err(error), cx);
        return;
    }
    cx.spawn(async move |cx| {
        let result = receiver.await.unwrap_or(Ok(None));
        cx.update(|cx| finish(result, cx));
    })
    .detach();
}

fn remember(role: FileDialogRole, outcome: &FileDialogOutcome, is_directory: bool, cx: &mut App) {
    if let FileDialogOutcome::Selected(paths) = outcome
        && let Some(first) = paths.first()
        && cx.has_global::<LastDirMemory>()
    {
        cx.update_global::<LastDirMemory, _>(|memory, _| {
            memory.remember_chosen(role, first, is_directory);
        });
    }
}

fn outcome_of(result: io::Result<Option<Vec<PathBuf>>>) -> FileDialogOutcome {
    match result {
        Ok(Some(paths)) if !paths.is_empty() => FileDialogOutcome::Selected(paths),
        Ok(_) => FileDialogOutcome::Cancelled,
        Err(error) => FileDialogOutcome::Error(error.to_string()),
    }
}

impl FileDialogBackend for WindowsFileDialogBackend {
    fn open_files(
        &self,
        request: OpenFileRequest,
        initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        let dialog = NativeFileDialog {
            kind: NativeDialogKind::OpenFiles {
                multiple: request.multiple,
            },
            title: prompt.to_string(),
            filters: file_types(&request.filters, cx),
            folder: folder(initial_dir),
            owner: owner(cx),
        };
        show(dialog, cx, move |result, cx| {
            let outcome = match outcome_of(result) {
                FileDialogOutcome::Selected(paths) => {
                    let matched = filter_matching_paths(paths, &request.filters);
                    if matched.is_empty() {
                        FileDialogOutcome::Cancelled
                    } else {
                        FileDialogOutcome::Selected(matched)
                    }
                }
                other => other,
            };
            remember(request.role, &outcome, false, cx);
            on_done(outcome, cx);
        });
    }

    fn open_folders(
        &self,
        request: OpenFolderRequest,
        initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        let dialog = NativeFileDialog {
            kind: NativeDialogKind::OpenFolders {
                multiple: request.multiple,
            },
            title: prompt.to_string(),
            filters: Vec::new(),
            folder: folder(initial_dir),
            owner: owner(cx),
        };
        show(dialog, cx, move |result, cx| {
            let outcome = outcome_of(result);
            remember(request.role, &outcome, true, cx);
            on_done(outcome, cx);
        });
    }

    fn save_file(
        &self,
        request: SaveFileRequest,
        initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        let dialog = NativeFileDialog {
            kind: NativeDialogKind::Save {
                file_name: request.suggested_name.clone(),
                default_extension: request.default_extension.clone(),
            },
            title: prompt.to_string(),
            filters: file_types(&request.filters, cx),
            folder: folder(initial_dir),
            owner: owner(cx),
        };
        show(dialog, cx, move |result, cx| {
            let outcome = match outcome_of(result) {
                FileDialogOutcome::Selected(mut paths) => {
                    let path = paths.remove(0);
                    FileDialogOutcome::Selected(vec![ensure_default_extension(
                        path,
                        &request.filters,
                        request.default_extension.as_deref(),
                    )])
                }
                other => other,
            };
            remember(request.role, &outcome, false, cx);
            on_done(outcome, cx);
        });
    }
}
