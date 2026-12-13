use std::path::PathBuf;

use hikari_i18n::{FluentArgs, I18n};
use hikari_matroska::Timecodes;
use hikari_matroska::mux::chapters::{
    ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet, chapters_every_interval,
    chapters_from_marked_lines, format_timestamp_ns, parse_chapters_ogm, parse_chapters_xml,
    shift_chapters, snap_chapters_to_frames,
};
use hikari_matroska::mux::recipes::{
    ExportedRecipeBundle, MuxPreset, build_mkvmerge_options, export_recipe_bundle, preset_from_plan,
};
use hikari_matroska::mux::runner::{MuxJob, MuxJobState, MuxQueue};
use hikari_matroska::mux::{
    ChapterSourceChoice, MuxAttachmentPlan, MuxError, MuxPlan, MuxProblem, MuxSource, TrackFlags,
    TrackType, font_mime_type,
};

/// Simple vs Advanced mode in the Mux window (`docs/ux/mkv-mux.md`, Q921).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MuxViewMode {
    Simple,
    Advanced,
}

/// Active card inside the Simple view's 4-step stepper (Q948).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SimpleStep {
    Video,
    Subtitles,
    Chapters,
    Output,
}

/// Lower tab inside the Advanced view (Q921).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AdvancedTab {
    Output,
    Attachments,
    Chapters,
}

/// Severity of a step header notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuxStepSeverity {
    Warning,
    Error,
}

/// Problem notice rendered on a Simple step header or footer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuxStepNotice {
    pub severity: MuxStepSeverity,
    pub message: String,
}

/// Summary of font collection across kept subtitle tracks (Q920/Q934/Q935).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontCheckSummary {
    pub found: usize,
    pub missing: usize,
    pub substituted: usize,
    pub restricted: usize,
    pub unused: usize,
}

impl FontCheckSummary {
    pub fn summary_line(&self) -> String {
        self.summary_line_with(&I18n::bundled())
    }

    pub fn summary_line_with(&self, i18n: &I18n) -> String {
        let mut args = FluentArgs::new();
        if self.missing == 0 && self.substituted == 0 {
            args.set("count", self.found as i64);
            i18n.format("matroska-mux-fonts-all-found", &args)
        } else if self.missing > 0 {
            args.set("count", self.missing as i64);
            i18n.format("matroska-mux-fonts-missing", &args)
        } else {
            args.set("count", self.substituted as i64);
            i18n.format("matroska-mux-fonts-substituted", &args)
        }
    }
}

/// Pure controller driving the Mux queue sidebar (panel 22).
#[derive(Debug, Clone, Default)]
pub struct MuxQueueController {
    pub queue: MuxQueue,
    pub max_concurrent_jobs: u8,
    pub last_batch_summary: Option<String>,
    pub selected_job_id: Option<u64>,
    pub showing_log_job_id: Option<u64>,
}

impl MuxQueueController {
    pub fn new() -> Self {
        Self {
            queue: MuxQueue::default(),
            max_concurrent_jobs: 1,
            last_batch_summary: None,
            selected_job_id: None,
            showing_log_job_id: None,
        }
    }

    pub fn set_max_concurrent_jobs(&mut self, jobs: u8) {
        self.max_concurrent_jobs = jobs.clamp(1, 4);
    }

    pub fn badge_count(&self) -> usize {
        self.queue.active_count()
    }

    pub fn enqueue(&mut self, label: impl Into<String>, plan: MuxPlan) -> u64 {
        self.queue.enqueue(label, plan)
    }

    pub fn record_batch_run(&mut self, command: &str, queued: usize, skipped: usize) {
        self.record_batch_run_with(command, queued, skipped, &I18n::bundled());
    }

    pub fn record_batch_run_with(
        &mut self,
        command: &str,
        queued: usize,
        skipped: usize,
        i18n: &I18n,
    ) {
        let mut args = FluentArgs::new();
        args.set("arg1", command);
        args.set("arg2", queued as i64);
        args.set("arg3", skipped as i64);
        self.last_batch_summary = Some(i18n.format("matroska-mux-batch-summary", &args));
    }

    pub fn cancel_job(&mut self, id: u64) -> bool {
        if let Some(job) = self.queue.jobs.iter_mut().find(|j| j.id == id)
            && matches!(job.state, MuxJobState::Pending | MuxJobState::Running)
        {
            job.state = MuxJobState::Cancelled;
            return true;
        }
        false
    }

    pub fn retry_job(&mut self, id: u64) -> bool {
        if let Some(job) = self.queue.jobs.iter_mut().find(|j| j.id == id)
            && matches!(job.state, MuxJobState::Failed | MuxJobState::Cancelled)
        {
            job.state = MuxJobState::Pending;
            job.progress = 0;
            job.warnings.clear();
            return true;
        }
        false
    }

    pub fn take_for_edit(&mut self, id: u64) -> Option<MuxJob> {
        if self.selected_job_id == Some(id) {
            self.selected_job_id = None;
        }
        if self.showing_log_job_id == Some(id) {
            self.showing_log_job_id = None;
        }
        self.queue.take_for_edit(id)
    }

    pub fn clear_finished(&mut self) {
        self.queue.clear_finished();
    }
}

/// Flat display row for one chapter in the Chapters panel (panel 23).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterRow {
    pub index: usize,
    pub start_ns: u64,
    pub end_ns: Option<u64>,
    pub time_label: String,
    pub title: String,
    pub hidden: bool,
    pub enabled: bool,
}

/// Pure controller driving the Chapters sidebar (panel 23) and chapter editor.
#[derive(Debug, Clone, Default)]
pub struct ChaptersController {
    pub chapters: ChapterSet,
    pub selected_edition: usize,
    pub selected_chapter: Option<usize>,
    pub default_language: String,
}

impl ChaptersController {
    pub fn new() -> Self {
        Self {
            chapters: ChapterSet::default(),
            selected_edition: 0,
            selected_chapter: None,
            default_language: "en".to_owned(),
        }
    }

    fn ensure_default_edition(&mut self) -> &mut ChapterEdition {
        if self.chapters.editions.is_empty() {
            self.chapters.editions.push(ChapterEdition {
                uid: None,
                default: true,
                hidden: false,
                ordered: false,
                atoms: Vec::new(),
            });
            self.selected_edition = 0;
        }
        let idx = self
            .selected_edition
            .min(self.chapters.editions.len().saturating_sub(1));
        self.selected_edition = idx;
        &mut self.chapters.editions[idx]
    }

    pub fn default_edition_index(&self) -> Option<usize> {
        self.chapters
            .editions
            .iter()
            .position(|e| e.default)
            .or_else(|| (!self.chapters.editions.is_empty()).then_some(0))
    }

    pub fn rows(&self) -> Vec<ChapterRow> {
        self.rows_with(&I18n::bundled())
    }

    pub fn rows_with(&self, i18n: &I18n) -> Vec<ChapterRow> {
        let Some(ed_idx) = self.default_edition_index() else {
            return Vec::new();
        };
        let ed = &self.chapters.editions[ed_idx];
        ed.atoms
            .iter()
            .enumerate()
            .map(|(index, atom)| {
                let title = atom.displays.first().map_or_else(
                    || {
                        let mut args = FluentArgs::new();
                        args.set("arg1", (index + 1) as i64);
                        i18n.format("matroska-mux-chapter-number", &args)
                    },
                    |d| d.title.clone(),
                );
                ChapterRow {
                    index,
                    start_ns: atom.start_ns,
                    end_ns: atom.end_ns,
                    time_label: format_timestamp_ns(atom.start_ns),
                    title,
                    hidden: atom.hidden,
                    enabled: atom.enabled,
                }
            })
            .collect()
    }

    /// Adds a chapter at `time_ms` (snapping to the start of its video frame if `timecodes` is supplied).
    pub fn add_chapter_at_ms(
        &mut self,
        time_ms: u64,
        title: Option<String>,
        timecodes: Option<&Timecodes>,
    ) -> usize {
        let lang = if self.default_language.is_empty() {
            "en".to_owned()
        } else {
            self.default_language.clone()
        };
        let ed = self.ensure_default_edition();
        let next_num = ed.atoms.len() + 1;
        let label = title.unwrap_or_else(|| {
            let mut args = FluentArgs::new();
            args.set("arg1", next_num as i64);
            I18n::bundled().format("matroska-mux-chapter-number", &args)
        });
        ed.atoms.push(ChapterAtom {
            uid: None,
            start_ns: time_ms.saturating_mul(1_000_000),
            end_ns: None,
            hidden: false,
            enabled: true,
            displays: vec![ChapterDisplay {
                title: label,
                language_bcp47: lang,
                language_legacy: None,
            }],
            children: Vec::new(),
        });
        ed.atoms.sort_by_key(|a| a.start_ns);
        if let Some(tc) = timecodes {
            snap_chapters_to_frames(&mut self.chapters, tc);
        }
        let target_ns = time_ms.saturating_mul(1_000_000);
        let idx = self.chapters.editions[self.selected_edition]
            .atoms
            .iter()
            .position(|a| a.start_ns >= target_ns)
            .unwrap_or_else(|| {
                self.chapters.editions[self.selected_edition]
                    .atoms
                    .len()
                    .saturating_sub(1)
            });
        self.selected_chapter = Some(idx);
        idx
    }

    pub fn remove_chapter(&mut self, index: usize) -> bool {
        let Some(ed) = self.chapters.editions.get_mut(self.selected_edition) else {
            return false;
        };
        if index >= ed.atoms.len() {
            return false;
        }
        ed.atoms.remove(index);
        if self.selected_chapter == Some(index) {
            self.selected_chapter = None;
        }
        true
    }

    pub fn renumber(&mut self, pattern: &str) {
        let Some(ed) = self.chapters.editions.get_mut(self.selected_edition) else {
            return;
        };
        for (i, atom) in ed.atoms.iter_mut().enumerate() {
            let name = pattern.replace("{n}", &(i + 1).to_string());
            if let Some(display) = atom.displays.first_mut() {
                display.title = name;
            } else {
                atom.displays.push(ChapterDisplay {
                    title: name,
                    language_bcp47: self.default_language.clone(),
                    language_legacy: None,
                });
            }
        }
    }

    pub fn shift_ms(&mut self, delta_ms: i64) {
        shift_chapters(&mut self.chapters, delta_ms);
    }

    pub fn snap_to_frames(&mut self, timecodes: &Timecodes) {
        snap_chapters_to_frames(&mut self.chapters, timecodes);
    }

    pub fn import_xml(&mut self, bytes: &[u8]) -> Result<(), MuxError> {
        self.chapters = parse_chapters_xml(bytes)?;
        self.selected_edition = 0;
        self.selected_chapter = None;
        Ok(())
    }

    pub fn import_ogm(&mut self, text: &str) -> Result<(), MuxError> {
        let lang = if self.default_language.is_empty() {
            "en"
        } else {
            self.default_language.as_str()
        };
        self.chapters = parse_chapters_ogm(text, lang)?;
        self.selected_edition = 0;
        self.selected_chapter = None;
        Ok(())
    }

    pub fn generate_from_marked_lines(&mut self, lines: &[(i64, &str, &str)]) {
        let lang = if self.default_language.is_empty() {
            "en"
        } else {
            self.default_language.as_str()
        };
        self.chapters = chapters_from_marked_lines(lines, lang);
        self.selected_edition = 0;
        self.selected_chapter = None;
    }

    pub fn generate_every_interval(&mut self, duration_ms: u64, interval_ms: u64, pattern: &str) {
        let lang = if self.default_language.is_empty() {
            "en"
        } else {
            self.default_language.as_str()
        };
        self.chapters = chapters_every_interval(duration_ms, interval_ms, pattern, lang);
        self.selected_edition = 0;
        self.selected_chapter = None;
    }
}

/// Pure controller driving the Mux window (Simple + Advanced views, Q921–Q949).
#[derive(Debug, Clone)]
pub struct MuxWindowController {
    pub view_mode: MuxViewMode,
    pub simple_step: SimpleStep,
    pub advanced_tab: AdvancedTab,
    pub source_path: Option<PathBuf>,
    pub source: Option<MuxSource>,
    pub plan: MuxPlan,
    pub is_hss_document: bool,
    pub hss_chapters: Option<ChapterSet>,
    pub video_chapters: Option<ChapterSet>,
    pub font_summary: FontCheckSummary,
    pub subset_fonts: bool,
    pub output_exists: bool,
    pub replace_existing: bool,
    pub selected_track_index: Option<usize>,
    pub active_preset_name: String,
}

impl Default for MuxWindowController {
    fn default() -> Self {
        Self {
            view_mode: MuxViewMode::Simple,
            simple_step: SimpleStep::Video,
            advanced_tab: AdvancedTab::Output,
            source_path: None,
            source: None,
            plan: MuxPlan::default(),
            is_hss_document: false,
            hss_chapters: None,
            video_chapters: None,
            font_summary: FontCheckSummary::default(),
            subset_fonts: false,
            output_exists: false,
            replace_existing: false,
            selected_track_index: None,
            active_preset_name: I18n::bundled()
                .get("matroska-mux-preset-this-project")
                .into_owned(),
        }
    }
}

impl MuxWindowController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_view_mode(&mut self, mode: MuxViewMode) {
        self.view_mode = mode;
    }

    pub fn video_step_notice(&self) -> Option<MuxStepNotice> {
        self.video_step_notice_with(&I18n::bundled())
    }

    pub fn video_step_notice_with(&self, i18n: &I18n) -> Option<MuxStepNotice> {
        let missing_video = || MuxStepNotice {
            severity: MuxStepSeverity::Error,
            message: i18n.get("matroska-mux-error-no-video").into_owned(),
        };
        let Some(src) = &self.source else {
            return Some(missing_video());
        };
        if !src.has_video() {
            return Some(missing_video());
        }
        let kept_video = self
            .plan
            .tracks
            .iter()
            .any(|t| t.keep && t.track_type == TrackType::Video);
        if !kept_video {
            return Some(missing_video());
        }
        None
    }

    pub fn subtitles_step_notice(&self) -> Option<MuxStepNotice> {
        self.subtitles_step_notice_with(&I18n::bundled())
    }

    pub fn subtitles_step_notice_with(&self, i18n: &I18n) -> Option<MuxStepNotice> {
        if self.font_summary.missing > 0 || self.font_summary.substituted > 0 {
            return Some(MuxStepNotice {
                severity: MuxStepSeverity::Warning,
                message: self.font_summary.summary_line_with(i18n),
            });
        }
        None
    }

    pub fn output_step_notice(&self) -> Option<MuxStepNotice> {
        self.output_step_notice_with(&I18n::bundled())
    }

    pub fn output_step_notice_with(&self, i18n: &I18n) -> Option<MuxStepNotice> {
        if self.plan.output_path.as_os_str().is_empty() {
            return Some(MuxStepNotice {
                severity: MuxStepSeverity::Error,
                message: i18n.get("matroska-mux-error-choose-output").into_owned(),
            });
        }
        if self.output_replaces_any_input() {
            return Some(MuxStepNotice {
                severity: MuxStepSeverity::Error,
                message: i18n
                    .get("matroska-mux-error-output-replaces-input")
                    .into_owned(),
            });
        }
        None
    }

    pub fn output_replaces_any_input(&self) -> bool {
        if self.plan.output_path.as_os_str().is_empty() {
            return false;
        }
        if self
            .source_path
            .as_ref()
            .is_some_and(|p| p == &self.plan.output_path)
        {
            return true;
        }
        self.plan
            .tracks
            .iter()
            .any(|t| t.keep && t.source_file == self.plan.output_path)
            || self
                .plan
                .attachments
                .iter()
                .any(|a| a.keep && a.path == self.plan.output_path)
    }

    pub fn video_summary(&self) -> String {
        self.video_summary_with(&I18n::bundled())
    }

    pub fn video_summary_with(&self, i18n: &I18n) -> String {
        let name = self
            .source_path
            .as_ref()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| i18n.get("matroska-mux-no-video-selected").into_owned());
        let videos = self
            .plan
            .tracks
            .iter()
            .filter(|t| t.keep && t.track_type == TrackType::Video)
            .count();
        let audios: Vec<&str> = self
            .plan
            .tracks
            .iter()
            .filter(|t| t.keep && t.track_type == TrackType::Audio)
            .map(|t| t.language.as_deref().unwrap_or("und"))
            .collect();
        let mut args = FluentArgs::new();
        args.set("arg1", name);
        args.set("arg2", videos as i64);
        if audios.is_empty() {
            i18n.format("matroska-mux-video-summary", &args)
        } else {
            args.set("arg3", audios.len() as i64);
            args.set("arg4", audios.join(", "));
            i18n.format("matroska-mux-video-audio-summary", &args)
        }
    }

    pub fn subtitles_summary(&self) -> String {
        self.subtitles_summary_with(&I18n::bundled())
    }

    pub fn subtitles_summary_with(&self, i18n: &I18n) -> String {
        let subs = self
            .plan
            .tracks
            .iter()
            .filter(|t| t.keep && t.track_type == TrackType::Subtitles)
            .count();
        let mut args = FluentArgs::new();
        args.set("count", subs as i64);
        args.set("arg1", self.font_summary.summary_line_with(i18n));
        i18n.format("matroska-mux-subtitles-summary", &args)
    }

    pub fn chapters_summary(&self) -> String {
        self.chapters_summary_with(&I18n::bundled())
    }

    pub fn chapters_summary_with(&self, i18n: &I18n) -> String {
        match self.plan.chapters_choice {
            ChapterSourceChoice::Hss => {
                let count = self
                    .hss_chapters
                    .as_ref()
                    .and_then(|c| c.editions.first())
                    .map_or(0, |e| e.atoms.len());
                let mut args = FluentArgs::new();
                args.set("count", count as i64);
                i18n.format("matroska-mux-chapters-from-hss", &args)
            }
            ChapterSourceChoice::Video => {
                let count = self
                    .video_chapters
                    .as_ref()
                    .and_then(|c| c.editions.first())
                    .map_or_else(
                        || self.source.as_ref().map_or(0, |s| s.chapter_count),
                        |e| e.atoms.len(),
                    );
                let mut args = FluentArgs::new();
                args.set("count", count as i64);
                i18n.format("matroska-mux-chapters-from-video", &args)
            }
            ChapterSourceChoice::None => i18n.get("matroska-mux-no-chapters").into_owned(),
        }
    }

    pub fn output_summary(&self) -> String {
        self.output_summary_with(&I18n::bundled())
    }

    pub fn output_summary_with(&self, i18n: &I18n) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", self.plan.output_path.display().to_string());
        let id = if self.output_exists {
            if self.replace_existing {
                "matroska-mux-output-replaces-existing"
            } else {
                "matroska-mux-output-already-exists"
            }
        } else {
            "matroska-mux-output-new-file"
        };
        i18n.format(id, &args)
    }

    /// True when no blocking errors exist (warnings such as missing fonts keep Mux enabled per Q948).
    pub fn can_mux(&self) -> bool {
        self.video_step_notice()
            .is_none_or(|n| n.severity != MuxStepSeverity::Error)
            && self
                .output_step_notice()
                .is_none_or(|n| n.severity != MuxStepSeverity::Error)
    }

    /// True only when header-only `mkvpropedit` edit-in-place is valid (Q943).
    pub fn can_edit_in_place(&self) -> bool {
        let (Some(src_path), Some(src)) = (&self.source_path, &self.source) else {
            return false;
        };
        if &self.plan.output_path != src_path {
            return false;
        }
        if self.plan.tracks.len() != src.tracks.len() {
            return false;
        }
        self.plan
            .tracks
            .iter()
            .zip(&src.tracks)
            .all(|(p, s)| p.keep && p.from_source && p.source_track_id == s.id)
    }

    /// Adds an attachment to the plan, rejecting `.hss` files per Q920 / docs/ux/mkv-mux.md.
    pub fn add_attachment(
        &mut self,
        path: PathBuf,
        description: Option<String>,
    ) -> Result<(), MuxError> {
        let is_hss = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("hss"));
        if is_hss {
            return Err(MuxError::new(
                MuxProblem::HssForbidden,
                I18n::bundled()
                    .get("matroska-mux-error-hss-forbidden")
                    .into_owned(),
            ));
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let is_font = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc" | "woff" | "woff2"
            )
        });
        let mime_type = if is_font {
            font_mime_type(&name, self.plan.legacy_font_types).to_owned()
        } else {
            "application/octet-stream".to_owned()
        };
        self.plan.attachments.push(MuxAttachmentPlan {
            path,
            name,
            mime_type,
            description,
            keep: true,
            is_font,
        });
        Ok(())
    }

    pub fn reorder_track(&mut self, from: usize, to: usize) -> bool {
        if from >= self.plan.tracks.len() || to >= self.plan.tracks.len() {
            return false;
        }
        let item = self.plan.tracks.remove(from);
        self.plan.tracks.insert(to, item);
        if self.selected_track_index == Some(from) {
            self.selected_track_index = Some(to);
        }
        true
    }

    pub fn toggle_track_keep(&mut self, index: usize) -> bool {
        if let Some(track) = self.plan.tracks.get_mut(index) {
            track.keep = !track.keep;
            true
        } else {
            false
        }
    }

    pub fn set_track_name(&mut self, index: usize, name: Option<String>) -> bool {
        if let Some(track) = self.plan.tracks.get_mut(index) {
            track.name = name;
            true
        } else {
            false
        }
    }

    pub fn set_track_language(&mut self, index: usize, lang: Option<String>) -> bool {
        if let Some(track) = self.plan.tracks.get_mut(index) {
            track.language = lang;
            true
        } else {
            false
        }
    }

    pub fn set_track_flags(&mut self, index: usize, flags: TrackFlags) -> bool {
        if let Some(track) = self.plan.tracks.get_mut(index) {
            track.flags = flags;
            true
        } else {
            false
        }
    }

    pub fn save_as_preset(&self, output_pattern: Option<String>) -> MuxPreset {
        preset_from_plan(&self.plan, output_pattern)
    }

    pub fn build_options(&self) -> Result<Vec<String>, MuxError> {
        build_mkvmerge_options(&self.plan)
    }

    pub fn export_recipe(&self, mkvmerge_program: &str) -> Result<ExportedRecipeBundle, MuxError> {
        export_recipe_bundle(&self.plan, mkvmerge_program)
    }
}
