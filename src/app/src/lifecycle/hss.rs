//! Opens, saves and recovers `.hss` files.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{App, Global, SharedString};
use hikari_ass::{Loaded, load_subtitle};
use hikari_document::{DocumentId, RecoveryContent, SubtitleDocument, atomic_write};
use hikari_hss::{IncludeError, IncludeResolver};
use hikari_hss_session::{
    FsIncludeResolver, HSS_EXTENSION, HssBinding, HssSave, HssSaveRefusal, IncludeSource,
    LocalPath, LockReason, UnsupportedEdit, open_hss, open_hss_file,
};
use hikari_shell::{LogNoticeRequest, LogSeverity, WorkspaceHandle, post_notice};
use hikari_subtitle::LineId;
use hikari_workspace::nearest_project_root;

use super::dialog_window::{tr, tr_args, tr_count};

const LISTED_PROBLEMS: usize = 20;

pub(crate) fn is_hss_extension(extension: &str) -> bool {
    extension.eq_ignore_ascii_case(HSS_EXTENSION)
}

pub(crate) fn load_hss(bytes: &[u8], path: &Path) -> Loaded {
    open_hss_file(bytes, path, nearest_project_root(path).as_deref())
}

/// The file at `path` as a Document, for the ways to open that don't go through a background load.
pub(crate) fn load_file(bytes: &[u8], path: &Path) -> Option<Loaded> {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("ass");
    if is_hss_extension(extension) {
        Some(load_hss(bytes, path))
    } else {
        load_subtitle(bytes, extension)
    }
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
    };
    Some(open_hss(&content.bytes, Some(source)))
}

/// Why a `.hss` save wrote nothing.
#[derive(Debug)]
pub(crate) enum NotSaved {
    OtherFormat,
    Refused(HssSaveRefusal),
    /// A font or graphic beside the file.
    File(PathBuf),
}

/// The bytes a save of `document` to `target` writes there, or `None` when it isn't a `.hss` document. Its new fonts
/// and graphics are written beside `target` first, so the file never names one that isn't there.
pub(crate) fn encode_for_save(
    document: &SubtitleDocument,
    target: &Path,
) -> Option<Result<HssSave, NotSaved>> {
    let binding = HssBinding::of(document)?;
    Some(encode_and_write_files(binding, document, target))
}

fn encode_and_write_files(
    binding: &HssBinding,
    document: &SubtitleDocument,
    target: &Path,
) -> Result<HssSave, NotSaved> {
    let extension = target.extension().and_then(|e| e.to_str());
    if !extension.is_some_and(is_hss_extension) {
        return Err(NotSaved::OtherFormat);
    }
    let folder = target.parent().unwrap_or(Path::new(""));
    let on_disk = |path: &str| fs::read(folder.join(path)).ok();
    let save = binding
        .encode_beside(document, &on_disk)
        .map_err(NotSaved::Refused)?;
    for file in &save.added_files {
        let path = folder.join(&file.path);
        if on_disk(&file.path).as_ref() != Some(&file.bytes)
            && atomic_write(&path, &file.bytes, None).is_err()
        {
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
        UnsupportedEdit::StyleOrderNotKept => tr(cx, "hss-lost-style-order"),
        UnsupportedEdit::ScriptInfoNotKept { key } | UnsupportedEdit::ProjectKeyNotKept { key } => {
            name("hss-lost-property", key)
        }
        UnsupportedEdit::AttachmentsNotKept => tr(cx, "hss-lost-fonts"),
        UnsupportedEdit::SectionNotKept { header } => name("hss-lost-section", header),
        UnsupportedEdit::RecordNotKept { text } => name("hss-lost-record", text),
    }
}

fn problem_list(problems: &[UnsupportedEdit], document: &SubtitleDocument, cx: &App) -> String {
    let opened = HssBinding::of(document);
    let row = |id: LineId| {
        let shown = document.row(id).map(|row| (row + 1).to_string());
        shown
            .or_else(|| opened?.hss_id(id).map(|id| format!("@{id}")))
            .unwrap_or_default()
    };
    let mut listed: Vec<String> = problems
        .iter()
        .take(LISTED_PROBLEMS)
        .map(|problem| problem_text(problem, &row, cx).to_string())
        .collect();
    let more = problems.len().saturating_sub(LISTED_PROBLEMS);
    if more > 0 {
        listed.push(tr_count(cx, "hss-lost-more", more as i64, &[]).to_string());
    }
    listed.join("\n")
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
    notice.window = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).window_of(id));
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
        NotSaved::Refused(HssSaveRefusal::Unsupported(problems)) => (
            tr(cx, "hss-not-saved"),
            problem_list(problems, document, cx),
        ),
        NotSaved::Refused(
            refusal @ (HssSaveRefusal::Unreadable(_) | HssSaveRefusal::IdGeneration(_)),
        ) => (tr(cx, "hss-not-saved"), format!("{refusal:?}")),
    };
    notify(id, target, LogSeverity::Error, text.clone(), details, cx);
    text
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
        let text = tr(cx, "hss-path-not-in-file");
        notify(id, target, LogSeverity::Warning, text, new.join("\n"), cx);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, Entity, TestAppContext};
    use hikari_document::{AutosaveRequest, AutosaveStatus};
    use hikari_document::{RecoveryStore, start_background_autosave};
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, SettingsHandle, WorkspaceEntity, install_shell_globals};
    use hikari_subtitle::{AttachmentKind, Line, SharedLine, attached_files};
    use hikari_task_pool::TaskPool;
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use super::*;
    use crate::document_commands::save_document;

    const EPISODE: &str = "HikariSub Source 1
include: op.hss

[style Default]
font: 72 Gandhi Sans

@k3m5x2qa 1 2
status: checked
> One
";
    const OP: &str = "HikariSub Source 1

@b2b3c4d5 0 1
> La la
";

    struct Opened {
        dir: PathBuf,
        workspace: Entity<WorkspaceEntity>,
        id: DocumentId,
    }

    impl Opened {
        fn episode(name: &str, cx: &mut App) -> Self {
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
            fs::write(&path, EPISODE).unwrap();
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

    fn set_text(document: &mut SubtitleDocument, row: usize, text: &str) -> bool {
        let mut line = Line::clone(document.lines().nth(row).unwrap());
        line.text = text.as_bytes().to_vec();
        document.replace_line(SharedLine::new(line))
    }

    #[gpui::test]
    fn a_refused_save_leaves_the_file_and_the_unsaved_mark(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let opened = Opened::episode("refused", cx);
            opened.edit(cx, |doc| set_text(doc, 1, "Two"));
            opened.edit(cx, |doc| set_text(doc, 0, "Not mine"));
            assert!(save_document(opened.id, None, cx).is_err());
            assert_eq!(opened.file(), EPISODE);
            assert!(opened.dirty(cx));

            opened.edit(cx, |doc| set_text(doc, 0, "La la"));
            save_document(opened.id, None, cx).unwrap();
            assert_eq!(opened.file(), EPISODE.replace("One", "Two"));
            assert!(!opened.dirty(cx));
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
            let reopened =
                SubtitleDocument::new(load_hss(&fs::read(&path).unwrap(), &path).document);
            assert_eq!(attached_files(reopened.parts())[0].bytes, b"mine");
            assert_eq!(fs::read_dir(&fonts).unwrap().count(), 2);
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
            let document = SubtitleDocument::new(load_recovered(&entry.latest).unwrap().document);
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
        });
    }
}
