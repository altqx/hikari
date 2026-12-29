use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::rc::Rc;

use crate::accel::same_chord;
use crate::ids::{
    FIRST_SCRIPT_HOTKEY_ID, HotkeyKey, HotkeyWindow, VIDEO_5_SECONDS_BACKWARD_ID,
    VIDEO_PLAY_PAUSE_ID, hotkey_name, hotkey_names, hotkey_order, hotkey_window_name,
    hotkey_window_of, is_plugin_command,
};
use crate::map::{Hotkey, HotkeyMap, default_hotkey, default_hotkeys};

/// Natural numeric-aware case-insensitive comparison (`"Macro 2"` before `"Macro 10"`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let an = take_digits(&mut ai);
                let bn = take_digits(&mut bi);
                let ord = compare_numeric_str(&an, &bn);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(ac), Some(bc)) => {
                ai.next();
                bi.next();
                let ord = ac.to_lowercase().cmp(bc.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn take_digits(iter: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut out = String::new();
    while let Some(&c) = iter.peek() {
        if c.is_ascii_digit() {
            out.push(c);
            iter.next();
        } else {
            break;
        }
    }
    out
}

fn compare_numeric_str(a: &str, b: &str) -> Ordering {
    let at = a.trim_start_matches('0');
    let bt = b.trim_start_matches('0');
    at.len()
        .cmp(&bt.len())
        .then_with(|| at.cmp(bt))
        .then_with(|| a.len().cmp(&b.len()))
}

fn in_video_play_range(id: i32) -> bool {
    (VIDEO_PLAY_PAUSE_ID..=VIDEO_5_SECONDS_BACKWARD_ID).contains(&id)
}

fn video_or_audio(window: HotkeyWindow) -> bool {
    matches!(window, HotkeyWindow::Video | HotkeyWindow::Audio)
}

fn report_name(key: HotkeyKey, hotkey: &Hotkey) -> String {
    match hotkey_name(key.id) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => hotkey.name.clone(),
    }
}

fn windows_overlap(a: HotkeyKey, b: HotkeyKey) -> bool {
    a.window == b.window || a.window == HotkeyWindow::Global || b.window == HotkeyWindow::Global
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConflict {
    pub doubled: bool,
    pub count: usize,
    pub message: String,
    pub can_switch: bool,
    pub can_set_anyway: bool,
    pub commands: Vec<String>,
    pub holders: Vec<HotkeyKey>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyAnswer {
    Switch,
    Delete,
    SetAnyway,
    Cancel,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HotkeyFilterMode {
    #[default]
    All = 0,
    SetShortcuts = 1,
    Global = 2,
    Grid = 3,
    Editor = 4,
    Video = 5,
    Audio = 6,
    Automation = 7,
    Plugins = 8,
    NodeGraph = 9,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HotkeySourceFilter {
    #[default]
    All = 0,
    BuiltIn = 1,
    Yours = 2,
    Plugins = 3,
    Macros = 4,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum HiddenBlockState {
    #[default]
    None = 0,
    Hidden = 1,
    Shown = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyListRow {
    pub text: String,
    pub text_modified: bool,
    pub name: String,
    pub accel: String,
    pub key_modified: bool,
    pub key: HotkeyKey,
    pub visible: u8,
}

pub type NameLessFn = Box<dyn Fn(&str, &str) -> bool>;
pub type RowSearchAlsoFn = Box<dyn Fn(&HotkeyListRow) -> String>;

#[derive(Default)]
pub struct HotkeyListOrder {
    pub menu: Vec<i32>,
    pub name_less: Option<NameLessFn>,
}

#[derive(Default)]
struct ConflictScan {
    doubled: bool,
    names: String,
    commands: Vec<String>,
    holders: Vec<HotkeyKey>,
    audio_named: bool,
}

fn add_conflict_name(scan: &mut ConflictScan, key: HotkeyKey, hotkey: &Hotkey) {
    if !scan.names.is_empty() {
        scan.names.push_str(", ");
    }
    let cmd = report_name(key, hotkey);
    scan.names
        .push_str(&format!("{} {}", hotkey_window_name(key.window), cmd));
    scan.commands.push(cmd);
    scan.holders.push(key);
}

fn conflict_question(scan: ConflictScan, count: usize) -> HotkeyConflict {
    if scan.doubled {
        HotkeyConflict {
            doubled: true,
            count,
            message: format!(
                "This hotkey already exists for \"{}\".\nWhat to do?",
                scan.names
            ),
            can_switch: true,
            can_set_anyway: false,
            commands: scan.commands,
            holders: scan.holders,
        }
    } else {
        HotkeyConflict {
            doubled: false,
            count,
            message: format!(
                "This shortcut already exists in {} as a shortcut for \"{}\".\nWhat would you like to do?",
                if count > 1 {
                    "other windows"
                } else {
                    "another window"
                },
                scan.names
            ),
            can_switch: count < 2,
            can_set_anyway: true,
            commands: scan.commands,
            holders: scan.holders,
        }
    }
}

/// Undoable, filterable, conflict-aware editor state backing Settings › Shortcuts.
pub struct HotkeyList {
    copy: HotkeyMap,
    rows: Vec<Rc<HotkeyListRow>>,
    filtered: Vec<Rc<HotkeyListRow>>,
    history: Vec<Vec<Rc<HotkeyListRow>>>,
    iter: usize,
    sel: Option<usize>,
    modified: bool,
    is_filtered: bool,
    filter_mode: HotkeyFilterMode,
    source_filter: HotkeySourceFilter,
    conflicts_only: bool,
    search_text: String,
    search_also: Option<RowSearchAlsoFn>,
}

impl Default for HotkeyList {
    fn default() -> Self {
        Self::new(HotkeyMap::new())
    }
}

impl HotkeyList {
    pub fn new(copy: HotkeyMap) -> Self {
        Self {
            copy,
            rows: Vec::new(),
            filtered: Vec::new(),
            history: Vec::new(),
            iter: 0,
            sel: None,
            modified: false,
            is_filtered: false,
            filter_mode: HotkeyFilterMode::All,
            source_filter: HotkeySourceFilter::All,
            conflicts_only: false,
            search_text: String::new(),
            search_also: None,
        }
    }

    /// Returns the working copy (which outlives `clear` / dialog reopen until committed).
    pub fn copy_map(&self) -> &HotkeyMap {
        &self.copy
    }

    pub fn into_copy_map(self) -> HotkeyMap {
        self.copy
    }

    pub fn clear(&mut self) {
        self.history.clear();
        self.iter = 0;
        self.rows.clear();
        self.filtered.clear();
    }

    fn append_row(&mut self, text: String, name: String, accel: String, key: HotkeyKey) {
        let row = Rc::new(HotkeyListRow {
            text,
            text_modified: false,
            name,
            accel,
            key_modified: false,
            key,
            visible: 1,
        });
        self.rows.push(Rc::clone(&row));
        self.filtered.push(row);
    }

    pub fn build(
        &mut self,
        live: &HotkeyMap,
        hidden: Option<&dyn Fn(i32) -> bool>,
        order: &HotkeyListOrder,
    ) {
        let mut unlisted = live.clone();
        let named = hotkey_names();

        for window in HotkeyWindow::ALL {
            let mut ids = Vec::new();
            let mut placed = BTreeSet::new();
            let mut place = |id: i32| {
                if named.contains_key(&id) && hotkey_window_of(id) == window && placed.insert(id) {
                    ids.push(id);
                }
            };
            if window == HotkeyWindow::Global {
                for &id in &order.menu {
                    place(id);
                }
            }
            for &id in hotkey_order(window) {
                place(id);
            }
            for &id in named.keys() {
                place(id);
            }
            for id in ids {
                if hidden.is_some_and(|f| f(id)) {
                    continue;
                }
                let key = HotkeyKey { id, window };
                let accel = unlisted.remove(&key).map(|h| h.accel).unwrap_or_default();
                let name = named[&id].to_owned();
                let text = format!("{} {}", hotkey_window_name(window), name);
                self.append_row(text, name, accel, key);
            }

            let matching_keys: Vec<HotkeyKey> = unlisted
                .keys()
                .copied()
                .filter(|k| k.window == window)
                .collect();
            let mut rest: Vec<(HotkeyKey, String, String)> = Vec::new();
            for key in matching_keys {
                if let Some(hotkey) = unlisted.remove(&key) {
                    let name = named
                        .get(&key.id)
                        .map(|s| (*s).to_owned())
                        .unwrap_or(hotkey.name);
                    rest.push((key, name, hotkey.accel));
                }
            }
            rest.sort_by(|a, b| {
                if let Some(less) = &order.name_less {
                    if less(&a.1, &b.1) {
                        Ordering::Less
                    } else if less(&b.1, &a.1) {
                        Ordering::Greater
                    } else {
                        a.0.id.cmp(&b.0.id)
                    }
                } else {
                    a.1.cmp(&b.1).then_with(|| a.0.id.cmp(&b.0.id))
                }
            });
            for (key, name, accel) in rest {
                let text = format!("{} {}", hotkey_window_name(window), name);
                self.append_row(text, name, accel, key);
            }
        }

        self.history.push(self.rows.clone());
        self.sel = self.find_shown(0);
    }

    pub fn add_rows(&mut self, more: &HotkeyMap) {
        let selected = self.sel.and_then(|idx| self.filtered.get(idx)).cloned();
        for (&key, hotkey) in more {
            let mut row = HotkeyListRow {
                text: format!("{} {}", hotkey_window_name(key.window), hotkey.name),
                text_modified: false,
                name: hotkey.name.clone(),
                accel: hotkey.accel.clone(),
                key_modified: false,
                key,
                visible: 1,
            };
            let vis = self.shown_now(&row);
            row.visible = u8::from(vis);
            if !vis {
                self.is_filtered = true;
            }
            let rc = Rc::new(row);
            self.rows.push(Rc::clone(&rc));
            for step in &mut self.history {
                step.push(Rc::clone(&rc));
            }
        }
        self.rebuild_filtered();
        if let Some(sel_row) = selected
            && let Some(pos) = self.filtered.iter().position(|r| Rc::ptr_eq(r, &sel_row))
        {
            self.sel = Some(pos);
        }
    }

    pub fn remove_unchanged_rows(&mut self, gone: impl Fn(&HotkeyListRow) -> bool) {
        let selected = self.sel.and_then(|idx| self.filtered.get(idx)).cloned();
        let dropped: Vec<Rc<HotkeyListRow>> = self
            .rows
            .iter()
            .filter(|row| {
                gone(row)
                    && self
                        .history
                        .iter()
                        .all(|step| step.iter().any(|s| Rc::ptr_eq(s, row)))
            })
            .cloned()
            .collect();
        if dropped.is_empty() {
            return;
        }
        for row in &dropped {
            self.rows.retain(|r| !Rc::ptr_eq(r, row));
            for step in &mut self.history {
                step.retain(|r| !Rc::ptr_eq(r, row));
            }
        }
        self.rebuild_filtered();
        if let Some(sel_row) = selected
            && let Some(pos) = self.filtered.iter().position(|r| Rc::ptr_eq(r, &sel_row))
        {
            self.sel = Some(pos);
        } else if let Some(sel) = self.sel
            && sel >= self.filtered.len()
        {
            self.sel = self.filtered.len().checked_sub(1);
        }
    }

    pub fn row_count(&self) -> usize {
        self.rows.len()
    }

    pub fn row(&self, index: usize) -> &HotkeyListRow {
        &self.rows[index]
    }

    pub fn shown(&self) -> Vec<usize> {
        self.filtered
            .iter()
            .filter_map(|r| self.rows.iter().position(|row| Rc::ptr_eq(row, r)))
            .collect()
    }

    pub fn modified(&self) -> bool {
        self.modified
    }

    pub fn is_filtered(&self) -> bool {
        self.is_filtered
    }

    pub fn filter_mode(&self) -> HotkeyFilterMode {
        self.filter_mode
    }

    pub fn source_filter(&self) -> HotkeySourceFilter {
        self.source_filter
    }

    pub fn conflicts_only(&self) -> bool {
        self.conflicts_only
    }

    pub fn search_text(&self) -> &str {
        &self.search_text
    }

    pub fn can_undo(&self) -> bool {
        self.iter > 0
    }

    pub fn can_redo(&self) -> bool {
        self.iter + 1 < self.history.len()
    }

    pub fn clashes(&self, index: usize) -> Vec<usize> {
        let Some(row) = self.rows.get(index) else {
            return Vec::new();
        };
        if row.accel.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::new();
        for (i, other) in self.rows.iter().enumerate() {
            if i != index
                && same_chord(&other.accel, &row.accel)
                && windows_overlap(other.key, row.key)
            {
                out.push(i);
            }
        }
        out
    }

    pub fn filter_source(&mut self, source: HotkeySourceFilter) {
        self.source_filter = source;
        self.filter(self.filter_mode);
    }

    pub fn filter_conflicts(&mut self, on: bool) {
        self.conflicts_only = on;
        self.filter(self.filter_mode);
    }

    pub fn search(&mut self, text: impl Into<String>, also: Option<RowSearchAlsoFn>) {
        self.search_text = text.into().to_lowercase();
        self.search_also = also;
        self.filter(self.filter_mode);
    }

    pub fn filter(&mut self, mode: HotkeyFilterMode) {
        self.filter_mode = mode;
        self.sel = Some(0);
        self.is_filtered = false;
        let vis_flags: Vec<bool> = self.rows.iter().map(|r| self.shown_now(r)).collect();
        for (row, vis) in self.rows.iter_mut().zip(vis_flags) {
            if !vis {
                self.is_filtered = true;
            }
            let new_vis = u8::from(vis);
            if row.visible != new_vis {
                let mut cloned = (**row).clone();
                cloned.visible = new_vis;
                *row = Rc::new(cloned);
            }
        }
        self.rebuild_filtered();
        if self.filtered.is_empty() {
            self.sel = None;
        }
    }

    fn shown_now(&self, row: &HotkeyListRow) -> bool {
        if !shown_by_filter(self.filter_mode, row) || !shown_by_source(self.source_filter, row) {
            return false;
        }
        if self.conflicts_only {
            let idx = self.rows.iter().position(|r| std::ptr::eq(r.as_ref(), row));
            if idx.is_none_or(|i| self.clashes(i).is_empty()) {
                return false;
            }
        }
        if self.search_text.is_empty() {
            return true;
        }
        let needle = &self.search_text;
        let holds = |s: &str| s.to_lowercase().contains(needle);
        holds(&row.text)
            || holds(&row.accel)
            || self.search_also.as_ref().is_some_and(|f| holds(&f(row)))
    }

    fn find_key(&self, position: isize) -> isize {
        if position < 0 || (position as usize) >= self.filtered.len() {
            return -1;
        }
        let target = &self.filtered[position as usize];
        self.rows
            .iter()
            .enumerate()
            .skip(position as usize)
            .find_map(|(i, row)| Rc::ptr_eq(row, target).then_some(i as isize))
            .unwrap_or(-1)
    }

    pub fn hidden_block(&self, position: isize) -> HiddenBlockState {
        let actual = self.find_key(position);
        let plus_one = self.find_key(position + 1);
        let plus_one_safe = if plus_one < 0 {
            self.rows.len() as isize
        } else {
            plus_one
        };
        if actual + 1 < plus_one_safe {
            return HiddenBlockState::Hidden;
        }
        if plus_one < 0 {
            return HiddenBlockState::None;
        }
        let prev_is_block = actual >= 0 && self.rows[actual as usize].visible == 2;
        if !prev_is_block && self.rows[plus_one as usize].visible == 2 {
            return HiddenBlockState::Shown;
        }
        HiddenBlockState::None
    }

    pub fn toggle_block(&mut self, position: isize) {
        if !self.is_filtered || self.hidden_block(position) == HiddenBlockState::None {
            return;
        }
        let selected = self.selection();
        let start = (self.find_key(position) + 1) as usize;
        for row in self.rows.iter_mut().skip(start) {
            match row.visible {
                0 => {
                    let mut cloned = (**row).clone();
                    cloned.visible = 2;
                    *row = Rc::new(cloned);
                }
                2 => {
                    let mut cloned = (**row).clone();
                    cloned.visible = 0;
                    *row = Rc::new(cloned);
                }
                _ => break,
            }
        }
        self.rebuild_filtered();
        self.sel = selected
            .and_then(|row| self.find_shown(row))
            .or((!self.filtered.is_empty()).then_some(0));
    }

    fn rebuild_filtered(&mut self) {
        self.filtered.clear();
        for r in &self.rows {
            if r.visible != 0 {
                self.filtered.push(Rc::clone(r));
            }
        }
    }

    pub fn selection(&self) -> Option<usize> {
        let sel = self.sel?;
        let target = self.filtered.get(sel)?;
        self.rows
            .iter()
            .enumerate()
            .skip(sel)
            .find_map(|(i, r)| Rc::ptr_eq(r, target).then_some(i))
    }

    pub fn select_shown(&mut self, position: Option<usize>) {
        self.sel = position;
    }

    pub fn find_shown(&self, row: usize) -> Option<usize> {
        let target = self.rows.get(row)?;
        if target.visible == 0 || self.filtered.is_empty() {
            return None;
        }
        let start = row.min(self.filtered.len() - 1);
        (0..=start)
            .rev()
            .find(|&i| Rc::ptr_eq(&self.filtered[i], target))
    }

    pub fn find(&self, text: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.text == text)
    }

    pub fn map_name(&self, index: usize) -> &str {
        &self.rows[index].name
    }

    pub fn map_offers_windows(&self, index: usize) -> bool {
        let name = &self.rows[index].name;
        !name.starts_with("Script") && !is_plugin_command(name)
    }

    fn update_row(&mut self, y: usize, edit: impl FnOnce(&mut HotkeyListRow)) {
        let shown_idx = self.find_shown(y);
        let mut cloned = (*self.rows[y]).clone();
        cloned.visible = 1;
        edit(&mut cloned);
        let rc = Rc::new(cloned);
        self.rows[y] = Rc::clone(&rc);
        if let Some(id) = shown_idx {
            self.filtered[id] = rc;
        }
    }

    fn push_row(&mut self, mut row: HotkeyListRow) -> usize {
        row.visible = 1;
        let rc = Rc::new(row);
        let idx = self.rows.len();
        self.rows.push(Rc::clone(&rc));
        self.filtered.push(rc);
        idx
    }

    fn push_history(&mut self) {
        if self.iter < self.history.len() {
            self.history.truncate(self.iter + 1);
        }
        self.history.push(self.rows.clone());
        self.iter += 1;
    }

    fn ensure_copy(&mut self, live: &HotkeyMap) {
        if self.copy.is_empty() {
            self.copy = live.clone();
        }
    }

    fn conflicts(&self, index: usize, accel: &str) -> Vec<HotkeyKey> {
        let target_id = self.rows[index].key.id;
        self.copy
            .iter()
            .filter_map(|(&key, hotkey)| {
                (same_chord(&hotkey.accel, accel) && key.id != target_id).then_some(key)
            })
            .collect()
    }

    pub fn map_conflict(
        &mut self,
        index: usize,
        accel: &str,
        window: HotkeyWindow,
        live: &HotkeyMap,
    ) -> Option<HotkeyConflict> {
        self.ensure_copy(live);
        let found = self.conflicts(index, accel);
        if found.is_empty() {
            return None;
        }
        let id = self.rows[index].key.id;
        let mut scan = ConflictScan::default();
        for &k in &found {
            if k.window == window
                || (video_or_audio(k.window) && video_or_audio(window))
                || ((in_video_play_range(id) || in_video_play_range(k.id))
                    && (k.window >= HotkeyWindow::Grid || window >= HotkeyWindow::Grid))
            {
                scan.doubled = true;
                scan.names = report_name(k, &self.copy[&k]);
                scan.commands = vec![scan.names.clone()];
                scan.holders = vec![k];
                break;
            }
            add_conflict_name(&mut scan, k, &self.copy[&k]);
        }
        Some(conflict_question(scan, found.len()))
    }

    pub fn map(
        &mut self,
        index: usize,
        accel: &str,
        window: HotkeyWindow,
        answer: HotkeyAnswer,
        live: &HotkeyMap,
    ) {
        if let Some(conflict) = self.map_conflict(index, accel, window, live) {
            if answer == HotkeyAnswer::Cancel {
                return;
            }
            if matches!(answer, HotkeyAnswer::Switch | HotkeyAnswer::Delete) {
                let replacement = if answer == HotkeyAnswer::Delete {
                    String::new()
                } else {
                    self.rows[index].accel.clone()
                };
                let found = self.conflicts(index, accel);
                for k in found {
                    if conflict.doubled && k.window != window {
                        continue;
                    }
                    let listed = format!(
                        "{} {}",
                        hotkey_window_name(k.window),
                        hotkey_name(k.id).unwrap_or("")
                    );
                    if let Some(other) = self.find(&listed) {
                        self.update_row(other, |r| {
                            r.accel = replacement.clone();
                            r.key_modified = true;
                            r.text_modified = true;
                        });
                        if let Some(entry) = self.copy.get_mut(&k) {
                            entry.accel = replacement.clone();
                        }
                    }
                }
            }
        }

        let current = (*self.rows[index]).clone();
        if current.key.window != window {
            let target_text = format!("{} {}", hotkey_window_name(window), current.name);
            if let Some(other) = self.find(&target_text) {
                self.update_row(other, |r| {
                    r.accel = accel.to_owned();
                    r.key_modified = true;
                    r.text_modified = true;
                });
                self.sel = self.find_shown(other);
            } else {
                let mut added = current.clone();
                added.text = target_text;
                added.text_modified = true;
                added.accel = accel.to_owned();
                added.key_modified = true;
                added.key = HotkeyKey {
                    id: current.key.id,
                    window,
                };
                self.push_row(added);
                self.sel = None;
            }
            self.copy.insert(
                HotkeyKey {
                    id: current.key.id,
                    window,
                },
                Hotkey {
                    name: current.name,
                    accel: accel.to_owned(),
                },
            );
            self.modified = true;
            self.push_history();
            self.rerun_search();
            return;
        }

        self.update_row(index, |r| {
            r.accel = accel.to_owned();
            r.key_modified = true;
            r.text_modified = true;
        });
        self.copy.insert(
            current.key,
            Hotkey {
                name: current.name,
                accel: accel.to_owned(),
            },
        );
        self.modified = true;
        self.push_history();
        self.rerun_search();
    }

    pub fn reset(&mut self, index: usize, live: &HotkeyMap) {
        self.ensure_copy(live);
        let key = self.rows[index].key;
        let name = self.rows[index].name.clone();
        let def = default_hotkey(key).to_owned();
        self.update_row(index, |r| {
            r.accel = def.clone();
            r.key_modified = true;
            r.text_modified = true;
        });
        self.modified = true;
        self.push_history();
        self.copy.insert(key, Hotkey { name, accel: def });
        self.rerun_search();
    }

    pub fn reset_all(&mut self, live: &HotkeyMap) {
        self.ensure_copy(live);
        let mut changed = false;
        for i in 0..self.rows.len() {
            let key = self.rows[i].key;
            let def = default_hotkey(key);
            if self.rows[i].accel == def {
                continue;
            }
            let visible = self.rows[i].visible;
            let name = self.rows[i].name.clone();
            self.update_row(i, |r| {
                r.visible = visible;
                r.accel = def.to_owned();
                r.key_modified = true;
                r.text_modified = true;
            });
            self.copy.insert(
                key,
                Hotkey {
                    name,
                    accel: def.to_owned(),
                },
            );
            changed = true;
        }
        if !changed {
            return;
        }
        self.modified = true;
        self.push_history();
        self.rerun_search();
    }

    pub fn remove(&mut self, index: usize, live: &HotkeyMap) {
        self.ensure_copy(live);
        let key = self.rows[index].key;
        let name = self.rows[index].name.clone();
        self.update_row(index, |r| {
            r.accel.clear();
            r.key_modified = true;
        });
        self.modified = true;
        self.push_history();
        self.copy.insert(
            key,
            Hotkey {
                name,
                accel: String::new(),
            },
        );
        self.rerun_search();
    }

    pub fn undo(&mut self) {
        if self.iter > 0 {
            self.move_in_history(self.iter - 1);
        }
    }

    pub fn redo(&mut self) {
        if self.iter + 1 < self.history.len() {
            self.move_in_history(self.iter + 1);
        }
    }

    fn move_in_history(&mut self, to: usize) {
        self.iter = to;
        let actual = self.history[to].clone();
        for row in &self.rows {
            if !actual.iter().any(|kept| kept.key == row.key) {
                self.copy.remove(&row.key);
                self.modified = true;
            }
        }
        for (i, row) in actual.iter().enumerate() {
            if !self.rows.get(i).is_some_and(|r| Rc::ptr_eq(r, row)) {
                self.copy.insert(
                    row.key,
                    Hotkey {
                        name: row.name.clone(),
                        accel: row.accel.clone(),
                    },
                );
                self.modified = true;
            }
        }
        self.rows = actual;
        self.rebuild_filtered();
        self.rerun_search();
    }

    fn rerun_search(&mut self) {
        if self.search_text.is_empty() {
            return;
        }
        let selected_key = self.selection().map(|idx| self.rows[idx].key);
        self.filter(self.filter_mode);
        self.sel = None;
        let Some(key) = selected_key else {
            return;
        };
        if let Some(pos) = self.filtered.iter().position(|r| r.key == key) {
            self.sel = Some(pos);
        } else if !self.filtered.is_empty() {
            self.sel = Some(0);
        }
    }

    pub fn commit(&mut self) -> Option<HotkeyMap> {
        if !self.modified || self.copy.is_empty() {
            return None;
        }
        for row in &mut self.rows {
            if row.key_modified || row.text_modified {
                let mut cloned = (**row).clone();
                cloned.key_modified = false;
                cloned.text_modified = false;
                *row = Rc::new(cloned);
            }
        }
        self.rebuild_filtered();
        self.modified = false;
        Some(self.copy.clone())
    }
}

fn shown_by_filter(mode: HotkeyFilterMode, row: &HotkeyListRow) -> bool {
    match mode {
        HotkeyFilterMode::All => true,
        HotkeyFilterMode::SetShortcuts => !row.accel.is_empty(),
        HotkeyFilterMode::Global => row.key.window == HotkeyWindow::Global,
        HotkeyFilterMode::Grid => row.key.window == HotkeyWindow::Grid,
        HotkeyFilterMode::Editor => row.key.window == HotkeyWindow::Editor,
        HotkeyFilterMode::Video => row.key.window == HotkeyWindow::Video,
        HotkeyFilterMode::Audio => row.key.window == HotkeyWindow::Audio,
        HotkeyFilterMode::NodeGraph => row.key.window == HotkeyWindow::NodeGraph,
        HotkeyFilterMode::Automation => {
            row.key.id >= FIRST_SCRIPT_HOTKEY_ID && !is_plugin_command(&row.name)
        }
        HotkeyFilterMode::Plugins => {
            row.key.id >= FIRST_SCRIPT_HOTKEY_ID && is_plugin_command(&row.name)
        }
    }
}

fn shown_by_source(source: HotkeySourceFilter, row: &HotkeyListRow) -> bool {
    match source {
        HotkeySourceFilter::All => true,
        HotkeySourceFilter::Plugins => {
            row.key.id >= FIRST_SCRIPT_HOTKEY_ID && is_plugin_command(&row.name)
        }
        HotkeySourceFilter::Macros => {
            row.key.id >= FIRST_SCRIPT_HOTKEY_ID && !is_plugin_command(&row.name)
        }
        HotkeySourceFilter::BuiltIn | HotkeySourceFilter::Yours => {
            let script = row.key.id >= FIRST_SCRIPT_HOTKEY_ID;
            let own = if script {
                !row.accel.is_empty()
            } else {
                row.accel != default_hotkey(row.key)
            };
            if source == HotkeySourceFilter::Yours {
                own
            } else {
                !script && !own
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyNowResult {
    pub changed: bool,
    pub save_audio: bool,
}

fn holding_accel(live: &HotkeyMap, accel: &str) -> Vec<HotkeyKey> {
    live.iter()
        .filter_map(|(&key, hotkey)| same_chord(&hotkey.accel, accel).then_some(key))
        .collect()
}

fn scan_now(live: &HotkeyMap, found: &[HotkeyKey], window: HotkeyWindow) -> ConflictScan {
    let mut scan = ConflictScan::default();
    for &k in found {
        if k.window == window {
            scan.doubled = true;
            scan.names = report_name(k, &live[&k]);
            scan.commands = vec![scan.names.clone()];
            scan.holders = vec![k];
            break;
        }
        add_conflict_name(&mut scan, k, &live[&k]);
        if k.window == HotkeyWindow::Audio {
            scan.audio_named = true;
        }
    }
    scan
}

/// Checks whether mapping `accel` directly via Shift+click gesture conflicts with any live binding.
pub fn map_hotkey_now_conflict(
    live: &HotkeyMap,
    _id: i32,
    accel: &str,
    window: HotkeyWindow,
) -> Option<HotkeyConflict> {
    let found = holding_accel(live, accel);
    if found.is_empty() {
        return None;
    }
    Some(conflict_question(
        scan_now(live, &found, window),
        found.len(),
    ))
}

/// Applies a direct Shift+click gesture binding onto `live`, following legacy conflict-switch order.
pub fn map_hotkey_now(
    live: &mut HotkeyMap,
    id: i32,
    name: &str,
    accel: &str,
    window: HotkeyWindow,
    answer: HotkeyAnswer,
) -> HotkeyNowResult {
    let mut out = HotkeyNowResult {
        changed: false,
        save_audio: window == HotkeyWindow::Audio,
    };
    let found = holding_accel(live, accel);
    if !found.is_empty() {
        let scan = scan_now(live, &found, window);
        out.save_audio = out.save_audio || scan.audio_named;
        if answer == HotkeyAnswer::Cancel {
            return out;
        }
        if answer != HotkeyAnswer::SetAnyway {
            let mine_key = HotkeyKey { id, window };
            for &k in &found {
                if scan.doubled && k.window != window {
                    continue;
                }
                if answer == HotkeyAnswer::Switch {
                    if let Some(entry) = live.get_mut(&k) {
                        entry.accel.clear();
                    }
                    let mine_accel = live
                        .get(&mine_key)
                        .map(|h| h.accel.clone())
                        .unwrap_or_default();
                    if let Some(entry) = live.get_mut(&k) {
                        entry.accel = mine_accel;
                    }
                } else if let Some(entry) = live.get_mut(&k) {
                    entry.accel.clear();
                }
            }
        }
    }
    live.insert(
        HotkeyKey { id, window },
        Hotkey {
            name: name.to_owned(),
            accel: accel.to_owned(),
        },
    );
    out.changed = true;
    out
}

/// Helper returning whether a binding differs from [`default_hotkeys`].
pub fn is_non_default_binding(key: HotkeyKey, accel: &str) -> bool {
    let defaults = default_hotkeys();
    let expected = defaults.get(&key).map_or("", |h| h.accel.as_str());
    accel != expected
}
