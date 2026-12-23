use hikari_i18n::{FluentArgs, I18n};
use hikari_matroska::Timecodes;
use hikari_matroska::mux::chapters::{
    ChapterAtom, ChapterDisplay, ChapterEdition, ChapterSet, chapters_every_interval,
    chapters_from_marked_lines, format_timestamp_ns, parse_chapters_ogm, parse_chapters_xml,
    shift_chapters, snap_chapters_to_frames,
};
use hikari_matroska::mux::runner::{MuxJob, MuxJobState, MuxQueue};
use hikari_matroska::mux::{MuxError, MuxPlan};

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
                default: true,
                ..ChapterEdition::default()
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
