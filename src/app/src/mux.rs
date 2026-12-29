use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;

use futures::channel::oneshot;
use gpui::{AnyWindowHandle, App, BorrowAppContext as _, SharedString, Window};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{SubtitleDocument, document_files::relative_file_path};
use hikari_fonts::FontAttachment;
use hikari_fonts_ui::FontCatalogsHandle;
use hikari_hss_session::open_hss_file;
use hikari_matroska::mux::chapters::write_chapters_xml;
use hikari_matroska::mux::picks::{
    AttachedFile, PicksLeftOut, PicksPlace, apply_picks, named_file,
};
use hikari_matroska::mux::presets::stays_inside;
use hikari_matroska::mux::recipes::{AddedSubtitle, MuxInputs, build_plan_from_preset};
use hikari_matroska::mux::{
    AddedFile, ChapterSourceChoice, MkvToolNixTools, MkvToolNixVersion, MuxError, MuxPlan,
    MuxSource, OutputTokens, VideoHashCache, deterministic_seed, expand_output_pattern,
    find_mkvtoolnix, output_place, read_source, refuse_subtitles_as_output,
};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, FileDialogOutcome, Need, SettingsHandle, WorkspaceHandle,
    command_window, waiting_hss_lua, window_project,
};
use hikari_subtitle::{AttachmentKind, Document, SharedLine, attachment_bytes, attachments};
use hikari_workspace::nearest_project_root;
use serde_json::{Value, json};

use crate::lifecycle::hss_lua_bar::ask_before_compile;
use crate::line_generators::{LineGenerators, MuxedVideo, SavedFileGenerators};
use crate::video_wiring::live_video;
use crate::window_media::for_window;

mod advanced;
mod batch;
mod cli;
mod fonts;
mod hashes;
mod hss;
mod in_place_view;
mod languages;
mod opening;
mod picks;
mod presets;
mod queue;
mod recipe;
mod recipe_view;
mod subset;
mod template;
mod text;
mod tools_row;
mod window;

pub(crate) use in_place_view::after_edits;

use hss::FromHss;
use opening::ActiveDocument;
use picks::FilePicks;
use presets::{AllowedPreset, PresetList};
use window::{MuxWindow, Start};

pub(crate) use cli::{fonts_of, install as install_for_command, run as run_cli};
pub(crate) use languages::language_box;
#[cfg(test)]
pub(crate) use languages::pick_language;
pub(crate) use queue::install as install_queue;

const COMMAND: &str = "GLOBAL_MUX_TO_MKV";
const IMPORT_COMMAND: &str = "GLOBAL_IMPORT_MTXCFG";
const DEFAULT_OUTPUT: &str = "mux/{video}.mkv";
const ASS_FILE: &str = "subtitles.ass";

pub(crate) fn register(cx: &mut App) {
    tools_row::register(cx);
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(COMMAND, |args, window, cx| {
            let exported = args.get("subtitles").and_then(Value::as_str);
            if exported.is_none() && asks_about_lua(args, window.as_deref(), cx) {
                return Ok(json!({ "opened": false }));
            }
            let active = match exported {
                Some(_) => None,
                None => Some(ActiveDocument::of(window.as_deref(), cx)?),
            };
            let shell_window = command_window(window.as_deref(), cx);
            let video = shell_window
                .and_then(|shell| for_window(shell, cx, |cx| live_video(cx)?.path()).flatten());
            let presets = PresetList::for_window(shell_window, cx);
            let picks = shell_window
                .filter(|_| exported.is_none())
                .map_or(Ok(None), |shell| picks_of_active_document(shell, cx));
            let session = shell_window
                .filter(|_| exported.is_none())
                .and_then(|shell| {
                    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
                    workspace.active_session_in(shell).map(|s| s.downgrade())
                });
            let settings = args.get("settings").and_then(Value::as_str);
            let start = Start::File {
                picks: picks.map(|picks| picks.map(Box::new)),
                video,
                settings: settings.map(PathBuf::from),
                session,
            };
            if let Some(active) = active {
                return active.open_window(presets, start, cx);
            }
            let script = Script::of_file(Path::new(exported.unwrap_or_default()))?;
            MuxWindow::open(script, presets, start, cx);
            Ok(json!({ "opened": true }))
        });
        reg.set_needs(COMMAND, &[Need::Document]);
        reg.register_handler(IMPORT_COMMAND, |_, window, cx| {
            if queue::is_window_open(cx) {
                return Ok(json!({ "opened": false }));
            }
            let shell = window.map(|window| window.window_handle());
            let done = move |outcome: FileDialogOutcome, cx: &mut App| {
                let FileDialogOutcome::Selected(files) = outcome else {
                    return;
                };
                let settings = files.first().and_then(|file| file.to_str());
                let args = json!({ "settings": settings });
                open_from(shell, &args, cx);
            };
            recipe_view::choose_settings(Box::new(done), cx);
            Ok(json!({ "opened": true }))
        });
        reg.set_needs(IMPORT_COMMAND, &[Need::Document]);
    });
}

/// Whether the user is asked about the Lua of the active `.hss` first. A yes opens the window.
fn asks_about_lua(args: &Value, window: Option<&Window>, cx: &mut App) -> bool {
    let shell = command_window(window, cx);
    let workspace = cx.try_global::<WorkspaceHandle>();
    let document = workspace
        .zip(shell)
        .and_then(|(workspace, shell)| workspace.0.read(cx).active_in(shell));
    let Some(document) = document.filter(|id| waiting_hss_lua(*id, cx).is_some()) else {
        return false;
    };
    let args = args.clone();
    let window = window.map(|window| window.window_handle());
    let answered = move |may_run: bool, cx: &mut App| {
        if may_run {
            open_from(window, &args, cx);
        }
    };
    ask_before_compile(document, Box::new(answered), cx);
    true
}

fn open_from(shell: Option<AnyWindowHandle>, args: &Value, cx: &mut App) {
    let open = |window: Option<&mut Window>, cx: &mut App| {
        let _ = CommandRegistry::dispatch_global(COMMAND, args, window, cx);
    };
    match shell {
        Some(shell) => {
            let _ = shell.update(cx, |_, window, cx| open(Some(window), cx));
        }
        None => open(None, cx),
    }
}

fn picks_of_active_document(shell: WindowId, cx: &App) -> Result<Option<FilePicks>, String> {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let file = workspace
        .active_in(shell)
        .and_then(|id| Some((workspace.destination(id)?, workspace.session_entity(id)?)));
    let Some((file, session)) = file else {
        return Ok(None);
    };
    let project = window_project(shell, cx);
    FilePicks::of_document(file, &session, project.as_ref(), cx)
}

/// A copy of the Document as it was when the window opened, unsaved edits included, or of an
/// exported file. Its attached fonts are apart: an MKV holds each font once for all its tracks.
struct Script {
    folder: PathBuf,
    ass: PathBuf,
    fonts: Vec<FontAttachment>,
    title: String,
    document: Option<PathBuf>,
    hss: Option<FromHss>,
}

impl Script {
    fn of_hss(
        open: &SubtitleDocument,
        title: String,
        document: Option<PathBuf>,
        generators: &LineGenerators,
    ) -> Result<Self, NotCopied> {
        let unsaved = || std::env::temp_dir().join("untitled.hss");
        let file = document.clone().unwrap_or_else(unsaved);
        let (ass, from_hss) = hss::compile(open, &file, generators).map_err(NotCopied::Hss)?;
        let compiled = Document::new(load_ass(&ass).document);
        let mut script = Self::write(compiled, title, document).map_err(NotCopied::Io)?;
        script.hss = Some(from_hss);
        Ok(script)
    }

    fn of_file(file: &Path) -> Result<Self, CommandError> {
        let bytes = fs::read(file).map_err(not_copied)?;
        let title = file.file_name().unwrap_or_default().to_string_lossy();
        Self::write(
            Document::new(load_ass(&bytes).document),
            title.into_owned(),
            Some(file.to_path_buf()),
        )
        .map_err(not_copied)
    }

    /// Reads a file whose tracks a mux adds to the ones of the video, and the fonts it has.
    fn add(
        &self,
        tools: &MkvToolNixTools,
        file: &Path,
        generators: &LineGenerators,
    ) -> Result<Added, NotAdded> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let folder = self
            .folder
            .join(format!("added-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir(&folder).map_err(not_writable(&folder))?;
        let ending = file.extension().unwrap_or_default().to_ascii_lowercase();
        let is_hss = ending == "hss";
        let mut added = AddedFile {
            file: file.to_path_buf(),
            muxed: file.to_path_buf(),
            source: MuxSource::default(),
            language: None,
        };
        let mut fonts = Vec::new();
        let is_apart_already = file.starts_with(&self.folder);
        if !is_apart_already && (is_hss || ending == "ass" || ending == "ssa") {
            let mut bytes = fs::read(file).map_err(unreadable(file))?;
            if is_hss {
                let (ass, from_hss) = hss::compile(&open_saved_hss(&bytes, file), file, generators)
                    .map_err(NotAdded::Hss)?;
                added.language = Some(from_hss.language).filter(|language| !language.is_empty());
                bytes = ass;
            }
            let (ass, in_script) = apart_from_fonts(Document::new(load_ass(&bytes).document));
            fonts = in_script;
            added.muxed = folder.join(stem_of(file)).with_added_extension("ass");
            fs::write(&added.muxed, ass).map_err(not_writable(&added.muxed))?;
        }
        added.source = read_source(tools, &added.muxed, None)?;
        fonts.extend(fonts::fonts_in(tools, file, &added.source, &folder)?);
        Ok(Added { file: added, fonts })
    }

    fn write(
        subtitles: Document<SharedLine>,
        title: String,
        document: Option<PathBuf>,
    ) -> std::io::Result<Self> {
        let (bytes, fonts) = apart_from_fonts(subtitles);
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let number = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("hikarisub-mux-window-{}-{number}", std::process::id());
        let folder = std::env::temp_dir().join(name);
        fs::create_dir(&folder)?;
        let script = Self {
            ass: folder.join(ASS_FILE),
            folder,
            fonts,
            title,
            document,
            hss: None,
        };
        fs::write(&script.ass, bytes)?;
        Ok(script)
    }

    /// Writes the script's own chapters for this MKVToolNix. `None` when it has none.
    fn write_chapters(&self, version: MkvToolNixVersion) -> Result<Option<PathBuf>, MuxError> {
        let Some(hss) = self.hss.as_ref().filter(|hss| !hss.chapters.is_empty()) else {
            return Ok(None);
        };
        let xml = write_chapters_xml(&hss.chapters, version)?;
        let file = self.folder.join("chapters.xml");
        fs::write(&file, xml).map_err(not_writable(&file))?;
        Ok(Some(file))
    }

    fn stem(&self) -> String {
        stem_of(Path::new(&self.title))
    }

    fn seed_key(&self) -> String {
        let from_header = self.hss.as_ref().and_then(|hss| hss.seed.clone());
        let from_project = || {
            let file = self.document.as_deref()?;
            relative_file_path(&nearest_project_root(file)?, file)
        };
        from_header
            .or_else(from_project)
            .unwrap_or_else(|| self.title.clone())
    }

    fn refuse_wrong_plan(&self, plan: &MuxPlan, video: Option<&Video>) -> Result<(), MuxError> {
        self.refuse_chapter_without_end(plan)?;
        self.refuse_own_files(plan, video)
    }

    fn refuse_chapter_without_end(&self, plan: &MuxPlan) -> Result<(), MuxError> {
        let takes_own = plan.chapters_choice == ChapterSourceChoice::Hss;
        let hss = self.hss.as_ref().filter(|_| takes_own);
        let chapter = hss.and_then(|hss| hss.chapters.without_needed_end());
        chapter.map_or(Ok(()), |chapter| {
            Err(MuxError::ChapterWithoutEnd {
                start_ns: chapter.start_ns,
            })
        })
    }

    /// Refuses an output that is one of the files the user made this from. mkvmerge only sees
    /// copies of them.
    fn refuse_own_files(&self, plan: &MuxPlan, video: Option<&Video>) -> Result<(), MuxError> {
        plan.refuse_linked_parts()?;
        let mut places = plan.existing_outputs();
        places.push(plan.first_output());
        for output in &mut places {
            refuse_subtitles_as_output(output)?;
            *output = output_place(output);
        }
        let hss = self.hss.iter().flat_map(|hss| &hss.includes);
        let video = video.into_iter().flat_map(|video| {
            let added = video.added.iter().map(|added| &added.file);
            added.chain([&video.file])
        });
        let mut own = self.document.iter().chain(hss).chain(video);
        if own.any(|file| places.contains(&output_place(file))) {
            return Err(MuxError::OutputReplacesInput);
        }
        Ok(())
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

struct Added {
    file: AddedFile,
    fonts: Vec<FontAttachment>,
}

enum NotCopied {
    Io(std::io::Error),
    Hss(hss::NotCompiled),
}

fn not_copied(error: std::io::Error) -> CommandError {
    CommandError::Execution(format!("could not copy the subtitles: {error}"))
}

/// Why another file's tracks can't be added.
enum NotAdded {
    Mux(MuxError),
    Hss(hss::NotCompiled),
}

impl From<MuxError> for NotAdded {
    fn from(why: MuxError) -> Self {
        Self::Mux(why)
    }
}

fn unreadable(file: &Path) -> impl Fn(std::io::Error) -> MuxError + '_ {
    move |error| MuxError::Unreadable {
        file: file.to_path_buf(),
        reason: error.to_string(),
    }
}

fn not_writable(file: &Path) -> impl Fn(std::io::Error) -> MuxError + '_ {
    move |error| MuxError::NotWritable {
        file: file.to_path_buf(),
        reason: error.to_string(),
    }
}

pub(crate) fn open_saved_hss(bytes: &[u8], file: &Path) -> SubtitleDocument {
    let root = nearest_project_root(file);
    SubtitleDocument::new(open_hss_file(bytes, file, root.as_deref()).document)
}

fn apart_from_fonts(mut subtitles: Document<SharedLine>) -> (Vec<u8>, Vec<FontAttachment>) {
    let fonts = attached_fonts(&subtitles);
    while subtitles.remove_attachment(0) {}
    let ass = encode_ass(subtitles.parts(), SaveOptions::default());
    (ass, fonts)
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

static MUXES: AtomicUsize = AtomicUsize::new(0);

/// A mux that runs for as long as this value lives.
struct CountedMux;

impl CountedMux {
    fn new() -> Self {
        MUXES.fetch_add(1, Ordering::Relaxed);
        Self
    }
}

impl Drop for CountedMux {
    fn drop(&mut self) {
        MUXES.fetch_sub(1, Ordering::Relaxed);
    }
}

pub(crate) fn is_muxing() -> bool {
    MUXES.load(Ordering::Relaxed) > 0
}

/// The fonts in the folders of `window`'s Project and in the one that Settings names.
pub(crate) fn fonts_in_folders(window: WindowId, cx: &App) -> Vec<FontAttachment> {
    cx.try_global::<FontCatalogsHandle>()
        .map(|catalogs| catalogs.0.read(cx).font_leases(window, None, cx))
        .unwrap_or_default()
}

pub(crate) fn error_text(error: &MuxError, cx: &App) -> SharedString {
    text::error(error, cx)
}

pub(crate) fn chosen_folder(cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?;
    let folder = settings
        .0
        .read(cx)
        .text(ids::MUX_MKVTOOLNIX_FOLDER, WindowId(0));
    (!folder.is_empty()).then(|| PathBuf::from(folder))
}

/// The MKVToolNix that the Windows package has beside the program.
fn bundled_folder() -> Option<PathBuf> {
    let program = env::current_exe().ok().filter(|_| cfg!(windows))?;
    Some(program.parent()?.join("mkvtoolnix"))
}

pub(crate) fn find_tools(folder: Option<&Path>) -> Result<MkvToolNixTools, MuxError> {
    find_mkvtoolnix(folder, bundled_folder().as_deref())
}

/// A read video and what the name parts of its output and title stand for.
struct Video {
    file: PathBuf,
    source: MuxSource,
    tokens: OutputTokens,
    hss_chapters: Option<PathBuf>,
    /// The other files whose tracks can be muxed, and the fonts that come with each muxed one.
    added: Vec<AddedFile>,
    added_fonts: Vec<(PathBuf, Vec<FontAttachment>)>,
    not_added: Vec<(PathBuf, NotAdded)>,
    attached: Vec<AttachedFile>,
}

#[derive(Default)]
struct OtherFiles {
    tracks: Vec<PathBuf>,
    attached: Vec<PathBuf>,
}

fn attached_file(file: PathBuf) -> Result<AttachedFile, MuxError> {
    Ok(AttachedFile {
        sha256: VideoHashCache::default().hash_file(&file, None)?,
        file,
    })
}

impl Video {
    fn push(&mut self, added: Added) {
        let Added { file, fonts } = added;
        self.added_fonts.push((file.muxed.clone(), fonts));
        self.added.push(file);
    }

    /// The fonts that come with the subtitles.
    fn fonts_with(&self, script: &Script) -> Vec<FontAttachment> {
        script
            .fonts
            .iter()
            .chain(self.added_fonts.iter().flat_map(|(_, fonts)| fonts))
            .cloned()
            .collect()
    }
}

/// Reads the video and those of the `other` files that can be read.
fn read_video(
    tools: &MkvToolNixTools,
    file: PathBuf,
    other: OtherFiles,
    script: &Script,
    lines: &SavedFileGenerators,
) -> Result<Video, MuxError> {
    let source = read_source(tools, &file, None)?;
    video_of(tools, file, source, other, script, lines)
}

/// The video whose `source` was read already, with the `other` files that can be read.
fn video_of(
    tools: &MkvToolNixTools,
    file: PathBuf,
    source: MuxSource,
    other: OtherFiles,
    script: &Script,
    lines: &SavedFileGenerators,
) -> Result<Video, MuxError> {
    let video_size = source.video_size();
    let hss = script.hss.as_ref();
    let tokens = OutputTokens {
        video: stem_of(&file),
        hss: script.stem(),
        episode: hss.map(|hss| hss.episode.clone()).unwrap_or_default(),
        title: hss.map(|hss| hss.title.clone()).unwrap_or_default(),
        lang: hss.map(|hss| hss.language.clone()).unwrap_or_default(),
        height: source
            .video_height()
            .map(|height| height.to_string())
            .unwrap_or_default(),
        crc32: None,
    };
    let attached = other.attached.into_iter().map(attached_file);
    let mut video = Video {
        file,
        source,
        tokens,
        added: Vec::new(),
        added_fonts: Vec::new(),
        not_added: Vec::new(),
        attached: attached.filter_map(Result::ok).collect(),
        hss_chapters: script.write_chapters(tools.version)?,
    };
    let muxed = video.file.clone();
    let muxed = MuxedVideo {
        file: &muxed,
        size: video_size,
    };
    for file in other.tracks {
        match script.add(tools, &file, &lines.of(&file, Some(muxed))) {
            Ok(added) => video.push(added),
            Err(why) => video.not_added.push((file, why)),
        }
    }
    Ok(video)
}

/// What an untrusted Project's preset asked for and didn't get.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct LeftOut {
    options: bool,
    output: bool,
}

#[derive(Debug, Default)]
struct Planned {
    plan: MuxPlan,
    /// The plan without the file's own choices.
    without_own: MuxPlan,
    as_kept: MuxPlan,
    preset_left_out: LeftOut,
    picks_left_out: PicksLeftOut,
}

fn plan_for_file(
    allowed: AllowedPreset,
    picks: Option<&FilePicks>,
    video: &Video,
    script: &Script,
) -> Result<Planned, MuxError> {
    let (mut plan, preset_left_out) = plan_with(allowed, video, script)?;
    for added in &video.added {
        plan.tracks.extend(added.tracks());
        plan.source_attachments.extend(added.attachments());
    }
    let Some(picks) = picks else {
        let plan = tidied(plan);
        return Ok(Planned {
            without_own: plan.clone(),
            as_kept: plan.clone(),
            plan,
            preset_left_out,
            ..Planned::default()
        });
    };
    let place = picks.place(video, script);
    let series = apply_picks(&picks.series, place, &mut plan)?;
    let without_own = tidied(plan.clone());
    let own = apply_picks(&picks.own, place, &mut plan)?;
    let as_kept = tidied(plan.clone());
    let place = PicksPlace {
        confined_to: None,
        ..place
    };
    let imported = apply_picks(&picks.imported, place, &mut plan)?;
    let picks_left_out = imported.and(own).and(series);
    Ok(Planned {
        plan: tidied(plan),
        without_own,
        as_kept,
        preset_left_out,
        picks_left_out,
    })
}

/// `plan` as the window's fields give it back.
fn tidied(mut plan: MuxPlan) -> MuxPlan {
    let trim = |text: String| text.trim().to_owned();
    let filled = |text: &String| !text.is_empty();
    for track in &mut plan.tracks {
        track.name = track.name.take().map(trim);
        track.language = track.language.take().map(trim).filter(filled);
    }
    plan.title = plan.title.take().map(trim).filter(filled);
    if let Some(output) = plan.output_path.to_str() {
        plan.output_path = PathBuf::from(output.trim());
    }
    if !plan.output_path.as_os_str().is_empty() && plan.output_path.extension().is_none() {
        plan.output_path.set_extension("mkv");
    }
    plan
}

fn plan_with(
    allowed: AllowedPreset,
    video: &Video,
    script: &Script,
) -> Result<(MuxPlan, LeftOut), MuxError> {
    let AllowedPreset {
        mut preset,
        confined_to,
    } = allowed;
    let folder = script.output_folder(&video.file);
    let place = |pattern: &str| {
        let name = expand_output_pattern(pattern, &video.tokens)?;
        Ok::<_, MuxError>(named_file(&folder, &name))
    };
    let mut left_out = LeftOut::default();
    let mut output = place(preset.output.as_deref().unwrap_or(DEFAULT_OUTPUT))?;
    if let Some(project) = confined_to {
        left_out.options = !std::mem::take(&mut preset.options).is_empty();
        if preset.output.is_some() && !stays_inside(&output, &project) {
            left_out.output = true;
            output = place(DEFAULT_OUTPUT)?;
        }
    }
    let hss = script.hss.as_ref();
    let language = hss.map(|hss| hss.language.as_str());
    let subtitle = AddedSubtitle {
        file: &script.ass,
        name: None,
        language: language.filter(|language| !language.is_empty()),
    };
    let inputs = MuxInputs {
        source_file: &video.file,
        source: &video.source,
        subtitles: &[subtitle],
        hss_chapters: video.hss_chapters.as_deref(),
        tokens: &video.tokens,
    };
    let mut plan = build_plan_from_preset(&preset, inputs, output)?;
    let seed = deterministic_seed(&script.seed_key(), &video.tokens.episode);
    plan.deterministic_seed = Some(seed);
    Ok((plan, left_out))
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::DocumentSession;
    use hikari_hss_compile::ProblemKind;
    use hikari_matroska::mux::MuxTrackPlan;
    use hikari_matroska::mux::chapters::{ChapterAtom, parse_chapters_xml};
    use hikari_matroska::mux::identify::parse_mkvmerge_identify_json;
    use hikari_matroska::mux::presets::NamePatterns;
    use hikari_matroska::mux::recipes::MuxPreset;
    use hikari_shell::{DocumentSessionEntity, OpenProject};

    use super::picks::{Choices, PickedVideo};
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

        let exported = unsaved.folder.join("exported.ass");
        fs::write(&exported, [b"\xef\xbb\xbf", &text[..]].concat()).unwrap();
        let of_file = Script::of_file(&exported).unwrap();
        assert_eq!(of_file.title, "exported.ass");
        assert_eq!(of_file.output_folder(video), unsaved.folder);
        assert_eq!(of_file.fonts[0].name, "a_0.ttf");
        drop(of_file);
        assert!(exported.exists());
    }

    #[test]
    fn an_ass_seeds_the_mux_with_its_path_from_the_project_root() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-seed-{}", std::process::id()));
        fs::create_dir_all(folder.join(".hikari")).unwrap();
        let seed_key = |document: Option<PathBuf>| {
            let script = Document::new(load_ass(b"").document);
            let script = Script::write(script, "01.ass".into(), document).unwrap();
            script.seed_key()
        };
        assert_eq!(seed_key(Some(folder.join("s1/01.ass"))), "s1/01.ass");
        assert_eq!(seed_key(Some(folder.join("s2/01.ass"))), "s2/01.ass");
        assert_eq!(seed_key(None), "01.ass");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_hss_is_muxed_compiled_and_with_its_own_chapters() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-hss-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let included = "HikariSub Source 1\n\n[style Sign]\nfont: 50 Arial\n\n\
            @bbbbbbbb 1 2\nstyle: Sign\n> Shared\n\n[chapter cccccccc] 1\nname: Theirs\n";
        fs::write(folder.join("signs.hss"), included).unwrap();
        let file = folder.join("ep04.hss");
        let source = "HikariSub Source 1\nseed: q4m7d2xa\ntitle: Show\nepisode: 4\nlanguage: pl\n\
            include: signs.hss 0:10.000\n\n[style Default]\nfont: 72 Arial\n\n\
            @aaaaaaaa 1 2\nstyle: Default\n> Own\n\n\
            [edition eeeeeeee]\nname: Main\n\n[edition ffffffff]\nname: Empty\n\n\
            [chapter dddddddd] 3:00\nname: Part A\n\n[chapter gggggggg] 1:30\nname: Opening\n\
            name.ja: オープニング\n\n[chapter hhhhhhhh] 1:40\nname: Verse\nparent: gggggggg\n";
        let open = open_hss_file(source.as_bytes(), &file, Some(&folder)).document;
        let script = Script::of_hss(
            &Document::new(open),
            "ep04.hss".into(),
            Some(file.clone()),
            &LineGenerators::default(),
        );
        let script = script.ok().unwrap();
        let ass = String::from_utf8(fs::read(&script.ass).unwrap()).unwrap();
        assert!(ass.contains("0:00:01.00,0:00:02.00,Default") && ass.contains(",Own"));
        assert!(ass.contains("0:00:11.00,0:00:12.00,Sign") && ass.contains(",Shared"));

        let hss = script.hss.as_ref().unwrap();
        assert_eq!((hss.language.as_str(), hss.episode.as_str()), ("pl", "4"));
        assert_eq!(hss.seed.as_deref(), Some("q4m7d2xa"));
        assert!(hss.included_chapters_left_out);
        assert_eq!(hss::chapter_count(&hss.chapters), 3);

        let written = script
            .write_chapters(MkvToolNixVersion::new(104, 0))
            .unwrap()
            .unwrap();
        let written = parse_chapters_xml(&fs::read(written).unwrap()).unwrap();
        assert_eq!(written.editions.len(), 1);
        let [opening, part_a] = &written.editions[0].atoms[..] else {
            panic!("{written:?}");
        };
        let names = |chapter: &ChapterAtom| {
            let names = chapter.displays.iter();
            names
                .map(|name| format!("{} {}", name.language_bcp47, name.title))
                .collect::<Vec<_>>()
        };
        assert_eq!(names(opening), ["pl Opening", "ja オープニング"]);
        assert_eq!(names(&opening.children[0]), ["pl Verse"]);
        assert_eq!(
            (names(part_a), part_a.start_ns),
            (vec!["pl Part A".into()], 180_000_000_000)
        );

        let mut plan = MuxPlan {
            output_path: folder.join("out.mkv"),
            chapters_choice: ChapterSourceChoice::Hss,
            ..MuxPlan::default()
        };
        assert_eq!(script.refuse_wrong_plan(&plan, None), Ok(()));
        let ordered = source.replace("name: Main", "ordered");
        let open = open_hss_file(ordered.as_bytes(), &file, Some(&folder)).document;
        let endless = Script::of_hss(
            &Document::new(open),
            "ep04.hss".into(),
            Some(file.clone()),
            &LineGenerators::default(),
        );
        let endless = endless.ok().unwrap();
        let start_ns = 180_000_000_000;
        assert_eq!(
            endless.refuse_wrong_plan(&plan, None),
            Err(MuxError::ChapterWithoutEnd { start_ns })
        );
        plan.chapters_choice = ChapterSourceChoice::None;
        assert_eq!(endless.refuse_wrong_plan(&plan, None), Ok(()));

        let mistaken = source.replace("language: pl", "playres: 640x360");
        assert_ne!(mistaken, source);
        let open = open_hss_file(mistaken.as_bytes(), &file, Some(&folder)).document;
        let refused = Script::of_hss(
            &Document::new(open),
            "ep04.hss".into(),
            Some(file.clone()),
            &LineGenerators::default(),
        );
        let problem_of = |refused: Result<Script, NotCopied>| match refused {
            Err(NotCopied::Hss(hss::NotCompiled::Refused(problem))) => (problem.line, problem.kind),
            _ => panic!("it isn't refused for a problem"),
        };
        assert!(matches!(problem_of(refused), (5, ProblemKind::Source(_))));

        fs::remove_file(folder.join("signs.hss")).unwrap();
        let open = open_hss_file(source.as_bytes(), &file, Some(&folder)).document;
        let refused = Script::of_hss(
            &Document::new(open),
            "ep04.hss".into(),
            Some(file.clone()),
            &LineGenerators::default(),
        );
        assert!(matches!(problem_of(refused), (6, ProblemKind::File(_))));
        fs::remove_dir_all(folder).unwrap();
    }

    #[gpui::test]
    fn the_choices_for_a_file_are_kept_in_it_or_in_its_project(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-mux-picks-{}", std::process::id()));
        fs::create_dir_all(folder.join(".hikari")).unwrap();
        let source = br#"{"container": {"type": "Matroska", "properties": {}}, "tracks": [
            {"id": 0, "type": "video", "codec": "AVC", "properties": {}},
            {"id": 1, "type": "audio", "codec": "AAC", "properties": {"language_ietf": "ja"}},
            {"id": 2, "type": "audio", "codec": "AAC",
             "properties": {"language_ietf": "en", "track_name": "Commentary "}}]}"#;
        let video = Video {
            file: folder.join("raws/ep04.mkv"),
            source: parse_mkvmerge_identify_json(source).unwrap(),
            tokens: OutputTokens {
                video: "ep04".into(),
                ..OutputTokens::default()
            },
            hss_chapters: None,
            added: Vec::new(),
            added_fonts: Vec::new(),
            not_added: Vec::new(),
            attached: Vec::new(),
        };
        let project = OpenProject {
            root: folder.clone(),
            name: "show".into(),
            trusted: true,
        };
        let hss = b"HikariSub Source 1\n\n[style Default]\nfont: 72 Arial\n\n\
            @aaaaaaaa 1 2\nstyle: Default\n> Own\n\n\
            [mux-track source audio ja]\nname: Japanese\n";
        let ass = b"[Script Info]\n[Events]\n";
        let project_file = folder.join(".hikari/project.toml");
        let kept_text = "version = 1\n# Ours\n[mux.files.\"./ep04.ass\"]\nlater-key = \"4\"\n\
            output = \"mux/{video}\"\n\
            track = [{ key = \"source audio ja\", name = \"Japanese\", later-field = 7 }]\n";
        fs::write(&project_file, kept_text).unwrap();
        for (name, bytes) in [("ep04.hss", &hss[..]), ("ep04.ass", &ass[..])] {
            let file = folder.join(name);
            let document = if name == "ep04.hss" {
                open_hss_file(bytes, &file, Some(&folder)).document
            } else {
                load_ass(bytes).document
            };
            let document = SubtitleDocument::new(document);
            let session =
                cx.new(|_| DocumentSessionEntity::new(DocumentSession::new(document, false)));
            let script = Document::new(load_ass(ass).document);
            let script = Script::write(script, name.into(), Some(file.clone())).unwrap();
            let read = |cx: &App| {
                let picks = FilePicks::of_document(&file, &session, Some(&project), cx);
                picks.unwrap().unwrap()
            };
            let planned = |picks: &FilePicks| {
                plan_for_file(AllowedPreset::default(), Some(picks), &video, &script).unwrap()
            };

            let mut picks = cx.update(|cx| read(cx));
            let chosen_before = picks.own.clone();
            let first = planned(&picks);
            let names = NamePatterns::default();
            let choices = |plan, is_new_video| Choices {
                plan,
                without_own: &first.without_own,
                as_kept: &first.plan,
                video: &video,
                is_new_video,
                script: &script,
                names: &names,
                fonts: &[],
            };
            let mut same = first.plan.clone();
            for track in &mut same.tracks {
                track.name = Some(track.name.as_deref().unwrap_or_default().trim().to_owned());
            }
            let same = tidied(same);
            let kept = cx.update(|cx| picks.remember(choices(&same, false), "Mux choices", cx));
            assert!(kept.is_ok() && picks.own == chosen_before, "{name}");
            assert_eq!(fs::read_to_string(&project_file).unwrap(), kept_text);

            let mut plan = first.plan.clone();
            plan.title = Some("Four".into());
            let english = |track: &&mut MuxTrackPlan| track.source_track_id == 2;
            plan.tracks.iter_mut().find(english).unwrap().keep = false;
            let kept = cx.update(|cx| picks.remember(choices(&plan, true), "Mux choices", cx));
            assert!(kept.is_ok(), "{name}");
            let again = cx.update(|cx| read(cx));
            assert_eq!(again.own.source.as_deref(), Some("raws/ep04.mkv"));
            assert_eq!(planned(&again).plan, plan, "{name}");
            if name == "ep04.hss" {
                cx.update(|cx| session.update(cx, |session, cx| assert!(session.undo(cx))));
                assert_eq!(cx.update(|cx| read(cx)).own, chosen_before);
            }
        }
        let text = fs::read_to_string(&project_file).unwrap();
        assert!(
            text.contains("# Ours\n[mux.files.\"./ep04.ass\"]\n"),
            "{text}"
        );
        let table: toml::Table = text.parse().unwrap();
        let kept = &table["mux"]["files"]["./ep04.ass"];
        assert_eq!(kept["later-key"].as_str(), Some("4"));
        let tracks = kept["track"].as_array().unwrap();
        let later: Vec<_> = tracks
            .iter()
            .filter_map(|track| track.get("later-field"))
            .collect();
        assert_eq!(later, [&toml::Value::Integer(7)]);
        let saved = FilePicks::of_saved_file(&folder.join("ep04.ass"), &project).unwrap();
        assert_eq!(saved.own.source.as_deref(), Some("raws/ep04.mkv"));
        fs::remove_dir_all(folder).unwrap();
    }

    #[gpui::test]
    fn choices_that_are_not_trusted_name_no_video_outside_their_folder(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-mux-video-{}", std::process::id()));
        for name in ["show/subs", "show/raws", "other"] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
        let (raw, away) = (folder.join("show/raws/a.mkv"), folder.join("other/a.mkv"));
        fs::write(&raw, "").unwrap();
        fs::write(&away, "").unwrap();
        let project = |root: &str, trusted| OpenProject {
            root: folder.join(root),
            name: "show".into(),
            trusted,
        };
        let mut picked = |source: &str, project: Option<OpenProject>| {
            let file = folder.join("show/subs/ep04.hss");
            let text = format!("HikariSub Source 1\n\n[mux]\nsource: {source}\n");
            let document = open_hss_file(text.as_bytes(), &file, None).document;
            let document = SubtitleDocument::new(document);
            let session =
                cx.new(|_| DocumentSessionEntity::new(DocumentSession::new(document, false)));
            let picks = cx.update(|cx| {
                FilePicks::of_document(&file, &session, project.as_ref(), cx)
                    .unwrap()
                    .unwrap()
            });
            picks.video().unwrap()
        };
        let sources = ["../raws/a.mkv", "../../other/a.mkv", "//host/share/a.mkv"];
        let untrusted = [
            None,
            Some(project("other", true)),
            Some(project("show", false)),
        ];
        for (project, sees_raws) in untrusted.into_iter().zip([false, false, true]) {
            let seen = sources.map(|source| picked(source, project.clone()));
            let raws = if sees_raws {
                PickedVideo::Here(folder.join("show/subs/../raws/a.mkv"))
            } else {
                PickedVideo::Outside
            };
            assert_eq!(seen, [raws, PickedVideo::Outside, PickedVideo::Outside]);
        }
        let trusted = picked(sources[1], Some(project("show", true)));
        assert_eq!(
            trusted,
            PickedVideo::Here(folder.join("show/subs/../../other/a.mkv"))
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn an_untrusted_project_gets_no_options_and_no_output_elsewhere() {
        let folder = std::env::temp_dir().join(format!("hikari-mux-trust-{}", std::process::id()));
        fs::create_dir_all(folder.join("subs")).unwrap();
        let source = br#"{"container": {"type": "Matroska", "properties": {}},
            "tracks": [{"id": 0, "type": "video", "codec": "AVC", "properties": {}}]}"#;
        let video = Video {
            file: folder.join("ep04.mkv"),
            source: parse_mkvmerge_identify_json(source).unwrap(),
            tokens: OutputTokens {
                video: "ep04".into(),
                ..OutputTokens::default()
            },
            hss_chapters: None,
            added: Vec::new(),
            added_fonts: Vec::new(),
            not_added: Vec::new(),
            attached: Vec::new(),
        };
        let document = Some(folder.join("subs/ep04.ass"));
        let script = Document::new(load_ass(b"").document);
        let script = Script::write(script, "ep04.ass".into(), document).unwrap();
        let plan = |output: &str, confined_to: Option<&PathBuf>| {
            let preset = MuxPreset {
                output: Some(output.into()),
                options: "--attach-file /etc/passwd".into(),
                ..MuxPreset::default()
            };
            let confined_to = confined_to.cloned();
            let allowed = AllowedPreset {
                preset,
                confined_to,
            };
            plan_with(allowed, &video, &script).unwrap()
        };
        let away = "../../{video}.mkv";
        let (free, left_out) = plan(away, None);
        assert_eq!(free.output_path, folder.join("subs").join("../../ep04.mkv"));
        assert_eq!(free.additional_options.len(), 2);
        assert_eq!(left_out, LeftOut::default());
        let (kept, left_out) = plan(away, Some(&folder));
        assert_eq!(kept.output_path, folder.join("subs/mux/ep04.mkv"));
        assert!(kept.additional_options.is_empty());
        assert!(left_out.options && left_out.output);
        let (inside, left_out) = plan("../{video}.mkv", Some(&folder));
        assert_eq!(inside.output_path, folder.join("subs").join("../ep04.mkv"));
        assert!(!left_out.output);
        fs::remove_dir_all(folder).unwrap();
    }
}
