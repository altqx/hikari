use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use gpui::{App, Context, Entity, EventEmitter, Global};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{
    AttachmentFile, Command, CommandRefusal, DocumentId, LineId, SubtitleDocument,
};
use hikari_fonts::{
    Block, CollectedFile, CollectorAction, CollectorDocument, CollectorOutput, CollectorPlace,
    CollectorResult, CollectorReview, FileReader, FolderCollectorOutput, FontAttachment,
    FontCollector, FontError, FontServicePort, MatroskaFont, MatroskaFontTab,
    MatroskaFontTabStatus, MatroskaFontsSaved, NoteKind, PlaceProblem, UsedFace, UsedFaceStatus,
    ZipCollectorOutput, existing_files, fonts_from_mkv_enabled, is_mkv_extension, is_taken,
    read_matroska_font_tabs, save_matroska_fonts, usable_matroska_fonts,
};
use hikari_i18n::I18n;
use hikari_matroska::{AttachmentReadLimits, EbmlAttachmentReader};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, I18nEntity, MediaSessionEntity, SettingsEntity, WorkspaceEntity,
    document_project,
};
use hikari_subtitle::{AttachmentKind, SubtitleFormat, attachment_name, attachments};
use hikari_workspace::project_file::ProjectFile;

use crate::catalogs::{FolderFonts, FontCatalogsEntity};
use crate::collector_log as log;

/// Built-in command ID opening the Font Collector dialog.
pub const GLOBAL_OPEN_FONT_COLLECTOR: &str = "GLOBAL_OPEN_FONT_COLLECTOR";

const PROGRESS_INTERVAL: Duration = Duration::from_millis(50);

/// Stage of the Font Collector dialog workflow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollectorStage {
    #[default]
    Options,
    Running,
    Review,
    Done,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectorRowState {
    Found,
    Simulated,
    Missing,
    /// The file is here but the run couldn't write it; holds the reason.
    NotWritten(String),
}

/// One used face listed by the Font Collector.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectorRowView {
    pub family: String,
    pub bold: i32,
    pub italic: bool,
    pub state: CollectorRowState,
    pub file: String,
    pub from_video: bool,
    pub lines: usize,
    pub notes: String,
    pub simulated_bold: bool,
    pub simulated_italic: bool,
    pub first_use: Option<(DocumentId, LineId)>,
}

/// Events emitted by [`FontCollectorEntity`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontCollectorEvent {
    Opened,
    Closed,
    StageChanged(CollectorStage),
}

/// Why [`FontCollectorEntity::start`] didn't start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectorStop {
    Refused { message: String, path_needed: bool },
    ArchiveExists(PathBuf),
}

/// What [`FontCollectorEntity::apply`] would replace.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CollectorConflict {
    Archive(PathBuf),
    /// Files of these `names` in the folder `place`.
    Files {
        place: String,
        names: Vec<String>,
    },
    /// Fonts of these `names` attached to the subtitles `place`.
    Attached {
        place: String,
        names: Vec<String>,
    },
}

struct RunTarget {
    action: CollectorAction,
    destination: PathBuf,
    subtitles: Option<DocumentId>,
    replace_archive: bool,
}

enum Collected {
    Subtitles(Box<CollectorReview>),
    Matroska(MatroskaFontTab),
}

struct StagedRun {
    target: RunTarget,
    collected: Collected,
    checked_in: Duration,
}

enum Written {
    Subtitles(Box<CollectorReview>, CollectorResult),
    Matroska(Vec<MatroskaFont>, MatroskaFontsSaved),
}

/// GPUI entity driving the Font Collector workflow (Check, Copy, Link, Zip, Attach, and MKV demux).
pub struct FontCollectorEntity {
    visible: bool,
    stage: CollectorStage,
    action: CollectorAction,
    from_mkv: bool,
    use_subs_directory: bool,
    path_text: String,
    path_chosen: bool,
    log_text: String,
    rows: Vec<CollectorRowView>,
    faces_to_check: usize,
    files_to_write: usize,
    files_copied_instead: usize,
    attach_warnings: Vec<String>,
    outcome_text: String,
    /// Videos of other tabs that gave no fonts, and why.
    videos_left_out: String,
    outcome_failed: bool,
    review_text: String,
    output_folder: Option<PathBuf>,
    documents: Vec<(i32, DocumentId, SubtitleDocument)>,
    staged: Option<StagedRun>,
    cancel: Arc<AtomicBool>,
    service: Arc<dyn FontServicePort>,
    catalogs: Entity<FontCatalogsEntity>,
    settings: Option<Entity<SettingsEntity>>,
    i18n: Option<Entity<I18nEntity>>,
    workspace: Option<Entity<WorkspaceEntity>>,
    media: Option<Entity<MediaSessionEntity>>,
}

impl EventEmitter<FontCollectorEvent> for FontCollectorEntity {}

impl FontCollectorEntity {
    pub fn new(
        service: Arc<dyn FontServicePort>,
        catalogs: Entity<FontCatalogsEntity>,
        settings: Option<Entity<SettingsEntity>>,
        i18n: Option<Entity<I18nEntity>>,
        workspace: Option<Entity<WorkspaceEntity>>,
        media: Option<Entity<MediaSessionEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut this = Self {
            visible: false,
            stage: CollectorStage::Options,
            action: CollectorAction::Check,
            from_mkv: false,
            use_subs_directory: false,
            path_text: String::new(),
            path_chosen: false,
            log_text: String::new(),
            rows: Vec::new(),
            faces_to_check: 0,
            files_to_write: 0,
            files_copied_instead: 0,
            attach_warnings: Vec::new(),
            outcome_text: String::new(),
            videos_left_out: String::new(),
            outcome_failed: false,
            review_text: String::new(),
            output_folder: None,
            documents: Vec::new(),
            staged: None,
            cancel: Arc::default(),
            service,
            catalogs,
            settings,
            i18n,
            workspace,
            media,
        };
        this.load_options(cx);
        this
    }

    pub fn set_font_service(&mut self, service: Arc<dyn FontServicePort>) {
        self.service = service;
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn stage(&self) -> CollectorStage {
        self.stage
    }

    /// What the collection under review will do, whatever is picked for the next one.
    pub fn review_action(&self) -> CollectorAction {
        self.staged
            .as_ref()
            .map_or(self.action, |run| run.target.action)
    }

    pub fn action(&self) -> CollectorAction {
        self.action
    }

    pub fn from_mkv(&self) -> bool {
        self.from_mkv
    }

    /// Whether the loaded video is an MKV file whose fonts this action can take.
    pub fn from_mkv_enabled(&self, cx: &App) -> bool {
        self.action != CollectorAction::Attach
            && self
                .video_path(cx)
                .is_some_and(|p| fonts_from_mkv_enabled(&p.to_string_lossy()))
    }

    pub fn use_subs_directory(&self) -> bool {
        self.use_subs_directory
    }

    pub fn path_text(&self) -> &str {
        &self.path_text
    }

    pub fn log_text(&self) -> &str {
        &self.log_text
    }

    pub fn rows(&self) -> &[CollectorRowView] {
        &self.rows
    }

    /// How many faces the running check lists in all; 0 until the first one is checked.
    pub fn faces_to_check(&self) -> usize {
        self.faces_to_check
    }

    /// Number of font files the last check found to write.
    pub fn files_to_write(&self) -> usize {
        self.files_to_write
    }

    /// How many of [`Self::files_to_write`] a Link run copies because they have no file to link to.
    pub fn files_copied_instead(&self) -> usize {
        self.files_copied_instead
    }

    pub fn attach_warnings(&self) -> &[String] {
        &self.attach_warnings
    }

    /// What the last Copy, Link, Zip or Attach run did; empty before one.
    pub fn outcome_text(&self) -> &str {
        &self.outcome_text
    }

    pub fn outcome_failed(&self) -> bool {
        self.outcome_failed
    }

    pub fn review_text(&self) -> &str {
        &self.review_text
    }

    /// True while the staged review misses fonts, so applying it needs the user's acknowledgement.
    pub fn review_incomplete(&self) -> bool {
        matches!(
            &self.staged,
            Some(StagedRun { collected: Collected::Subtitles(review), .. }) if !review.complete()
        )
    }

    /// The folder the last Copy, Link or Zip run wrote to, if any.
    pub fn output_folder(&self) -> Option<&Path> {
        self.output_folder.as_deref()
    }

    pub fn action_hint(&self, cx: &App) -> String {
        let id = match self.action {
            CollectorAction::Check => "fonts-lists-the-fonts-the-subtitles",
            CollectorAction::CopyToFolder => "fonts-copies-each-font-file-the",
            CollectorAction::LinkToFolder => "fonts-links-each-font-file-the",
            CollectorAction::Zip => "fonts-puts-each-font-file-the",
            CollectorAction::Attach => "fonts-adds-each-font-file-the",
        };
        let mut hint = self.tr(id, cx);
        if self.action == CollectorAction::LinkToFolder && self.takes_from_mkv(cx) {
            hint.push('\n');
            hint.push_str(&self.tr("fonts-fonts-from-the-mkv-file", cx));
        }
        hint
    }

    /// Starts afresh, or shows a run its dialog was closed on.
    pub fn open(&mut self, cx: &mut Context<Self>) {
        if self.visible {
            return;
        }
        self.load_options(cx);
        self.visible = true;
        self.clear_run();
        self.output_folder = None;
        cx.emit(FontCollectorEvent::Opened);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.staged = None;
        cx.emit(FontCollectorEvent::Closed);
        cx.notify();
    }

    /// Asks the running check or write to stop.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn load_options(&mut self, cx: &App) {
        let Some(settings) = &self.settings else {
            return;
        };
        let store = settings.read(cx);
        self.action = action_from_setting(store.integer(ids::FONT_COLLECTOR_ACTION, WindowId(0)));
        self.from_mkv = store.boolean(ids::FONT_COLLECTOR_FROM_MKV, WindowId(0));
        self.use_subs_directory =
            store.boolean(ids::FONT_COLLECTOR_USE_SUBS_DIRECTORY, WindowId(0));
        self.path_chosen = false;
        self.path_text = self
            .active_document(cx)
            .and_then(|(id, _)| project_font_folders(id, cx).into_iter().next())
            .map_or_else(
                || store.text(ids::FONT_COLLECTOR_DIRECTORY, WindowId(0)),
                |folder| folder.to_string_lossy().into_owned(),
            );
    }

    fn store(&self, id: &str, value: SettingValue, cx: &mut Context<Self>) {
        if let Some(settings) = &self.settings {
            settings.update(cx, |store, cx| {
                let _ = store.set(id, value, cx);
            });
        }
    }

    pub fn set_action(&mut self, action: CollectorAction, cx: &mut Context<Self>) {
        self.action = action;
        let value = SettingValue::Int(setting_from_action(action));
        self.store(ids::FONT_COLLECTOR_ACTION, value, cx);
        cx.notify();
    }

    pub fn set_from_mkv(&mut self, from_mkv: bool, cx: &mut Context<Self>) {
        self.from_mkv = from_mkv;
        let value = SettingValue::Bool(from_mkv);
        self.store(ids::FONT_COLLECTOR_FROM_MKV, value, cx);
        cx.notify();
    }

    pub fn set_use_subs_directory(&mut self, use_subs: bool, cx: &mut Context<Self>) {
        self.use_subs_directory = use_subs;
        let value = SettingValue::Bool(use_subs);
        self.store(ids::FONT_COLLECTOR_USE_SUBS_DIRECTORY, value, cx);
        cx.notify();
    }

    pub fn set_path_text(&mut self, path: impl Into<String>, cx: &mut Context<Self>) {
        let path = path.into();
        self.path_chosen |= path != self.path_text;
        self.path_text = path;
        cx.notify();
    }

    fn takes_from_mkv(&self, cx: &App) -> bool {
        self.from_mkv && self.from_mkv_enabled(cx)
    }

    /// Checks the fonts of the active subtitles, of all tabs, or of the loaded MKV file.
    /// `replace` is the archive of a [`CollectorStop::ArchiveExists`] that the user agreed to replace.
    pub fn start(
        &mut self,
        all_tabs: bool,
        replace: Option<&Path>,
        cx: &mut Context<Self>,
    ) -> Result<(), CollectorStop> {
        if self.stage == CollectorStage::Running {
            return Ok(());
        }
        let refuse = |this: &Self, id: &str, cx: &App| CollectorStop::Refused {
            message: this.tr(id, cx),
            path_needed: false,
        };
        let action = self.action;
        let from_mkv = self.takes_from_mkv(cx);
        let active = self.active_document(cx);
        self.clear_run();
        if action == CollectorAction::Attach
            && !active
                .as_ref()
                .is_some_and(|(_, session)| session.read(cx).parts().format == SubtitleFormat::Ass)
        {
            return Err(refuse(self, "fonts-attachments-need-ass-subtitles", cx));
        }
        let destination = if writes_files(action) {
            if self.path_chosen {
                let path = SettingValue::Text(self.path_text.clone());
                self.store(ids::FONT_COLLECTOR_DIRECTORY, path, cx);
            }
            self.destination(from_mkv, active.as_ref().map(|(id, _)| *id), cx)?
        } else {
            PathBuf::new()
        };
        let replace_archive = replace == Some(destination.as_path());
        if action == CollectorAction::Zip && is_taken(&destination) && !replace_archive {
            return Err(CollectorStop::ArchiveExists(destination));
        }
        let target = RunTarget {
            action,
            destination,
            subtitles: active.as_ref().map(|(id, _)| *id),
            replace_archive,
        };
        if from_mkv {
            self.check_matroska(target, all_tabs, cx);
            return Ok(());
        }
        self.documents = self.documents_to_check(
            all_tabs && action != CollectorAction::Attach,
            active.map(|(id, _)| id),
            cx,
        );
        if self.documents.is_empty() {
            return Err(refuse(self, "fonts-no-subtitles-loaded-load-subtitles", cx));
        }
        self.check_subtitles(target, cx);
        Ok(())
    }

    fn destination(
        &self,
        from_mkv: bool,
        active: Option<DocumentId>,
        cx: &App,
    ) -> Result<PathBuf, CollectorStop> {
        let folder_name = self.tr("fonts-fonts-67d15136", cx);
        let source = if from_mkv {
            self.video_path(cx)
        } else {
            let workspace = self.workspace.as_ref().map(|w| w.read(cx));
            workspace
                .zip(active)
                .and_then(|(w, id)| w.destination(id))
                .map(Path::to_path_buf)
        };
        let place = if self.use_subs_directory {
            CollectorPlace::Beside {
                file: source.as_deref(),
                folder_name: &folder_name,
            }
        } else {
            CollectorPlace::Typed(&self.path_text)
        };
        place
            .resolve(self.action == CollectorAction::Zip)
            .map_err(|problem| {
                let id = match (problem, self.action) {
                    (PlaceProblem::NoFileToWriteBeside, _) => {
                        "fonts-no-subtitles-loaded-load-subtitles"
                    }
                    (PlaceProblem::NotAbsolute, _) => "fonts-the-save-path-is-not",
                    (_, CollectorAction::LinkToFolder) => {
                        "fonts-select-the-folder-where-you-d0a75107"
                    }
                    (_, CollectorAction::Zip) => "fonts-choose-a-name-for-the",
                    _ => "fonts-select-the-folder-where-you-f0945e13",
                };
                CollectorStop::Refused {
                    message: self.tr(id, cx),
                    path_needed: problem != PlaceProblem::NoFileToWriteBeside,
                }
            })
    }

    fn documents_to_check(
        &self,
        all_tabs: bool,
        active: Option<DocumentId>,
        cx: &App,
    ) -> Vec<(i32, DocumentId, SubtitleDocument)> {
        let Some(workspace) = self.workspace.as_ref().map(|w| w.read(cx)) else {
            return Vec::new();
        };
        (0..)
            .zip(workspace.open_documents())
            .filter(|(_, id)| all_tabs || Some(**id) == active)
            .filter_map(|(tab, &id)| {
                let session = workspace.session_entity(id)?;
                Some((tab, id, session.read(cx).document().clone()))
            })
            .collect()
    }

    fn check_subtitles(&mut self, target: RunTarget, cx: &mut Context<Self>) {
        let font_folders: BTreeSet<PathBuf> = self
            .documents
            .iter()
            .flat_map(|(_, id, _)| project_font_folders(*id, cx))
            .collect();
        let job = CheckJob {
            service: Arc::clone(&self.service),
            action: target.action,
            documents: self
                .documents
                .iter()
                .map(|(tab, _, document)| (*tab, document.clone()))
                .collect(),
            font_folders: font_folders.into_iter().collect(),
            fonts: self.catalogs.read(cx).environment().external_fonts,
            videos: self
                .documents
                .iter()
                .filter_map(|(_, id, _)| self.catalogs.read(cx).video(*id, cx))
                .collect(),
        };
        let (faces, checked) = mpsc::channel();
        self.run(
            move |cancel| job.run(cancel, &faces),
            move |this, review, took, cx| this.subtitles_checked(target, review, took, cx),
            cx,
        );
        let run = Arc::clone(&self.cancel);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_INTERVAL).await;
                let running = this.update(cx, |this, cx| this.show_progress(&run, &checked, cx));
                if !matches!(running, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Lists the faces `run` checked so far; false once it has ended.
    fn show_progress(
        &mut self,
        run: &Arc<AtomicBool>,
        checked: &mpsc::Receiver<(UsedFace, usize)>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.stage != CollectorStage::Running || !Arc::ptr_eq(run, &self.cancel) {
            return false;
        }
        for (face, total) in checked.try_iter() {
            self.faces_to_check = total;
            let row = self.row(&face, String::new());
            self.rows.push(row);
            cx.notify();
        }
        true
    }

    fn check_matroska(&mut self, target: RunTarget, all_tabs: bool, cx: &mut Context<Self>) {
        let mut videos = if all_tabs {
            self.tab_videos(cx)
        } else {
            Vec::new()
        };
        if videos.is_empty() {
            videos.extend(self.video_path(cx));
        }
        self.run(
            move |cancel| {
                let limits = AttachmentReadLimits::default();
                read_matroska_font_tabs(&EbmlAttachmentReader, &videos, limits, cancel)
            },
            move |this, tabs, took, cx| this.matroska_checked(target, tabs, took, cx),
            cx,
        );
    }

    /// Every open tab's video, in the tabs' order; one that several tabs have is listed once.
    fn tab_videos(&self, cx: &App) -> Vec<PathBuf> {
        let documents = self
            .workspace
            .as_ref()
            .map_or(&[][..], |workspace| workspace.read(cx).open_documents());
        let catalogs = self.catalogs.read(cx);
        let mut listed = BTreeSet::new();
        documents
            .iter()
            .filter_map(|&document| catalogs.video(document, cx))
            .filter(|video| listed.insert(video.clone()))
            .collect()
    }

    fn run<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&AtomicBool) -> T + Send + 'static,
        done: impl FnOnce(&mut Self, T, Duration, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Arc::clone(&cancel);
        self.set_stage(CollectorStage::Running, cx);
        let started = Instant::now();
        let work = cx.background_executor().spawn(async move { work(&cancel) });
        cx.spawn(async move |this, cx| {
            let out = work.await;
            let _ = this.update(cx, |this, cx| done(this, out, started.elapsed(), cx));
        })
        .detach();
    }

    fn subtitles_checked(
        &mut self,
        target: RunTarget,
        review: Result<CollectorReview, FontError>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let review = match review {
            Ok(review) if !review.retrieve_failed => review,
            stopped => {
                let id = match stopped {
                    Ok(_) => "fonts-cannot-retrieve-the-font-file",
                    Err(FontError::Cancelled) => "fonts-cancelled-nothing-was-written",
                    Err(_) => "fonts-the-subtitle-renderer-is-not",
                };
                self.nothing_written(id, took, cx);
                return;
            }
        };
        self.faces_to_check = review.faces.len();
        self.files_to_write = review.files.len();
        if target.action == CollectorAction::LinkToFolder {
            let no_file = |file: &&CollectedFile| file.path.is_empty();
            self.files_copied_instead = review.files.iter().filter(no_file).count();
        }
        if target.action == CollectorAction::Attach {
            self.attach_warnings = self.warnings_for(&review.files, cx);
        }
        let shown_by = other_renderer(cx);
        let (rows, log_text) = self.with_text(cx, |text| {
            let rows = review
                .faces
                .iter()
                .map(|face| {
                    let block = family_block(&review.found, &review.not_found, &face.family);
                    self.row(
                        face,
                        block.map_or_else(String::new, |b| log::family_notes(text, b)),
                    )
                })
                .collect();
            let mut out = log::retrieved(text, &review);
            out.push_str(&log::families(text, &review.found, &review.not_found));
            out.push_str(&log::renderer_check(text, &review, shown_by.as_deref()));
            if target.action == CollectorAction::Check {
                let result = FontCollector::new(self.service.as_ref(), None).result(&review);
                out.push_str(&log::outcome(text, &review, &result, ""));
                out.push_str(&log::finished_in(text, took));
            }
            (rows, out)
        });
        self.rows = rows;
        self.log_text = log_text;
        if target.action == CollectorAction::Check {
            self.set_stage(CollectorStage::Done, cx);
        } else {
            self.stage_run(target, Collected::Subtitles(Box::new(review)), took, cx);
        }
    }

    fn matroska_checked(
        &mut self,
        target: RunTarget,
        tabs: Option<Vec<MatroskaFontTab>>,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let Some(tabs) = tabs else {
            self.nothing_written("fonts-cancelled-nothing-was-written", took, cx);
            return;
        };
        if let [tab] = &tabs[..]
            && let Some(id) = log::left_out(tab.status)
        {
            self.nothing_written(id, took, cx);
            return;
        }
        self.videos_left_out = self.with_text(cx, |text| log::videos_left_out(text, &tabs));
        let app: &App = cx;
        let named = |video: &str| self.say("fonts-video", &[video], app);
        let rows: Vec<CollectorRowView> = tabs
            .iter()
            .flat_map(|tab| tab.fonts.iter().map(move |font| (tab, font)))
            .map(|(tab, font)| CollectorRowView {
                family: font.name.clone(),
                bold: 400,
                italic: false,
                state: CollectorRowState::Found,
                file: font.name.clone(),
                from_video: false,
                lines: 0,
                notes: named(&tab.video_path),
                simulated_bold: false,
                simulated_italic: false,
                first_use: None,
            })
            .collect();
        self.files_to_write = rows.len();
        self.rows = rows;
        self.log_text.clone_from(&self.videos_left_out);
        if target.action == CollectorAction::Check || self.rows.is_empty() {
            self.set_stage(CollectorStage::Done, cx);
            return;
        }
        let tab = MatroskaFontTab {
            video_path: String::new(),
            status: MatroskaFontTabStatus::Fonts,
            fonts: tabs.into_iter().flat_map(|tab| tab.fonts).collect(),
        };
        self.stage_run(target, Collected::Matroska(tab), took, cx);
    }

    fn stage_run(
        &mut self,
        target: RunTarget,
        collected: Collected,
        checked_in: Duration,
        cx: &mut Context<Self>,
    ) {
        let place = target.destination.to_string_lossy();
        self.review_text = match target.action {
            CollectorAction::Attach => {
                let subtitles = self.subtitles_name(target.subtitles, cx);
                self.say("fonts-ready-to-attach-to-513c89eb", &[&subtitles], cx)
            }
            CollectorAction::Zip => self.say("fonts-ready-to-write", &[&place], cx),
            CollectorAction::LinkToFolder => {
                self.say("fonts-ready-to-link-into-faed4343", &[&place], cx)
            }
            _ => self.say("fonts-ready-to-copy-to-a2467d8f", &[&place], cx),
        };
        self.staged = Some(StagedRun {
            target,
            collected,
            checked_in,
        });
        self.set_stage(CollectorStage::Review, cx);
    }

    fn nothing_written(&mut self, id: &str, took: Duration, cx: &mut Context<Self>) {
        self.rows.clear();
        self.log_text = self.with_text(cx, |text| {
            format!(
                "{}\n{}",
                log::say(text, id, &[]),
                log::finished_in(text, took)
            )
        });
        self.set_stage(CollectorStage::Done, cx);
    }

    /// The files or attachments the staged run would replace, to ask about before [`Self::apply`].
    fn conflict(&self, cx: &App) -> Option<CollectorConflict> {
        let StagedRun {
            target, collected, ..
        } = self.staged.as_ref()?;
        let names: Vec<&str> = match collected {
            Collected::Subtitles(review) => review.files.iter().map(|f| f.name.as_str()).collect(),
            Collected::Matroska(tab) => tab.fonts.iter().map(|f| f.name.as_str()).collect(),
        };
        match target.action {
            CollectorAction::Check => None,
            CollectorAction::Zip => (!target.replace_archive && is_taken(&target.destination))
                .then(|| CollectorConflict::Archive(target.destination.clone())),
            CollectorAction::CopyToFolder | CollectorAction::LinkToFolder => {
                let existing = existing_files(&target.destination, names);
                (!existing.is_empty()).then(|| CollectorConflict::Files {
                    place: target.destination.to_string_lossy().into_owned(),
                    names: existing,
                })
            }
            CollectorAction::Attach => {
                let session = self.session(target.subtitles?, cx)?;
                let attached: BTreeSet<Vec<u8>> = attachments(session.read(cx).parts())
                    .into_iter()
                    .filter(|a| a.kind == AttachmentKind::Font)
                    .map(|a| a.name)
                    .collect();
                let existing: BTreeSet<String> = names
                    .into_iter()
                    .filter(|name| {
                        attached.contains(&attachment_name(AttachmentKind::Font, name.as_bytes()))
                    })
                    .map(str::to_owned)
                    .collect();
                (!existing.is_empty()).then(|| CollectorConflict::Attached {
                    place: self.subtitles_name(target.subtitles, cx),
                    names: existing.into_iter().collect(),
                })
            }
        }
    }

    /// Writes the staged fonts, replacing what [`Self::conflict`] lists unless `keep_existing`.
    /// Does nothing for an incomplete collection that wasn't `acknowledged`. Returns what it would
    /// replace, and writes nothing, unless that is exactly the `answered` conflict.
    pub fn apply(
        &mut self,
        acknowledged: bool,
        answered: Option<&CollectorConflict>,
        keep_existing: bool,
        cx: &mut Context<Self>,
    ) -> Option<CollectorConflict> {
        if self.stage != CollectorStage::Review || (self.review_incomplete() && !acknowledged) {
            return None;
        }
        let conflict = self.conflict(cx);
        if conflict.is_some() && conflict.as_ref() != answered {
            return conflict;
        }
        let kept = match conflict {
            Some(
                CollectorConflict::Files { names, .. } | CollectorConflict::Attached { names, .. },
            ) if keep_existing => names,
            _ => Vec::new(),
        };
        let StagedRun {
            target,
            mut collected,
            checked_in,
        } = self.staged.take()?;
        match &mut collected {
            Collected::Subtitles(review) => review.files.retain(|f| !kept.contains(&f.name)),
            Collected::Matroska(tab) => tab.fonts.retain(|f| !kept.contains(&f.name)),
        }
        let service = Arc::clone(&self.service);
        if target.action == CollectorAction::Attach {
            let started = Instant::now();
            let session = target.subtitles.and_then(|id| self.session(id, cx));
            let written = {
                let mut output = AttachOutput {
                    files: Vec::new(),
                    attach: |files: &[AttachmentFile]| {
                        session
                            .as_ref()
                            .is_some_and(|session| attach_fonts(session, files, cx))
                    },
                };
                let never = AtomicBool::new(false);
                write(collected, &mut output, service.as_ref(), &never)
            };
            self.written(target, &kept, written, checked_in + started.elapsed(), cx);
            return None;
        }
        let destination = target.destination.clone();
        let zip = target.action == CollectorAction::Zip;
        self.run(
            move |cancel| {
                if zip {
                    let mut output = ZipCollectorOutput::new(destination);
                    write(collected, &mut output, service.as_ref(), cancel)
                } else {
                    let mut output = FolderCollectorOutput::new(destination);
                    write(collected, &mut output, service.as_ref(), cancel)
                }
            },
            move |this, written, took, cx| {
                this.written(target, &kept, written, checked_in + took, cx);
            },
            cx,
        );
        None
    }

    fn written(
        &mut self,
        target: RunTarget,
        kept: &[String],
        written: Written,
        took: Duration,
        cx: &mut Context<Self>,
    ) {
        let subtitles = self.subtitles_name(target.subtitles, cx);
        let mut rows = std::mem::take(&mut self.rows);
        let shown_by = other_renderer(cx);
        let (log_text, outcome, failed) = self.with_text(cx, |text| {
            let mut out = self.videos_left_out.clone();
            let (outcome, failed) = match &written {
                Written::Subtitles(review, result) => {
                    out.push_str(&log::retrieved(text, review));
                    if !result.path_not_available {
                        out.push_str(&log::families(text, &result.found, &result.not_found));
                        out.push_str(&log::kept(text, target.action, kept));
                        out.push_str(&log::renderer_check(text, review, shown_by.as_deref()));
                    }
                    mark_result(&mut rows, text, result);
                    let outcome = log::outcome(text, review, result, &subtitles);
                    (outcome, !result.complete)
                }
                Written::Matroska(fonts, saved) => {
                    for (index, font) in fonts.iter().enumerate() {
                        let ok = saved.saved.get(index).copied().unwrap_or(false);
                        let id = if ok {
                            "fonts-saved-a-font-named"
                        } else {
                            "fonts-cannot-save-font-named"
                        };
                        let said = log::say(text, id, &[&font.name]);
                        out.push_str(&said);
                        out.push('\n');
                        if !ok {
                            for row in rows.iter_mut().filter(|row| row.file == font.name) {
                                row.state = CollectorRowState::NotWritten(said.clone());
                            }
                        }
                    }
                    out.push_str(&log::kept(text, target.action, kept));
                    let failed = saved.saved.len() < fonts.len() || saved.saved.contains(&false);
                    (log::matroska_outcome(text, fonts, saved), failed)
                }
            };
            out.push_str(&outcome);
            out.push_str(&log::finished_in(text, took));
            let kept = log::kept(text, target.action, kept);
            let outcome = format!("{}{kept}{outcome}", self.videos_left_out);
            (out, outcome.trim_end().replace('\n', " "), failed)
        });
        self.rows = rows;
        self.log_text = log_text;
        self.outcome_text = outcome;
        self.outcome_failed = failed;
        self.output_folder = match target.action {
            CollectorAction::Zip => target.destination.parent().map(Path::to_path_buf),
            CollectorAction::Attach => None,
            _ => Some(target.destination),
        };
        self.set_stage(CollectorStage::Done, cx);
    }

    /// Goes to the first line that uses the font of row `index`.
    pub fn choose_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some((id, line)) = self.rows.get(index).and_then(|row| row.first_use) else {
            return;
        };
        let Some(workspace) = self.workspace.clone() else {
            return;
        };
        workspace.update(cx, |ws, cx| {
            ws.set_active(id, cx);
        });
        if let Some(session) = self.session(id, cx) {
            session.update(cx, |session, cx| {
                session.navigate_to(line, cx);
            });
        }
    }

    fn row(&self, face: &UsedFace, notes: String) -> CollectorRowView {
        let state = match face.status {
            UsedFaceStatus::Found => CollectorRowState::Found,
            UsedFaceStatus::Simulated => CollectorRowState::Simulated,
            UsedFaceStatus::Missing => CollectorRowState::Missing,
        };
        let (tab, line) = face.first_use;
        let first_use = usize::try_from(line).ok().and_then(|line| {
            let (_, id, document) = self.documents.iter().find(|(t, _, _)| *t == tab)?;
            Some((*id, document.lines().nth(line)?.as_arc().id))
        });
        CollectorRowView {
            family: face.family.clone(),
            bold: face.bold,
            italic: face.italic,
            state,
            file: face.file.clone(),
            from_video: is_from_video(&face.attachment),
            lines: face.lines.max(0) as usize,
            notes,
            simulated_bold: face.simulated_bold,
            simulated_italic: face.simulated_italic,
            first_use,
        }
    }

    fn warnings_for(&self, files: &[CollectedFile], cx: &App) -> Vec<String> {
        let attached = self.documents.first().map_or(0, |(_, _, document)| {
            attachments(document.parts())
                .iter()
                .map(|a| a.decoded_size as u64)
                .sum()
        });
        let files: Vec<AttachmentFile> = files
            .iter()
            .filter_map(|file| {
                Some(AttachmentFile {
                    name: file.name.clone(),
                    bytes: file.bytes.as_ref()?.to_vec(),
                })
            })
            .collect();
        self.with_text(cx, |text| log::attach_warnings(text, attached, &files))
    }

    fn clear_run(&mut self) {
        self.stage = CollectorStage::Options;
        self.rows.clear();
        self.log_text.clear();
        self.faces_to_check = 0;
        self.files_to_write = 0;
        self.files_copied_instead = 0;
        self.attach_warnings.clear();
        self.outcome_text.clear();
        self.videos_left_out.clear();
        self.outcome_failed = false;
        self.review_text.clear();
        self.documents.clear();
        self.staged = None;
    }

    fn set_stage(&mut self, stage: CollectorStage, cx: &mut Context<Self>) {
        self.stage = stage;
        cx.emit(FontCollectorEvent::StageChanged(stage));
        cx.notify();
    }

    fn video_path(&self, cx: &App) -> Option<PathBuf> {
        let media = self.media.as_ref()?.read(cx);
        media.timeline().video_path().map(Path::to_path_buf)
    }

    fn session(&self, id: DocumentId, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        self.workspace.as_ref()?.read(cx).session_entity(id)
    }

    fn active_document(&self, cx: &App) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
        let workspace = self.workspace.as_ref()?.read(cx);
        let id = workspace.active_document()?;
        Some((id, workspace.session_entity(id)?))
    }

    fn subtitles_name(&self, id: Option<DocumentId>, cx: &App) -> String {
        let workspace = self.workspace.as_ref().map(|w| w.read(cx));
        workspace
            .zip(id)
            .and_then(|(w, id)| {
                let file = w.destination(id).and_then(Path::file_name);
                file.map(|name| name.to_string_lossy().into_owned())
                    .or_else(|| w.title(id).map(str::to_owned))
            })
            .unwrap_or_else(|| self.tr("documents-untitled", cx))
    }

    fn with_text<R>(&self, cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
        match &self.i18n {
            Some(i18n) => f(i18n.read(cx).runtime()),
            None => f(&I18n::bundled()),
        }
    }

    fn tr(&self, id: &str, cx: &App) -> String {
        self.say(id, &[], cx)
    }

    fn say(&self, id: &str, args: &[&str], cx: &App) -> String {
        self.with_text(cx, |text| log::say(text, id, args))
    }
}

struct CheckJob {
    service: Arc<dyn FontServicePort>,
    action: CollectorAction,
    documents: Vec<(i32, SubtitleDocument)>,
    font_folders: Vec<PathBuf>,
    fonts: Vec<FontAttachment>,
    videos: BTreeSet<PathBuf>,
}

impl CheckJob {
    fn run(
        self,
        cancel: &AtomicBool,
        faces: &mpsc::Sender<(UsedFace, usize)>,
    ) -> Result<CollectorReview, FontError> {
        let documents: Vec<_> = self
            .documents
            .iter()
            .map(|(tab, document)| {
                let ass = document.parts().format == SubtitleFormat::Ass;
                CollectorDocument {
                    tab: *tab,
                    ass,
                    script: if ass {
                        encode_ass(document.parts(), SaveOptions::default())
                    } else {
                        Vec::new()
                    },
                    document: Some(document),
                }
            })
            .collect();
        let mut fonts: Vec<_> = self.videos.iter().flat_map(|v| video_fonts(v)).collect();
        fonts.extend(FolderFonts::load(self.font_folders).fonts);
        fonts.extend(self.fonts);
        let read: FileReader = Arc::new(|path| std::fs::read(path).ok().map(Arc::from));
        FontCollector::new(self.service.as_ref(), Some(read)).prepare(
            &documents,
            self.action,
            Some(cancel),
            fonts,
            Some(&mut |face: &UsedFace, _, total| {
                let _ = faces.send((face.clone(), total));
            }),
        )
    }
}

/// The fonts attached to `video`, named as if it were a folder so it shows where they come from.
fn video_fonts(video: &Path) -> Vec<FontAttachment> {
    if !is_mkv_extension(&video.to_string_lossy()) {
        return Vec::new();
    }
    let limits = AttachmentReadLimits::default();
    usable_matroska_fonts(&EbmlAttachmentReader, video, limits)
        .into_iter()
        .map(|font| FontAttachment {
            name: video.join(font.name).to_string_lossy().into_owned(),
            bytes: font.data,
        })
        .collect()
}

/// The name of the renderer that the video shows the subtitles with, when the check can't speak for it.
#[derive(Default)]
pub struct OtherVideoRenderer(pub Option<String>);

impl Global for OtherVideoRenderer {}

fn other_renderer(cx: &App) -> Option<String> {
    cx.try_global::<OtherVideoRenderer>()?.0.clone()
}

fn is_from_video(attachment: &str) -> bool {
    let video = Path::new(attachment).parent();
    video.is_some_and(|video| is_mkv_extension(&video.to_string_lossy()))
}

fn write(
    collected: Collected,
    output: &mut dyn CollectorOutput,
    service: &dyn FontServicePort,
    cancel: &AtomicBool,
) -> Written {
    match collected {
        Collected::Subtitles(review) => {
            let result =
                FontCollector::new(service, None).apply(&review, output, true, Some(cancel));
            Written::Subtitles(review, result)
        }
        Collected::Matroska(tab) => {
            let saved = save_matroska_fonts(std::slice::from_ref(&tab), output, Some(cancel));
            Written::Matroska(tab.fonts, saved.into_iter().next().unwrap_or_default())
        }
    }
}

struct AttachOutput<F> {
    files: Vec<AttachmentFile>,
    attach: F,
}

impl<F: FnMut(&[AttachmentFile]) -> bool> CollectorOutput for AttachOutput<F> {
    fn open(&mut self) -> bool {
        true
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> bool {
        self.files.push(AttachmentFile {
            name: name.to_owned(),
            bytes: bytes.to_vec(),
        });
        true
    }

    fn link(&mut self, _name: &str, _target: &str) -> bool {
        false
    }

    fn label(&mut self, _utf8_text: &str) -> bool {
        true
    }

    fn unlabel(&mut self) -> bool {
        true
    }

    fn commit(&mut self) -> bool {
        (self.attach)(&self.files)
    }

    fn discard(&mut self) {
        self.files.clear();
    }
}

/// Attaches all of `files` or none, as one undo step, replacing fonts attached under the same name.
fn attach_fonts(
    session: &Entity<DocumentSessionEntity>,
    files: &[AttachmentFile],
    cx: &mut Context<FontCollectorEntity>,
) -> bool {
    let attach = |document: &mut SubtitleDocument| {
        files.iter().all(|file| {
            let name = attachment_name(AttachmentKind::Font, file.name.as_bytes());
            let attached = attachments(document.parts());
            for (index, old) in attached.iter().enumerate().rev() {
                if old.kind == AttachmentKind::Font && old.name == name {
                    document.remove_attachment(index);
                }
            }
            document.add_attachment(AttachmentKind::Font, &name, &file.bytes)
        })
    };
    session.update(cx, |session, cx| {
        let mut run = || {
            let revision = session.session().revision();
            let command = Command::new(b"Attach fonts", revision, BTreeSet::new(), true, attach);
            session.run(command, cx)
        };
        // MUST KILL: `run` commits a pending line edit first, which makes the revision above stale.
        match run() {
            Err(CommandRefusal::StaleRevision) => run().is_ok(),
            done => done.is_ok(),
        }
    })
}

fn project_font_folders(document: DocumentId, cx: &App) -> Vec<PathBuf> {
    document_project(document, cx)
        .map(|project| ProjectFile::open(&project.root).font_folders())
        .unwrap_or_default()
}

fn family_block<'a>(
    found: &'a BTreeMap<String, Block>,
    not_found: &'a BTreeMap<String, Block>,
    family: &str,
) -> Option<&'a Block> {
    found.get(family).or_else(|| not_found.get(family))
}

/// Puts what `result` says about each file on the rows that use it.
fn mark_result(rows: &mut [CollectorRowView], text: &I18n, result: &CollectorResult) {
    for row in rows.iter_mut() {
        if let Some(block) = family_block(&result.found, &result.not_found, &row.family) {
            row.notes = log::family_notes(text, block);
        }
    }
    let blocks = result.found.values().chain(result.not_found.values());
    for note in blocks.flat_map(|block| &block.warnings) {
        let reason = match note.kind {
            NoteKind::CannotLink if cfg!(windows) => {
                log::say(text, "fonts-couldn-t-link-turn-on", &[])
            }
            NoteKind::CannotLink => log::say(text, "fonts-couldn-t-link", &[]),
            NoteKind::CannotCopy | NoteKind::CannotZip | NoteKind::CannotAttach => {
                log::note_text(text, note)
            }
            _ => continue,
        };
        let by_file = rows.iter().any(|row| row.file == note.a);
        for row in rows.iter_mut() {
            if (by_file && row.file == note.a) || (!by_file && row.family == note.family) {
                row.state = CollectorRowState::NotWritten(reason.clone());
            }
        }
    }
}

fn writes_files(action: CollectorAction) -> bool {
    matches!(
        action,
        CollectorAction::CopyToFolder | CollectorAction::LinkToFolder | CollectorAction::Zip
    )
}

fn action_from_setting(v: i64) -> CollectorAction {
    match v {
        1 => CollectorAction::CopyToFolder,
        2 => CollectorAction::Zip,
        3 => CollectorAction::LinkToFolder,
        4 => CollectorAction::Attach,
        _ => CollectorAction::Check,
    }
}

fn setting_from_action(action: CollectorAction) -> i64 {
    match action {
        CollectorAction::Check => 0,
        CollectorAction::CopyToFolder => 1,
        CollectorAction::Zip => 2,
        CollectorAction::LinkToFolder => 3,
        CollectorAction::Attach => 4,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_seams::NoopFontResolver;

    use super::*;
    use crate::FallbackFontService;

    #[gpui::test]
    fn agreeing_to_replace_one_archive_never_covers_another(cx: &mut TestAppContext) {
        let folder =
            std::env::temp_dir().join(format!("hikari-replace-archive-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let (asked, other) = (folder.join("asked.zip"), folder.join("other.zip"));
        fs::write(&asked, "asked").unwrap();
        fs::write(&other, "other").unwrap();

        let service: Arc<dyn FontServicePort> =
            Arc::new(FallbackFontService::new(Arc::new(NoopFontResolver)));
        let collector = cx.update(|cx| {
            let catalogs = cx.new(|cx| {
                let service = Arc::clone(&service);
                FontCatalogsEntity::new(folder.clone(), service, None, None, None, cx)
            });
            cx.new(|cx| FontCollectorEntity::new(service, catalogs, None, None, None, None, cx))
        });
        collector.update(cx, |c, cx| {
            c.set_action(CollectorAction::Zip, cx);
            c.set_path_text(folder.join("asked").to_string_lossy(), cx);
            let stop = CollectorStop::ArchiveExists(asked.clone());
            assert_eq!(c.start(false, None, cx), Err(stop.clone()));

            c.stage = CollectorStage::Review;
            c.set_path_text(other.to_string_lossy(), cx);
            let other_stop = CollectorStop::ArchiveExists(other.clone());
            assert_eq!(c.start(false, Some(&asked), cx), Err(other_stop));
            assert_eq!(c.stage, CollectorStage::Options);

            c.set_path_text(asked.to_string_lossy(), cx);
            let agreed = c.start(false, Some(&asked), cx);
            assert!(matches!(agreed, Err(CollectorStop::Refused { .. })));
            assert_eq!(c.start(false, None, cx), Err(stop));
        });
        let _ = fs::remove_dir_all(&folder);
    }
}
