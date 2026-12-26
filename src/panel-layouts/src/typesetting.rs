use std::collections::BTreeSet;

use hikari_document::{Command, DocumentSession, Selection};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_settings::{FileStorage, Settings, ids};
use hikari_subtitle::{Colour as AssColour, LineId, StyleSlot, decode_styles, style_raw_fields};
use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};

use crate::presets::{PRESET_TYPESETTING, PanelRect, PresetArrangement};

const DEFAULT_PREVIEW_SAMPLE: &str = "光 Hikari 日本";

/// Header action buttons hosted in the Styles panel's dock header toolbar.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StyleHeaderCommand {
    New,
    Edit,
    Duplicate,
    Delete,
    CopyTo,
    Import,
}

pub const STYLE_HEADER_COMMANDS: [StyleHeaderCommand; 6] = [
    StyleHeaderCommand::New,
    StyleHeaderCommand::Edit,
    StyleHeaderCommand::Duplicate,
    StyleHeaderCommand::Delete,
    StyleHeaderCommand::CopyTo,
    StyleHeaderCommand::Import,
];

/// Returns the foreground colour used by combo-box / array choice items in `theme`.
pub fn array_choice_text_colour(theme: BuiltinTheme) -> Colour {
    builtin_resolved(theme, &ThemePicks::default()).roles.text()
}

/// Verified panel arrangement for the shipped Typesetting preset.
#[derive(Clone, Debug, PartialEq)]
pub struct TypesettingArrangement {
    pub inner: PresetArrangement,
}

impl TypesettingArrangement {
    pub fn build(width: f32, height: f32) -> Self {
        Self {
            inner: PresetArrangement::for_preset(PRESET_TYPESETTING, width, height),
        }
    }

    pub fn rect(&self, panel: &str) -> Option<PanelRect> {
        self.inner.rects.get(panel).copied()
    }

    pub fn is_valid_shipped_geometry(&self) -> bool {
        let (Some(video), Some(styles), Some(editor), Some(grid)) = (
            self.rect("Video"),
            self.rect("Styles"),
            self.rect("Editor"),
            self.rect("Grid"),
        ) else {
            return false;
        };
        styles.x > video.right() - 1.0
            && editor.y >= styles.bottom() - 1.0
            && (editor.x - styles.x).abs() < 2.0
            && grid.y >= video.bottom() - 1.0
            && grid.y >= editor.bottom() - 1.0
            && !self.inner.is_open("Audio")
    }
}

/// One row displayed in the Styles panel, always rendered as plain text (no HTML interpretation).
#[derive(Clone, Debug, PartialEq)]
pub struct StyleRow {
    pub index: usize,
    pub name: String,
    pub font: String,
    pub size: String,
    pub bold: bool,
    pub italic: bool,
    pub primary_colour: AssColour,
    pub line_count: usize,
    pub active_line_uses: bool,
    pub plain_text: bool,
    pub subtitle_meta: String,
    pub sample_preview: String,
}

/// Strips `{...}` ASS override blocks from a preview sample string.
pub fn strip_ass_override_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut depth = 0usize;
    for ch in input.chars() {
        match ch {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Controller for the Typesetting preset's Styles panel: listing, previewing, filtering,
/// applying, renaming, and deleting styles (including duplicate-name disambiguation by row index).
#[derive(Clone, Debug)]
pub struct StylesPanelController {
    chosen_index: Option<usize>,
    filter: String,
    preview_text: String,
    has_document: bool,
    rows: Vec<StyleRow>,
}

impl Default for StylesPanelController {
    fn default() -> Self {
        Self::new()
    }
}

impl StylesPanelController {
    pub fn new() -> Self {
        Self {
            chosen_index: None,
            filter: String::new(),
            preview_text: DEFAULT_PREVIEW_SAMPLE.to_owned(),
            has_document: false,
            rows: Vec::new(),
        }
    }

    pub fn sync_preview_from_store(&mut self, store: &Settings<FileStorage>) {
        let configured = store.text(ids::STYLES_PREVIEW_TEXT);
        self.set_preview_text(&configured);
    }

    pub fn set_preview_text(&mut self, raw: &str) {
        let stripped = strip_ass_override_tags(raw);
        self.preview_text = if stripped.is_empty() {
            DEFAULT_PREVIEW_SAMPLE.to_owned()
        } else {
            stripped
        };
        for row in &mut self.rows {
            row.sample_preview = self.preview_text.clone();
        }
    }

    pub fn clear_document(&mut self) {
        self.has_document = false;
        self.chosen_index = None;
        self.rows.clear();
    }

    pub fn command_enabled(&self, command: StyleHeaderCommand) -> bool {
        if !self.has_document {
            return false;
        }
        match command {
            StyleHeaderCommand::New | StyleHeaderCommand::Import => true,
            StyleHeaderCommand::Edit
            | StyleHeaderCommand::Duplicate
            | StyleHeaderCommand::Delete
            | StyleHeaderCommand::CopyTo => self.chosen_index.is_some(),
        }
    }

    pub fn sync_document(
        &mut self,
        session: &DocumentSession,
        select_active_style: bool,
        i18n: &I18n,
    ) {
        self.has_document = true;
        let doc = session.document();
        let active_style = session
            .selection()
            .active
            .and_then(|id| doc.line(id))
            .map(|l| String::from_utf8_lossy(&l.style).into_owned());

        let decoded = decode_styles(doc);
        let mut rows = Vec::with_capacity(decoded.len());
        for (index, style) in decoded.iter().enumerate() {
            let name = String::from_utf8_lossy(&style.name).into_owned();
            let font = String::from_utf8_lossy(&style.fontname).into_owned();
            let size_text = String::from_utf8_lossy(&style.fontsize).trim().to_owned();
            let line_count = doc.lines().filter(|l| l.style == style.name).count();
            let active_line_uses = active_style.as_deref() == Some(name.as_str());
            let mut count_args = FluentArgs::new();
            count_args.set("count", FluentValue::from(line_count as i64));
            let line_count_text = i18n.format("styles-line-s-664cf0ab", &count_args);
            let subtitle_meta = format!("{font} · {size_text} · {line_count_text}");
            rows.push(StyleRow {
                index,
                name,
                font,
                size: size_text,
                bold: style.bold,
                italic: style.italic,
                primary_colour: style.primary,
                line_count,
                active_line_uses,
                plain_text: true,
                subtitle_meta,
                sample_preview: self.preview_text.clone(),
            });
        }
        self.rows = rows;

        if select_active_style {
            self.chosen_index = active_style
                .as_deref()
                .and_then(|name| self.rows.iter().position(|r| r.name == name))
                .or_else(|| (!self.rows.is_empty()).then_some(0));
        } else if let Some(idx) = self.chosen_index
            && idx >= self.rows.len()
        {
            self.chosen_index = (!self.rows.is_empty()).then_some(self.rows.len() - 1);
        }
    }

    pub fn rows(&self) -> &[StyleRow] {
        &self.rows
    }

    pub fn filtered_rows(&self) -> Vec<&StyleRow> {
        let q = self.filter.trim().to_lowercase();
        if q.is_empty() {
            return self.rows.iter().collect();
        }
        self.rows
            .iter()
            .filter(|r| r.name.to_lowercase().contains(&q) || r.font.to_lowercase().contains(&q))
            .collect()
    }

    pub fn set_filter(&mut self, query: impl Into<String>) {
        self.filter = query.into();
    }

    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn choose_index(&mut self, index: usize) -> bool {
        if index < self.rows.len() {
            self.chosen_index = Some(index);
            true
        } else {
            false
        }
    }

    pub fn chosen_index(&self) -> Option<usize> {
        self.chosen_index
    }

    pub fn chosen_name(&self) -> Option<&str> {
        self.chosen_index
            .and_then(|ix| self.rows.get(ix))
            .map(|r| r.name.as_str())
    }

    /// Applies the chosen style (or `explicit_name`) to every selected line in one undo step,
    /// refusing empty or whitespace-only style names.
    pub fn apply_style_to_selected(
        &mut self,
        session: &mut DocumentSession,
        explicit_name: Option<&str>,
        i18n: &I18n,
    ) -> bool {
        let Some(name) = explicit_name
            .or_else(|| self.chosen_name())
            .map(str::to_owned)
        else {
            return false;
        };
        if name.trim().is_empty() {
            return false;
        }
        let ids = session.selection().selected.clone();
        if ids.is_empty() {
            return false;
        }
        let rev = session.revision();
        let target_ids = ids.clone();
        let style_bytes = name.into_bytes();
        let ok = session
            .run_on_unlocked(Command::new("Apply style", rev, ids, false, move |doc| {
                doc.update_lines(|line| {
                    if !target_ids.contains(&line.id) {
                        return None;
                    }
                    let mut next = (**line).clone();
                    next.style = style_bytes.clone().into();
                    Some(next.into())
                }) > 0
            }))
            .is_ok();
        if ok {
            self.sync_document(session, false, i18n);
        }
        ok
    }

    /// Renames the chosen style in place and keeps it chosen.
    pub fn rename_chosen_style(
        &mut self,
        session: &mut DocumentSession,
        new_name: &str,
        i18n: &I18n,
    ) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(idx) = self.chosen_index else {
            return false;
        };
        let styles = decode_styles(session.document());
        let Some(mut target) = styles.get(idx).cloned() else {
            return false;
        };
        let old_name = target.name.clone();
        let new_bytes = trimmed.as_bytes().to_vec();
        target.name = new_bytes.clone();
        let fields = style_raw_fields(&target);
        let rev = session.revision();
        let ok = session
            .run(Command::new(
                "Rename style",
                rev,
                BTreeSet::new(),
                false,
                move |doc| {
                    let edited = doc.edit_style(idx, fields);
                    if edited {
                        doc.update_lines(|line| {
                            if line.style != old_name {
                                return None;
                            }
                            let mut next = (**line).clone();
                            next.style = new_bytes.clone().into();
                            Some(next.into())
                        });
                    }
                    edited
                },
            ))
            .is_ok();
        if ok {
            self.sync_document(session, false, i18n);
            self.chosen_index = Some(idx);
        }
        ok
    }

    /// Deletes the exact chosen row index (disambiguating duplicate style names).
    pub fn delete_chosen_style(&mut self, session: &mut DocumentSession, i18n: &I18n) -> bool {
        let Some(idx) = self.chosen_index else {
            return false;
        };
        let count = decode_styles(session.document()).len();
        if idx >= count {
            return false;
        }
        let slots: Vec<StyleSlot> = (0..count)
            .filter(|&i| i != idx)
            .map(|i| StyleSlot {
                from: Some(i),
                fields: None,
            })
            .collect();
        let rev = session.revision();
        let ok = session
            .run(Command::new(
                "Delete style",
                rev,
                BTreeSet::new(),
                false,
                move |doc| doc.rearrange_styles(&slots),
            ))
            .is_ok();
        if ok {
            self.sync_document(session, false, i18n);
        }
        ok
    }

    /// Selects every line using `style_name`, clearing range extent and keeping `active` intact
    /// when no line matches.
    pub fn select_lines_with_style(session: &mut DocumentSession, style_name: &str) -> bool {
        let needle = style_name.as_bytes();
        let matches: Vec<LineId> = session
            .document()
            .lines()
            .filter(|l| l.style.as_slice() == needle)
            .map(|l| l.id)
            .collect();
        if matches.is_empty() {
            let prev_active = session.selection().active;
            session.set_selection(Selection {
                active: prev_active,
                anchor: prev_active,
                extent: None,
                selected: BTreeSet::new(),
            });
            return false;
        }
        let active = session
            .selection()
            .active
            .filter(|id| matches.contains(id))
            .unwrap_or(matches[0]);
        let selected: BTreeSet<LineId> = matches.into_iter().collect();
        session.set_selection(Selection {
            active: Some(active),
            anchor: Some(active),
            extent: None,
            selected,
        });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_document_formats_line_count_in_supplied_locale() {
        let session = DocumentSession::new_empty_ass();
        let mut ctrl = StylesPanelController::new();
        let en = I18n::bundled();
        let mut th = I18n::bundled();
        assert!(th.set_language("th-TH"));

        ctrl.sync_document(&session, true, &en);
        let en_meta = ctrl.rows()[0].subtitle_meta.clone();

        ctrl.sync_document(&session, false, &th);
        let th_meta = ctrl.rows()[0].subtitle_meta.clone();
        assert_ne!(th_meta, en_meta);
        assert!(th_meta.contains("บรรทัด"), "got {th_meta}");
    }
}
