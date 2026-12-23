use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

use futures::channel::oneshot;
use gpui::{App, BorrowAppContext as _, Window};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_fonts::FontAttachment;
use hikari_matroska::mux::recipes::{AddedSubtitle, MuxInputs, MuxPreset, build_plan_from_preset};
use hikari_matroska::mux::{
    MkvToolNixTools, MuxError, MuxPlan, MuxSource, OutputTokens, deterministic_seed,
    expand_output_pattern, find_mkvtoolnix, read_source,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, Need, SettingsHandle, WorkspaceHandle, command_window,
};
use hikari_subtitle::{AttachmentKind, Document, SharedLine, attachment_bytes, attachments};
use serde_json::json;

use crate::video_wiring::live_video;
use crate::window_media::for_window;

mod fonts;
mod text;
mod window;

use window::MuxWindow;

const COMMAND: &str = "GLOBAL_MUX_TO_MKV";
const DEFAULT_OUTPUT: &str = "mux/{video}.mkv";

pub(crate) fn register(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND, |_, window, cx| {
            let script = Script::of_active_document(window.as_deref(), cx)?;
            let video = command_window(window.as_deref(), cx)
                .and_then(|shell| for_window(shell, cx, |cx| live_video(cx)?.path()).flatten());
            MuxWindow::open(script, video, cx);
            Ok(json!({ "opened": true }))
        });
        reg.set_needs(COMMAND, &[Need::Document]);
    });
}

/// The Document as it was when the window opened, unsaved edits included, written as ASS. The
/// fonts attached to it are apart, because an MKV holds each font once for all its tracks.
struct Script {
    folder: PathBuf,
    ass: PathBuf,
    fonts: Vec<FontAttachment>,
    title: String,
    document: Option<PathBuf>,
}

impl Script {
    fn of_active_document(window: Option<&Window>, cx: &mut App) -> Result<Self, CommandError> {
        let refused = |why: &str| CommandError::Execution(why.to_owned());
        let workspace = cx
            .try_global::<WorkspaceHandle>()
            .map(|handle| handle.0.clone())
            .ok_or_else(|| refused("WorkspaceHandle is not installed"))?;
        let shell_window = command_window(window, cx)
            .ok_or_else(|| refused("the command came from no shell window"))?;
        let workspace = workspace.read(cx);
        let id = workspace
            .active_in(shell_window)
            .ok_or_else(|| refused("no active document"))?;
        let session = workspace
            .session(id, cx)
            .ok_or_else(|| refused("the document has no session"))?;
        let subtitles = Document::new(session.parts().clone());
        let document = workspace.destination(id).map(Path::to_path_buf);
        let title = document
            .as_deref()
            .and_then(Path::file_name)
            .map(|name| name.to_string_lossy().into_owned())
            .or_else(|| workspace.title(id).map(str::to_owned))
            .unwrap_or_default();
        Self::write(subtitles, title, document)
            .map_err(|e| CommandError::Execution(format!("could not write the subtitles: {e}")))
    }

    fn write(
        mut subtitles: Document<SharedLine>,
        title: String,
        document: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        let fonts = attached_fonts(&subtitles);
        while subtitles.remove_attachment(0) {}
        let bytes = encode_ass(subtitles.parts(), SaveOptions::default());
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("hikarisub-mux-window-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir(&folder)?;
        let script = Self {
            ass: folder.join("subtitles.ass"),
            folder,
            fonts,
            title,
            document,
        };
        fs::write(&script.ass, bytes)?;
        Ok(script)
    }

    fn stem(&self) -> String {
        stem_of(Path::new(&self.title))
    }

    /// Where a relative output goes: beside the document, or beside the video of an unsaved one.
    fn output_folder(&self, video: &Path) -> PathBuf {
        let beside = self.document.as_deref().unwrap_or(video);
        beside.parent().map(Path::to_path_buf).unwrap_or_default()
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn attached_fonts(subtitles: &Document<SharedLine>) -> Vec<FontAttachment> {
    attachments(subtitles.parts())
        .into_iter()
        .enumerate()
        .filter(|(_, attachment)| attachment.kind == AttachmentKind::Font)
        .map(|(index, attachment)| FontAttachment {
            name: String::from_utf8_lossy(&attachment.name).into_owned(),
            bytes: attachment_bytes(subtitles.parts(), index).into(),
        })
        .collect()
}

fn stem_of(file: &Path) -> String {
    let stem = file.file_stem().unwrap_or_default();
    stem.to_string_lossy().into_owned()
}

/// Runs work that waits for mkvmerge on its own thread, so it takes no thread from the app's pool.
fn on_own_thread<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> oneshot::Receiver<T> {
    let (done, result) = oneshot::channel();
    thread::spawn(move || {
        let _ = done.send(work());
    });
    result
}

fn chosen_folder(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?;
    let folder = settings
        .0
        .read(cx)
        .text(ids::MUX_MKVTOOLNIX_FOLDER, WindowId(0));
    (!folder.is_empty()).then(|| PathBuf::from(folder))
}

fn find_tools(folder: Option<&Path>) -> Result<MkvToolNixTools, MuxError> {
    find_mkvtoolnix(folder, None)
}

/// A read video and the plan that muxes it with the script.
struct Prepared {
    source: MuxSource,
    plan: MuxPlan,
}

fn prepare(tools: &MkvToolNixTools, video: &Path, script: &Script) -> Result<Prepared, MuxError> {
    let source = read_source(tools, video, None)?;
    let tokens = OutputTokens {
        video: stem_of(video),
        hss: script.stem(),
        height: source
            .video_height()
            .map(|height| height.to_string())
            .unwrap_or_default(),
        ..OutputTokens::default()
    };
    let output = script
        .output_folder(video)
        .join(expand_output_pattern(DEFAULT_OUTPUT, &tokens)?);
    let subtitle = AddedSubtitle {
        file: &script.ass,
        name: None,
        language: None,
    };
    let inputs = MuxInputs {
        source_file: video,
        source: &source,
        subtitles: &[subtitle],
        hss_chapters: None,
        tokens: &tokens,
    };
    let mut plan = build_plan_from_preset(&MuxPreset::default(), inputs, output)?;
    plan.deterministic_seed = Some(deterministic_seed(&script.title, &tokens.episode));
    Ok(Prepared { source, plan })
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;

    use super::*;

    #[test]
    fn the_script_is_apart_from_its_fonts_and_goes_away_with_the_window() {
        let load = |text: &[u8]| Document::new(load_ass(text).document);
        let video = Path::new("/videos/ep04.mkv");
        let document = Path::new("/subs/ep04.ass").to_path_buf();
        let text = b"[Script Info]\nTitle: a\n\n[Fonts]\nfontname: a_0.ttf\n!!!!\n";
        let saved = Script::write(load(text), "ep04.ass".into(), Some(document)).unwrap();
        let unsaved = Script::write(load(b""), "Untitled".into(), None).unwrap();
        assert_ne!(saved.ass, unsaved.ass);
        assert_eq!(saved.output_folder(video), Path::new("/subs"));
        assert_eq!(unsaved.output_folder(video), Path::new("/videos"));
        let written = saved.ass.clone();
        let bytes = fs::read(&written).unwrap();
        assert!(!bytes.windows(6).any(|part| part == b"[Fonts"));
        assert_eq!(saved.fonts[0].name, "a_0.ttf");
        assert_eq!(*saved.fonts[0].bytes, [0, 0, 0]);
        drop(saved);
        assert!(!written.exists());
    }
}
