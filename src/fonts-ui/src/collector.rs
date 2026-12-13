use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use gpui::{
    App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px,
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{Command, DocumentId, LineId};
use hikari_fonts::{
    Block, BlockHeader, CollectorAction, CollectorDocument, CollectorOutput, CollectorResult,
    CollectorReview, FolderCollectorOutput, FontCollector, FontServicePort, MatroskaFont,
    MatroskaFontTab, MatroskaFontTabStatus, NoteKind, UsedFace, UsedFaceStatus, ZipCollectorOutput,
    fonts_from_mkv_enabled, read_matroska_fonts, save_matroska_fonts,
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_matroska::{AttachmentReadLimits, EbmlAttachmentReader};
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    DocumentSessionEntity, EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, MediaSessionEntity, SettingsEntity, WorkspaceEntity, active_theme,
    colour_to_rgba, panel_padding_px,
};
use hikari_subtitle::{AttachmentKind, DocumentParts, SharedLine, SubtitleFormat};

use crate::catalogs::FontCatalogsEntity;
use crate::decode_document_font_attachments;

/// Built-in command ID opening the Font Collector dialog.
pub const GLOBAL_OPEN_FONT_COLLECTOR: &str = "GLOBAL_OPEN_FONT_COLLECTOR";

/// Stage of the Font Collector dialog workflow.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollectorStage {
    #[default]
    Options,
    Running,
    Review,
    Done,
}

/// One structured face row displayed by the Font Collector review/results list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectorRowView {
    pub family: String,
    pub bold: i32,
    pub italic: bool,
    pub status: String,
    pub file: String,
    pub lines: usize,
    pub notes: String,
    pub missing: bool,
    pub window_id: usize,
    pub document_id: Option<DocumentId>,
    pub first_line_id: Option<LineId>,
}

/// Events emitted by [`FontCollectorEntity`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontCollectorEvent {
    Opened,
    Closed,
    StageChanged(CollectorStage),
    RowChosen {
        window_id: usize,
        document_id: Option<DocumentId>,
        line_id: Option<LineId>,
    },
}

/// Validation refusal returned by [`FontCollectorEntity::start`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectorStartRefusal {
    pub title: String,
    pub message: String,
}

struct StagedMkvRun {
    fonts: Vec<MatroskaFont>,
    destination: PathBuf,
    started_at: Instant,
}

struct StagedSubtitlesRun {
    review: CollectorReview,
    destination: PathBuf,
    target_session: Option<Entity<DocumentSessionEntity>>,
    started_at: Instant,
}

/// GPUI entity driving the Font Collector workflow (Check, Copy, Link, Zip, Attach, and MKV demux).
pub struct FontCollectorEntity {
    visible: bool,
    stage: CollectorStage,
    action: CollectorAction,
    from_mkv: bool,
    use_subs_directory: bool,
    path_text: String,
    log_text: String,
    rows: Vec<CollectorRowView>,
    summary_text: String,
    review_text: String,
    copy_path: String,
    video_path: Option<PathBuf>,
    active_window: usize,
    window_documents: BTreeMap<usize, DocumentId>,
    staged_mkv: Option<StagedMkvRun>,
    staged_subtitles: Option<StagedSubtitlesRun>,
    last_result: Option<CollectorResult>,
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
        let mut action = CollectorAction::Check;
        let mut from_mkv = false;
        let mut use_subs_directory = false;
        if let Some(ref s) = settings {
            let store = s.read(cx);
            action = action_from_setting(store.integer(ids::FONT_COLLECTOR_ACTION, WindowId(0)));
            from_mkv = store.boolean(ids::FONT_COLLECTOR_FROM_MKV, WindowId(0));
            use_subs_directory = store.boolean(ids::FONT_COLLECTOR_USE_SUBS_DIRECTORY, WindowId(0));
        }

        Self {
            visible: false,
            stage: CollectorStage::Options,
            action,
            from_mkv,
            use_subs_directory,
            path_text: String::new(),
            log_text: String::new(),
            rows: Vec::new(),
            summary_text: String::new(),
            review_text: String::new(),
            copy_path: String::new(),
            video_path: None,
            active_window: 0,
            window_documents: BTreeMap::new(),
            staged_mkv: None,
            staged_subtitles: None,
            last_result: None,
            service,
            catalogs,
            settings,
            i18n,
            workspace,
            media,
        }
    }

    pub fn set_font_service(&mut self, service: Arc<dyn FontServicePort>) {
        self.service = service;
    }

    pub fn set_video_path(&mut self, path: Option<PathBuf>, cx: &mut Context<Self>) {
        self.video_path = path;
        cx.notify();
    }

    pub fn set_active_window(&mut self, window_id: usize, doc_id: Option<DocumentId>) {
        self.active_window = window_id;
        if let Some(id) = doc_id {
            self.window_documents.insert(window_id, id);
        }
    }

    pub fn register_window_document(&mut self, window_id: usize, doc_id: DocumentId) {
        self.window_documents.insert(window_id, doc_id);
    }

    pub fn active_window(&self) -> usize {
        self.active_window
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn stage(&self) -> CollectorStage {
        self.stage
    }

    pub fn action(&self) -> CollectorAction {
        self.action
    }

    pub fn from_mkv(&self) -> bool {
        self.from_mkv
    }

    pub fn from_mkv_enabled(&self, cx: &App) -> bool {
        self.resolved_video_path(cx)
            .and_then(|p| p.to_str().map(fonts_from_mkv_enabled))
            .unwrap_or(false)
    }

    pub fn use_subs_directory(&self) -> bool {
        self.use_subs_directory
    }

    pub fn path_text(&self) -> &str {
        &self.path_text
    }

    pub fn is_path_enabled(&self) -> bool {
        matches!(
            self.action,
            CollectorAction::CopyToFolder | CollectorAction::LinkToFolder | CollectorAction::Zip
        )
    }

    pub fn is_save_folder_enabled(&self) -> bool {
        self.is_path_enabled() && !self.copy_path.is_empty()
    }

    pub fn copy_path(&self) -> &str {
        &self.copy_path
    }

    pub fn log_text(&self) -> &str {
        &self.log_text
    }

    pub fn rows(&self) -> &[CollectorRowView] {
        &self.rows
    }

    pub fn summary_text(&self) -> &str {
        &self.summary_text
    }

    pub fn review_text(&self) -> &str {
        &self.review_text
    }

    pub fn last_result(&self) -> Option<&CollectorResult> {
        self.last_result.as_ref()
    }

    pub fn action_choices(&self, cx: &App) -> Vec<String> {
        vec![
            self.tr("fonts-check-fonts", cx),
            self.tr("fonts-copy-to-a-folder", cx),
            self.tr("fonts-link-to-a-folder", cx),
            self.tr("fonts-zip-archive", cx),
            self.tr("fonts-attach-to-subtitles", cx),
        ]
    }

    pub fn action_hint(&self, cx: &App) -> String {
        match self.action {
            CollectorAction::Check => self.tr("fonts-lists-the-fonts-the-subtitles", cx),
            CollectorAction::CopyToFolder => self.tr("fonts-copies-each-font-file-the", cx),
            CollectorAction::LinkToFolder => self.tr("fonts-links-each-font-file-the", cx),
            CollectorAction::Zip => self.tr("fonts-puts-each-font-file-the", cx),
            CollectorAction::Attach => self.tr("fonts-adds-each-font-file-the", cx),
        }
    }

    pub fn from_mkv_label(&self, cx: &App) -> String {
        self.tr("fonts-take-the-fonts-from-the", cx)
    }

    pub fn apply_button_label(&self, cx: &App) -> String {
        let incomplete = self
            .staged_subtitles
            .as_ref()
            .is_some_and(|s| !s.review.complete());
        match (self.action, incomplete) {
            (CollectorAction::CopyToFolder, true) => {
                self.tr("fonts-copy-it-labelled-incomplete", cx)
            }
            (CollectorAction::CopyToFolder, false) => self.tr("fonts-copy-fonts", cx),
            (CollectorAction::LinkToFolder, true) => {
                self.tr("fonts-link-it-labelled-incomplete", cx)
            }
            (CollectorAction::LinkToFolder, false) => self.tr("fonts-link-fonts", cx),
            (CollectorAction::Zip, true) => self.tr("fonts-write-it-labelled-incomplete", cx),
            (CollectorAction::Zip, false) => self.tr("fonts-write-archive", cx),
            (CollectorAction::Attach, _) => self.tr("attachments-attach", cx),
            (CollectorAction::Check, _) => self.tr("fonts-start", cx),
        }
    }

    pub fn open(&mut self, cx: &mut Context<Self>) {
        if let Some(ref s) = self.settings {
            let store = s.read(cx);
            self.action =
                action_from_setting(store.integer(ids::FONT_COLLECTOR_ACTION, WindowId(0)));
            self.from_mkv = store.boolean(ids::FONT_COLLECTOR_FROM_MKV, WindowId(0));
            self.use_subs_directory =
                store.boolean(ids::FONT_COLLECTOR_USE_SUBS_DIRECTORY, WindowId(0));
        }
        self.stage = CollectorStage::Options;
        self.visible = true;
        self.staged_mkv = None;
        self.staged_subtitles = None;
        cx.emit(FontCollectorEvent::Opened);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.staged_mkv = None;
        self.staged_subtitles = None;
        cx.emit(FontCollectorEvent::Closed);
        cx.notify();
    }

    pub fn set_action(&mut self, action: CollectorAction, cx: &mut Context<Self>) {
        self.action = action;
        if let Some(ref s) = self.settings {
            let value = SettingValue::Int(setting_from_action(action));
            s.update(cx, |store, cx| {
                let _ = store.set(ids::FONT_COLLECTOR_ACTION, value, cx);
            });
        }
        cx.notify();
    }

    pub fn set_from_mkv(&mut self, from_mkv: bool, cx: &mut Context<Self>) {
        self.from_mkv = from_mkv;
        if let Some(ref s) = self.settings {
            s.update(cx, |store, cx| {
                let _ = store.set(
                    ids::FONT_COLLECTOR_FROM_MKV,
                    SettingValue::Bool(from_mkv),
                    cx,
                );
            });
        }
        cx.notify();
    }

    pub fn set_use_subs_directory(&mut self, use_subs: bool, cx: &mut Context<Self>) {
        self.use_subs_directory = use_subs;
        if let Some(ref s) = self.settings {
            s.update(cx, |store, cx| {
                let _ = store.set(
                    ids::FONT_COLLECTOR_USE_SUBS_DIRECTORY,
                    SettingValue::Bool(use_subs),
                    cx,
                );
            });
        }
        cx.notify();
    }

    pub fn set_path_text(&mut self, path: impl Into<String>, cx: &mut Context<Self>) {
        self.path_text = path.into();
        cx.notify();
    }

    pub fn change_options(
        &mut self,
        action: CollectorAction,
        from_mkv: bool,
        cx: &mut Context<Self>,
    ) {
        self.set_action(action, cx);
        self.set_from_mkv(from_mkv, cx);
    }

    /// Starts the Font Collector review/check phase for either MKV fonts or open subtitles.
    pub fn start(
        &mut self,
        destination_override: Option<&str>,
        all_tabs: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), CollectorStartRefusal> {
        let dest_str = destination_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.path_text.trim())
            .to_owned();

        if self.from_mkv && self.action != CollectorAction::Attach {
            return self.start_mkv(&dest_str, cx);
        }

        if self.action == CollectorAction::Attach {
            let Some((_, session_entity)) = self.active_target_session(cx) else {
                return Err(CollectorStartRefusal {
                    title: self.tr("fonts-collect-fonts", cx),
                    message: self.tr("fonts-no-subtitles-loaded-load-subtitles", cx),
                });
            };
            if session_entity.read(cx).document().parts().format != SubtitleFormat::Ass {
                return Err(CollectorStartRefusal {
                    title: self.tr("fonts-collect-fonts", cx),
                    message: self.tr("fonts-attachments-need-ass-subtitles", cx),
                });
            }
        } else if self.is_path_enabled() && dest_str.is_empty() {
            let msg_id = match self.action {
                CollectorAction::LinkToFolder => "fonts-select-the-folder-where-you-d0a75107",
                CollectorAction::Zip => "fonts-choose-a-name-for-the",
                _ => "fonts-select-the-folder-where-you-f0945e13",
            };
            return Err(CollectorStartRefusal {
                title: self.tr("fonts-collect-fonts", cx),
                message: self.tr(msg_id, cx),
            });
        }

        self.start_subtitles(&dest_str, all_tabs, cx)
    }

    fn start_mkv(
        &mut self,
        dest_str: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), CollectorStartRefusal> {
        if self.is_path_enabled() && dest_str.is_empty() {
            let msg_id = match self.action {
                CollectorAction::LinkToFolder => "fonts-select-the-folder-where-you-d0a75107",
                CollectorAction::Zip => "fonts-choose-a-name-for-the",
                _ => "fonts-select-the-folder-where-you-f0945e13",
            };
            return Err(CollectorStartRefusal {
                title: self.tr("fonts-collect-fonts", cx),
                message: self.tr(msg_id, cx),
            });
        }

        let started = Instant::now();
        self.stage = CollectorStage::Running;
        self.rows.clear();
        self.summary_text.clear();
        self.review_text.clear();
        self.copy_path.clear();
        self.staged_mkv = None;
        self.staged_subtitles = None;

        let Some(video_path) = self.resolved_video_path(cx) else {
            self.log_text = self.tr("fonts-this-video-is-not-an", cx);
            self.stage = CollectorStage::Done;
            cx.emit(FontCollectorEvent::StageChanged(self.stage));
            cx.notify();
            return Ok(());
        };
        if !video_path.to_str().is_some_and(fonts_from_mkv_enabled) {
            self.log_text = self.tr("fonts-this-video-is-not-an", cx);
            self.stage = CollectorStage::Done;
            cx.emit(FontCollectorEvent::StageChanged(self.stage));
            cx.notify();
            return Ok(());
        }

        let reader = EbmlAttachmentReader;
        let fonts = match read_matroska_fonts(&reader, &video_path, AttachmentReadLimits::default())
        {
            Ok(list) => list,
            Err(_) => {
                self.log_text = self.tr("fonts-cannot-open-mkv-file", cx);
                self.stage = CollectorStage::Done;
                cx.emit(FontCollectorEvent::StageChanged(self.stage));
                cx.notify();
                return Ok(());
            }
        };

        if fonts.is_empty() {
            self.log_text = self.tr("fonts-loaded-mkv-file-does-not", cx);
            self.stage = CollectorStage::Done;
            cx.emit(FontCollectorEvent::StageChanged(self.stage));
            cx.notify();
            return Ok(());
        }

        let mut log = String::new();
        for font in &fonts {
            let mut args = FluentArgs::new();
            args.set("arg1", font.name.as_str());
            log.push_str(&self.tr_fmt("fonts-font-named", &args, cx));
            log.push('\n');
        }

        if self.action == CollectorAction::Check {
            log.push('\n');
            log.push_str(&format_finished_in_with(
                started.elapsed(),
                self.i18n.as_ref(),
                cx,
            ));
            self.log_text = log;
            self.stage = CollectorStage::Done;
        } else {
            let target_display = ensure_trailing_sep(dest_str);
            let count_phrase = self.format_font_count(fonts.len(), cx);
            let mut args = FluentArgs::new();
            args.set("arg1", count_phrase.as_str());
            args.set("arg2", target_display.as_str());
            log.push('\n');
            log.push_str(&self.tr_fmt("fonts-ready-to-copy-to-590a50b5", &args, cx));
            log.push('\n');

            let mut rev_args = FluentArgs::new();
            rev_args.set("arg1", target_display.as_str());
            self.review_text = self.tr_fmt("fonts-ready-to-copy-to-a2467d8f", &rev_args, cx);
            self.log_text = log;
            self.staged_mkv = Some(StagedMkvRun {
                fonts,
                destination: PathBuf::from(dest_str),
                started_at: started,
            });
            self.stage = CollectorStage::Review;
        }
        cx.emit(FontCollectorEvent::StageChanged(self.stage));
        cx.notify();
        Ok(())
    }

    fn start_subtitles(
        &mut self,
        dest_str: &str,
        all_tabs: bool,
        cx: &mut Context<Self>,
    ) -> Result<(), CollectorStartRefusal> {
        let started = Instant::now();
        self.stage = CollectorStage::Running;
        self.rows.clear();
        self.summary_text.clear();
        self.review_text.clear();
        self.copy_path.clear();
        self.staged_mkv = None;
        self.staged_subtitles = None;

        let targets = self.target_sessions(all_tabs, cx);
        if targets.is_empty() {
            return Err(CollectorStartRefusal {
                title: self.tr("fonts-collect-fonts", cx),
                message: self.tr("fonts-no-subtitles-loaded-load-subtitles", cx),
            });
        }

        let docs_owned: Vec<(
            usize,
            DocumentId,
            Entity<DocumentSessionEntity>,
            hikari_subtitle::Document<SharedLine>,
        )> = targets
            .into_iter()
            .map(|(win, doc_id, sess)| {
                let doc = sess.read(cx).document().clone();
                (win, doc_id, sess, doc)
            })
            .collect();

        let collector_docs: Vec<CollectorDocument<'_, SharedLine>> = docs_owned
            .iter()
            .enumerate()
            .map(|(idx, (_, _, _, doc))| CollectorDocument {
                tab: (idx + 1) as i32,
                ass: doc.parts().format == SubtitleFormat::Ass,
                script: encode_ass(doc.parts(), SaveOptions::default()),
                document: Some(doc),
            })
            .collect();

        let folder_fonts = self.catalogs.read(cx).environment().external_fonts;
        let cancel = AtomicBool::new(false);
        let mut collector = FontCollector::new(self.service.as_ref(), None);
        let review = match collector.prepare(
            &collector_docs,
            self.action,
            Some(&cancel),
            folder_fonts,
            None,
        ) {
            Ok(rev) => rev,
            Err(_) => {
                self.log_text = self.tr("fonts-path-is-not-available", cx);
                self.stage = CollectorStage::Done;
                cx.emit(FontCollectorEvent::StageChanged(self.stage));
                cx.notify();
                return Ok(());
            }
        };

        self.rows = build_row_views(&review, &docs_owned, self.i18n.as_ref(), cx);
        self.summary_text = build_summary_text(&review, self.i18n.as_ref(), cx);

        let mut log = format_review_blocks(&review, self.i18n.as_ref(), cx);
        if self.action == CollectorAction::Check {
            log.push_str(&format_check_footer(
                &review,
                started.elapsed(),
                self.i18n.as_ref(),
                cx,
            ));
            self.log_text = log;
            self.stage = CollectorStage::Done;
        } else {
            let target_display = match self.action {
                CollectorAction::CopyToFolder | CollectorAction::LinkToFolder => {
                    ensure_trailing_sep(dest_str)
                }
                _ => dest_str.to_owned(),
            };
            let ready_line = self.format_ready_line(review.files.len(), &target_display, cx);
            log.push_str(&ready_line);
            self.review_text = self.format_review_banner(&target_display, cx);
            self.log_text = log;
            let active_sess = docs_owned.first().map(|(_, _, s, _)| s.clone());
            self.staged_subtitles = Some(StagedSubtitlesRun {
                review,
                destination: PathBuf::from(dest_str),
                target_session: active_sess,
                started_at: started,
            });
            self.stage = CollectorStage::Review;
        }
        cx.emit(FontCollectorEvent::StageChanged(self.stage));
        cx.notify();
        Ok(())
    }

    /// Executes the staged Review action (Copy, Link, Zip, Attach, or MKV demux copy).
    pub fn apply(
        &mut self,
        acknowledge_incomplete: bool,
        keep_existing: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.stage != CollectorStage::Review {
            return false;
        }

        if let Some(staged) = self.staged_mkv.take() {
            return self.apply_mkv(staged, cx);
        }
        if let Some(staged) = self.staged_subtitles.take() {
            return self.apply_subtitles(staged, acknowledge_incomplete, keep_existing, cx);
        }
        false
    }

    fn apply_mkv(&mut self, staged: StagedMkvRun, cx: &mut Context<Self>) -> bool {
        let font_names: Vec<String> = staged.fonts.iter().map(|f| f.name.clone()).collect();
        let tab = MatroskaFontTab {
            video_path: self
                .video_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            status: MatroskaFontTabStatus::Fonts,
            fonts: staged.fonts,
        };
        let mut output = FolderCollectorOutput::new(&staged.destination);
        let saved = save_matroska_fonts(&[tab], &mut output, None);
        let outcome = saved.first().cloned().unwrap_or_default();

        let mut log = String::new();
        let mut saved_count = 0usize;
        let mut failed_count = 0usize;
        for (idx, name) in font_names.iter().enumerate() {
            let ok = outcome.saved.get(idx).copied().unwrap_or(false);
            let mut args = FluentArgs::new();
            args.set("arg1", name.as_str());
            if ok {
                saved_count += 1;
                log.push_str(&self.tr_fmt("fonts-saved-a-font-named", &args, cx));
            } else {
                failed_count += 1;
                log.push_str(&self.tr_fmt("fonts-cannot-save-font-named", &args, cx));
            }
            log.push_str("\n \n");
        }
        if failed_count == 0 && !outcome.output_failed {
            let mut args = FluentArgs::new();
            args.set("arg1", saved_count.to_string());
            log.push_str(&self.tr_fmt("fonts-completed-successfully-and-copied-fonts", &args, cx));
            log.push('\n');
            self.copy_path = staged.destination.to_string_lossy().into_owned();
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", saved_count.to_string());
            args.set("arg2", failed_count.to_string());
            log.push_str(&self.tr_fmt("fonts-completed-copied-fonts-failed-to", &args, cx));
            log.push('\n');
        }
        log.push_str(&format_finished_in_with(
            staged.started_at.elapsed(),
            self.i18n.as_ref(),
            cx,
        ));
        self.log_text = log;
        self.stage = CollectorStage::Done;
        cx.emit(FontCollectorEvent::StageChanged(self.stage));
        cx.notify();
        failed_count == 0 && !outcome.output_failed
    }

    fn apply_subtitles(
        &mut self,
        staged: StagedSubtitlesRun,
        acknowledge_incomplete: bool,
        keep_existing: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let collector = FontCollector::new(self.service.as_ref(), None);
        let mut log = String::new();
        let result = match staged.review.action {
            CollectorAction::CopyToFolder => {
                let mut output = FolderCollectorOutput::new(&staged.destination);
                let res =
                    collector.apply(&staged.review, &mut output, acknowledge_incomplete, None);
                for file in &staged.review.files {
                    let display = if file.name.is_empty() {
                        file.shown.as_str()
                    } else {
                        file.name.as_str()
                    };
                    let mut args = FluentArgs::new();
                    args.set("arg1", display);
                    log.push_str(&self.tr_fmt("fonts-copied-font", &args, cx));
                    log.push('\n');
                }
                if !res.refused && res.written {
                    self.copy_path = staged.destination.to_string_lossy().into_owned();
                }
                res
            }
            CollectorAction::LinkToFolder => {
                let mut output = FolderCollectorOutput::new(&staged.destination);
                let res =
                    collector.apply(&staged.review, &mut output, acknowledge_incomplete, None);
                for file in &staged.review.files {
                    let display = if file.name.is_empty() {
                        file.shown.as_str()
                    } else {
                        file.name.as_str()
                    };
                    let mut args = FluentArgs::new();
                    args.set("arg1", display);
                    log.push_str(&self.tr_fmt("fonts-linked-font", &args, cx));
                    log.push('\n');
                }
                if !res.refused && res.written {
                    let count_phrase = self.format_font_count(res.linked_count.max(0) as usize, cx);
                    let mut args = FluentArgs::new();
                    args.set("arg1", count_phrase.as_str());
                    log.push('\n');
                    log.push_str(&self.tr_fmt("fonts-completed-successfully-linked", &args, cx));
                    log.push('\n');
                    self.copy_path = staged.destination.to_string_lossy().into_owned();
                }
                res
            }
            CollectorAction::Zip => {
                let mut output = ZipCollectorOutput::new(&staged.destination);
                let res =
                    collector.apply(&staged.review, &mut output, acknowledge_incomplete, None);
                for file in &staged.review.files {
                    let display = if file.name.is_empty() {
                        file.shown.as_str()
                    } else {
                        file.name.as_str()
                    };
                    let mut args = FluentArgs::new();
                    args.set("arg1", display);
                    log.push_str(&self.tr_fmt("fonts-added-font-to-the-archive", &args, cx));
                    log.push('\n');
                }
                res
            }
            CollectorAction::Attach => {
                let mut output = StagedAttachOutput::default();
                let mut res =
                    collector.apply(&staged.review, &mut output, acknowledge_incomplete, None);
                if !res.refused && output.committed {
                    let attached = if let Some(ref session_entity) = staged.target_session {
                        apply_attachments_to_session(
                            session_entity,
                            &output.entries,
                            keep_existing,
                            cx,
                        )
                    } else {
                        false
                    };
                    if attached {
                        for (name, _) in &output.entries {
                            let mut args = FluentArgs::new();
                            args.set("arg1", name.as_str());
                            log.push_str(&self.tr_fmt("fonts-attached-font", &args, cx));
                            log.push('\n');
                        }
                        if let Some(ref session_entity) = staged.target_session {
                            let parts = session_entity.read(cx).parts().clone();
                            self.catalogs.update(cx, |cats, cx| {
                                cats.sync_document_attachments(Some(&parts), cx);
                            });
                        }
                    } else {
                        res.written = false;
                    }
                }
                res
            }
            CollectorAction::Check => collector.result(&staged.review),
        };

        log.push_str(&format_finished_in_with(
            staged.started_at.elapsed(),
            self.i18n.as_ref(),
            cx,
        ));
        self.log_text = log;
        self.last_result = Some(result.clone());
        self.stage = CollectorStage::Done;
        cx.emit(FontCollectorEvent::StageChanged(self.stage));
        cx.notify();
        !result.refused
    }

    /// Selects a face row, activating its owning window, tab, and first referencing subtitle line.
    pub fn choose_row(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(row) = self.rows.get(index).cloned() else {
            return false;
        };
        self.active_window = row.window_id;
        if let (Some(ws_entity), Some(doc_id)) = (&self.workspace, row.document_id) {
            ws_entity.update(cx, |ws, cx| {
                ws.set_active(doc_id, cx);
            });
            if let Some(line_id) = row.first_line_id
                && let Some(session_entity) = ws_entity.read(cx).session_entity(doc_id)
            {
                session_entity.update(cx, |session, cx| {
                    session.navigate_to(line_id, cx);
                });
            }
        }
        cx.emit(FontCollectorEvent::RowChosen {
            window_id: row.window_id,
            document_id: row.document_id,
            line_id: row.first_line_id,
        });
        cx.notify();
        true
    }

    fn resolved_video_path(&self, _cx: &App) -> Option<PathBuf> {
        let _ = &self.media;
        self.video_path.clone()
    }

    fn active_target_session(
        &self,
        cx: &Context<Self>,
    ) -> Option<(DocumentId, Entity<DocumentSessionEntity>)> {
        let ws_entity = self.workspace.as_ref()?;
        let ws = ws_entity.read(cx);
        if let Some(&doc_id) = self.window_documents.get(&self.active_window)
            && let Some(sess) = ws.session_entity(doc_id)
        {
            return Some((doc_id, sess));
        }
        let doc_id = ws.active_document()?;
        let sess = ws.session_entity(doc_id)?;
        Some((doc_id, sess))
    }

    fn target_sessions(
        &self,
        all_tabs: bool,
        cx: &Context<Self>,
    ) -> Vec<(usize, DocumentId, Entity<DocumentSessionEntity>)> {
        let Some(ref ws_entity) = self.workspace else {
            return Vec::new();
        };
        let ws = ws_entity.read(cx);
        if all_tabs {
            ws.open_documents()
                .iter()
                .filter_map(|&doc_id| {
                    let sess = ws.session_entity(doc_id)?;
                    let win = self
                        .window_documents
                        .iter()
                        .find_map(|(&w, &d)| (d == doc_id).then_some(w))
                        .unwrap_or(self.active_window);
                    Some((win, doc_id, sess))
                })
                .collect()
        } else if let Some((doc_id, sess)) = self.active_target_session(cx) {
            vec![(self.active_window, doc_id, sess)]
        } else {
            Vec::new()
        }
    }

    fn format_font_count(&self, count: usize, cx: &Context<Self>) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", count.to_string());
        if count == 1 {
            self.tr_fmt("fonts-font-a8db6470", &args, cx)
        } else {
            self.tr_fmt("fonts-fonts-cfcbff71", &args, cx)
        }
    }

    fn format_ready_line(&self, file_count: usize, target: &str, cx: &Context<Self>) -> String {
        let count_phrase = self.format_font_count(file_count, cx);
        match self.action {
            CollectorAction::LinkToFolder => {
                let mut args = FluentArgs::new();
                args.set("arg1", count_phrase.as_str());
                args.set("arg2", target);
                format!(
                    "{}\n",
                    self.tr_fmt("fonts-ready-to-link-into-fc55a28b", &args, cx)
                )
            }
            CollectorAction::CopyToFolder => {
                let mut args = FluentArgs::new();
                args.set("arg1", count_phrase.as_str());
                args.set("arg2", target);
                format!(
                    "{}\n",
                    self.tr_fmt("fonts-ready-to-copy-to-590a50b5", &args, cx)
                )
            }
            CollectorAction::Zip => {
                let mut args = FluentArgs::new();
                args.set("arg1", target);
                format!("{}\n", self.tr_fmt("fonts-ready-to-write", &args, cx))
            }
            CollectorAction::Attach => {
                let mut args = FluentArgs::new();
                args.set("count", file_count as i64);
                format!(
                    "{}\n",
                    self.tr_fmt("fonts-attach-to-subtitles-adds-file", &args, cx)
                )
            }
            CollectorAction::Check => String::new(),
        }
    }

    fn format_review_banner(&self, target: &str, cx: &Context<Self>) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", target);
        match self.action {
            CollectorAction::LinkToFolder => {
                self.tr_fmt("fonts-ready-to-link-into-faed4343", &args, cx)
            }
            CollectorAction::CopyToFolder => {
                self.tr_fmt("fonts-ready-to-copy-to-a2467d8f", &args, cx)
            }
            CollectorAction::Zip => self.tr_fmt("fonts-ready-to-write", &args, cx),
            CollectorAction::Attach => self.tr("fonts-attach-to-subtitles", cx),
            CollectorAction::Check => String::new(),
        }
    }

    fn tr(&self, id: &str, cx: &App) -> String {
        tr_with(self.i18n.as_ref(), id, cx)
    }

    fn tr_fmt(&self, id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
        tr_fmt_with(self.i18n.as_ref(), id, args, cx)
    }
}

#[derive(Default)]
struct StagedAttachOutput {
    entries: Vec<(String, Vec<u8>)>,
    committed: bool,
}

impl CollectorOutput for StagedAttachOutput {
    fn open(&mut self) -> bool {
        true
    }

    fn put(&mut self, name: &str, bytes: &[u8]) -> bool {
        let att_name = ass_font_attachment_name(name);
        if let Some(existing) = self
            .entries
            .iter_mut()
            .find(|(n, _)| n.eq_ignore_ascii_case(&att_name))
        {
            existing.1 = bytes.to_vec();
        } else {
            self.entries.push((att_name, bytes.to_vec()));
        }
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
        self.committed = true;
        true
    }

    fn discard(&mut self) {
        self.entries.clear();
        self.committed = false;
    }
}

/// Formats an attachment name with the ASS `_0` convention before its extension (`arial.ttf` -> `arial_0.ttf`).
pub fn ass_font_attachment_name(raw_name: &str) -> String {
    let base = Path::new(raw_name)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(raw_name);
    if let Some((stem, ext)) = base.rsplit_once('.') {
        if stem.ends_with("_0") {
            base.to_owned()
        } else {
            format!("{stem}_0.{ext}")
        }
    } else if base.ends_with("_0") {
        base.to_owned()
    } else {
        format!("{base}_0")
    }
}

fn apply_attachments_to_session(
    session_entity: &Entity<DocumentSessionEntity>,
    entries: &[(String, Vec<u8>)],
    keep_existing: bool,
    cx: &mut Context<FontCollectorEntity>,
) -> bool {
    if entries.is_empty() {
        return true;
    }
    let batch: Vec<(String, Vec<u8>)> = entries.to_vec();
    let result = session_entity.update(cx, |session, cx| {
        let rev = session.session().revision();
        session.run(
            Command::new(
                b"Attach fonts".to_vec(),
                rev,
                BTreeSet::new(),
                true,
                move |doc: &mut hikari_subtitle::Document<SharedLine>| {
                    let existing = decode_document_font_attachments(doc.parts());
                    let mut replacement_indices: Vec<usize> = Vec::new();
                    let mut to_add: Vec<(String, Vec<u8>)> = Vec::new();
                    for (name, bytes) in &batch {
                        if let Some(pos) = existing
                            .iter()
                            .position(|a| a.name.eq_ignore_ascii_case(name))
                        {
                            if keep_existing {
                                continue;
                            }
                            replacement_indices.push(pos);
                        }
                        to_add.push((name.clone(), bytes.clone()));
                    }
                    replacement_indices.sort_unstable();
                    replacement_indices.dedup();
                    for idx in replacement_indices.into_iter().rev() {
                        let _ = doc.remove_attachment(idx);
                    }
                    let mut changed = false;
                    for (name, bytes) in to_add {
                        changed |=
                            doc.add_attachment(AttachmentKind::Font, name.as_bytes(), &bytes);
                    }
                    changed
                },
            ),
            cx,
        )
    });
    result.is_ok()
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

fn ensure_trailing_sep(path: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    if path.ends_with(sep) || path.ends_with('/') {
        path.to_owned()
    } else {
        format!("{path}{sep}")
    }
}

fn build_row_views(
    review: &CollectorReview,
    docs: &[(
        usize,
        DocumentId,
        Entity<DocumentSessionEntity>,
        hikari_subtitle::Document<SharedLine>,
    )],
    i18n: Option<&Entity<I18nEntity>>,
    cx: &App,
) -> Vec<CollectorRowView> {
    review
        .faces
        .iter()
        .map(|face: &UsedFace| {
            let status = match face.status {
                UsedFaceStatus::Found => "found",
                UsedFaceStatus::Missing => "missing",
                UsedFaceStatus::Simulated => "simulated",
            };
            let missing = face.status == UsedFaceStatus::Missing;
            let file = if missing {
                String::new()
            } else {
                face.file.clone()
            };
            let block = review
                .found
                .get(&face.family)
                .or_else(|| review.not_found.get(&face.family));
            let style_names: Vec<String> = block
                .map(|b| b.styles.keys().cloned().collect())
                .unwrap_or_default();
            let notes = if !style_names.is_empty() {
                let mut args = FluentArgs::new();
                args.set("arg1", style_names.join(", "));
                tr_fmt_with(i18n, "fonts-styles", &args, cx)
            } else {
                String::new()
            };
            let (first_tab, first_line) = face.first_use;
            let first_tab_idx = first_tab.saturating_sub(1).max(0) as usize;
            let target = docs.get(first_tab_idx).or_else(|| docs.first());
            let (window_id, document_id, first_line_id) = match target {
                Some((win, doc_id, _, doc)) => {
                    let line_idx = first_line.max(0) as usize;
                    let line_id = doc
                        .lines()
                        .nth(line_idx)
                        .or_else(|| doc.lines().next())
                        .map(|l| l.as_arc().id);
                    (*win, Some(*doc_id), line_id)
                }
                None => (0, None, None),
            };
            CollectorRowView {
                family: face.family.clone(),
                bold: face.bold,
                italic: face.italic,
                status: status.to_owned(),
                file,
                lines: face.lines.max(0) as usize,
                notes,
                missing,
                window_id,
                document_id,
                first_line_id,
            }
        })
        .collect()
}

fn build_summary_text(
    review: &CollectorReview,
    i18n: Option<&Entity<I18nEntity>>,
    cx: &App,
) -> String {
    let total = review.faces.len();
    let missing = review
        .faces
        .iter()
        .filter(|f| f.status == UsedFaceStatus::Missing)
        .count();
    let total_phrase = format_font_count_with(total, i18n, cx);
    if missing > 0 {
        let mut args = FluentArgs::new();
        args.set("count", missing as i64);
        let missing_phrase = tr_fmt_with(i18n, "fonts-missing", &args, cx);
        format!("{total_phrase} · {missing_phrase}.")
    } else {
        format!("{total_phrase}.")
    }
}

fn format_review_blocks(
    review: &CollectorReview,
    i18n: Option<&Entity<I18nEntity>>,
    cx: &App,
) -> String {
    let mut out = String::new();
    for block in review.found.values() {
        append_block(&mut out, block, i18n, cx);
    }
    for block in review.not_found.values() {
        append_block(&mut out, block, i18n, cx);
    }
    out
}

fn append_block(out: &mut String, block: &Block, i18n: Option<&Entity<I18nEntity>>, cx: &App) {
    let mut args = FluentArgs::new();
    args.set("arg1", block.family.as_str());
    match block.header {
        BlockHeader::Found | BlockHeader::FoundDot => {
            out.push_str(&tr_fmt_with(i18n, "fonts-found-font-56a2f6c0", &args, cx));
            out.push('\n');
        }
        BlockHeader::NotFound => {
            out.push_str(&tr_fmt_with(i18n, "fonts-font-not-found", &args, cx));
            out.push('\n');
        }
    }
    if !block.styles.is_empty() {
        out.push_str(&tr_with(i18n, "fonts-in-styles", cx));
        let tabs_sep = tr_with(i18n, "fonts-tabs", cx);
        for (style_name, tabs) in &block.styles {
            let tab_list = tabs
                .iter()
                .map(i32::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            out.push_str(&format!(" - {style_name}{tabs_sep}{tab_list}\n"));
        }
    }
    if !block.lines.is_empty() {
        let mut flat = Vec::new();
        for lines in block.lines.values() {
            flat.extend(lines.iter().copied());
        }
        let line_list = flat
            .iter()
            .map(i32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let in_lines = tr_with(i18n, "fonts-in-lines", cx);
        out.push_str(&format!("{in_lines}{line_list}\n"));
    }
    for note in block.warnings.iter().chain(block.infos.iter()) {
        if matches!(
            note.kind,
            NoteKind::MissingCharacters | NoteKind::FallbackCharacters
        ) {
            let mut n_args = FluentArgs::new();
            n_args.set("arg1", note.a.as_str());
            n_args.set("arg2", note.b.as_str());
            let key = if note.kind == NoteKind::MissingCharacters {
                "fonts-font-does-not-contain-characters"
            } else {
                "fonts-characters-were-drawn-by-the"
            };
            out.push_str(&tr_fmt_with(i18n, key, &n_args, cx));
            out.push('\n');
        }
    }
    out.push('\n');
}

fn format_check_footer(
    review: &CollectorReview,
    elapsed: Duration,
    i18n: Option<&Entity<I18nEntity>>,
    cx: &App,
) -> String {
    let mut out = String::new();
    let found_count = review.found_count.max(0) as usize;
    let found_phrase = format_font_count_with(found_count, i18n, cx);
    let found_verb = tr_with(i18n, "fonts-found", cx);
    let mut fin_args = FluentArgs::new();
    fin_args.set("arg1", found_verb.as_str());
    fin_args.set("arg2", found_phrase.as_str());
    out.push('\n');
    out.push_str(&tr_fmt_with(i18n, "fonts-finished", &fin_args, cx));
    out.push('\n');
    if review.not_found_count > 0 {
        let miss_phrase = format_font_count_with(review.not_found_count as usize, i18n, cx);
        let mut miss_args = FluentArgs::new();
        miss_args.set("arg1", miss_phrase.as_str());
        out.push_str(&tr_fmt_with(i18n, "fonts-not-found", &miss_args, cx));
        out.push('\n');
    }
    out.push('\n');
    out.push_str(&format_finished_in_with(elapsed, i18n, cx));
    out
}

fn format_font_count_with(count: usize, i18n: Option<&Entity<I18nEntity>>, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", count.to_string());
    if count == 1 {
        tr_fmt_with(i18n, "fonts-font-a8db6470", &args, cx)
    } else {
        tr_fmt_with(i18n, "fonts-fonts-cfcbff71", &args, cx)
    }
}

fn format_finished_in_with(
    elapsed: Duration,
    i18n: Option<&Entity<I18nEntity>>,
    cx: &App,
) -> String {
    let secs = elapsed.as_secs();
    let mins = (secs / 60) % 60;
    let hours = secs / 3600;
    let rem_secs = secs % 60;
    let time_str = format!("{hours:02}:{mins:02}:{rem_secs:02}");
    let mut args = FluentArgs::new();
    args.set("arg1", time_str.as_str());
    format!("{}\n", tr_fmt_with(i18n, "fonts-finished-in", &args, cx))
}

fn tr_with(i18n: Option<&Entity<I18nEntity>>, id: &str, cx: &App) -> String {
    if let Some(entity) = i18n {
        entity.read(cx).get(id).into_owned()
    } else {
        I18n::bundled().get(id).into_owned()
    }
}

fn tr_fmt_with(
    i18n: Option<&Entity<I18nEntity>>,
    id: &str,
    args: &FluentArgs<'_>,
    cx: &App,
) -> String {
    if let Some(entity) = i18n {
        entity.read(cx).format(id, args)
    } else {
        I18n::bundled().format(id, args)
    }
}

/// Decodes raw font bytes attached under `[Fonts]` for a document.
pub fn attached_font_bytes(parts: &DocumentParts<SharedLine>, index: usize) -> Option<Vec<u8>> {
    decode_document_font_attachments(parts)
        .into_iter()
        .nth(index)
        .map(|a| a.bytes.to_vec())
}

/// GPUI view rendering [`FontCollectorEntity`].
pub struct FontCollectorView {
    controller: Entity<FontCollectorEntity>,
    _i18n_sub: Option<Subscription>,
}

impl FontCollectorView {
    pub fn new(controller: Entity<FontCollectorEntity>) -> Self {
        Self {
            controller,
            _i18n_sub: None,
        }
    }

    pub fn controller(&self) -> &Entity<FontCollectorEntity> {
        &self.controller
    }
}

impl Render for FontCollectorView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none()
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self._i18n_sub = Some(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let (visible, title, hint, summary, review_banner, rows, not_on_computer, empty_msg) = {
            let ctrl = self.controller.read(cx);
            let title = ctrl.tr("fonts-collect-fonts", cx);
            let hint = ctrl.action_hint(cx);
            let not_on_computer = ctrl.tr("fonts-not-on-this-computer", cx);
            let empty_msg = ctrl.tr("fonts-it-holds-no-fonts", cx);
            (
                ctrl.is_visible(),
                title,
                hint,
                ctrl.summary_text().to_owned(),
                ctrl.review_text().to_owned(),
                ctrl.rows().to_vec(),
                not_on_computer,
                empty_msg,
            )
        };
        if !visible {
            return div().id("font-collector-hidden");
        }
        let mut list = div()
            .id("font-collector-rows")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .text_align_for(dir)
            .gap(px(2.0));
        if rows.is_empty() {
            list = list.child(EmptyStateView::new(empty_msg).with_icon("font-collector"));
        } else {
            for (idx, row) in rows.into_iter().enumerate() {
                let ctrl = self.controller.clone();
                let file_label = if row.missing {
                    not_on_computer.clone()
                } else {
                    row.file.clone()
                };
                list = list.child(
                    div()
                        .id(("font-collector-row", idx))
                        .h(px(22.0))
                        .flex()
                        .gap(px(8.0))
                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                            ctrl.update(cx, |c, cx| {
                                c.choose_row(idx, cx);
                            });
                        })
                        .child(SharedString::from(row.family))
                        .child(SharedString::from(file_label)),
                );
            }
        }
        div()
            .id("font-collector-dialog")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(theme.roles.panel()))
            .text_color(colour_to_rgba(theme.roles.text()))
            .child(
                div()
                    .id("font-collector-title")
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .id("font-collector-hint")
                    .child(SharedString::from(hint)),
            )
            .child(
                div()
                    .id("font-collector-summary")
                    .child(SharedString::from(summary)),
            )
            .child(
                div()
                    .id("font-collector-review")
                    .child(SharedString::from(review_banner)),
            )
            .child(list)
    }
}
