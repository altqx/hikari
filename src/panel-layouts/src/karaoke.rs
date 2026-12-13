use std::collections::BTreeSet;

use hikari_audio_core::{AudioKaraoke, KaraokeCharClass, KaraokeLine, KaraokeSplitRules};
use hikari_document::{Command, DocumentSession, Selection};
use hikari_grid_core::{FoldState, GridColumn, LineTableModel};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{FileStorage, SettingValue, Settings, ids};
use hikari_subtitle::{Line, LineId};

use crate::presets::{PRESET_KARAOKE, PanelRect, PresetArrangement};

pub const TYPING_BURST_GAP_MS: u64 = 1200;
const AUTO_COMMIT_IDLE_MS: u64 = 350;
const ROW_HEIGHT_PX: f32 = 22.0;

/// Verified panel arrangement for the shipped Karaoke preset.
#[derive(Clone, Debug, PartialEq)]
pub struct KaraokeArrangement {
    pub inner: PresetArrangement,
}

impl KaraokeArrangement {
    pub fn build(width: f32, height: f32) -> Self {
        Self {
            inner: PresetArrangement::for_preset(PRESET_KARAOKE, width, height),
        }
    }

    pub fn rect(&self, panel: &str) -> Option<PanelRect> {
        self.inner.rects.get(panel).copied()
    }

    pub fn is_valid_shipped_geometry(&self) -> bool {
        let (Some(video), Some(templates), Some(audio), Some(grid)) = (
            self.rect("Video"),
            self.rect("Template"),
            self.rect("Audio"),
            self.rect("Grid"),
        ) else {
            return false;
        };
        !self.inner.is_panel_visible("Editor")
            && templates.x > video.right() - 1.0
            && (templates.bottom() - video.bottom()).abs() < 2.0
            && video.width < templates.width + 2.0
            && audio.y > video.bottom() - 1.0
            && audio.y > templates.bottom() - 1.0
            && (audio.x - grid.x).abs() < 2.0
            && (audio.right() - grid.right()).abs() < 2.0
            && audio.x < video.x + 2.0
            && audio.right() > templates.right() - 2.0
            && grid.y > audio.bottom() - 1.0
            && video.height > audio.height
            && video.height > grid.height
            && grid.height < ROW_HEIGHT_PX * 9.0 + 1.0
            && grid.height > ROW_HEIGHT_PX * 6.0
    }
}

/// Manages Karaoke mode flags (`audio.karaoke`, `grid.foldGenerated`, `workspace.karaokeTurnedOn`),
/// burst-coalesced typing commits, and live `AudioKaraoke` syllable sync.
#[derive(Clone)]
pub struct KaraokeModeController {
    tabs: Vec<String>,
    active_tab: usize,
    audio_karaoke: bool,
    fold_generated: bool,
    turned_on_by_karaoke: BTreeSet<String>,
    pending_draft: Option<(LineId, String)>,
    last_keystroke_ms: Option<u64>,
    last_commit_ms: Option<u64>,
    last_commit_line: Option<LineId>,
    last_commit_merged_text: Option<String>,
    audio_model: AudioKaraoke,
}

impl Default for KaraokeModeController {
    fn default() -> Self {
        Self::new()
    }
}

impl KaraokeModeController {
    pub fn new() -> Self {
        Self {
            tabs: vec!["Editing".to_owned()],
            active_tab: 0,
            audio_karaoke: false,
            fold_generated: false,
            turned_on_by_karaoke: BTreeSet::new(),
            pending_draft: None,
            last_keystroke_ms: None,
            last_commit_ms: None,
            last_commit_line: None,
            last_commit_merged_text: None,
            audio_model: AudioKaraoke::default(),
        }
    }

    /// Restores `audio.karaoke`, `grid.foldGenerated`, and `workspace.karaokeTurnedOn` from `store`.
    pub fn from_store(store: &Settings<FileStorage>, active_preset: &str) -> Self {
        let mut ctrl = Self::new();
        ctrl.tabs = vec![active_preset.to_owned()];
        ctrl.audio_karaoke = store.boolean(ids::AUDIO_KARAOKE);
        ctrl.fold_generated = store.boolean(ids::GRID_FOLD_GENERATED);
        for item in store.list(ids::WORKSPACE_KARAOKE_TURNED_ON) {
            ctrl.turned_on_by_karaoke.insert(item);
        }
        ctrl
    }

    pub fn save_to_store(&self, store: &mut Settings<FileStorage>) {
        let _ = store.set(ids::AUDIO_KARAOKE, SettingValue::Bool(self.audio_karaoke));
        let _ = store.set(
            ids::GRID_FOLD_GENERATED,
            SettingValue::Bool(self.fold_generated),
        );
        let list: Vec<String> = self.turned_on_by_karaoke.iter().cloned().collect();
        let _ = store.set(ids::WORKSPACE_KARAOKE_TURNED_ON, SettingValue::List(list));
        store.storage_mut().flush();
    }

    pub fn active_preset(&self) -> &str {
        self.tabs
            .get(self.active_tab)
            .map_or("Editing", String::as_str)
    }

    pub fn add_tab(&mut self) -> usize {
        self.tabs.push("Editing".to_owned());
        self.tabs.len() - 1
    }

    pub fn select_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            self.active_tab = index;
        }
    }

    pub fn audio_karaoke(&self) -> bool {
        self.audio_karaoke
    }

    pub fn fold_generated(&self) -> bool {
        self.fold_generated
    }

    pub fn toggle_audio_karaoke(&mut self) {
        self.audio_karaoke = !self.audio_karaoke;
        self.turned_on_by_karaoke.remove(ids::AUDIO_KARAOKE);
    }

    pub fn set_fold_generated(&mut self, on: bool) {
        self.fold_generated = on;
        self.turned_on_by_karaoke.remove(ids::GRID_FOLD_GENERATED);
    }

    pub fn grid_fold_menu_label<'a>(&self, i18n: &'a I18n) -> std::borrow::Cow<'a, str> {
        i18n.get("grid-fold-generated-lines")
    }

    pub fn apply_preset(&mut self, preset: &str) {
        let was_karaoke = self.active_preset() == PRESET_KARAOKE;
        let now_karaoke = preset == PRESET_KARAOKE;
        if let Some(slot) = self.tabs.get_mut(self.active_tab) {
            *slot = preset.to_owned();
        }

        if now_karaoke && !was_karaoke {
            if !self.audio_karaoke {
                self.audio_karaoke = true;
                self.turned_on_by_karaoke
                    .insert(ids::AUDIO_KARAOKE.to_owned());
            }
            if !self.fold_generated {
                self.fold_generated = true;
                self.turned_on_by_karaoke
                    .insert(ids::GRID_FOLD_GENERATED.to_owned());
            }
        } else if !now_karaoke && !self.turned_on_by_karaoke.is_empty() {
            let owned = std::mem::take(&mut self.turned_on_by_karaoke);
            if owned.contains(ids::AUDIO_KARAOKE) {
                self.audio_karaoke = false;
            }
            if owned.contains(ids::GRID_FOLD_GENERATED) {
                self.fold_generated = false;
            }
        }
    }

    pub fn audio_model(&self) -> &AudioKaraoke {
        &self.audio_model
    }

    pub fn sync_audio_line(&mut self, line: &Line) {
        let text_str = String::from_utf8_lossy(&line.text);
        let kline = KaraokeLine {
            text: text_str.encode_utf16().collect(),
            start_ms: (line.start.value.microseconds() / 1000).clamp(0, i64::from(i32::MAX)) as i32,
            end_ms: (line.end.value.microseconds() / 1000).clamp(0, i64::from(i32::MAX)) as i32,
        };
        self.audio_model.split(
            &kline,
            false,
            &KaraokeSplitRules::default(),
            &KaraokeCharClass::default(),
        );
    }

    pub fn draft_line(&self) -> Option<LineId> {
        self.pending_draft.as_ref().map(|(id, _)| *id)
    }

    pub fn draft_text(&self) -> Option<&str> {
        self.pending_draft.as_ref().map(|(_, t)| t.as_str())
    }

    pub fn discard_draft(&mut self, session: &mut DocumentSession) {
        self.pending_draft = None;
        self.last_keystroke_ms = None;
        session.discard_draft();
    }

    /// Appends typed text to `line_id`'s live draft without immediately mutating the document.
    pub fn type_text(
        &mut self,
        session: &mut DocumentSession,
        line_id: LineId,
        typed: &str,
        now_ms: u64,
    ) {
        let base = match &self.pending_draft {
            Some((id, text)) if *id == line_id => text.clone(),
            _ => session
                .document()
                .line(line_id)
                .map(|l| String::from_utf8_lossy(&l.text).into_owned())
                .unwrap_or_default(),
        };
        let next = format!("{base}{typed}");
        self.pending_draft = Some((line_id, next.clone()));
        self.last_keystroke_ms = Some(now_ms);
        session.edit_draft_text(line_id, next.into_bytes());
    }

    /// Advances simulated time; in Karaoke mode commits idle typing after `AUTO_COMMIT_IDLE_MS`,
    /// coalescing bursts within `TYPING_BURST_GAP_MS` into one undo step.
    pub fn tick(&mut self, session: &mut DocumentSession, now_ms: u64) -> bool {
        if self.active_preset() != PRESET_KARAOKE {
            return false;
        }
        let Some(last_key) = self.last_keystroke_ms else {
            return false;
        };
        if now_ms.saturating_sub(last_key) < AUTO_COMMIT_IDLE_MS {
            return false;
        }
        self.flush_typing(session, now_ms)
    }

    /// Commits pending typing immediately on focus loss when in Karaoke mode.
    pub fn on_focus_lost(&mut self, session: &mut DocumentSession, now_ms: u64) -> bool {
        if self.active_preset() != PRESET_KARAOKE {
            return false;
        }
        self.flush_typing(session, now_ms)
    }

    fn flush_typing(&mut self, session: &mut DocumentSession, now_ms: u64) -> bool {
        let Some((line_id, text)) = self.pending_draft.take() else {
            return false;
        };
        self.last_keystroke_ms = None;
        session.discard_draft();

        let within_burst = self.last_commit_line == Some(line_id)
            && self
                .last_commit_ms
                .is_some_and(|prev| now_ms.saturating_sub(prev) <= TYPING_BURST_GAP_MS)
            && session.document().line(line_id).is_some_and(|l| {
                l.text.as_slice()
                    == self
                        .last_commit_merged_text
                        .as_deref()
                        .unwrap_or("")
                        .as_bytes()
            });

        if within_burst {
            let _ = session.undo();
        }
        let rev = session.revision();
        let touches = BTreeSet::from([line_id]);
        let next_bytes = text.as_bytes().to_vec();
        let committed = session
            .run(Command::new("Edit text", rev, touches, false, move |doc| {
                let Some(mut updated) = doc.line(line_id).map(|l| (**l).clone()) else {
                    return false;
                };
                updated.text = next_bytes;
                doc.replace_line(updated.into())
            }))
            .is_ok();
        if committed {
            self.last_commit_ms = Some(now_ms);
            self.last_commit_line = Some(line_id);
            self.last_commit_merged_text = Some(text);
            if let Some(line) = session.document().line(line_id) {
                self.sync_audio_line(line);
            }
        }
        committed
    }
}

/// Summary cells displayed for one collapsed generated-lines run in the grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldedRowSummary {
    pub number: String,
    pub start: String,
    pub end: String,
    pub style: String,
    pub effect: String,
    pub summary_text: String,
    pub count: usize,
}

/// Manages folded generated-line runs, selection expansion, navigation, and Find unfolding on top
/// of `hikari_grid_core::LineTableModel` and `DocumentSession`.
pub struct FoldedGridController {
    model: LineTableModel,
}

impl Default for FoldedGridController {
    fn default() -> Self {
        Self::new()
    }
}

impl FoldedGridController {
    pub fn new() -> Self {
        Self {
            model: LineTableModel::new(),
        }
    }

    pub fn model(&self) -> &LineTableModel {
        &self.model
    }

    pub fn sync(&mut self, session: &DocumentSession) {
        self.model.set_document(session.document(), None);
    }

    pub fn set_fold_generated(&mut self, session: &mut DocumentSession, on: bool) {
        self.model.set_document(session.document(), None);
        self.model.set_fold_generated(on);
        if on {
            self.expand_selection_for_collapsed_runs(session);
        }
    }

    pub fn fold_generated(&self) -> bool {
        self.model.fold_generated()
    }

    pub fn visible_doc_rows(&self) -> Vec<usize> {
        (0..self.model.row_count())
            .filter(|&row| !self.model.folded_member(row))
            .collect()
    }

    pub fn fold_state(&self, doc_row: usize) -> FoldState {
        self.model.fold_state(doc_row)
    }

    /// Estimated number-column width in logical pixels (widens when folded ranges are shown).
    pub fn number_column_width(&self) -> f32 {
        let base = 52.0_f32;
        if self.model.folded_runs().is_empty() {
            base
        } else {
            let range_width = "000–000".chars().count() as f32 * 8.0 + 8.0;
            base.max(range_width)
        }
    }

    /// Returns the `[first..=last]` document row range of the generated run containing `doc_row`.
    pub fn run_bounds(&self, doc_row: usize) -> Option<(usize, usize)> {
        if self.model.fold_state(doc_row) != FoldState::NotRunFirst {
            let count = self.model.run_lines(doc_row).len();
            if count > 0 {
                return Some((doc_row, doc_row + count - 1));
            }
        }
        for start in (0..doc_row).rev() {
            if self.model.fold_state(start) != FoldState::NotRunFirst {
                let count = self.model.run_lines(start).len();
                if doc_row < start + count {
                    return Some((start, start + count - 1));
                }
                break;
            }
        }
        None
    }

    pub fn folded_summary(&self, doc_row: usize, i18n: &I18n) -> Option<FoldedRowSummary> {
        if self.model.fold_state(doc_row) != FoldState::Folded {
            return None;
        }
        let count = self.model.run_lines(doc_row).len();
        if count == 0 {
            return None;
        }
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(count));
        Some(FoldedRowSummary {
            number: self.model.display_text(doc_row, GridColumn::Number),
            start: self.model.display_text(doc_row, GridColumn::Start),
            end: self.model.display_text(doc_row, GridColumn::End),
            style: self.model.display_text(doc_row, GridColumn::Style),
            effect: self.model.display_text(doc_row, GridColumn::Effect),
            summary_text: i18n.format("grid-generated-lines", &args),
            count,
        })
    }

    pub fn selection_status(&self, session: &DocumentSession, i18n: &I18n) -> String {
        let mut args = FluentArgs::new();
        args.set(
            "arg1",
            FluentValue::from(session.selection().selected.len()),
        );
        i18n.format("status-bar-lines-selected", &args)
    }

    fn row_ids_for_click(&self, session: &DocumentSession, doc_row: usize) -> Vec<LineId> {
        if self.model.fold_state(doc_row) == FoldState::Folded {
            let run = self.model.run_lines(doc_row);
            if !run.is_empty() {
                return run;
            }
        }
        session
            .document()
            .lines()
            .nth(doc_row)
            .map(|l| vec![l.id])
            .unwrap_or_default()
    }

    fn expand_selection_for_collapsed_runs(&self, session: &mut DocumentSession) {
        let mut next = session.selection().clone();
        let mut changed = false;
        for run_start in self.model.folded_runs() {
            let run_ids = self.model.run_lines(run_start);
            if run_ids.is_empty() {
                continue;
            }
            if run_ids.iter().any(|id| next.selected.contains(id)) {
                for id in &run_ids {
                    if next.selected.insert(*id) {
                        changed = true;
                    }
                }
                if next
                    .active
                    .is_some_and(|a| run_ids.contains(&a) && a != run_ids[0])
                {
                    next.active = Some(run_ids[0]);
                    changed = true;
                }
            }
        }
        if changed {
            session.set_selection(next);
        }
    }

    pub fn click_row(
        &self,
        session: &mut DocumentSession,
        doc_row: usize,
        shift: bool,
        ctrl: bool,
    ) {
        let ids = self.row_ids_for_click(session, doc_row);
        let Some(&first) = ids.first() else {
            return;
        };
        if ctrl {
            let mut next = session.selection().clone();
            let all_selected = ids.iter().all(|id| next.selected.contains(id));
            if all_selected {
                for id in &ids {
                    next.selected.remove(id);
                }
            } else {
                for id in &ids {
                    next.selected.insert(*id);
                }
                next.active = Some(first);
                next.anchor = Some(first);
            }
            session.set_selection(next);
        } else if shift {
            let anchor_id = session
                .selection()
                .anchor
                .or(session.selection().active)
                .unwrap_or(first);
            let anchor_row = session.document().row(anchor_id).unwrap_or(doc_row);
            let lo = anchor_row.min(doc_row);
            let hi = anchor_row.max(doc_row);
            let mut selected = BTreeSet::new();
            for row in lo..=hi {
                for id in self.row_ids_for_click(session, row) {
                    selected.insert(id);
                }
            }
            session.set_selection(Selection {
                active: Some(first),
                anchor: Some(anchor_id),
                extent: Some(first),
                selected,
            });
        } else {
            let selected: BTreeSet<LineId> = ids.into_iter().collect();
            session.set_selection(Selection {
                active: Some(first),
                anchor: Some(first),
                extent: None,
                selected,
            });
        }
    }

    pub fn arrow_down(&self, session: &mut DocumentSession) {
        let visible = self.visible_doc_rows();
        if visible.is_empty() {
            return;
        }
        let active_row = session
            .selection()
            .active
            .and_then(|id| session.document().row(id))
            .unwrap_or(0);
        let pos = visible.iter().position(|&r| r == active_row).unwrap_or(0);
        let next_row = visible[(pos + 1).min(visible.len() - 1)];
        self.click_row(session, next_row, false, false);
    }

    /// Toggles fold on the run starting at `doc_row`, selecting the whole run as its first line
    /// when collapsing back down.
    pub fn toggle_fold(&mut self, session: &mut DocumentSession, doc_row: usize) -> bool {
        let state = self.model.fold_state(doc_row);
        if state == FoldState::NotRunFirst {
            return false;
        }
        let Some(first_id) = self.model.line_at(doc_row) else {
            return false;
        };
        let next_folded = state == FoldState::Unfolded;
        self.model.set_run_folded(first_id, next_folded);
        if next_folded {
            self.expand_selection_for_collapsed_runs(session);
        }
        true
    }

    /// Right arrow unfolds a collapsed run; Left arrow folds an expanded run.
    pub fn arrow_fold(&mut self, session: &mut DocumentSession, expand: bool) -> bool {
        let Some(active_id) = session.selection().active else {
            return false;
        };
        let Some(active_row) = session.document().row(active_id) else {
            return false;
        };
        let Some((start, _)) = self.run_bounds(active_row) else {
            return false;
        };
        let state = self.model.fold_state(start);
        if expand {
            if state == FoldState::Folded {
                return self.toggle_fold(session, start);
            }
            false
        } else if state == FoldState::Unfolded {
            let changed = self.toggle_fold(session, start);
            if changed {
                self.click_row(session, start, false, false);
            }
            changed
        } else {
            false
        }
    }

    /// Selects a specific subset of document rows; if the subset covers only part of a collapsed
    /// run, unfolds that run so the partial selection is visible.
    pub fn select_exact_rows(&mut self, session: &mut DocumentSession, rows: &[usize]) {
        let row_set: BTreeSet<usize> = rows.iter().copied().collect();
        let mut to_unfold = Vec::new();
        for run_start in self.model.folded_runs() {
            let count = self.model.run_lines(run_start).len();
            let in_run = (run_start..run_start + count)
                .filter(|r| row_set.contains(r))
                .count();
            if in_run > 0
                && in_run < count
                && let Some(first_id) = self.model.line_at(run_start)
            {
                to_unfold.push(first_id);
            }
        }
        for id in to_unfold {
            self.model.set_run_folded(id, false);
        }
        let ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let selected: BTreeSet<LineId> = rows.iter().filter_map(|&r| ids.get(r).copied()).collect();
        let active = rows.first().and_then(|&r| ids.get(r).copied());
        session.set_selection(Selection {
            active,
            anchor: active,
            extent: None,
            selected,
        });
    }

    /// Finds the next line matching `needle` (case-insensitive), unfolding its collapsed run if
    /// needed, and selects that line.
    pub fn find_next(&mut self, session: &mut DocumentSession, needle: &str) -> Option<usize> {
        let lower = needle.to_lowercase();
        let texts: Vec<String> = session
            .document()
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect();
        let total = texts.len();
        if total == 0 {
            return None;
        }
        let start = session
            .selection()
            .active
            .and_then(|id| session.document().row(id))
            .map_or(0, |r| r + 1);
        for offset in 0..total {
            let row = (start + offset) % total;
            if texts[row].to_lowercase().contains(&lower) {
                self.select_exact_rows(session, &[row]);
                return Some(row);
            }
        }
        None
    }

    pub fn delete_selected_lines(&mut self, session: &mut DocumentSession) -> bool {
        let ids = session.selection().selected.clone();
        if ids.is_empty() {
            return false;
        }
        let rev = session.revision();
        let remove_ids = ids.clone();
        let ok = session
            .run(Command::new("Delete lines", rev, ids, false, move |doc| {
                doc.remove_lines_if(|line| remove_ids.contains(&line.id)) > 0
            }))
            .is_ok();
        if ok {
            self.sync(session);
        }
        ok
    }

    pub fn delete_text_on_selected(&mut self, session: &mut DocumentSession) -> bool {
        let ids = session.selection().selected.clone();
        if ids.is_empty() {
            return false;
        }
        let rev = session.revision();
        let target_ids = ids.clone();
        let ok = session
            .run(Command::new("Delete text", rev, ids, false, move |doc| {
                doc.update_lines(|line| {
                    if !target_ids.contains(&line.id) {
                        return None;
                    }
                    let mut next = (**line).clone();
                    next.text.clear();
                    Some(next.into())
                }) > 0
            }))
            .is_ok();
        if ok {
            self.sync(session);
        }
        ok
    }
}
