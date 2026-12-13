use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{DocumentId, DocumentSession};
use hikari_matroska::{
    MatroskaFailure, MatroskaLoadHooks, MatroskaLoadState, MatroskaLoaded, MatroskaPort,
    MatroskaSubtitleLoad,
};

use crate::Workspace;

/// Returns `true` when `path` has a Matroska container extension (`.mkv`, `.mks`, `.mka`, `.mk3d`).
pub fn is_matroska_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("mkv")
                || ext.eq_ignore_ascii_case("mks")
                || ext.eq_ignore_ascii_case("mka")
                || ext.eq_ignore_ascii_case("mk3d")
        })
}

/// User-visible notice emitted when a Matroska subtitle import cannot produce tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatroskaImportNotice {
    NoSubtitleTracks,
    CannotOpen(String),
    Failed,
}

impl MatroskaImportNotice {
    pub fn default_message(&self) -> String {
        match self {
            Self::NoSubtitleTracks => "The file does not contain any subtitle tracks.".to_owned(),
            Self::CannotOpen(msg) => msg.clone(),
            Self::Failed => "Could not read subtitles from the Matroska file.".to_owned(),
        }
    }
}

/// User choice on the dirty-tab prompt before importing subtitles from the open MKV video.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MkvDirtyChoice {
    Save,
    Load,
    Cancel,
}

/// Save routing for a document tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveRoute {
    Direct,
    Dialog,
}

/// Origin recorded when a Matroska subtitle load begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MkvTabOrigin {
    Home,
    Tab(DocumentId),
}

/// Action outcome returned by [`MatroskaTabImporter`] operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatroskaImportAction {
    Started,
    AskedDirtyPrompt,
    Cancelled,
    Unavailable,
}

/// Per-tab document state managed alongside [`Workspace`] during MKV subtitle import.
pub struct TabEntry {
    pub session: DocumentSession,
    pub path: Option<PathBuf>,
    pub untitled: bool,
    pub save_dialog_file: Option<PathBuf>,
    pub reload_epoch: u64,
}

impl TabEntry {
    pub fn from_file(path: PathBuf, session: DocumentSession) -> Self {
        Self {
            session,
            path: Some(path),
            untitled: false,
            save_dialog_file: None,
            reload_epoch: 0,
        }
    }

    pub fn untitled(session: DocumentSession) -> Self {
        Self {
            session,
            path: None,
            untitled: true,
            save_dialog_file: None,
            reload_epoch: 0,
        }
    }

    pub fn save_route(&self) -> SaveRoute {
        if self.untitled || self.path.is_none() {
            SaveRoute::Dialog
        } else {
            SaveRoute::Direct
        }
    }

    pub fn has_unsaved_changes(&self) -> bool {
        self.session.is_dirty() || self.session.draft_text().is_some()
    }
}

/// Writes `session` to `path` as ASS bytes, refusing to overwrite symlinks.
pub fn save_ass_safely(path: &Path, session: &mut DocumentSession) -> io::Result<()> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "refusing to write through a symlink",
        ));
    }
    let bytes = encode_ass(session.document().parts(), SaveOptions::default());
    fs::write(path, bytes)?;
    let content_id = session.content_id();
    session.mark_saved(content_id);
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TabSnapshot {
    id: DocumentId,
    revision: u64,
    draft_text: Option<Vec<u8>>,
    reload_epoch: u64,
    video_path: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum OriginSnapshot {
    Home,
    Tab(TabSnapshot),
}

#[derive(Default)]
struct SharedState {
    chooser_open: bool,
    chooser_labels: Vec<String>,
    chooser_current: usize,
    notice: Option<MatroskaImportNotice>,
    pending_loaded: Option<MatroskaLoaded>,
    last_failure: Option<MatroskaFailure>,
}

/// Coordinates [`MatroskaSubtitleLoad`] with [`Workspace`] tab replacement, dirty prompts,
/// track choosing, and concurrent tab/video edits.
pub struct MatroskaTabImporter<P: MatroskaPort + 'static> {
    loader: MatroskaSubtitleLoad<P>,
    shared: Rc<RefCell<SharedState>>,
    dirty_prompt: bool,
    pending_video_path: Option<String>,
    origin: Option<OriginSnapshot>,
}

impl<P: MatroskaPort + 'static> MatroskaTabImporter<P> {
    pub fn new(port: Rc<P>) -> Self {
        let shared = Rc::new(RefCell::new(SharedState::default()));
        let s_open = Rc::clone(&shared);
        let s_none = Rc::clone(&shared);
        let s_choose = Rc::clone(&shared);
        let s_read = Rc::clone(&shared);
        let s_loaded = Rc::clone(&shared);
        let s_ended = Rc::clone(&shared);

        let hooks = MatroskaLoadHooks {
            cannot_open: Some(Box::new(move |msg| {
                let mut st = s_open.borrow_mut();
                st.chooser_open = false;
                st.notice = Some(MatroskaImportNotice::CannotOpen(msg.to_owned()));
            })),
            no_tracks: Some(Box::new(move || {
                let mut st = s_none.borrow_mut();
                st.chooser_open = false;
                st.notice = Some(MatroskaImportNotice::NoSubtitleTracks);
            })),
            choose_track: Some(Box::new(move |labels| {
                let mut st = s_choose.borrow_mut();
                st.chooser_open = true;
                st.chooser_current = 0;
                st.chooser_labels = labels
                    .iter()
                    .map(|raw| String::from_utf8_lossy(raw).into_owned())
                    .collect();
            })),
            reading: Some(Box::new(move || {
                s_read.borrow_mut().chooser_open = false;
            })),
            progress: None,
            loaded: Some(Box::new(move |loaded| {
                let mut st = s_loaded.borrow_mut();
                st.chooser_open = false;
                st.pending_loaded = Some(loaded);
            })),
            ended: Some(Box::new(move |failure| {
                let mut st = s_ended.borrow_mut();
                st.chooser_open = false;
                st.last_failure = Some(failure);
                if failure == MatroskaFailure::Failed && st.notice.is_none() {
                    st.notice = Some(MatroskaImportNotice::Failed);
                }
            })),
        };

        Self {
            loader: MatroskaSubtitleLoad::new(port, hooks),
            shared,
            dirty_prompt: false,
            pending_video_path: None,
            origin: None,
        }
    }

    pub fn available(video_path: Option<&str>, video_ready: bool) -> bool {
        video_ready && video_path.is_some_and(|p| is_matroska_path(Path::new(p)))
    }

    pub fn state(&self) -> MatroskaLoadState {
        self.loader.state()
    }

    pub fn dirty_prompt_shown(&self) -> bool {
        self.dirty_prompt
    }

    pub fn chooser_opened(&self) -> bool {
        self.shared.borrow().chooser_open
    }

    pub fn chooser_title(&self) -> &'static str {
        "Choose the subtitle track"
    }

    pub fn chooser_labels(&self) -> Vec<String> {
        self.shared.borrow().chooser_labels.clone()
    }

    pub fn set_chooser_row(&self, row: usize) {
        let mut st = self.shared.borrow_mut();
        if row < st.chooser_labels.len() {
            st.chooser_current = row;
        }
    }

    pub fn origin(&self) -> Option<MkvTabOrigin> {
        self.origin.as_ref().map(|o| match o {
            OriginSnapshot::Home => MkvTabOrigin::Home,
            OriginSnapshot::Tab(t) => MkvTabOrigin::Tab(t.id),
        })
    }

    pub fn origin_label(&self) -> &'static str {
        match self.origin {
            Some(OriginSnapshot::Home) => "home",
            Some(OriginSnapshot::Tab(_)) => "tab",
            None => "",
        }
    }

    pub fn notice(&self) -> Option<MatroskaImportNotice> {
        self.shared.borrow().notice.clone()
    }

    pub fn clear_notice(&self) {
        self.shared.borrow_mut().notice = None;
    }

    /// Starts importing subtitles from the currently loaded video, prompting first if the active tab is dirty.
    pub fn start_from_video(
        &mut self,
        video_path: Option<&str>,
        video_ready: bool,
        workspace: &Workspace,
        tabs: &BTreeMap<DocumentId, TabEntry>,
        bypass_dirty_prompt: bool,
    ) -> MatroskaImportAction {
        if !Self::available(video_path, video_ready) {
            return MatroskaImportAction::Unavailable;
        }
        let Some(video) = video_path else {
            return MatroskaImportAction::Unavailable;
        };
        self.clear_notice();
        self.shared.borrow_mut().last_failure = None;

        let needs_prompt = !bypass_dirty_prompt
            && workspace
                .editing_target()
                .and_then(|id| tabs.get(&id))
                .is_some_and(TabEntry::has_unsaved_changes);

        if needs_prompt {
            self.dirty_prompt = true;
            self.pending_video_path = Some(video.to_owned());
            return MatroskaImportAction::AskedDirtyPrompt;
        }

        self.begin_load(video, Some(video), workspace, tabs);
        MatroskaImportAction::Started
    }

    /// Resolves the dirty-tab prompt with `Save`, `Load`, or `Cancel`.
    pub fn answer_dirty_prompt(
        &mut self,
        choice: MkvDirtyChoice,
        workspace: &Workspace,
        tabs: &mut BTreeMap<DocumentId, TabEntry>,
        mut save_tab: impl FnMut(DocumentId, &mut TabEntry) -> bool,
    ) -> MatroskaImportAction {
        if !self.dirty_prompt {
            return MatroskaImportAction::Cancelled;
        }
        self.dirty_prompt = false;
        let Some(video) = self.pending_video_path.take() else {
            return MatroskaImportAction::Cancelled;
        };
        match choice {
            MkvDirtyChoice::Cancel => MatroskaImportAction::Cancelled,
            MkvDirtyChoice::Load => {
                self.begin_load(&video, Some(&video), workspace, tabs);
                MatroskaImportAction::Started
            }
            MkvDirtyChoice::Save => {
                if let Some(target) = workspace.editing_target()
                    && let Some(entry) = tabs.get_mut(&target)
                    && !save_tab(target, entry)
                {
                    return MatroskaImportAction::Cancelled;
                }
                self.begin_load(&video, Some(&video), workspace, tabs);
                MatroskaImportAction::Started
            }
        }
    }

    /// Starts importing subtitles from an MKV chosen in Open Subtitles (no dirty-tab prompt).
    pub fn start_from_open_subtitles(
        &mut self,
        mkv_path: &str,
        active_video_path: Option<&str>,
        workspace: &Workspace,
        tabs: &BTreeMap<DocumentId, TabEntry>,
    ) -> MatroskaImportAction {
        if !is_matroska_path(Path::new(mkv_path)) {
            return MatroskaImportAction::Unavailable;
        }
        self.dirty_prompt = false;
        self.pending_video_path = None;
        self.clear_notice();
        self.shared.borrow_mut().last_failure = None;
        self.begin_load(mkv_path, active_video_path, workspace, tabs);
        MatroskaImportAction::Started
    }

    pub fn choose(&self, row: usize) {
        self.set_chooser_row(row);
        self.loader.choose(row as isize);
    }

    pub fn choose_current(&self) {
        let row = self.shared.borrow().chooser_current;
        self.loader.choose(row as isize);
    }

    pub fn cancel(&mut self) {
        self.dirty_prompt = false;
        self.pending_video_path = None;
        self.origin = None;
        self.loader.cancel();
    }

    /// Applies any completed [`MatroskaLoaded`] result to `workspace` and `tabs`,
    /// replacing the origin tab only when it remained unchanged since the load started.
    pub fn apply_pending_loaded(
        &mut self,
        workspace: &mut Workspace,
        tabs: &mut BTreeMap<DocumentId, TabEntry>,
        active_video_path: Option<&str>,
    ) -> Option<DocumentId> {
        let loaded = self.shared.borrow_mut().pending_loaded.take()?;
        let origin = self.origin.take();

        let replace_id = match origin {
            Some(OriginSnapshot::Tab(snap)) => {
                let still_target = workspace.editing_target() == Some(snap.id);
                let unchanged = tabs.get(&snap.id).is_some_and(|entry| {
                    entry.session.revision() == snap.revision
                        && entry.session.draft_text().map(|b| b.to_vec()) == snap.draft_text
                        && entry.reload_epoch == snap.reload_epoch
                });
                let same_video = active_video_path == snap.video_path.as_deref();
                if still_target && unchanged && same_video {
                    Some(snap.id)
                } else {
                    None
                }
            }
            _ => None,
        };

        let title = Path::new(&loaded.subtitle_path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("subtitles.ass")
            .to_owned();

        let mkv = Path::new(&loaded.mkv_path);
        let stem = mkv
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("subtitles");
        let save_dialog_file = mkv
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(|dir| dir.join(stem))
            .unwrap_or_else(|| PathBuf::from(stem));

        let mut session = DocumentSession::new(loaded.document, false);
        session.mark_unsaved();
        let entry = TabEntry {
            session,
            path: None,
            untitled: true,
            save_dialog_file: Some(save_dialog_file),
            reload_epoch: 0,
        };

        let new_id = workspace.add(title);
        tabs.insert(new_id, entry);
        if let Some(old_id) = replace_id {
            workspace.replace(old_id, new_id);
            tabs.remove(&old_id);
        } else {
            workspace.set_editing_target(new_id);
        }

        Some(new_id)
    }

    fn begin_load(
        &mut self,
        mkv_path: &str,
        active_video_path: Option<&str>,
        workspace: &Workspace,
        tabs: &BTreeMap<DocumentId, TabEntry>,
    ) {
        self.origin = Some(match workspace.editing_target() {
            None => OriginSnapshot::Home,
            Some(id) => match tabs.get(&id) {
                Some(entry) => OriginSnapshot::Tab(TabSnapshot {
                    id,
                    revision: entry.session.revision(),
                    draft_text: entry.session.draft_text().map(|b| b.to_vec()),
                    reload_epoch: entry.reload_epoch,
                    video_path: active_video_path.map(str::to_owned),
                }),
                None => OriginSnapshot::Home,
            },
        });
        self.loader.start(mkv_path);
    }
}
