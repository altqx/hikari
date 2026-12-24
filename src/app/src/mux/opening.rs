//! Opens the Mux window for the active Document, once the Lines of a `.hss` are made.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Task, Window};
use hikari_document::SubtitleDocument;
use hikari_hss_generate::Stop;
use hikari_shell::{
    CommandError, LogNoticeRequest, LogSeverity, ToastHandle, ToastLevel, WorkspaceHandle,
    command_window, post_notice,
};
use hikari_subtitle::Document;
use serde_json::{Value, json};

use super::hss::{NotCompiled, is_hss};
use super::presets::PresetList;
use super::window::{MuxWindow, Start};
use super::{NotCopied, Script, not_writable, text};
use crate::lifecycle::dialog_window::tr_args;
use crate::line_generators::LineGenerators;

const BEFORE_TOAST: Duration = Duration::from_millis(300);

/// The active Document as it was when the user asked for the window, unsaved edits included.
pub(super) struct ActiveDocument {
    open: SubtitleDocument,
    title: String,
    file: Option<PathBuf>,
    generators: Option<LineGenerators>,
}

#[derive(Default)]
struct Opening {
    stop: Stop,
    toast: Option<u64>,
    _work: Option<Task<()>>,
}

impl Global for Opening {}

/// Ends the run that a window waits for, so that it doesn't open.
fn end(cx: &mut App) {
    let opening = std::mem::take(cx.default_global::<Opening>());
    opening.stop.stop();
    if let Some(toast) = opening.toast
        && let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone())
    {
        toasts.update(cx, |toasts, cx| toasts.dismiss(toast, cx));
    }
}

impl ActiveDocument {
    pub(super) fn of(window: Option<&Window>, cx: &mut App) -> Result<Self, CommandError> {
        let refused = |why: &str| CommandError::Execution(why.to_owned());
        let shell_window = command_window(window, cx)
            .ok_or_else(|| refused("the command came from no shell window"))?;
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .ok_or_else(|| refused("WorkspaceHandle is not installed"))?;
        let workspace = workspace.0.read(cx);
        let id = workspace
            .active_in(shell_window)
            .ok_or_else(|| refused("no active document"))?;
        let session = workspace
            .session(id, cx)
            .ok_or_else(|| refused("the document has no session"))?;
        let open = session.document().clone();
        let file = workspace.destination(id).map(Path::to_path_buf);
        let title = file
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| workspace.title(id).map(str::to_owned))
            .unwrap_or_default();
        let generators = is_hss(&open).then(|| LineGenerators::of(id, cx));
        Ok(Self {
            open,
            title,
            file,
            generators,
        })
    }

    fn into_script(self) -> Result<Script, NotCopied> {
        let Some(generators) = &self.generators else {
            let subtitles = Document::new(self.open.parts().clone());
            return Script::write(subtitles, self.title, self.file).map_err(NotCopied::Io);
        };
        Script::of_hss(&self.open, self.title, self.file, generators)
    }

    /// Opens the window now for an `.ass`, and for a `.hss` when its Lines are made.
    pub(super) fn open_window(
        self,
        presets: PresetList,
        start: Start,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        let title = self.title.clone();
        if self.generators.is_none() {
            let script = self.into_script();
            let script = script.map_err(|why| CommandError::Failed(not_copied(why, &title, cx)))?;
            MuxWindow::open(script, presets, start, cx);
            return Ok(json!({ "opened": true }));
        }
        let open = move |script, cx: &mut App| match script {
            Ok(script) => MuxWindow::open(script, presets, start, cx),
            Err(NotCopied::Hss(NotCompiled::Stopped)) => {}
            Err(why) => {
                let notice = not_copied(why, &title, cx);
                post_notice(cx, notice);
            }
        };
        self.make_script(open, cx);
        Ok(json!({ "opened": false }))
    }

    /// Makes the Lines on another thread. `then` isn't called when the user cancels.
    fn make_script(
        mut self,
        then: impl FnOnce(Result<Script, NotCopied>, &mut App) + 'static,
        cx: &mut App,
    ) {
        end(cx);
        let stop = Stop::default();
        if let Some(generators) = &mut self.generators {
            generators.inputs.stop = stop.clone();
        }
        let title = self.title.clone();
        let making = cx.background_spawn(async move { self.into_script() });
        let telling = cx.spawn(async move |cx| {
            cx.background_executor().timer(BEFORE_TOAST).await;
            cx.update(|cx| tell_making(&title, cx));
        });
        let work = cx.spawn(async move |cx| {
            let script = making.await;
            drop(telling);
            cx.update(|cx| {
                end(cx);
                then(script, cx);
            });
        });
        cx.update_default_global(|opening: &mut Opening, _| {
            opening.stop = stop;
            opening._work = Some(work);
        });
    }
}

fn not_copied(why: NotCopied, title: &str, cx: &App) -> LogNoticeRequest {
    let text = match why {
        NotCopied::Io(error) => text::error(&not_writable(&std::env::temp_dir())(error), cx),
        NotCopied::Hss(why) => text::not_compiled(&why, title, cx),
    };
    LogNoticeRequest::new(LogSeverity::Error, title.to_owned(), text)
}

fn tell_making(title: &str, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let text = tr_args(cx, "matroska-mux-hss-making", &[("file", title.to_owned())]);
    let toast = toasts.update(cx, |toasts, cx| {
        toasts.push_progress(
            ToastLevel::Info,
            text,
            None,
            Some("hss-stop-making-lines".into()),
            Some(Arc::new(end)),
            cx,
        )
    });
    cx.default_global::<Opening>().toast = Some(toast);
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;
    use std::rc::Rc;

    use gpui::TestAppContext;
    use hikari_export::{ExportFormat, ExportOptions};
    use hikari_motion_data::FrameTimes;
    use hikari_settings::WindowId;
    use hikari_shell::CommandRegistry;
    use hikari_subtitle::DocumentTime;
    use hikari_tools_ui::hss_export::{GeneratorsOf, HssExport};

    use super::super::{load_ass, open_saved_hss};
    use super::*;
    use crate::background_save::tests::Desk;
    use crate::generated_lines::see_video;
    use crate::line_generators::SavedFileGenerators;

    #[gpui::test]
    fn the_lines_are_made_after_the_command_returns_and_not_when_it_is_cancelled(
        cx: &mut TestAppContext,
    ) {
        let desk = cx.update(|cx| {
            let desk = Desk::new("mux-opening", cx);
            let file = desk.folder.join("ep.hss");
            let text = "HikariSub Source 1\n\n[style Default]\nfont: 40 Arial\n\n\
                @aaaaaaaa 0 1\nstyle: Default\n> Abc\n";
            fs::write(&file, text).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            desk
        });
        let made = Rc::new(Cell::new(0));
        let ask = |cx: &mut TestAppContext| {
            let made = Rc::clone(&made);
            let then = move |script: Result<Script, NotCopied>, _: &mut App| {
                let Ok(script) = script else {
                    panic!("it doesn't compile");
                };
                assert!(fs::read_to_string(&script.ass).unwrap().contains(",Abc"));
                made.set(made.get() + 1);
            };
            cx.update(|cx| {
                let active = ActiveDocument::of(None, cx).unwrap();
                active.make_script(then, cx);
            });
        };
        ask(cx);
        assert_eq!(made.get(), 0);
        cx.update(end);
        cx.run_until_parked();
        assert_eq!(made.get(), 0);
        ask(cx);
        ask(cx);
        cx.run_until_parked();
        assert_eq!(made.get(), 1);
        drop(desk);
    }

    const MOVED: &str = "HikariSub Source 1
playres: 1920 1080

[style Default]
font: 40 Arial

@aaaaaaaa 0 1
style: Default
> {\\pos(10,20)}Moved

@bbbbbbbb 0 1
style: Default
> {\\fad(200,0)}Split

[motion mmmmmmmm]
source: aaaaaaaa
fps: 10
size: 1920 1080
frames: 0 3
reference: 1
track:
  100 200 100 100 0
  110 200 100 100 0
  120 200 100 100 0
  130 200 100 100 0

[effect eeeeeeee] frames
source: bbbbbbbb
animations: bake
";

    #[gpui::test]
    fn an_open_file_that_follows_the_video_is_muxed_with_the_lines_of_an_export(
        cx: &mut TestAppContext,
    ) {
        let starts = vec![0, 250, 500, 750, 1000];
        let times = FrameTimes::from_frame_starts(starts).unwrap();
        cx.update(|cx| {
            let desk = Desk::new("mux-frames", cx);
            let file = desk.folder.join("ep.hss");
            fs::write(&file, MOVED).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let id = desk.workspace.read(cx).active_document().unwrap();
            let lines_in = |ass: &SubtitleDocument| -> Vec<(DocumentTime, DocumentTime, String)> {
                let texts = ass.lines().filter(|line| !line.comment);
                let shown = texts.map(|line| {
                    let text = String::from_utf8_lossy(&line.text).into_owned();
                    (line.start.value, line.end.value, text)
                });
                shown.collect()
            };
            let muxed = |script: &Script| {
                let ass = load_ass(&fs::read(&script.ass).unwrap()).document;
                lines_in(&Document::new(ass))
            };

            let Err(NotCopied::Hss(why)) = ActiveDocument::of(None, cx).unwrap().into_script()
            else {
                panic!("no video is open");
            };
            let told = text::not_compiled(&why, "ep.hss", cx);
            assert!(told.contains("Open the file and its video"), "{told}");

            see_video(id, times, cx);
            cx.set_global(GeneratorsOf(LineGenerators::for_export));
            let open = ActiveDocument::of(None, cx).unwrap();
            let export = HssExport::of(id, cx).unwrap();
            let options = ExportOptions::default();
            let output = desk.folder.join("ep.ass");
            let exported = export.compile(&open.open, &output, ExportFormat::Ass, &options);
            let exported = lines_in(&exported.unwrap().0);
            assert!(exported.len() > 4, "{exported:?}");
            let Ok(script) = open.into_script() else {
                panic!("the open file isn't muxed");
            };
            assert_eq!(muxed(&script), exported);

            let saved = SavedFileGenerators::for_app(WindowId(0), Stop::default(), cx);
            let document = open_saved_hss(&fs::read(&file).unwrap(), &file);
            let generators = saved.of(&file, None);
            let Ok(script) = Script::of_hss(&document, String::new(), Some(file), &generators)
            else {
                panic!("the saved file isn't muxed");
            };
            assert_eq!(muxed(&script), exported);
        });
    }
}
