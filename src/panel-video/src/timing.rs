use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use hikari_document::{CommandRefusal, DocumentSession};
use hikari_subtitle::LineId;
use hikari_tools::center_times::center_times_in_frames;
use hikari_tools::timebase::LegacyTimebase as ToolsTimebase;
use hikari_tools::timecodes_file::{Timecodes, TimecodesRules, parse_timecodes};
use hikari_video::selection::SubtitleRendererSelection;
use hikari_video::subtitle_render::SubtitleRendererPort;
use hikari_video::timing::{
    LegacyTimebase as VideoTimebase, legacy_insert_time_from_video, set_times_from_video,
};

/// Upper bound on VFR timecodes file size read by [`read_timecodes_file_bounded`].
pub const MAX_TIMECODES_FILE_BYTES: usize = 32 * 1024 * 1024;

/// Coalesces multiple subtitle document/draft edits within a single UI turn into one video
/// overlay refresh.
#[derive(Clone, Debug, Default)]
pub struct VideoRefreshCoalescer {
    dirty: bool,
    pending_text: Option<String>,
    subtitle_updates: u64,
    last_rendered_text: String,
}

impl VideoRefreshCoalescer {
    pub fn mark_edited(&mut self, text: impl Into<String>) {
        self.pending_text = Some(text.into());
        self.dirty = true;
    }

    /// Flushes at most one subtitle render for all edits queued since the last flush.
    pub fn flush(&mut self) -> bool {
        if !self.dirty {
            return false;
        }
        self.dirty = false;
        if let Some(t) = self.pending_text.take() {
            self.last_rendered_text = t;
        }
        self.subtitle_updates = self.subtitle_updates.saturating_add(1);
        true
    }

    pub fn subtitle_updates(&self) -> u64 {
        self.subtitle_updates
    }

    pub fn last_rendered_text(&self) -> &str {
        &self.last_rendered_text
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }
}

/// Bridges live draft edits to the video subtitle overlay honoring `video.disableLiveEditing`.
#[derive(Clone, Debug, Default)]
pub struct LiveEditOverlayBridge {
    disable_live_editing: bool,
    committed_text: String,
    draft_text: Option<String>,
    renders: u64,
}

impl LiveEditOverlayBridge {
    pub fn new(committed: impl Into<String>) -> Self {
        Self {
            disable_live_editing: false,
            committed_text: committed.into(),
            draft_text: None,
            renders: 0,
        }
    }

    pub fn set_disable_live_editing(&mut self, disabled: bool) {
        if self.disable_live_editing != disabled {
            self.disable_live_editing = disabled;
            self.renders = self.renders.saturating_add(1);
        }
    }

    pub fn edit_draft(&mut self, draft: impl Into<String>) {
        self.draft_text = Some(draft.into());
        if !self.disable_live_editing {
            self.renders = self.renders.saturating_add(1);
        }
    }

    pub fn commit_draft(&mut self) {
        if let Some(draft) = self.draft_text.take() {
            self.committed_text = draft;
            self.renders = self.renders.saturating_add(1);
        }
    }

    pub fn discard_draft(&mut self) {
        if self.draft_text.take().is_some() && !self.disable_live_editing {
            self.renders = self.renders.saturating_add(1);
        }
    }

    pub fn shown_text(&self) -> &str {
        if !self.disable_live_editing
            && let Some(draft) = self.draft_text.as_deref()
        {
            return draft;
        }
        &self.committed_text
    }

    pub fn committed_text(&self) -> &str {
        &self.committed_text
    }

    pub fn render_count(&self) -> u64 {
        self.renders
    }
}

/// Video-panel bridge around L0 [`SubtitleRendererSelection`] tracking active provider switches
/// and forced overlay refreshes on the loaded video.
pub struct VideoSubtitleFilterBridge<L: SubtitleRendererPort> {
    selection: SubtitleRendererSelection<L>,
    overlay_generation: u64,
}

impl<L: SubtitleRendererPort> VideoSubtitleFilterBridge<L> {
    pub fn new(selection: SubtitleRendererSelection<L>) -> Self {
        Self {
            selection,
            overlay_generation: 1,
        }
    }

    pub fn selection(&self) -> &SubtitleRendererSelection<L> {
        &self.selection
    }

    pub fn selection_mut(&mut self) -> &mut SubtitleRendererSelection<L> {
        &mut self.selection
    }

    pub fn switch_provider(&mut self, provider: &str, allow_external: bool) -> bool {
        let changed = self
            .selection
            .select_with_platform(provider, allow_external);
        if changed {
            self.overlay_generation = self.overlay_generation.saturating_add(1);
        }
        changed
    }

    pub fn overlay_generation(&self) -> u64 {
        self.overlay_generation
    }
}

/// Boundary entry mapping a video frame to the subtitle line that owns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubtitleBoundary {
    pub frame: i32,
    pub line_id: LineId,
    pub line_number: usize,
}

/// Steps across subtitle start/end frame boundaries from the pending requested frame so rapid
/// consecutive boundary presses advance without waiting for decode completion.
#[derive(Clone, Debug, Default)]
pub struct SubtitleBoundaryStepper {
    pending_frame: i32,
    shown_frame: i32,
    active_line_number: usize,
}

impl SubtitleBoundaryStepper {
    pub fn new(initial_frame: i32, active_line_number: usize) -> Self {
        Self {
            pending_frame: initial_frame,
            shown_frame: initial_frame,
            active_line_number,
        }
    }

    pub fn pending_frame(&self) -> i32 {
        self.pending_frame
    }

    pub fn shown_frame(&self) -> i32 {
        self.shown_frame
    }

    pub fn active_line_number(&self) -> usize {
        self.active_line_number
    }

    pub fn settle(&mut self) {
        self.shown_frame = self.pending_frame;
    }

    /// Builds sorted unique subtitle start/end frame boundaries for `session` using `timebase`.
    pub fn boundaries(
        session: &DocumentSession,
        timebase: &VideoTimebase,
    ) -> Vec<SubtitleBoundary> {
        let mut out = Vec::new();
        for (idx, line) in session.document().lines().enumerate() {
            if line.comment || line.unparsed {
                continue;
            }
            let start_ms = (line.start.value.microseconds() / 1_000) as i32;
            let end_ms = (line.end.value.microseconds() / 1_000) as i32;
            let start_frame = timebase.frame_at(start_ms);
            let end_frame = (timebase.frame_at(end_ms) - 1).max(start_frame);
            let line_number = idx + 1;
            out.push(SubtitleBoundary {
                frame: start_frame,
                line_id: line.id,
                line_number,
            });
            if end_frame != start_frame {
                out.push(SubtitleBoundary {
                    frame: end_frame,
                    line_id: line.id,
                    line_number,
                });
            }
        }
        out.sort_by_key(|b| (b.frame, b.line_number));
        out.dedup_by_key(|b| b.frame);
        out
    }

    /// Steps to the next (`forward == true`) or previous (`forward == false`) boundary starting
    /// from `pending_frame`. Yields (`None`) when focus is inside a text input field.
    pub fn step(
        &mut self,
        session: &DocumentSession,
        timebase: &VideoTimebase,
        forward: bool,
        in_text_field: bool,
    ) -> Option<SubtitleBoundary> {
        if in_text_field {
            return None;
        }
        let boundaries = Self::boundaries(session, timebase);
        let chosen = if forward {
            boundaries
                .iter()
                .copied()
                .find(|b| b.frame > self.pending_frame)
        } else {
            boundaries
                .iter()
                .rev()
                .copied()
                .find(|b| b.frame < self.pending_frame)
        }?;
        self.pending_frame = chosen.frame;
        self.active_line_number = chosen.line_number;
        Some(chosen)
    }
}

/// Reads and parses a VFR timecodes file using a bounded read (`MAX_TIMECODES_FILE_BYTES`) and
/// refusing symlinks and non-regular files.
pub fn read_timecodes_file_bounded(path: &Path) -> Result<Timecodes, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("failed stating timecodes: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("refusing to read symlink or non-file timecodes".to_owned());
    }
    let file = File::open(path).map_err(|e| format!("failed opening timecodes: {e}"))?;
    let mut buf = Vec::new();
    file.take((MAX_TIMECODES_FILE_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed reading timecodes: {e}"))?;
    if buf.len() > MAX_TIMECODES_FILE_BYTES {
        return Err("timecodes file exceeds size limit".to_owned());
    }
    let text = String::from_utf8(buf).map_err(|e| format!("invalid UTF-8 timecodes: {e}"))?;
    parse_timecodes(&text, TimecodesRules::AEGISUB)
        .map_err(|e| format!("invalid timecodes ({:?}) at line {}", e.problem, e.line))
}

/// Per-tab loaded VFR timecodes entry.
#[derive(Clone, Debug)]
pub struct LoadedTabTimecodes {
    pub path: PathBuf,
    pub starts_ms: Vec<i32>,
    pub average_fps: f64,
}

impl LoadedTabTimecodes {
    pub fn video_timebase(&self) -> VideoTimebase {
        VideoTimebase::new(self.starts_ms.clone(), self.average_fps)
    }

    pub fn tools_timebase(&self) -> ToolsTimebase {
        ToolsTimebase::new(self.starts_ms.clone(), self.average_fps)
    }

    pub fn fps_field_text(&self) -> String {
        if (self.average_fps - self.average_fps.round()).abs() < 1e-3 {
            format!("{}", self.average_fps.round() as i64)
        } else {
            format!("{:.3}", self.average_fps)
        }
    }

    pub fn fps_tooltip(&self) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("Frames per second, average of the timecodes file {name}")
    }
}

/// Stores per-tab VFR timecode overrides so switching tabs activates that tab's frame times and
/// opening a fresh video clears the active tab's override.
#[derive(Clone, Debug, Default)]
pub struct TabTimecodesRegistry {
    active_tab: u64,
    per_tab: HashMap<u64, LoadedTabTimecodes>,
}

impl TabTimecodesRegistry {
    pub fn select_tab(&mut self, tab_id: u64) {
        self.active_tab = tab_id;
    }

    pub fn active_tab(&self) -> u64 {
        self.active_tab
    }

    pub fn open_for_active_tab(&mut self, path: &Path) -> Result<&LoadedTabTimecodes, String> {
        let parsed = read_timecodes_file_bounded(path)?;
        let starts_ms: Vec<i32> = parsed
            .starts_ms
            .iter()
            .map(|&ms| ms.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
            .collect();
        let average_fps = if starts_ms.len() >= 2 {
            let span_ms =
                i64::from(*starts_ms.last().unwrap_or(&0)).saturating_sub(i64::from(starts_ms[0]));
            if span_ms > 0 {
                ((starts_ms.len() - 1) as f64) * 1000.0 / (span_ms as f64)
            } else {
                24.0
            }
        } else {
            24.0
        };
        let entry = LoadedTabTimecodes {
            path: path.to_path_buf(),
            starts_ms,
            average_fps,
        };
        self.per_tab.insert(self.active_tab, entry);
        Ok(self.per_tab.get(&self.active_tab).expect("inserted"))
    }

    pub fn close_for_active_tab(&mut self) -> bool {
        self.per_tab.remove(&self.active_tab).is_some()
    }

    pub fn active(&self) -> Option<&LoadedTabTimecodes> {
        self.per_tab.get(&self.active_tab)
    }

    pub fn effective_video_timebase(&self, video_fps: f64) -> VideoTimebase {
        self.active()
            .map(LoadedTabTimecodes::video_timebase)
            .unwrap_or_else(|| VideoTimebase::new(Vec::new(), video_fps))
    }

    pub fn effective_tools_timebase(&self, video_fps: f64) -> ToolsTimebase {
        self.active()
            .map(LoadedTabTimecodes::tools_timebase)
            .unwrap_or_else(|| ToolsTimebase::new(Vec::new(), video_fps))
    }
}

/// Inserts start or end time from the active video frame into selected lines via L0
/// [`set_times_from_video`].
pub fn insert_time_from_video(
    session: &mut DocumentSession,
    timebase: &VideoTimebase,
    frame: i32,
    end: bool,
) -> Result<i32, CommandRefusal> {
    if timebase.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let tell_ms = timebase.ms_at(frame);
    let ms = legacy_insert_time_from_video(timebase, tell_ms, !end, 0);
    set_times_from_video(session, end, ms)?;
    Ok(ms)
}

/// Centers selected line start and end times inside their current frames via L0
/// [`center_times_in_frames`].
pub fn center_selected_times_in_frames(
    session: &mut DocumentSession,
    timebase: &ToolsTimebase,
) -> Result<(), CommandRefusal> {
    center_times_in_frames(session, timebase)
}
