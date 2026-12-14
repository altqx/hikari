use std::io;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeDialogKind {
    OpenFiles {
        multiple: bool,
    },
    OpenFolders {
        multiple: bool,
    },
    Save {
        file_name: Option<String>,
        default_extension: Option<String>,
    },
}

/// A system file dialog; Windows only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFileDialog {
    pub kind: NativeDialogKind,
    pub title: String,
    /// `(label, "*.ass;*.ssa")` pairs, in order; the first is selected.
    pub filters: Vec<(String, String)>,
    /// `None` leaves the system's choice: the last folder this app used, else Documents.
    pub folder: Option<PathBuf>,
    /// The owning top-level window's `HWND`.
    pub owner: Option<isize>,
}

/// Shows `dialog` modally and blocks until it closes; `Ok(None)` when cancelled.
/// Call it on a thread of its own: it runs a COM apartment and a modal loop there.
pub fn show(dialog: &NativeFileDialog) -> io::Result<Option<Vec<PathBuf>>> {
    platform::show(dialog)
}

#[cfg(windows)]
mod platform {
    use super::{NativeDialogKind, NativeFileDialog};
    use std::io;
    use std::path::PathBuf;
    use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoTaskMemFree, CoUninitialize,
    };
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::{
        FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT,
        FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog, IFileDialog,
        IFileOpenDialog, IFileSaveDialog, IShellItem, SHCreateItemFromParsingName,
        SIGDN_FILESYSPATH,
    };
    use windows::core::{HRESULT, HSTRING, Interface, PCWSTR};

    struct Apartment;

    impl Drop for Apartment {
        fn drop(&mut self) {
            // SAFETY: Balances the successful CoInitializeEx on this thread.
            unsafe { CoUninitialize() };
        }
    }

    fn io_error(error: windows::core::Error) -> io::Error {
        io::Error::other(error)
    }

    fn path_of(item: &IShellItem) -> io::Result<PathBuf> {
        // SAFETY: `item` is a live shell item; the returned string is freed below.
        let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.map_err(io_error)?;
        // SAFETY: `name` is a NUL-terminated string from the shell.
        let text = unsafe { name.to_string() };
        // SAFETY: Frees the CoTaskMemAlloc'd string GetDisplayName returned.
        unsafe { CoTaskMemFree(Some(name.0.cast())) };
        text.map(PathBuf::from).map_err(io::Error::other)
    }

    fn prepare(dialog: &IFileDialog, request: &NativeFileDialog) -> io::Result<()> {
        let labels: Vec<HSTRING> = request.filters.iter().map(|(l, _)| l.into()).collect();
        let specs: Vec<HSTRING> = request.filters.iter().map(|(_, s)| s.into()).collect();
        let filters: Vec<COMDLG_FILTERSPEC> = labels
            .iter()
            .zip(&specs)
            .map(|(label, spec)| COMDLG_FILTERSPEC {
                pszName: PCWSTR(label.as_ptr()),
                pszSpec: PCWSTR(spec.as_ptr()),
            })
            .collect();
        // SAFETY: `dialog` is live and `labels`/`specs` outlive these calls.
        unsafe {
            if !request.title.is_empty() {
                dialog
                    .SetTitle(&HSTRING::from(request.title.as_str()))
                    .map_err(io_error)?;
            }
            if !filters.is_empty() {
                dialog.SetFileTypes(&filters).map_err(io_error)?;
                dialog.SetFileTypeIndex(1).map_err(io_error)?;
            }
            if let Some(folder) = request.folder.as_ref().filter(|f| f.is_dir())
                && let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(
                    &HSTRING::from(folder.as_os_str()),
                    None,
                )
            {
                dialog.SetFolder(&item).map_err(io_error)?;
            }
        }
        Ok(())
    }

    fn shown(dialog: &IFileDialog, owner: Option<HWND>) -> io::Result<bool> {
        // SAFETY: `dialog` is live; `owner` is a top-level window of this process or none.
        match unsafe { dialog.Show(owner) } {
            Ok(()) => Ok(true),
            Err(error) if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) => Ok(false),
            Err(error) => Err(io_error(error)),
        }
    }

    pub fn show(request: &NativeFileDialog) -> io::Result<Option<Vec<PathBuf>>> {
        // SAFETY: Initialises COM for this thread; Apartment's drop balances it.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
            .ok()
            .map_err(io_error)?;
        let _apartment = Apartment;
        let owner = request.owner.map(|hwnd| HWND(hwnd as *mut _));
        match &request.kind {
            NativeDialogKind::OpenFiles { multiple }
            | NativeDialogKind::OpenFolders { multiple } => {
                // SAFETY: Creates the in-process shell open dialog.
                let dialog: IFileOpenDialog =
                    unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
                        .map_err(io_error)?;
                let folders = matches!(request.kind, NativeDialogKind::OpenFolders { .. });
                // SAFETY: `dialog` is live.
                unsafe {
                    let mut options = dialog.GetOptions().map_err(io_error)?
                        | FOS_FORCEFILESYSTEM
                        | FOS_PATHMUSTEXIST;
                    options |= if folders {
                        FOS_PICKFOLDERS
                    } else {
                        FOS_FILEMUSTEXIST
                    };
                    if *multiple {
                        options |= FOS_ALLOWMULTISELECT;
                    }
                    dialog.SetOptions(options).map_err(io_error)?;
                }
                let common: IFileDialog = dialog.cast().map_err(io_error)?;
                prepare(&common, request)?;
                if !shown(&common, owner)? {
                    return Ok(None);
                }
                // SAFETY: The dialog closed with a choice, so it has results.
                let results = unsafe { dialog.GetResults() }.map_err(io_error)?;
                // SAFETY: `results` is a live item array.
                let count = unsafe { results.GetCount() }.map_err(io_error)?;
                let mut paths = Vec::with_capacity(count as usize);
                for index in 0..count {
                    // SAFETY: `index` is below the array's count.
                    let item = unsafe { results.GetItemAt(index) }.map_err(io_error)?;
                    paths.push(path_of(&item)?);
                }
                Ok(Some(paths))
            }
            NativeDialogKind::Save {
                file_name,
                default_extension,
            } => {
                // SAFETY: Creates the in-process shell save dialog.
                let dialog: IFileSaveDialog =
                    unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }
                        .map_err(io_error)?;
                // SAFETY: `dialog` is live.
                unsafe {
                    let options = dialog.GetOptions().map_err(io_error)?
                        | FOS_FORCEFILESYSTEM
                        | FOS_PATHMUSTEXIST
                        | FOS_OVERWRITEPROMPT;
                    dialog.SetOptions(options).map_err(io_error)?;
                    if let Some(name) = file_name {
                        dialog
                            .SetFileName(&HSTRING::from(name.as_str()))
                            .map_err(io_error)?;
                    }
                    if let Some(extension) = default_extension {
                        dialog
                            .SetDefaultExtension(&HSTRING::from(extension.trim_start_matches('.')))
                            .map_err(io_error)?;
                    }
                }
                let common: IFileDialog = dialog.cast().map_err(io_error)?;
                prepare(&common, request)?;
                if !shown(&common, owner)? {
                    return Ok(None);
                }
                // SAFETY: The dialog closed with a choice, so it has a result.
                let item = unsafe { dialog.GetResult() }.map_err(io_error)?;
                Ok(Some(vec![path_of(&item)?]))
            }
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::NativeFileDialog;
    use std::io;
    use std::path::PathBuf;

    pub fn show(_dialog: &NativeFileDialog) -> io::Result<Option<Vec<PathBuf>>> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native file dialogs are Windows only",
        ))
    }
}
