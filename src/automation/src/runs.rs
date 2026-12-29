use hikari_settings::{SettingType, SettingValue, Settings, SettingsStorage, convert, ids};
use std::collections::VecDeque;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::Instant;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RunTimestamp {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl RunTimestamp {
    pub const fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Self {
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        }
    }

    pub fn now() -> Self {
        let now = jiff::Timestamp::now().to_zoned_datetime(jiff::tz::TimeZone::system());
        Self {
            year: i32::from(now.year()),
            month: now.month() as u8,
            day: now.day() as u8,
            hour: now.hour() as u8,
            minute: now.minute() as u8,
            second: now.second() as u8,
        }
    }

    pub fn iso_string(self) -> String {
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    pub fn file_stamp(self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}-{:02}",
            self.year, self.month, self.day, self.hour, self.minute
        )
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RunLineLevel {
    Debug(i32),
    #[default]
    Unlevelled,
    HostError,
    HostInfo,
}

impl RunLineLevel {
    pub const NO_LEVEL: i32 = -1;
    pub const HOST_ERROR: i32 = -2;
    pub const HOST_INFO: i32 = -3;

    pub fn from_raw(level: i32) -> Self {
        match level {
            Self::NO_LEVEL => Self::Unlevelled,
            Self::HOST_ERROR => Self::HostError,
            Self::HOST_INFO => Self::HostInfo,
            n if n >= 0 => Self::Debug(n),
            _ => Self::Unlevelled,
        }
    }

    pub fn as_raw(self) -> i32 {
        match self {
            Self::Debug(n) => n,
            Self::Unlevelled => Self::NO_LEVEL,
            Self::HostError => Self::HOST_ERROR,
            Self::HostInfo => Self::HOST_INFO,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationRunLine {
    pub level: RunLineLevel,
    pub elapsed_ms: i64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AutomationRun {
    pub id: i32,
    pub macro_name: String,
    pub script: String,
    pub document: String,
    pub started: RunTimestamp,
    pub started_at_ms: i64,
    pub duration_ms: Option<i64>,
    pub state: String,
    pub task: String,
    pub message: String,
    pub progress: f64,
    pub lines: Vec<AutomationRunLine>,
    open: bool,
    chars: usize,
    full: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunCutNotes {
    pub output: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LinesDelta {
    pub run_id: i32,
    pub first: usize,
    pub last: usize,
    pub changed: Option<usize>,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    text.chars().take(max_chars).collect()
}

fn take_chars_prefix(text: &str, max_chars: usize) -> (&str, usize) {
    if max_chars == 0 {
        return ("", 0);
    }
    let mut count = 0usize;
    for (byte_idx, _) in text.char_indices() {
        if count == max_chars {
            return (&text[..byte_idx], count);
        }
        count += 1;
    }
    (text, count)
}

pub struct AutomationRuns {
    runs: VecDeque<AutomationRun>,
    next_id: i32,
    clock: Box<dyn FnMut() -> i64>,
    wall_clock: Box<dyn FnMut() -> RunTimestamp>,
    removed_ids: Vec<i32>,
    cut_notes: RunCutNotes,
}

impl Default for AutomationRuns {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationRuns {
    pub const KEPT: usize = 20;
    pub const MAX_LINES: usize = 10_000;
    pub const MAX_CHARS: usize = 4_000_000;
    pub const MAX_NOTE_LINES: usize = 200;
    pub const MAX_TEXT: usize = 4_000;

    pub fn new() -> Self {
        let made = Instant::now();
        Self {
            runs: VecDeque::new(),
            next_id: 1,
            clock: Box::new(move || i64::try_from(made.elapsed().as_millis()).unwrap_or(i64::MAX)),
            wall_clock: Box::new(RunTimestamp::now),
            removed_ids: Vec::new(),
            cut_notes: RunCutNotes::default(),
        }
    }

    pub fn set_clock(&mut self, clock: impl FnMut() -> i64 + 'static) {
        self.clock = Box::new(clock);
    }

    pub fn set_wall_clock(&mut self, wall_clock: impl FnMut() -> RunTimestamp + 'static) {
        self.wall_clock = Box::new(wall_clock);
    }

    pub fn set_cut_notes(&mut self, notes: RunCutNotes) {
        self.cut_notes = notes;
    }

    pub fn take_removed_ids(&mut self) -> Vec<i32> {
        std::mem::take(&mut self.removed_ids)
    }

    pub fn count(&self) -> usize {
        self.runs.len()
    }

    pub fn run(&self, id: i32) -> Option<&AutomationRun> {
        self.runs.iter().find(|r| r.id == id)
    }

    fn run_mut(&mut self, id: i32) -> Option<&mut AutomationRun> {
        self.runs.iter_mut().find(|r| r.id == id)
    }

    pub fn row_of(&self, id: i32) -> Option<usize> {
        self.runs.iter().position(|r| r.id == id)
    }

    pub fn id_at(&self, row: usize) -> i32 {
        self.runs.get(row).map_or(0, |r| r.id)
    }

    pub fn run_at(&self, row: usize) -> Option<&AutomationRun> {
        self.runs.get(row)
    }

    pub fn document_of(&self, id: i32) -> String {
        self.run(id).map(|r| r.document.clone()).unwrap_or_default()
    }

    pub fn begin(&mut self, macro_name: &str, script: &str, document: &str) -> i32 {
        while self.runs.len() >= Self::KEPT {
            let Some(row) = self.runs.iter().rposition(|r| r.duration_ms.is_some()) else {
                break;
            };
            let removed = self.runs.remove(row).unwrap();
            self.removed_ids.push(removed.id);
        }
        let id = self.next_id;
        self.next_id += 1;
        let started = (self.wall_clock)();
        let started_at_ms = (self.clock)();
        self.runs.push_front(AutomationRun {
            id,
            macro_name: truncate_chars(macro_name, Self::MAX_TEXT),
            script: truncate_chars(script, Self::MAX_TEXT),
            document: truncate_chars(document, Self::MAX_TEXT),
            started,
            started_at_ms,
            duration_ms: None,
            state: "running".to_owned(),
            task: String::new(),
            message: String::new(),
            progress: -1.0,
            lines: Vec::new(),
            open: false,
            chars: 0,
            full: false,
        });
        id
    }

    pub fn append(&mut self, id: i32, text: &str, level: RunLineLevel) -> Option<LinesDelta> {
        if text.is_empty() {
            return None;
        }
        let now = (self.clock)();
        let run = self.runs.iter_mut().find(|run| run.id == id)?;
        if run.full {
            return None;
        }
        let level = match level {
            RunLineLevel::Debug(n) => RunLineLevel::Debug(n.max(0)),
            other => other,
        };
        let at = now - run.started_at_ms;
        let mut changed = None;
        let first = run.lines.len();
        let mut rest = text;
        let mut at_start = true;
        while !rest.is_empty() {
            if run.lines.len() >= Self::MAX_LINES || run.chars >= Self::MAX_CHARS {
                run.full = true;
                break;
            }
            let (segment, next_rest, has_newline) = match rest.find('\n') {
                Some(idx) => (&rest[..idx], &rest[idx + 1..], true),
                None => (rest, "", false),
            };
            let avail = Self::MAX_CHARS.saturating_sub(run.chars);
            let (piece, piece_chars) = take_chars_prefix(segment, avail);
            if piece.len() < segment.len() {
                run.full = true;
            }
            run.chars += piece_chars;
            if at_start && run.open && !run.lines.is_empty() {
                let last_idx = run.lines.len() - 1;
                run.lines[last_idx].text.push_str(piece);
                changed = Some(last_idx);
            } else {
                run.lines.push(AutomationRunLine {
                    level,
                    elapsed_ms: at,
                    text: piece.to_owned(),
                });
            }
            at_start = false;
            run.open = !has_newline;
            if !has_newline || run.full {
                break;
            }
            rest = next_rest;
            if rest.is_empty() {
                run.open = false;
            }
        }
        if run.full {
            run.lines.push(AutomationRunLine {
                level: RunLineLevel::HostInfo,
                elapsed_ms: at,
                text: self.cut_notes.output.clone(),
            });
            run.open = false;
        }
        if run.lines.len() > first || changed.is_some() {
            Some(LinesDelta {
                run_id: id,
                first,
                last: run.lines.len().saturating_sub(1),
                changed,
            })
        } else {
            None
        }
    }

    pub fn note(&mut self, id: i32, text: &str, kind: RunLineLevel) -> Option<LinesDelta> {
        if text.is_empty() {
            return None;
        }
        let now = (self.clock)();
        let run = self.runs.iter_mut().find(|run| run.id == id)?;
        let at = now - run.started_at_ms;
        let first = run.lines.len();
        let trimmed = text.trim_end_matches('\n');
        let (body, _) = take_chars_prefix(trimmed, Self::MAX_CHARS);
        let mut cut = body.len() < trimmed.len();
        let mut rest = body;
        for i in 0.. {
            if i == Self::MAX_NOTE_LINES {
                cut = true;
                break;
            }
            let (segment, next_rest) = match rest.find('\n') {
                Some(idx) => (&rest[..idx], Some(&rest[idx + 1..])),
                None => (rest, None),
            };
            run.lines.push(AutomationRunLine {
                level: if i == 0 {
                    kind
                } else {
                    RunLineLevel::Unlevelled
                },
                elapsed_ms: at,
                text: segment.to_owned(),
            });
            match next_rest {
                Some(n) => rest = n,
                None => break,
            }
        }
        if cut {
            run.lines.push(AutomationRunLine {
                level: RunLineLevel::HostInfo,
                elapsed_ms: at,
                text: self.cut_notes.message.clone(),
            });
        }
        run.open = false;
        Some(LinesDelta {
            run_id: id,
            first,
            last: run.lines.len().saturating_sub(1),
            changed: None,
        })
    }

    pub fn set_task(&mut self, id: i32, task: &str) {
        if let Some(run) = self.run_mut(id) {
            run.task = truncate_chars(task, Self::MAX_TEXT);
        }
    }

    pub fn set_progress(&mut self, id: i32, percent: f64) {
        if let Some(run) = self.run_mut(id) {
            run.progress = percent;
        }
    }

    pub fn finish(&mut self, id: i32, state: &str, message: &str) {
        let now = (self.clock)();
        if let Some(run) = self.run_mut(id) {
            run.state = state.to_owned();
            run.message = truncate_chars(message, Self::MAX_TEXT);
            run.duration_ms = Some(now - run.started_at_ms);
            run.open = false;
        }
    }

    /// Whether [`Self::clear`] has a run to remove: one that has ended.
    pub fn can_clear(&self) -> bool {
        self.runs.iter().any(|run| run.duration_ms.is_some())
    }

    pub fn clear(&mut self) -> Vec<i32> {
        let mut removed = Vec::new();
        let mut i = self.runs.len();
        while i > 0 {
            i -= 1;
            if self.runs[i].duration_ms.is_none() {
                continue;
            }
            let r = self.runs.remove(i).unwrap();
            removed.push(r.id);
            self.removed_ids.push(r.id);
        }
        removed
    }

    pub fn level_name(level: RunLineLevel) -> String {
        match level {
            RunLineLevel::Debug(0) => "fatal".to_owned(),
            RunLineLevel::Debug(1) => "error".to_owned(),
            RunLineLevel::Debug(2) => "warning".to_owned(),
            RunLineLevel::Debug(3) => "hint".to_owned(),
            RunLineLevel::Debug(4) => "debug".to_owned(),
            RunLineLevel::Debug(5) => "trace".to_owned(),
            RunLineLevel::Debug(n) if n > 5 => n.to_string(),
            _ => String::new(),
        }
    }

    pub fn elapsed_text(ms: i64) -> String {
        let ms = ms.max(0);
        format!("{}:{:02}.{:03}", ms / 60_000, (ms / 1_000) % 60, ms % 1_000)
    }

    pub fn text(
        &self,
        id: i32,
        times: bool,
        accept: impl Fn(&AutomationRunLine) -> bool,
        header: bool,
    ) -> String {
        let Some(run) = self.run(id) else {
            return String::new();
        };
        let mut out = String::new();
        if header {
            out.push_str(&format!("{} ({})\n", run.macro_name, run.script));
            if !run.document.is_empty() {
                out.push_str(&run.document);
                out.push('\n');
            }
            out.push_str(&format!("{}, {}\n", run.started.iso_string(), run.state));
            if !run.message.is_empty() {
                out.push_str(&run.message);
                out.push('\n');
            }
            out.push('\n');
        }
        for line in &run.lines {
            if !accept(line) {
                continue;
            }
            if times {
                out.push_str(&Self::elapsed_text(line.elapsed_ms));
                out.push(' ');
            }
            if matches!(line.level, RunLineLevel::Debug(_)) {
                out.push('[');
                out.push_str(&Self::level_name(line.level));
                out.push_str("] ");
            }
            out.push_str(&line.text);
            out.push('\n');
        }
        out
    }
}

#[derive(Debug, Clone)]
pub struct AutomationRunLines {
    run_id: i32,
    level_limit: i32,
    filter: String,
    times: bool,
    shown: Vec<usize>,
}

impl Default for AutomationRunLines {
    fn default() -> Self {
        Self::new()
    }
}

impl AutomationRunLines {
    pub fn new() -> Self {
        Self {
            run_id: 0,
            level_limit: 5,
            filter: String::new(),
            times: false,
            shown: Vec::new(),
        }
    }

    pub fn set_run(&mut self, runs: &AutomationRuns, run_id: i32) {
        self.run_id = run_id;
        self.rebuild(runs);
    }

    pub fn set_level_limit(&mut self, runs: &AutomationRuns, level: i32) {
        let clamped = level.clamp(0, 5);
        if self.level_limit != clamped {
            self.level_limit = clamped;
            self.rebuild(runs);
        }
    }

    pub fn set_filter_text(&mut self, runs: &AutomationRuns, text: &str) {
        if self.filter != text {
            self.filter = text.to_owned();
            self.rebuild(runs);
        }
    }

    pub fn set_times(&mut self, on: bool) {
        self.times = on;
    }

    pub fn times(&self) -> bool {
        self.times
    }

    /// Reads `automation.runLogTimes` from `settings` and updates timestamp display.
    pub fn sync_from_settings<S: SettingsStorage>(&mut self, settings: &Settings<S>) {
        self.times = settings.boolean(ids::AUTOMATION_RUN_LOG_TIMES);
    }

    /// Applies `automation.runLogTimes` when `id` matches; returns `true` when handled.
    pub fn setting_changed<S: SettingsStorage>(
        &mut self,
        id: &str,
        settings: &Settings<S>,
    ) -> bool {
        if id != ids::AUTOMATION_RUN_LOG_TIMES {
            return false;
        }
        self.sync_from_settings(settings);
        true
    }

    /// Applies a `SettingValue` delivered by `Hub::bind` for `automation.runLogTimes`.
    pub fn apply_times_value(&mut self, value: &SettingValue) -> bool {
        let SettingValue::Bool(on) = convert(value, SettingType::Bool) else {
            return false;
        };
        self.times = on;
        true
    }

    pub fn count(&self) -> usize {
        self.shown.len()
    }

    pub fn total(&self, runs: &AutomationRuns) -> usize {
        runs.run(self.run_id).map_or(0, |r| r.lines.len())
    }

    pub fn accepts(&self, line: &AutomationRunLine) -> bool {
        if let RunLineLevel::Debug(lvl) = line.level
            && lvl > self.level_limit
        {
            return false;
        }
        let needle = self.filter.trim();
        if needle.is_empty() {
            return true;
        }
        line.text.to_lowercase().contains(&needle.to_lowercase())
    }

    pub fn rebuild(&mut self, runs: &AutomationRuns) {
        self.shown.clear();
        if let Some(run) = runs.run(self.run_id) {
            for (idx, line) in run.lines.iter().enumerate() {
                if self.accepts(line) {
                    self.shown.push(idx);
                }
            }
        }
    }

    pub fn on_lines_added(&mut self, runs: &AutomationRuns, delta: LinesDelta) {
        if delta.run_id != self.run_id {
            return;
        }
        let Some(run) = runs.run(self.run_id) else {
            return;
        };
        if let Some(changed) = delta.changed
            && let Some(line) = run.lines.get(changed)
        {
            let takes = self.accepts(line);
            if let Some(pos) = self.shown.iter().position(|&idx| idx == changed) {
                if !takes {
                    self.shown.remove(pos);
                }
            } else if takes {
                self.shown.push(changed);
            }
        }
        for i in delta.first..=delta.last {
            if Some(i) != delta.changed
                && let Some(line) = run.lines.get(i)
                && self.accepts(line)
            {
                self.shown.push(i);
            }
        }
    }

    pub fn on_run_removed(&mut self, runs: &AutomationRuns, removed_id: i32) {
        if removed_id == self.run_id {
            self.rebuild(runs);
        }
    }

    pub fn line_at<'a>(
        &self,
        runs: &'a AutomationRuns,
        row: usize,
    ) -> Option<&'a AutomationRunLine> {
        let run = runs.run(self.run_id)?;
        let idx = *self.shown.get(row)?;
        run.lines.get(idx)
    }

    pub fn texts(&self, runs: &AutomationRuns) -> Vec<String> {
        let Some(run) = runs.run(self.run_id) else {
            return Vec::new();
        };
        self.shown
            .iter()
            .filter_map(|&idx| run.lines.get(idx).map(|l| l.text.clone()))
            .collect()
    }

    pub fn count_at(&self, runs: &AutomationRuns, level: RunLineLevel) -> usize {
        let Some(run) = runs.run(self.run_id) else {
            return 0;
        };
        run.lines.iter().filter(|l| l.level == level).count()
    }

    pub fn shown_text(&self, runs: &AutomationRuns) -> String {
        runs.text(self.run_id, self.times, |l| self.accepts(l), false)
    }

    pub fn save_shown(&self, runs: &AutomationRuns, path: &Path) -> io::Result<()> {
        let body = runs.text(self.run_id, self.times, |l| self.accepts(l), true);
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        let written = fs::File::create(&tmp).and_then(|mut file| {
            file.write_all(body.as_bytes())?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp, path)
        });
        if written.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        written
    }

    pub fn suggested_name(&self, runs: &AutomationRuns) -> String {
        let Some(run) = runs.run(self.run_id) else {
            return String::new();
        };
        let sanitized: String = run
            .macro_name
            .chars()
            .map(|c| {
                if "\\/:*?\"<>|".contains(c) || (c as u32) < 32 {
                    '_'
                } else {
                    c
                }
            })
            .collect();
        format!("{sanitized} {}.log", run.started.file_stamp())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_settings::{Defaults, Hub, MemoryStorage, WindowId, find_setting};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn run_log_lines_syncs_automation_run_log_times_live_and_formats_output() {
        let now = Rc::new(std::cell::Cell::new(1000_i64));
        let now_ref = Rc::clone(&now);
        let mut runs = AutomationRuns::new();
        runs.set_clock(move || now_ref.get());
        let id = runs.begin("Test", "m.lua", "");
        now.set(2250);
        runs.append(id, "hello", RunLineLevel::Unlevelled);

        let mut settings = Settings::new(MemoryStorage::default());
        let mut lines = AutomationRunLines::new();
        lines.set_run(&runs, id);
        lines.sync_from_settings(&settings);
        assert!(!lines.times());
        assert_eq!(lines.shown_text(&runs), "hello\n");

        settings.set(ids::AUTOMATION_RUN_LOG_TIMES, true).unwrap();
        assert!(lines.setting_changed(ids::AUTOMATION_RUN_LOG_TIMES, &settings));
        assert!(lines.times());
        assert_eq!(
            lines.shown_text(&runs),
            format!("{} hello\n", AutomationRuns::elapsed_text(1250))
        );
        assert!(!lines.setting_changed(ids::AUTOMATION_TRACE_LEVEL, &settings));

        let lines_rc = Rc::new(RefCell::new(lines));
        let mut hub = Hub::new(Defaults::default());
        let w = WindowId(1);
        hub.open_window(w, None, false);
        let target = Rc::clone(&lines_rc);
        hub.bind(
            find_setting(ids::AUTOMATION_RUN_LOG_TIMES).unwrap(),
            w,
            move |val| {
                target.borrow_mut().apply_times_value(val);
            },
        );
        hub.set(ids::AUTOMATION_RUN_LOG_TIMES, true).unwrap();
        assert!(lines_rc.borrow().times());
        hub.reset(ids::AUTOMATION_RUN_LOG_TIMES);
        assert!(!lines_rc.borrow().times());
    }
}
