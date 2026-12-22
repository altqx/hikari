use std::borrow::Cow;
use std::fs::File;
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};

use gpui::{AppContext as _, Context};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, OpenFileRequest,
    all_files_filter,
};

use crate::motion_window::tr;
use crate::views::translate;

const SIZE_LIMIT: u64 = 16 * 1024 * 1024;

#[derive(Debug)]
enum ReadProblem {
    TooLarge,
    Io(io::Error),
}

fn read(path: &Path, limit: u64) -> Result<String, ReadProblem> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(ReadProblem::Io)?;
    if bytes.len() as u64 > limit {
        return Err(ReadProblem::TooLarge);
    }
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(bytes).into_owned())
}

/// Lets the user choose a tracking data file and gives `done` its text or the message to show.
pub(crate) fn choose_tracking_file<V: 'static>(
    cx: &mut Context<V>,
    done: impl FnOnce(&mut V, Result<String, String>, &mut Context<V>) + 'static,
) {
    let Some(service) = cx.try_global::<FileDialogService>() else {
        return;
    };
    let backend = service.backend().clone();
    let view = cx.weak_entity();
    let prompt = translate(cx, "tracking-open-tracking-data");
    backend.open_files(
        OpenFileRequest {
            role: FileDialogRole::Custom("tracking"),
            prompt_ftl: Cow::Borrowed("tracking-open-tracking-data"),
            filters: vec![
                FileFilter::new("tracking-tracking-data-txt", ["txt"]),
                all_files_filter(),
            ],
            multiple: false,
            initial_dir: None,
        },
        PathBuf::new(),
        prompt,
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let text = cx.background_spawn(async move { read(&path, SIZE_LIMIT) });
            cx.spawn(async move |cx| {
                let text = text.await;
                let _ = view.update(cx, |view, cx| {
                    let text = text.map_err(|problem| {
                        let reason = match problem {
                            ReadProblem::TooLarge => {
                                translate(cx, "tracking-the-file-is-too-large").to_string()
                            }
                            ReadProblem::Io(error) => error.to_string(),
                        };
                        tr(
                            cx,
                            "tracking-could-not-read-the-file",
                            None,
                            &[("arg1", reason)],
                        )
                    });
                    done(view, text, cx);
                });
            })
            .detach();
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tracking_file_is_read_up_to_the_limit_and_without_its_byte_order_mark() {
        let path = std::env::temp_dir().join(format!("hikari-tracking-{}", std::process::id()));
        std::fs::write(&path, "\u{feff}Adobe").expect("write");
        assert_eq!(read(&path, 8).expect("text"), "Adobe");
        assert!(matches!(read(&path, 7), Err(ReadProblem::TooLarge)));
        let _ = std::fs::remove_file(&path);
    }
}
