//! Opens, saves and recovers `.hss` files.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use gpui::{App, Entity, Global, SharedString};
use hikari_ass::{Loaded, load_subtitle};
use hikari_document::{DocumentId, RecoveryContent, SessionEvent, SubtitleDocument, atomic_write};
use hikari_hss::{IdError, IncludeError, IncludeResolver};
use hikari_hss_session::{
    FsIncludeResolver, HSS_EXTENSION, HssBinding, HssSave, HssSaveRefusal, IncludeSource,
    LocalPath, LockReason, MovedPaths, NameOnDisk, UnsupportedEdit, is_new_hss, new_hss, open_hss,
    open_hss_file,
};
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, LogNoticeRequest, LogSeverity, WorkspaceHandle,
    post_notice,
};
use hikari_subtitle::{LineId, SavePlace, SubtitleFormat};
use hikari_workspace::nearest_project_root;

use super::dialog_window::{tr, tr_args, tr_count};
use crate::document_commands::window_of;

const LISTED_IN_LOG: usize = 20;
const LISTED_IN_NOTICE: usize = 3;

pub(crate) fn is_hss_extension(extension: &str) -> bool {
    extension.eq_ignore_ascii_case(HSS_EXTENSION)
}

pub(crate) fn load_hss(bytes: &[u8], path: &Path) -> Loaded {
    open_hss_file(bytes, path, nearest_project_root(path).as_deref())
}

/// An autosave's own files, then the ones beside the document it copied.
struct RecoveredFiles<'a> {
    files: &'a [(String, Vec<u8>)],
    beside: Option<FsIncludeResolver>,
}

impl IncludeResolver for RecoveredFiles<'_> {
    fn load(&self, path: &str) -> Result<Vec<u8>, IncludeError> {
        if let Some((_, bytes)) = self.files.iter().find(|(name, _)| name == path) {
            return Ok(bytes.clone());
        }
        match &self.beside {
            Some(beside) => beside.load(path),
            None => Err(IncludeError::NotFound(path.to_owned())),
        }
    }
}

pub(super) fn load_recovered(content: &RecoveryContent) -> Option<Loaded> {
    if !is_hss_extension(&content.extension) {
        return load_subtitle(&content.bytes, &content.extension);
    }
    let original = Path::new(&content.original_path);
    let root = original.file_name().map(|name| name.to_string_lossy());
    let beside = root
        .is_some()
        .then(|| FsIncludeResolver::new(original, nearest_project_root(original).as_deref()));
    let resolver = RecoveredFiles {
        files: &content.files,
        beside,
    };
    let source = IncludeSource {
        root_path: root.as_deref().unwrap_or(&content.title),
        resolver: &resolver,
        unsaved: true,
        folder: root.is_some().then(|| original.parent()).flatten(),
    };
    Some(open_hss(&content.bytes, Some(source)))
}

/// Makes a document without a file the `.hss` or the `.ass` that `destination` names.
pub(crate) fn settle_new_format(
    id: DocumentId,
    destination: &Path,
    cx: &mut App,
) -> Result<(), IdError> {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx)) else {
        return Ok(());
    };
    let (None, Some(session)) = (workspace.destination(id), workspace.session_entity(id)) else {
        return Ok(());
    };
    let wanted = destination.extension().and_then(|e| e.to_str());
    let native = match (wanted.is_some_and(is_hss_extension), new_format(id, cx)) {
        (true, Some(NewFormat::Ass)) => new_hss()?,
        (false, Some(NewFormat::Hss)) => None,
        _ => return Ok(()),
    };
    session.update(cx, |session, cx| session.set_native(native.as_ref(), cx));
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NewFormat {
    Hss,
    Ass,
}

/// What a document without a file saves as unless the user names the other one, or `None` when it has no choice.
pub(crate) fn new_format(id: DocumentId, cx: &App) -> Option<NewFormat> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    if workspace.destination(id).is_some() {
        return None;
    }
    let session = workspace.session_entity(id)?.read(cx);
    if is_new_hss(session.document()) {
        return Some(NewFormat::Hss);
    }
    let parts = session.parts();
    (parts.format == SubtitleFormat::Ass && parts.native.is_none()).then_some(NewFormat::Ass)
}

/// Why a `.hss` save wrote nothing.
#[derive(Debug)]
pub(crate) enum NotSaved {
    OtherFormat,
    Refused(HssSaveRefusal),
    /// A font or graphic beside the file.
    File(PathBuf),
}

/// The bytes a save of `document` to `place` writes there, or `None` when it isn't a `.hss` document. Its new fonts
/// and graphics are written beside it first, so the file never names one that isn't there.
pub(crate) fn encode_for_save(
    document: &SubtitleDocument,
    place: SavePlace<'_>,
) -> Option<Result<HssSave, NotSaved>> {
    let binding = HssBinding::of(document)?;
    Some(encode_and_write_files(binding, document, place))
}

fn encode_and_write_files(
    binding: &HssBinding,
    document: &SubtitleDocument,
    place: SavePlace<'_>,
) -> Result<HssSave, NotSaved> {
    let target = place.file;
    let extension = target.extension().and_then(|e| e.to_str());
    if !extension.is_some_and(is_hss_extension) {
        return Err(NotSaved::OtherFormat);
    }
    let folder = target.parent().unwrap_or(Path::new(""));
    let on_disk = |path: &str, bytes: &[u8]| NameOnDisk::find(&folder.join(path), bytes);
    let save = binding
        .encode_at(document, place, &on_disk)
        .map_err(NotSaved::Refused)?;
    for file in &save.added_files {
        let path = folder.join(&file.path);
        let written = match NameOnDisk::find(&path, &file.bytes) {
            NameOnDisk::SameBytes => true,
            NameOnDisk::Free => atomic_write(&path, &file.bytes, None).is_ok(),
            NameOnDisk::Taken => false,
        };
        if !written {
            return Err(NotSaved::File(path));
        }
    }
    Ok(save)
}

fn problem_text(
    problem: &UnsupportedEdit,
    row: &dyn Fn(LineId) -> String,
    cx: &App,
) -> SharedString {
    let line = |key: &str, id: &LineId| tr_args(cx, key, &[("line", row(*id))]);
    let name = |key: &str, name: &str| tr_args(cx, key, &[("name", name.to_owned())]);
    match problem {
        UnsupportedEdit::LockedLineEdited { line: id, lock }
        | UnsupportedEdit::LockedLineRemoved { line: id, lock } => match lock {
            LockReason::Included => line("hss-lost-included-line", id),
            LockReason::Karaoke | LockReason::KaraokePart | LockReason::Generated => {
                line("hss-lost-karaoke-line", id)
            }
        },
        UnsupportedEdit::GroupMarkers { line: id } => line("hss-lost-group", id),
        UnsupportedEdit::LineNotKept { line: id } => line("hss-lost-line", id),
        UnsupportedEdit::IncludedLinesMoved => tr(cx, "hss-lost-included-order"),
        UnsupportedEdit::IncludedStyleRemoved { name: n } => name("hss-lost-included-style", n),
        UnsupportedEdit::StyleNotKept { name: n } => name("hss-lost-style", n),
        UnsupportedEdit::StyleNamedTwice { name: n } => name("hss-lost-twin-style", n),
        UnsupportedEdit::StyleOrderNotKept => tr(cx, "hss-lost-style-order"),
        UnsupportedEdit::ScriptInfoNotKept { key } | UnsupportedEdit::ProjectKeyNotKept { key } => {
            name("hss-lost-property", key)
        }
        UnsupportedEdit::AttachmentsNotKept => tr(cx, "hss-lost-fonts"),
        UnsupportedEdit::SectionNotKept { header } => name("hss-lost-section", header),
        UnsupportedEdit::RecordNotKept { text } => name("hss-lost-record", text),
    }
}

fn problem_list(
    problems: &[UnsupportedEdit],
    document: &SubtitleDocument,
    cx: &App,
) -> Vec<String> {
    let opened = HssBinding::of(document);
    let row = |id: LineId| {
        let shown = document.row(id).map(|row| (row + 1).to_string());
        shown
            .or_else(|| opened?.hss_id(id).map(|id| format!("@{id}")))
            .unwrap_or_default()
    };
    let problems = problems.iter();
    problems
        .map(|problem| problem_text(problem, &row, cx).to_string())
        .collect()
}

fn first_of(list: &[String], count: usize, cx: &App) -> String {
    let mut lines: Vec<String> = list.iter().take(count).cloned().collect();
    let more = list.len().saturating_sub(count);
    if more > 0 {
        lines.push(tr_count(cx, "hss-lost-more", more as i64, &[]).to_string());
    }
    lines.join("\n")
}

/// `text` with the first of `list` for a notice, and the details its entry in the Log adds.
fn with_list(text: SharedString, list: &[String], cx: &App) -> (SharedString, String) {
    let shown = format!("{text}\n{}", first_of(list, LISTED_IN_NOTICE, cx));
    let details = if list.len() > LISTED_IN_NOTICE {
        first_of(list, LISTED_IN_LOG, cx)
    } else {
        String::new()
    };
    (shown.into(), details)
}

fn notify(
    id: DocumentId,
    target: &Path,
    severity: LogSeverity,
    text: SharedString,
    details: String,
    cx: &mut App,
) {
    let title = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut notice = LogNoticeRequest::new(severity, title, text).details(details);
    notice.window = window_of(id, cx);
    post_notice(cx, notice);
}

/// Tells the user what kept `document` from being written, and gives the message.
pub(crate) fn tell_not_saved(
    id: DocumentId,
    document: &SubtitleDocument,
    target: &Path,
    why: &NotSaved,
    cx: &mut App,
) -> SharedString {
    let (text, details) = match why {
        NotSaved::OtherFormat => (tr(cx, "hss-not-saved-other-format"), String::new()),
        NotSaved::File(path) => {
            let file = path.display().to_string();
            (
                tr_args(cx, "hss-not-saved-file", &[("file", file)]),
                String::new(),
            )
        }
        NotSaved::Refused(HssSaveRefusal::ReadOnly(_)) => {
            (tr(cx, "hss-not-saved-read-only"), String::new())
        }
        NotSaved::Refused(HssSaveRefusal::Unsupported(problems)) => {
            let list = problem_list(problems, document, cx);
            with_list(tr(cx, "hss-not-saved"), &list, cx)
        }
        NotSaved::Refused(HssSaveRefusal::Unreadable(diagnostics)) => {
            eprintln!("saving {}: {diagnostics:?}", target.display());
            (tr(cx, "hss-not-saved-unreadable"), String::new())
        }
        NotSaved::Refused(HssSaveRefusal::IdGeneration(error)) => {
            eprintln!("saving {}: {error}", target.display());
            (tr(cx, "hss-not-saved-no-ids"), String::new())
        }
    };
    notify(id, target, LogSeverity::Error, text.clone(), details, cx);
    text
}

/// Names the Lines an edit left alone because an included file or a karaoke block holds them.
pub(crate) fn install_lock_notices(cx: &mut App) {
    cx.observe_new(|_: &mut DocumentSessionEntity, _, cx| {
        cx.subscribe_self(|session, event: &DocumentSessionChanged, cx| {
            let locked = event.events.iter().filter_map(|event| match event {
                SessionEvent::LinesLocked { lines } => Some(lines),
                _ => None,
            });
            let problems: Vec<UnsupportedEdit> = locked
                .flatten()
                .map(|locked| UnsupportedEdit::LockedLineEdited {
                    line: locked.line,
                    lock: locked.lock,
                })
                .collect();
            if problems.is_empty() {
                return;
            }
            let list = problem_list(&problems, session.document(), cx);
            let session = cx.entity();
            cx.defer(move |cx| tell_locked(&session, &list, cx));
        })
        .detach();
    })
    .detach();
}

fn tell_locked(session: &Entity<DocumentSessionEntity>, list: &[String], cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let Some(id) = workspace.document_of(session) else {
        return;
    };
    let target = workspace.destination(id).map(Path::to_path_buf);
    let (text, details) = with_list(tr(cx, "hss-locked-lines"), list, cx);
    let target = target.unwrap_or_default();
    notify(id, &target, LogSeverity::Warning, text, details, cx);
}

#[derive(Default)]
struct ToldPaths(HashMap<DocumentId, HashSet<String>>);

impl Global for ToldPaths {}

/// Names the paths a save left out, each once for a document.
pub(crate) fn tell_local_paths(
    id: DocumentId,
    target: &Path,
    left_out: Vec<LocalPath>,
    cx: &mut App,
) {
    let left_out = super::hss_video::keep_on_this_computer(id, target, left_out, cx);
    if left_out.is_empty() {
        return;
    }
    let told = &mut cx.default_global::<ToldPaths>().0;
    let told = told.entry(id).or_default();
    let new: Vec<String> = left_out
        .into_iter()
        .map(|local| local.path)
        .filter(|path| told.insert(path.clone()))
        .collect();
    if !new.is_empty() {
        let (text, details) = with_list(tr(cx, "hss-path-not-in-file"), &new, cx);
        notify(id, target, LogSeverity::Warning, text, details, cx);
    }
}

/// Names the files a save into another folder can't reach from there.
pub(crate) fn tell_unreachable(id: DocumentId, target: &Path, moved: MovedPaths, cx: &mut App) {
    let folder = FsIncludeResolver::new(target, nearest_project_root(target).as_deref());
    let mut lost = moved.unreachable;
    for path in moved.includes {
        if !lost.contains(&path) && folder.load(&path).is_err() {
            lost.push(path);
        }
    }
    if !lost.is_empty() {
        let (text, details) = with_list(tr(cx, "hss-files-out-of-reach"), &lost, cx);
        notify(id, target, LogSeverity::Warning, text, details, cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_document::{ACTIVE_LINE_KEY, AutosaveRequest, AutosaveStatus, Command};
    use hikari_document::{RecoveryStore, load_subtitle_file_sync, start_background_autosave};
    use hikari_export::ExportOptions;
    use hikari_hss::{
        CompileError, EffectBlock, GeneratedAssLine, GeneratorContext, GeneratorProvider, HssBlock,
        attachment_file,
    };
    use hikari_hss_compile::{CompileJob, Target, compile_document};
    use hikari_hss_generate::{CacheSetup, CachedGenerators, Inputs};
    use hikari_settings::{Defaults, ids};
    use hikari_shell::{SettingsEntity, SettingsHandle, WorkspaceEntity, install_shell_globals};
    use hikari_subtitle::{AttachmentKind, Line, SharedLine, attached_files};
    use hikari_task_pool::TaskPool;
    use std::collections::BTreeSet;
    use std::fs;
    use std::sync::Arc;

    use super::*;
    use crate::background_open::load_options;
    use crate::document_commands::save_document;
    use crate::lifecycle::hss_finished;
    use crate::video_wiring::shown_script;

    const EPISODE: &str = "HikariSub Source 1
include: op.hss

[style Default]
font: 72 Gandhi Sans

@k3m5x2qa 1 2
style: Default
status: checked
> One
";
    const OP: &str = "HikariSub Source 1

@b2b3c4d5 0 1
style: Default
> La la
";

    struct Opened {
        dir: PathBuf,
        workspace: Entity<WorkspaceEntity>,
        id: DocumentId,
    }

    impl Opened {
        fn episode(name: &str, cx: &mut App) -> Self {
            Self::with(name, EPISODE, cx)
        }

        fn with(name: &str, episode: &str, cx: &mut App) -> Self {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let dir = std::env::temp_dir().join(format!("hk-hss-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join("op.hss"), OP).unwrap();
            let path = dir.join("ep04.hss");
            fs::write(&path, episode).unwrap();
            crate::video_wiring::open_subtitle_file(&path, cx).unwrap();
            let id = workspace.read(cx).open_documents()[0];
            Self { dir, workspace, id }
        }

        fn file(&self) -> String {
            fs::read_to_string(self.dir.join("ep04.hss")).unwrap()
        }

        fn edit(&self, cx: &mut App, edit: impl FnOnce(&mut SubtitleDocument) -> bool) {
            let session = self.workspace.read(cx).session_entity(self.id).unwrap();
            session.update(cx, |doc, cx| {
                let revision = doc.session().revision();
                let command =
                    hikari_document::Command::new("Edit", revision, BTreeSet::new(), true, edit);
                doc.run(command, cx).unwrap();
            });
        }

        fn save_text(&self, cx: &App) -> Option<&'static str> {
            self.workspace.read(cx).save_status_ftl(self.id, cx)
        }

        fn dirty(&self, cx: &App) -> bool {
            self.workspace
                .read(cx)
                .session(self.id, cx)
                .unwrap()
                .is_dirty()
        }
    }

    impl Drop for Opened {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn place(file: &Path) -> SavePlace<'_> {
        SavePlace {
            file,
            ..SavePlace::default()
        }
    }

    fn set_text(document: &mut SubtitleDocument, row: usize, text: &str) -> bool {
        let mut line = Line::clone(document.lines().nth(row).unwrap());
        line.text = text.as_bytes().to_vec();
        document.replace_line(SharedLine::new(line))
    }

    #[gpui::test]
    fn a_save_alone_leaves_the_script_on_the_video_as_it_was(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let opened = Opened::episode("picture", cx);
            opened.edit(cx, |doc| set_text(doc, 1, "Two"));
            let session = |cx: &App| opened.workspace.read(cx).session_entity(opened.id).unwrap();
            let shown = |cx: &App| shown_script(opened.id, session(cx).read(cx).session(), cx);
            let before = shown(cx);
            save_document(opened.id, None, cx).unwrap();
            let saved = session(cx);
            let info = saved.read(cx).document().parts();
            assert!(info.script_info(ACTIVE_LINE_KEY).is_some());
            assert_eq!(
                String::from_utf8(shown(cx)).unwrap(),
                String::from_utf8(before).unwrap()
            );
        });
    }

    #[gpui::test]
    fn a_refused_save_leaves_the_file_and_the_unsaved_mark(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let opened = Opened::episode("refused", cx);
            opened.edit(cx, |doc| set_text(doc, 1, "Two"));
            opened.edit(cx, |doc| doc.set_project_garbage(b"Odd", b"1".to_vec()));
            assert!(save_document(opened.id, None, cx).is_err());
            assert_eq!(opened.file(), EPISODE);
            assert!(opened.dirty(cx));
            assert_eq!(opened.save_text(cx), Some("editor-save-failed-the-file-on"));

            opened.edit(cx, |doc| doc.remove_project_garbage(b"Odd"));
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(opened.file(), EPISODE.replace("One", "Two"));
            assert!(!opened.dirty(cx));
            assert_eq!(opened.save_text(cx), Some("editor-saved"));
            let other = opened.dir.join("ep04.ass");
            assert!(save_document(opened.id, Some(other.clone()), cx).is_err());
            assert!(!other.exists());
        });
    }

    #[gpui::test]
    fn a_new_font_is_written_beside_the_file_and_never_over_another(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let opened = Opened::episode("font", cx);
            let fonts = opened.dir.join("fonts");
            fs::create_dir(&fonts).unwrap();
            fs::write(fonts.join("Sign.ttf"), b"someone else's").unwrap();
            opened.edit(cx, |doc| {
                doc.add_attachment(AttachmentKind::Font, b"Sign.ttf", b"mine")
            });
            for _ in 0..2 {
                save_document(opened.id, None, cx).unwrap();
            }
            assert_eq!(fs::read(fonts.join("Sign.ttf")).unwrap(), b"someone else's");
            let path = opened.dir.join("ep04.hss");
            let reopened = SubtitleDocument::new(
                load_subtitle_file_sync(&path, None, &load_options())
                    .unwrap()
                    .loaded
                    .document,
            );
            assert_eq!(attached_files(reopened.parts())[0].bytes, b"mine");
            assert_eq!(fs::read_dir(&fonts).unwrap().count(), 2);

            let saved = opened.file();
            let sha256 = attachment_file(AttachmentKind::Font, "", b"more").sha256;
            let names = [
                "More.ttf".to_owned(),
                format!("More-{}.ttf", &sha256[..8]),
                format!("More-{sha256}.ttf"),
            ];
            fs::create_dir(fonts.join(&names[0])).unwrap();
            for name in &names[1..] {
                fs::write(fonts.join(name), b"taken").unwrap();
            }
            opened.edit(cx, |doc| {
                doc.add_attachment(AttachmentKind::Font, b"More.ttf", b"more")
            });
            assert!(save_document(opened.id, None, cx).is_err());
            assert_eq!(opened.file(), saved);
            assert!(opened.dirty(cx));
            for name in &names[1..] {
                assert_eq!(fs::read(fonts.join(name)).unwrap(), b"taken");
            }
            fs::remove_file(fonts.join(&names[2])).unwrap();
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(fs::read(fonts.join(&names[2])).unwrap(), b"more");
        });
    }

    #[gpui::test]
    fn an_autosave_brings_back_what_the_document_cant_show(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let opened = Opened::episode("autosave", cx);
            opened.edit(cx, |doc| {
                set_text(doc, 1, "Two")
                    && doc.add_attachment(AttachmentKind::Font, b"Sign.ttf", b"mine")
            });
            let folder = opened.dir.join("autosaves");
            let store = |session: &str| RecoveryStore::new(folder.clone(), session.to_owned(), 3);
            let ended = Arc::new(store("gone"));
            let workspace = opened.workspace.read(cx);
            let original = opened.dir.join("ep04.hss");
            let request = AutosaveRequest::capture(
                workspace.session(opened.id, cx).unwrap(),
                "gone-1",
                "ep04.hss",
                original.to_string_lossy(),
                workspace.save_options(),
                None,
            )
            .unwrap();
            let pool = TaskPool::new(1);
            let written = start_background_autosave(&pool, ended, request, None);
            let status = written.recv().unwrap().status;
            assert!(matches!(status, AutosaveStatus::Written { .. }));

            let entry = store("now").leftovers(|_| true).remove(0);
            let mut document =
                SubtitleDocument::new(load_recovered(&entry.latest).unwrap().document);
            let shown: Vec<&[u8]> = document.lines().map(|line| line.text.as_slice()).collect();
            assert_eq!(shown, [b"La la".as_slice(), b"Two"]);
            assert_eq!(attached_files(document.parts())[0].bytes, b"mine");
            let saved = HssBinding::of(&document)
                .unwrap()
                .encode(&document)
                .unwrap();
            assert!(
                String::from_utf8(saved.bytes)
                    .unwrap()
                    .contains("status: checked")
            );

            let taken = opened.dir.join("fonts/Sign.ttf");
            fs::create_dir_all(taken.parent().unwrap()).unwrap();
            fs::write(&taken, b"someone else's").unwrap();
            let copy = opened.dir.join("copy.hss");
            for _ in 0..2 {
                let save = encode_for_save(&document, place(&copy)).unwrap().unwrap();
                let read = SubtitleDocument::new(load_hss(&save.bytes, &copy).document);
                assert_eq!(attached_files(read.parts())[0].bytes, b"mine");
            }
            assert_eq!(fs::read(&taken).unwrap(), b"someone else's");
            assert!(document.remove_attachment(0));
            let save = encode_for_save(&document, place(&copy)).unwrap().unwrap();
            assert!(!String::from_utf8(save.bytes).unwrap().contains("Sign"));
        });
    }

    #[gpui::test]
    fn a_new_document_becomes_the_format_it_is_first_saved_as(cx: &mut TestAppContext) {
        let opened = cx.update(|cx| Opened::episode("new", cx));
        cx.update(|cx| {
            for (choice, format) in [(0_i64, NewFormat::Hss), (1, NewFormat::Ass)] {
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |settings, cx| {
                    settings.set(ids::DOCUMENTS_NEW_FORMAT, choice, cx).unwrap();
                });
                for (name, header) in [
                    ("new.ass", "[Script Info]"),
                    ("new.hss", "HikariSub Source 1"),
                ] {
                    let id = opened.workspace.update(cx, |ws, cx| ws.create_new(cx));
                    let opened = Opened {
                        id,
                        dir: opened.dir.join(format!("{choice}-{name}")),
                        workspace: opened.workspace.clone(),
                    };
                    fs::create_dir_all(&opened.dir).unwrap();
                    let path = opened.dir.join(name);
                    let type_text = |text: &'static [u8], cx: &mut App| {
                        opened.edit(cx, |doc| {
                            let mut line = Line::clone(doc.lines().next().unwrap());
                            line.text = text.to_vec();
                            doc.replace_line(SharedLine::new(line))
                        });
                    };
                    assert_eq!(new_format(id, cx), Some(format));
                    type_text(b"One", cx);
                    save_document(id, Some(path.clone()), cx).unwrap();
                    let written = fs::read_to_string(&path).unwrap();
                    assert!(
                        written.trim_start_matches('\u{FEFF}').starts_with(header),
                        "{name}"
                    );
                    assert!(written.contains("One"));
                    assert_eq!(new_format(id, cx), None);

                    type_text(b"Two", cx);
                    save_document(id, None, cx).unwrap();
                    assert!(fs::read_to_string(&path).unwrap().contains("Two"));
                    let session = opened.workspace.read(cx).session_entity(id).unwrap();
                    session.update(cx, |session, cx| assert!(session.undo(cx)));
                    save_document(id, None, cx).unwrap();
                    assert_eq!(fs::read_to_string(&path).unwrap(), written);
                }
            }
        });
    }

    #[gpui::test]
    fn a_saved_hss_keeps_its_own_ass_up_to_date_and_leaves_another_one_alone(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            let opened = Opened::episode("also-ass", cx);
            let settings = cx.global::<SettingsHandle>().0.clone();
            let turn_on = |cx: &mut App| {
                settings.update(cx, |settings, cx| {
                    settings
                        .set(ids::DOCUMENTS_ALSO_WRITE_ASS, true, cx)
                        .unwrap();
                });
            };
            let ass = opened.dir.join("ep04.ass");
            let type_text = |text: &'static [u8], cx: &mut App| {
                opened.edit(cx, |doc| {
                    let mut line = Line::clone(doc.lines().last().unwrap());
                    line.text = text.to_vec();
                    doc.replace_line(SharedLine::new(line))
                });
                save_document(opened.id, None, cx).unwrap();
            };
            type_text(b"Off", cx);
            assert!(!ass.exists());

            turn_on(cx);
            fs::write(&ass, "[Script Info]\nTitle: mine\n").unwrap();
            type_text(b"Kept", cx);
            assert_eq!(fs::read(&ass).unwrap(), b"[Script Info]\nTitle: mine\n");
            assert!(opened.file().contains("Kept"));

            fs::remove_file(&ass).unwrap();
            for text in [&b"First"[..], b"Second"] {
                type_text(text, cx);
                let written = fs::read_to_string(&ass).unwrap();
                assert!(written.contains(std::str::from_utf8(text).unwrap()));
                assert!(written.contains("La la"), "the included Line is in it");
            }

            let by_hand = format!("{}; by hand\n", fs::read_to_string(&ass).unwrap());
            fs::write(&ass, &by_hand).unwrap();
            type_text(b"No place to keep it", cx);
            assert_eq!(fs::read_to_string(&ass).unwrap(), by_hand);

            crate::lifecycle::autosave::install(Some(&opened.dir.join("user")), cx);
            for text in [&b"Third"[..], b"Fourth"] {
                type_text(text, cx);
                let written = fs::read_to_string(&ass).unwrap();
                assert!(written.contains(std::str::from_utf8(text).unwrap()));
            }
            let kept: Vec<Vec<u8>> = crate::lifecycle::autosave::replaced_files(cx)
                .unwrap()
                .bundles()
                .into_iter()
                .filter(|kept| kept.latest.title == "ep04.ass")
                .flat_map(|kept| {
                    let store = crate::lifecycle::autosave::replaced_files(cx).unwrap();
                    let key = kept.key.clone();
                    kept.generations
                        .into_iter()
                        .filter_map(move |at| Some(store.read(&key, at)?.bytes))
                })
                .collect();
            assert_eq!(kept, [by_hand.into_bytes()], "only the edited file is kept");
        });
    }

    struct OneSign;

    impl GeneratorProvider for OneSign {
        fn run_effect(
            &self,
            _: &EffectBlock,
            source: &HssBlock,
            _: &GeneratorContext<'_>,
        ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
            let HssBlock::Line(line) = source else {
                return Ok(None);
            };
            Ok(Some(vec![GeneratedAssLine {
                comment: false,
                layer: 0,
                start: line.start,
                end: line.end,
                style: line.style.clone(),
                actor: String::new(),
                margin_left: 0,
                margin_right: 0,
                margin_vertical: 0,
                effect: String::new(),
                text: "Made".to_owned(),
                extradata: Vec::new(),
                place: None,
            }]))
        }
    }

    #[gpui::test]
    fn an_edited_ass_stays_until_its_edits_are_baked_or_given_up(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let effect = "\n[effect f4m2c7qa] gradient\nsource: k3m5x2qa\nmode: by-char\n\
                tag: 1c &H000000FF &H00FF0000\n";
            let opened = Opened::with("edited-ass", &format!("{EPISODE}{effect}"), cx);
            crate::lifecycle::autosave::install(Some(&opened.dir.join("user")), cx);
            let settings = cx.global::<SettingsHandle>().0.clone();
            settings.update(cx, |settings, cx| {
                let on = settings.set(ids::DOCUMENTS_ALSO_WRITE_ASS, true, cx);
                on.unwrap();
            });
            let (hss, ass) = (opened.dir.join("ep04.hss"), opened.dir.join("ep04.ass"));
            let inputs = Inputs::default();
            let setup = CacheSetup {
                generators: &OneSign,
                inputs: &inputs,
                file: &hss,
                app_version: "1",
                lua_version: "",
                fonts: None,
                cache: None,
                finished: None,
            };
            let workspace = opened.workspace.clone();
            let document = |cx: &App| {
                let session = workspace.read(cx).session(opened.id, cx).unwrap();
                session.document().clone()
            };
            let job = CompileJob {
                file: &hss,
                project: None,
                output: &ass,
                target: Target::Ass {
                    include_sources: false,
                    embed_fonts: true,
                },
                forced_only: false,
                no_sdh: false,
                app_version: "1",
                export: ExportOptions::default(),
                generators: &CachedGenerators::new(setup),
            };
            let made = compile_document(&document(cx), &job).unwrap().bytes;
            let by_hand = String::from_utf8(made).unwrap().replace("Made", "By hand");
            fs::write(&ass, &by_hand).unwrap();
            let read = |cx: &mut App| {
                let files = hss_finished::finished_files(opened.id, &hss, cx).unwrap();
                let found = files.read(&document(cx), setup);
                hss_finished::set_found(opened.id, found, cx);
            };
            let buttons = |cx: &App| hss_finished::bar(opened.id, cx).map(|bar| bar.actions.len());

            read(cx);
            assert_eq!(buttons(cx), Some(2));
            let session = opened.workspace.read(cx).session_entity(opened.id).unwrap();
            let revision = session.read(cx).session().revision();
            let later = Command::new("Edit", revision, BTreeSet::new(), true, |doc| {
                let own = doc.lines().find(|line| line.text == b"One");
                let mut line = Line::clone(own.unwrap());
                line.text = b"Later".to_vec();
                doc.replace_line(SharedLine::new(line))
            });
            session
                .update(cx, |session, cx| session.run(later, cx))
                .unwrap();
            assert_eq!(buttons(cx), Some(1), "the edits belong to an older .hss");
            let before = document(cx);
            hss_finished::bake_edits(opened.id, cx);
            assert!(document(cx).lines().eq(before.lines()));
            session.update(cx, |session, cx| session.undo(cx));
            assert_eq!(buttons(cx), Some(2));
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(fs::read_to_string(&ass).unwrap(), by_hand);

            hss_finished::bake_edits(opened.id, cx);
            assert_eq!(buttons(cx), None);
            let session = opened.workspace.read(cx).session_entity(opened.id).unwrap();
            session.update(cx, |session, cx| session.undo(cx));
            assert_eq!(buttons(cx), Some(2), "the edits can be baked again");
            save_document(opened.id, None, cx).unwrap();
            assert!(opened.file().contains("[effect"));
            assert_eq!(fs::read_to_string(&ass).unwrap(), by_hand);
            assert!(buttons(cx).is_some(), "an undone bake settles nothing");

            session.update(cx, |session, cx| session.redo(cx));
            assert_eq!(buttons(cx), None);
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(buttons(cx), None);
            assert!(opened.file().contains("> By hand"));
            assert!(!opened.file().contains("[effect"));
            let written = fs::read_to_string(&ass).unwrap();
            assert!(written.contains("By hand") && !written.contains("_hikari_from"));

            fs::write(&ass, &by_hand).unwrap();
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(fs::read_to_string(&ass).unwrap(), by_hand);
            assert_eq!(
                buttons(cx),
                Some(1),
                "Lines of another version aren't baked"
            );
            hss_finished::settle(opened.id, BTreeSet::new(), cx);
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(fs::read_to_string(&ass).unwrap(), written);
        });
    }
}
