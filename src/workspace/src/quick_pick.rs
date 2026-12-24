use std::cmp::Reverse;
use std::collections::BTreeSet;

const NONE_SCORE: i32 = i32::MIN / 2;
const LETTER_SCORE: i32 = 1;
const WORD_START_SCORE: i32 = 8;
const TEXT_START_SCORE: i32 = 2;
const RUN_SCORE: i32 = 10;
const NAME_FIRST_BONUS: i64 = 100_000;

/// Fuzzy subsequence match result with score and character offsets into the matched text.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct FuzzyMatch {
    pub score: i32,
    pub positions: Vec<usize>,
}

fn case_fold_char(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn is_word_start(chars: &[char], at: usize) -> bool {
    if at == 0 {
        return true;
    }
    let before = chars[at - 1];
    let here = chars[at];
    if !before.is_alphanumeric() {
        return here.is_alphanumeric();
    }
    before.is_lowercase() && here.is_uppercase()
}

/// Matches `query` letters in order against `text`, ignoring spaces in `query` and case.
///
/// Word starts and consecutive runs score higher. An empty query matches with score 0.
pub fn fuzzy_match(query: &str, text: &str) -> Option<FuzzyMatch> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(case_fold_char)
        .collect();
    let n = q.len();
    if n == 0 {
        return Some(FuzzyMatch::default());
    }
    let raw: Vec<char> = text.chars().collect();
    let m = raw.len();
    if n > m {
        return None;
    }

    let folded: Vec<char> = raw.iter().copied().map(case_fold_char).collect();
    let bonus: Vec<i32> = (0..m)
        .map(|j| {
            LETTER_SCORE
                + if is_word_start(&raw, j) {
                    WORD_START_SCORE
                } else {
                    0
                }
                + if j == 0 { TEXT_START_SCORE } else { 0 }
        })
        .collect();

    let mut score = vec![vec![NONE_SCORE; m]; n];
    let mut from = vec![vec![usize::MAX; m]; n];
    for j in 0..m {
        if folded[j] == q[0] {
            score[0][j] = bonus[j];
        }
    }

    for i in 1..n {
        let mut best_before = NONE_SCORE;
        let mut best_at = usize::MAX;
        for j in i..m {
            if j >= 2 && score[i - 1][j - 2] > best_before {
                best_before = score[i - 1][j - 2];
                best_at = j - 2;
            }
            if folded[j] != q[i] {
                continue;
            }
            let mut best = best_before;
            let mut at = best_at;
            let prev_adj = score[i - 1][j - 1];
            if prev_adj != NONE_SCORE && prev_adj + RUN_SCORE >= best {
                best = prev_adj + RUN_SCORE;
                at = j - 1;
            }
            if best == NONE_SCORE {
                continue;
            }
            score[i][j] = best + bonus[j];
            from[i][j] = at;
        }
    }

    let last = &score[n - 1];
    let mut best_end = 0usize;
    for j in 1..m {
        if last[j] > last[best_end] {
            best_end = j;
        }
    }
    if last[best_end] == NONE_SCORE {
        return None;
    }

    let mut positions = vec![0usize; n];
    let mut j = best_end;
    for i in (0..n).rev() {
        positions[i] = j;
        j = from[i][j];
    }
    Some(FuzzyMatch {
        score: last[best_end],
        positions,
    })
}

fn push_html_escaped_char(out: &mut String, c: char) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        _ => out.push(c),
    }
}

/// Escapes `text` for HTML and wraps character offsets in `matched` with `<b>...</b>`.
pub fn format_match_markup(text: &str, matched: &[usize]) -> String {
    let mut out = String::with_capacity(text.len() + matched.len() * 7);
    if matched.is_empty() {
        for c in text.chars() {
            push_html_escaped_char(&mut out, c);
        }
        return out;
    }
    let mut next = 0usize;
    let mut bold = false;
    for (i, c) in text.chars().enumerate() {
        let hit = next < matched.len() && matched[next] == i;
        if hit {
            next += 1;
        }
        if hit != bold {
            out.push_str(if hit { "<b>" } else { "</b>" });
            bold = hit;
        }
        push_html_escaped_char(&mut out, c);
    }
    if bold {
        out.push_str("</b>");
    }
    out
}

fn is_same_name(label: &str, typed: &str) -> bool {
    label.trim_end_matches('…').to_lowercase() == typed.trim().to_lowercase()
}

/// Secondary fields searchable by [`QuickPickModel`] in addition to the item label.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QuickPickMatchField {
    Description,
    Detail,
}

/// Entry kind supplied to [`QuickPickModel::set_items`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QuickPickItemKind {
    #[default]
    Item,
    Separator,
}

/// A small icon button at the end of the current row.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QuickPickButton {
    pub id: String,
    pub icon: String,
    pub tooltip: String,
}

/// Input item or group separator fed into [`QuickPickModel`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QuickPickItem {
    pub kind: QuickPickItemKind,
    pub id: String,
    pub label: String,
    pub description: String,
    pub detail: String,
    pub icon: String,
    pub group: Option<String>,
    pub shortcut: String,
    pub trailing: String,
    pub disabled: String,
    pub picked: bool,
    pub always_show: bool,
    pub rank: Option<i32>,
    pub tooltip: String,
    /// Shows a check mark in place of the icon, as a checkable menu entry does.
    pub checked: Option<bool>,
    pub buttons: Vec<QuickPickButton>,
}

impl QuickPickItem {
    /// Creates a standard selectable item with `id` and `label`.
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            ..Self::default()
        }
    }

    /// Creates a group separator starting a new heading group with `label`.
    pub fn separator(label: impl Into<String>) -> Self {
        Self {
            kind: QuickPickItemKind::Separator,
            label: label.into(),
            ..Self::default()
        }
    }
}

/// Rendered row produced by [`QuickPickModel`]: either a group heading or a matched item.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum QuickPickRow {
    Heading {
        label: String,
        first_heading: bool,
    },
    Item {
        item_index: usize,
        label_match: Vec<usize>,
        description_match: Vec<usize>,
    },
}

/// Filterable, groupable, keyboard-navigable quick-pick list model.
#[derive(Clone, Debug)]
pub struct QuickPickModel {
    items: Vec<QuickPickItem>,
    groups: Vec<String>,
    filter: String,
    match_on: Vec<QuickPickMatchField>,
    keep_order: bool,
    filtering: bool,
    many: bool,
    rows: Vec<QuickPickRow>,
    current: Option<usize>,
    shown: usize,
    picked: BTreeSet<String>,
    picked_changes: usize,
}

impl Default for QuickPickModel {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickPickModel {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            groups: Vec::new(),
            filter: String::new(),
            match_on: Vec::new(),
            keep_order: false,
            filtering: true,
            many: false,
            rows: Vec::new(),
            current: None,
            shown: 0,
            picked: BTreeSet::new(),
            picked_changes: 0,
        }
    }

    pub fn items(&self) -> &[QuickPickItem] {
        &self.items
    }

    pub fn set_items(&mut self, items: Vec<QuickPickItem>) {
        let previous = self.current_id().unwrap_or_default().to_owned();
        let mut groups = vec![String::new(); items.len()];
        let mut group = String::new();
        let mut picked = BTreeSet::new();
        for (i, item) in items.iter().enumerate() {
            if item.kind == QuickPickItemKind::Separator {
                group = item.label.clone();
                continue;
            }
            if let Some(explicit) = &item.group {
                group = explicit.clone();
            }
            groups[i] = group.clone();
            if item.picked {
                picked.insert(item.id.clone());
            }
        }
        self.items = items;
        self.groups = groups;
        if picked != self.picked {
            self.picked = picked;
            self.picked_changes += 1;
        }
        self.rebuild(&previous);
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn set_filter(&mut self, filter: impl Into<String>) {
        let filter = filter.into();
        if filter == self.filter {
            return;
        }
        self.filter = filter;
        let previous = self.current_id().unwrap_or_default().to_owned();
        self.rebuild(&previous);
    }

    pub fn match_on(&self) -> &[QuickPickMatchField] {
        &self.match_on
    }

    pub fn set_match_on(&mut self, fields: Vec<QuickPickMatchField>) {
        if fields == self.match_on {
            return;
        }
        self.match_on = fields;
        let previous = self.current_id().unwrap_or_default().to_owned();
        self.rebuild(&previous);
    }

    pub fn keep_order(&self) -> bool {
        self.keep_order
    }

    pub fn set_keep_order(&mut self, keep: bool) {
        if keep == self.keep_order {
            return;
        }
        self.keep_order = keep;
        let previous = self.current_id().unwrap_or_default().to_owned();
        self.rebuild(&previous);
    }

    pub fn filtering(&self) -> bool {
        self.filtering
    }

    pub fn set_filtering(&mut self, filtering: bool) {
        if filtering == self.filtering {
            return;
        }
        self.filtering = filtering;
        let previous = self.current_id().unwrap_or_default().to_owned();
        self.rebuild(&previous);
    }

    pub fn many(&self) -> bool {
        self.many
    }

    pub fn set_many(&mut self, many: bool) {
        self.many = many;
    }

    pub fn rows(&self) -> &[QuickPickRow] {
        &self.rows
    }

    /// Number of visible selectable items (excluding group headings).
    pub fn count(&self) -> usize {
        self.shown
    }

    pub fn current(&self) -> Option<usize> {
        self.current
    }

    pub fn set_current(&mut self, row: Option<usize>) {
        self.current = row.filter(|&r| self.is_item(r));
    }

    pub fn current_id(&self) -> Option<&str> {
        self.current
            .and_then(|row| self.item_at(row))
            .map(|item| item.id.as_str())
    }

    pub fn current_item(&self) -> Option<&QuickPickItem> {
        self.current.and_then(|row| self.item_at(row))
    }

    pub fn is_item(&self, row: usize) -> bool {
        matches!(self.rows.get(row), Some(QuickPickRow::Item { .. }))
    }

    pub fn item_at(&self, row: usize) -> Option<&QuickPickItem> {
        match self.rows.get(row) {
            Some(QuickPickRow::Item { item_index, .. }) => self.items.get(*item_index),
            _ => None,
        }
    }

    /// HTML-escaped label with matched characters wrapped in `<b>...</b>`.
    pub fn label_markup(&self, row: usize) -> String {
        match self.rows.get(row) {
            Some(QuickPickRow::Heading { label, .. }) => format_match_markup(label, &[]),
            Some(QuickPickRow::Item {
                item_index,
                label_match,
                ..
            }) => format_match_markup(&self.items[*item_index].label, label_match),
            None => String::new(),
        }
    }

    /// HTML-escaped description with matched characters wrapped in `<b>...</b>`.
    pub fn description_markup(&self, row: usize) -> String {
        match self.rows.get(row) {
            Some(QuickPickRow::Item {
                item_index,
                description_match,
                ..
            }) => format_match_markup(&self.items[*item_index].description, description_match),
            _ => String::new(),
        }
    }

    pub fn is_picked(&self, row: usize) -> bool {
        self.item_at(row)
            .is_some_and(|item| self.picked.contains(&item.id))
    }

    pub fn picked_count(&self) -> usize {
        self.picked.len()
    }

    pub fn picked_change_count(&self) -> usize {
        self.picked_changes
    }

    /// Moves the current selection by `delta` item rows, wrapping around and skipping headings.
    pub fn move_by(&mut self, delta: isize) {
        let len = self.rows.len();
        if self.shown == 0 || delta == 0 {
            return;
        }
        let mut row = match self.current {
            Some(cur) => cur as isize,
            None => {
                if delta > 0 {
                    -1
                } else {
                    len as isize
                }
            }
        };
        let step = if delta > 0 { 1isize } else { -1isize };
        let mut left = delta.unsigned_abs();
        while left > 0 {
            row = (row + step).rem_euclid(len as isize);
            if self.is_item(row as usize) {
                left -= 1;
            }
        }
        self.set_current(Some(row as usize));
    }

    /// Moves the current selection by `delta * rows.max(1)` rows, clamping at ends and skipping headings.
    pub fn page(&mut self, delta: isize, page_rows: usize) {
        if self.shown == 0 {
            return;
        }
        let cur = self.current.map_or(-1isize, |r| r as isize);
        let max_row = (self.rows.len() - 1) as isize;
        let mut row = (cur + delta * page_rows.max(1) as isize).clamp(0, max_row);
        let step = if delta > 0 { 1isize } else { -1isize };
        while !self.is_item(row as usize) && row + step >= 0 && row + step <= max_row {
            row += step;
        }
        while !self.is_item(row as usize) {
            row -= step;
        }
        self.set_current(Some(row as usize));
    }

    pub fn first(&mut self) {
        let found = self
            .rows
            .iter()
            .position(|r| matches!(r, QuickPickRow::Item { .. }));
        self.set_current(found);
    }

    pub fn last(&mut self) {
        let found = self
            .rows
            .iter()
            .rposition(|r| matches!(r, QuickPickRow::Item { .. }));
        self.set_current(found);
    }

    pub fn set_current_by_id(&mut self, id: &str) -> bool {
        if id.is_empty() {
            return false;
        }
        for (row, entry) in self.rows.iter().enumerate() {
            if let QuickPickRow::Item { item_index, .. } = entry
                && self.items[*item_index].id == id
            {
                self.set_current(Some(row));
                return true;
            }
        }
        false
    }

    /// Toggles the picked state of `row` when `many` is enabled and the item is not disabled.
    pub fn toggle(&mut self, row: usize) {
        if !self.many {
            return;
        }
        let Some(item) = self.item_at(row) else {
            return;
        };
        if !item.disabled.is_empty() {
            return;
        }
        let id = item.id.clone();
        if !self.picked.remove(&id) {
            self.picked.insert(id);
        }
        self.picked_changes += 1;
    }

    /// Marks every currently shown enabled item as picked when `many` is enabled.
    pub fn pick_all_shown(&mut self) {
        if !self.many {
            return;
        }
        for row in &self.rows {
            if let QuickPickRow::Item { item_index, .. } = row {
                let item = &self.items[*item_index];
                if item.disabled.is_empty() {
                    self.picked.insert(item.id.clone());
                }
            }
        }
        self.picked_changes += 1;
    }

    /// Returns picked item IDs in the original order supplied to [`Self::set_items`].
    pub fn picked_ids(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| !item.id.is_empty() && self.picked.contains(&item.id))
            .map(|item| item.id.as_str())
            .collect()
    }

    fn rebuild(&mut self, previous: &str) {
        struct Hit {
            item: usize,
            score: i64,
            is_exact: bool,
            rank: i32,
            label: Vec<usize>,
            description: Vec<usize>,
        }

        let typed = self.filtering && !self.filter.trim().is_empty();
        let match_desc = self.match_on.contains(&QuickPickMatchField::Description);
        let match_detail = self.match_on.contains(&QuickPickMatchField::Detail);
        let mut hits = Vec::new();
        for (i, item) in self.items.iter().enumerate() {
            if item.kind == QuickPickItemKind::Separator {
                continue;
            }
            let mut hit = Hit {
                item: i,
                score: 0,
                is_exact: false,
                rank: item.rank.unwrap_or(i32::MAX),
                label: Vec::new(),
                description: Vec::new(),
            };
            if typed {
                if let Some(by_label) = fuzzy_match(&self.filter, &item.label) {
                    hit.score = NAME_FIRST_BONUS + i64::from(by_label.score);
                    hit.label = by_label.positions;
                    hit.is_exact = is_same_name(&item.label, &self.filter);
                } else if let Some(by_desc) = match_desc
                    .then(|| fuzzy_match(&self.filter, &item.description))
                    .flatten()
                {
                    hit.score = i64::from(by_desc.score);
                    hit.description = by_desc.positions;
                } else if let Some(by_detail) = match_detail
                    .then(|| fuzzy_match(&self.filter, &item.detail))
                    .flatten()
                {
                    hit.score = i64::from(by_detail.score);
                } else if !item.always_show {
                    continue;
                }
            }
            hits.push(hit);
        }

        if typed && !self.keep_order {
            hits.sort_by_key(|hit| (Reverse(hit.score), !hit.is_exact, hit.rank));
        }

        let headings = !typed || self.keep_order;
        self.rows.clear();
        let mut group = String::new();
        let mut shown = 0usize;
        for hit in hits {
            let item_group = &self.groups[hit.item];
            if headings && *item_group != group && !item_group.is_empty() {
                let first_heading = self.rows.is_empty();
                self.rows.push(QuickPickRow::Heading {
                    label: item_group.clone(),
                    first_heading,
                });
            }
            group = item_group.clone();
            self.rows.push(QuickPickRow::Item {
                item_index: hit.item,
                label_match: hit.label,
                description_match: hit.description,
            });
            shown += 1;
        }
        self.shown = shown;
        self.current = None;
        if typed || !self.set_current_by_id(previous) {
            self.first();
        }
    }
}
