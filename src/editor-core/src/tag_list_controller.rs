use std::ops::Range;

use hikari_seams::{CompletionItem, EditorField, HoverInfo};

use crate::snippet;
use crate::tag_list::{TAG_ENTRIES, TAG_LIST_MAX_VISIBLE, TagCompletion, TagListOptions};

/// Plugin-provided snippet matched inside `{...}` tag blocks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginSnippet {
    pub plugin_id: String,
    pub plugin_name: String,
    pub title: String,
    pub prefix: String,
    pub insert: String,
    pub description: String,
}

/// Plugin snippet or completion row shown below the core ASS tag rows (UTF-16 offsets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderRow {
    pub label: String,
    pub insert: String,
    pub detail: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
    pub snippet: bool,
}

impl ProviderRow {
    /// Converts a UTF-8 `hikari-seams` [`CompletionItem`] into a UTF-16 [`ProviderRow`] for `text`.
    pub fn from_seam_item(
        item: CompletionItem,
        text: &str,
        source: impl Into<String>,
        snippet: bool,
    ) -> Self {
        let from = utf8_to_utf16_offset(text, item.replace_range.start);
        let to = utf8_to_utf16_offset(text, item.replace_range.end);
        Self {
            label: item.label,
            insert: item.insert_text,
            detail: item.detail.unwrap_or_default(),
            source: source.into(),
            from,
            to,
            snippet,
        }
    }
}

/// Hover tooltip delivered by a plugin hover provider (UTF-16 offsets).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderHover {
    pub text: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
}

impl ProviderHover {
    /// Converts a UTF-8 `hikari-seams` [`HoverInfo`] into a UTF-16 [`ProviderHover`] for `text`.
    pub fn from_seam_hover(info: HoverInfo, text: &str, source: impl Into<String>) -> Self {
        Self {
            text: info.markdown,
            source: source.into(),
            from: utf8_to_utf16_offset(text, info.range.start),
            to: utf8_to_utf16_offset(text, info.range.end),
        }
    }
}

/// Active hover state attached to a field and UTF-16 offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveHover {
    pub field: EditorField,
    pub at: usize,
    pub text: String,
    pub source: String,
    pub from: usize,
    pub to: usize,
}

/// Pending asynchronous completion query issued by [`TagListController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionQuery {
    pub request_id: u64,
    pub field: EditorField,
    pub text: String,
    pub caret: usize,
    pub trigger: Option<char>,
}

/// Pending asynchronous hover query issued by [`TagListController`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverQuery {
    pub request_id: u64,
    pub field: EditorField,
    pub text: String,
    pub position: usize,
}

/// Result of accepting the currently selected tag, snippet, or provider row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagListPut {
    pub text: String,
    pub caret: usize,
    pub snippet: Option<String>,
    pub snippet_at: Option<usize>,
}

/// Row entry exposed to the popup UI for rendering or accessibility announcements.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TagListRow {
    CoreTag {
        entry_index: usize,
        tag: &'static str,
    },
    Provider {
        label: String,
        detail: String,
        source: String,
    },
}

fn utf8_to_utf16_offset(text: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(text.len());
    text[..clamped].encode_utf16().count()
}

fn is_tag_word_u16(c: u16) -> bool {
    (u16::from(b'a')..=u16::from(b'z')).contains(&c)
        || (u16::from(b'A')..=u16::from(b'Z')).contains(&c)
        || (u16::from(b'0')..=u16::from(b'9')).contains(&c)
}

fn backslash_of_tag_in_block(units: &[u16], caret: usize) -> Option<usize> {
    let mut start = caret.min(units.len());
    while start > 0 && is_tag_word_u16(units[start - 1]) {
        start -= 1;
    }
    if start == 0 || units[start - 1] != u16::from(b'\\') {
        return None;
    }
    let mut i = start - 1;
    while i > 0 {
        i -= 1;
        if units[i] == u16::from(b'}') {
            return None;
        }
        if units[i] == u16::from(b'{') {
            return Some(start - 1);
        }
    }
    None
}

/// Coordinates core ASS tag completion, plugin snippets, async completion providers, and hover queries.
#[derive(Debug, Clone, Default)]
pub struct TagListController {
    completion: TagCompletion,
    options: TagListOptions,
    snippets_catalog: Vec<PluginSnippet>,
    matched_snippets: Vec<ProviderRow>,
    served: Vec<ProviderRow>,
    provided: Vec<ProviderRow>,
    provided_selection: isize,
    asked: u64,
    hover_asked: u64,
    hover: Option<ActiveHover>,
    generation: u64,
    hover_generation: u64,
}

impl TagListController {
    pub fn new() -> Self {
        Self {
            provided_selection: -1,
            ..Self::default()
        }
    }

    pub fn options(&self) -> TagListOptions {
        self.options
    }

    pub fn set_options(&mut self, options: TagListOptions) {
        self.options = options;
    }

    pub fn set_plugin_snippets(&mut self, snippets: Vec<PluginSnippet>) {
        self.snippets_catalog = snippets;
    }

    pub fn completion(&self) -> &TagCompletion {
        &self.completion
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn hover_generation(&self) -> u64 {
        self.hover_generation
    }

    pub fn open(&self) -> bool {
        self.completion.open() || !self.provided.is_empty()
    }

    pub fn popup_shown(&self) -> bool {
        self.tag_rows() > 0 || !self.provided.is_empty()
    }

    pub fn max_visible(&self) -> usize {
        TAG_LIST_MAX_VISIBLE
    }

    fn tags_shown(&self) -> bool {
        self.completion
            .list()
            .is_some_and(|list| list.popup_shown())
    }

    pub fn tag_rows(&self) -> usize {
        if self.tags_shown() {
            self.completion.list().map_or(0, |l| l.count())
        } else {
            0
        }
    }

    pub fn rows(&self) -> Vec<TagListRow> {
        let mut out = Vec::new();
        if let Some(list) = self.completion.list()
            && (self.provided.is_empty() || list.popup_shown())
        {
            for entry_index in list.shown_entries() {
                out.push(TagListRow::CoreTag {
                    entry_index,
                    tag: TAG_ENTRIES[entry_index].tag,
                });
            }
        }
        for row in &self.provided {
            out.push(TagListRow::Provider {
                label: row.label.clone(),
                detail: row.detail.clone(),
                source: row.source.clone(),
            });
        }
        out
    }

    pub fn row_labels(&self) -> Vec<String> {
        self.rows()
            .into_iter()
            .map(|row| match row {
                TagListRow::CoreTag { tag, .. } => tag.to_owned(),
                TagListRow::Provider { label, .. } => label,
            })
            .collect()
    }

    pub fn provider_details(&self) -> Vec<String> {
        self.provided
            .iter()
            .map(|row| {
                if row.detail.is_empty() {
                    row.source.clone()
                } else {
                    format!("{} · {}", row.detail, row.source)
                }
            })
            .collect()
    }

    pub fn selection(&self) -> isize {
        if self.provided_selection >= 0 {
            self.tag_rows() as isize + self.provided_selection
        } else {
            self.completion.list().map_or(-1, |l| l.selection())
        }
    }

    pub fn scroll_position(&self) -> isize {
        let tags_scroll = if self.tags_shown() {
            self.completion.list().map_or(0, |l| l.scroll_position())
        } else {
            0
        };
        if self.provided_selection < 0 {
            return self.completion.list().map_or(0, |l| l.scroll_position());
        }
        let at = self.selection();
        let max_vis = TAG_LIST_MAX_VISIBLE as isize;
        if at < tags_scroll {
            at
        } else if at >= tags_scroll + max_vis {
            at - max_vis + 1
        } else {
            tags_scroll
        }
    }

    pub fn selected_provider_row(&self) -> Option<&ProviderRow> {
        if self.provided_selection >= 0 {
            self.provided.get(self.provided_selection as usize)
        } else {
            None
        }
    }

    pub fn hover(&self) -> Option<&ActiveHover> {
        self.hover.as_ref()
    }

    /// Processes a typed character at UTF-16 `caret`; returns `(acted, optional async provider query)`.
    pub fn typed(
        &mut self,
        text: &str,
        caret_utf16: usize,
        key: char,
        field: EditorField,
        has_provider: bool,
        provider_triggers: &[char],
    ) -> (bool, Option<CompletionQuery>) {
        let acted = self.completion.typed(text, caret_utf16, key, self.options);
        let asks = has_provider && (provider_triggers.contains(&key) || !self.served.is_empty());
        let query = if asks {
            self.asked += 1;
            Some(CompletionQuery {
                request_id: self.asked,
                field,
                text: text.to_owned(),
                caret: caret_utf16,
                trigger: if self.served.is_empty() {
                    Some(key)
                } else {
                    None
                },
            })
        } else {
            None
        };
        let snipped = self.match_snippets(text, caret_utf16);
        if snipped {
            self.join_rows();
        }
        if !acted && !snipped {
            return (false, query);
        }
        if self.provided_selection >= 0 && self.tags_shown() {
            self.provided_selection = -1;
        } else if self.provided_selection < 0 && !self.tags_shown() && !self.provided.is_empty() {
            self.provided_selection = 0;
        }
        self.generation += 1;
        (true, query)
    }

    /// Handles Ctrl+Space trigger at UTF-16 `caret`; returns `(opened, optional async provider query)`.
    pub fn trigger(
        &mut self,
        text: &str,
        caret_utf16: usize,
        field: EditorField,
        has_provider: bool,
    ) -> (bool, Option<CompletionQuery>) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let at = caret_utf16.min(units.len());
        let mut start = at;
        while start > 0 {
            let u = units[start - 1];
            let ch = char::from_u32(u32::from(u)).unwrap_or('\0');
            if ch.is_whitespace()
                || u == u16::from(b'\\')
                || u == u16::from(b'{')
                || u == u16::from(b'}')
            {
                break;
            }
            start -= 1;
        }
        if !self.completion.open()
            && start > 0
            && units[start - 1] == u16::from(b'\\')
            && self.completion.typed(text, at, '\\', self.options)
            && start < at
        {
            let keyword = String::from_utf16_lossy(&units[start..at]);
            if let Some(list) = self.completion.list_mut() {
                list.filter_by_keyword(&keyword, true);
            }
        }
        if self.match_snippets(text, at) {
            self.join_rows();
        }
        let query = if has_provider {
            self.asked += 1;
            Some(CompletionQuery {
                request_id: self.asked,
                field,
                text: text.to_owned(),
                caret: at,
                trigger: None,
            })
        } else {
            None
        };
        self.generation += 1;
        let active = self.completion.open() || !self.matched_snippets.is_empty() || has_provider;
        (active, query)
    }

    /// Delivers an asynchronous completion response; stale `request_id`s are silently dropped.
    pub fn deliver_completions(&mut self, request_id: u64, rows: Vec<ProviderRow>) -> bool {
        if request_id != self.asked {
            return false;
        }
        self.served = rows;
        self.join_rows();
        self.generation += 1;
        true
    }

    /// Starts a hover request at UTF-16 `position`; returns `None` and clears hover if unsupported.
    pub fn request_hover(
        &mut self,
        field: EditorField,
        text: &str,
        position: usize,
        has_hover: bool,
    ) -> Option<HoverQuery> {
        if !has_hover {
            self.clear_hover();
            return None;
        }
        self.hover_asked += 1;
        Some(HoverQuery {
            request_id: self.hover_asked,
            field,
            text: text.to_owned(),
            position,
        })
    }

    /// Delivers an asynchronous hover response; stale `request_id`s are silently dropped.
    pub fn deliver_hover(&mut self, query: &HoverQuery, hover: Option<ProviderHover>) -> bool {
        if query.request_id != self.hover_asked {
            return false;
        }
        self.hover = hover.map(|h| ActiveHover {
            field: query.field,
            at: query.position,
            text: h.text,
            source: h.source,
            from: h.from,
            to: h.to,
        });
        self.hover_generation += 1;
        true
    }

    pub fn clear_hover(&mut self) {
        self.hover_asked += 1;
        if self.hover.is_none() {
            return;
        }
        self.hover = None;
        self.hover_generation += 1;
    }

    pub fn move_selection(&mut self, delta: isize) -> bool {
        if self.provided.is_empty() {
            if !self.completion.move_selection(delta) {
                return false;
            }
            self.generation += 1;
            return true;
        }
        let tags = self.tag_rows() as isize;
        let total = tags + self.provided.len() as isize;
        if total == 0 {
            return false;
        }
        let from = if self.selection() < 0 {
            if delta > 0 { -1 } else { total }
        } else {
            self.selection()
        };
        let to = (from + delta).rem_euclid(total);
        if to < tags {
            self.provided_selection = -1;
            if let Some(list) = self.completion.list_mut() {
                list.set_selection(to);
            }
        } else {
            self.provided_selection = to - tags;
        }
        self.generation += 1;
        true
    }

    pub fn put(&mut self, text: &str, caret_utf16: usize) -> Option<TagListPut> {
        if self.provided_selection >= 0 {
            let row = self.provided[self.provided_selection as usize].clone();
            self.close();
            let units: Vec<u16> = text.encode_utf16().collect();
            if row.to > units.len() || row.from > row.to {
                return None;
            }
            let prefix = String::from_utf16_lossy(&units[..row.from]);
            let suffix = String::from_utf16_lossy(&units[row.to..]);
            if !row.snippet {
                let inserted_len = row.insert.encode_utf16().count();
                return Some(TagListPut {
                    text: format!("{prefix}{}{suffix}", row.insert),
                    caret: row.from + inserted_len,
                    snippet: None,
                    snippet_at: None,
                });
            }
            let expanded = snippet::expand(&row.insert);
            let caret = row.from + expanded.stops[0].places[0].from;
            return Some(TagListPut {
                text: format!("{prefix}{}{suffix}", expanded.text),
                caret,
                snippet: Some(row.insert),
                snippet_at: Some(row.from),
            });
        }
        let put = self.completion.put(text, caret_utf16)?;
        self.matched_snippets.clear();
        self.served.clear();
        self.provided.clear();
        self.asked += 1;
        self.generation += 1;
        Some(TagListPut {
            text: put.text,
            caret: put.caret,
            snippet: None,
            snippet_at: None,
        })
    }

    pub fn close(&mut self) {
        self.asked += 1;
        if !self.open() {
            return;
        }
        self.completion.close();
        self.matched_snippets.clear();
        self.served.clear();
        self.provided.clear();
        self.provided_selection = -1;
        self.generation += 1;
    }

    pub fn pointer_at(&mut self, row: isize) -> bool {
        let tags = self.tag_rows() as isize;
        if !self.provided.is_empty() && row >= tags {
            let at = (row - tags).min(self.provided.len() as isize - 1);
            if at != self.provided_selection {
                self.provided_selection = at;
                self.generation += 1;
            }
            return true;
        }
        if self.provided_selection >= 0 {
            self.provided_selection = -1;
            self.generation += 1;
        }
        let Some(list) = self.completion.list_mut() else {
            return false;
        };
        let before = list.selection();
        let acts = list.pointer_at(row);
        if list.selection() != before {
            self.generation += 1;
        }
        acts
    }

    pub fn scroll_by(&mut self, rows: isize) {
        let Some(list) = self.completion.list_mut() else {
            return;
        };
        let before = list.scroll_position();
        list.scroll_by(rows);
        if list.scroll_position() != before {
            self.generation += 1;
        }
    }

    pub fn wheel(&mut self, notches: isize) {
        let Some(list) = self.completion.list_mut() else {
            return;
        };
        let before = list.scroll_position();
        list.wheel(-3 * notches);
        if list.scroll_position() != before {
            self.generation += 1;
        }
    }

    pub fn toggle_option(&mut self, flag: TagListOptions) -> Option<TagListOptions> {
        if !matches!(
            flag,
            TagListOptions::SHOW_ALL_TAGS
                | TagListOptions::SHOW_VSFILTER_MOD
                | TagListOptions::SHOW_DESCRIPTION
        ) {
            return None;
        }
        let list = self.completion.list_mut()?;
        let next = self.options.toggle(flag);
        self.options = next;
        list.filter_by_options(next);
        self.generation += 1;
        Some(next)
    }

    fn match_snippets(&mut self, text: &str, caret_utf16: usize) -> bool {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut rows = Vec::new();
        if let Some(from) = backslash_of_tag_in_block(&units, caret_utf16) {
            let end = caret_utf16.min(units.len());
            let typed = String::from_utf16_lossy(&units[from..end]);
            for snippet in &self.snippets_catalog {
                if snippet.prefix.starts_with(&typed) {
                    rows.push(ProviderRow {
                        label: snippet.title.clone(),
                        insert: snippet.insert.clone(),
                        detail: snippet.description.clone(),
                        source: snippet.plugin_name.clone(),
                        from,
                        to: end,
                        snippet: true,
                    });
                }
            }
        }
        if rows == self.matched_snippets {
            return false;
        }
        self.matched_snippets = rows;
        true
    }

    fn join_rows(&mut self) {
        self.provided.clear();
        self.provided.extend(self.matched_snippets.iter().cloned());
        self.provided.extend(self.served.iter().cloned());
        self.provided_selection = if self.provided.is_empty() || self.tags_shown() {
            -1
        } else {
            0
        };
    }
}

/// Converts a UTF-16 range inside `text` to a UTF-8 byte range.
pub fn utf16_range_to_utf8(text: &str, range: Range<usize>) -> Range<usize> {
    let mut u16_pos = 0usize;
    let mut start = text.len();
    let mut end = text.len();
    for (byte_idx, ch) in text.char_indices() {
        if u16_pos == range.start {
            start = byte_idx;
        }
        if u16_pos == range.end {
            end = byte_idx;
        }
        u16_pos += ch.len_utf16();
    }
    if u16_pos == range.start {
        start = text.len();
    }
    if u16_pos == range.end {
        end = text.len();
    }
    start..end
}
