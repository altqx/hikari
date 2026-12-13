use std::collections::BTreeSet;

use gpui::{App, Context, Entity};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_settings::WindowId;
use hikari_shell::MediaSessionEntity;
use hikari_subtitle::{Colour, StyleValues};
use hikari_tools::style_manager::{
    StyleEdit, StyleMove, clean_document_styles, commit_style, default_style, document_styles,
    move_styles, set_document_styles,
};

use crate::style_manager_panel::{StyleColourSlot, StyleEditorState, StyleManagerView};
use crate::style_preview::{
    PreviewChipLayout, PreviewFrame, PreviewTarget, RenderedStylePreview, format_preview_chip,
    place_preview_chip, render_style_on_frame,
};
use hikari_seams::SubtitleRenderer;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleFocusTarget {
    #[default]
    AssList,
    StyleName,
    StoreList,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StylePrompt {
    pub text: String,
    pub detail: String,
    pub default_button: String,
    pub kind: StylePromptKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StylePromptKind {
    PendingPick {
        in_store: bool,
        rows: Vec<usize>,
    },
    DeleteCatalog {
        name: String,
    },
    ChooseCatalog {
        name: String,
    },
    TabSwitch {
        from_doc: DocumentId,
        target_doc: DocumentId,
        new_catalog: Option<String>,
    },
    ExternalCatalogChange {
        old_catalog: String,
        new_catalog: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleToast {
    pub title: String,
    pub text: String,
    pub details: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DialogNaturalBounds {
    pub natural_width: f32,
    pub natural_height: f32,
    pub body_x: f32,
    pub body_width: f32,
}

pub fn dialog_natural_bounds(dialog_name: &str) -> DialogNaturalBounds {
    match dialog_name {
        "styleManager" => DialogNaturalBounds {
            natural_width: 960.0,
            natural_height: 600.0,
            body_x: 16.0,
            body_width: 928.0,
        },
        "removeTagsDialog" => DialogNaturalBounds {
            natural_width: 560.0,
            natural_height: 520.0,
            body_x: 16.0,
            body_width: 528.0,
        },
        "autosavesWindow" => DialogNaturalBounds {
            natural_width: 480.0,
            natural_height: 240.0,
            body_x: 24.0,
            body_width: 432.0,
        },
        _ => DialogNaturalBounds {
            natural_width: 640.0,
            natural_height: 480.0,
            body_x: 16.0,
            body_width: 608.0,
        },
    }
}

#[derive(Clone, Debug, Default)]
pub struct StyleInPlaceState {
    pub pending_new: bool,
    pub editing_doc: Option<DocumentId>,
    pub editing_catalog: Option<String>,
    pub tracked_rows: Vec<usize>,
    pub originals: Vec<StyleValues>,
    pub mixed: BTreeSet<String>,
    pub resolved: BTreeSet<String>,
    pub edited_fields: BTreeSet<String>,
    pub rename_lines: bool,
    pub filter_text: String,
    pub focus_target: StyleFocusTarget,
    pub prompt: Option<StylePrompt>,
    pub toasts: Vec<StyleToast>,
    pub new_catalog_popover_open: bool,
    pub new_catalog_name: String,
    pub colour_before: Option<(StyleColourSlot, Colour, bool, bool)>,
    pub preview_key: u64,
    pub preview_chip: String,
    pub preview_scale: f32,
    pub last_preview: Option<RenderedStylePreview>,
}

const ALL_COMPARE_FIELDS: &[&str] = &[
    "name",
    "fontname",
    "fontsize",
    "primary",
    "secondary",
    "outline",
    "back",
    "bold",
    "italic",
    "underline",
    "strike_out",
    "scale_x",
    "scale_y",
    "spacing",
    "angle",
    "border_style",
    "outline_width",
    "shadow",
    "alignment",
    "margin_left",
    "margin_right",
    "margin_vertical",
    "encoding",
];

fn styles_differ_on(a: &StyleValues, b: &StyleValues, field: &str) -> bool {
    match field {
        "name" => a.name != b.name,
        "fontname" => a.fontname != b.fontname,
        "fontsize" => a.fontsize != b.fontsize,
        "primary" => a.primary != b.primary,
        "secondary" => a.secondary != b.secondary,
        "outline" => a.outline != b.outline,
        "back" => a.back != b.back,
        "bold" => a.bold != b.bold,
        "italic" => a.italic != b.italic,
        "underline" => a.underline != b.underline,
        "strike_out" => a.strike_out != b.strike_out,
        "scale_x" => a.scale_x != b.scale_x,
        "scale_y" => a.scale_y != b.scale_y,
        "spacing" => a.spacing != b.spacing,
        "angle" => a.angle != b.angle,
        "border_style" => a.border_style != b.border_style,
        "outline_width" => a.outline_width != b.outline_width,
        "shadow" => a.shadow != b.shadow,
        "alignment" => a.alignment != b.alignment,
        "margin_left" => a.margin_left != b.margin_left,
        "margin_right" => a.margin_right != b.margin_right,
        "margin_vertical" => a.margin_vertical != b.margin_vertical,
        "encoding" => a.encoding != b.encoding,
        _ => false,
    }
}

fn copy_field(dst: &mut StyleValues, src: &StyleValues, field: &str) {
    match field {
        "name" => dst.name = src.name.clone(),
        "fontname" => dst.fontname = src.fontname.clone(),
        "fontsize" => dst.fontsize = src.fontsize.clone(),
        "primary" => dst.primary = src.primary,
        "secondary" => dst.secondary = src.secondary,
        "outline" => dst.outline = src.outline,
        "back" => dst.back = src.back,
        "bold" => dst.bold = src.bold,
        "italic" => dst.italic = src.italic,
        "underline" => dst.underline = src.underline,
        "strike_out" => dst.strike_out = src.strike_out,
        "scale_x" => dst.scale_x = src.scale_x.clone(),
        "scale_y" => dst.scale_y = src.scale_y.clone(),
        "spacing" => dst.spacing = src.spacing.clone(),
        "angle" => dst.angle = src.angle.clone(),
        "border_style" => dst.border_style = src.border_style,
        "outline_width" => dst.outline_width = src.outline_width.clone(),
        "shadow" => dst.shadow = src.shadow.clone(),
        "alignment" => dst.alignment = src.alignment.clone(),
        "margin_left" => dst.margin_left = src.margin_left.clone(),
        "margin_right" => dst.margin_right = src.margin_right.clone(),
        "margin_vertical" => dst.margin_vertical = src.margin_vertical.clone(),
        "encoding" => dst.encoding = src.encoding.clone(),
        _ => {}
    }
}

fn compute_mixed_fields(styles: &[StyleValues]) -> BTreeSet<String> {
    let mut mixed = BTreeSet::new();
    let Some(first) = styles.first() else {
        return mixed;
    };
    for other in &styles[1..] {
        for &field in ALL_COMPARE_FIELDS {
            if styles_differ_on(first, other, field) {
                mixed.insert(field.to_owned());
            }
        }
    }
    mixed
}

fn slot_field_name(slot: StyleColourSlot) -> &'static str {
    match slot {
        StyleColourSlot::Primary => "primary",
        StyleColourSlot::Secondary => "secondary",
        StyleColourSlot::Outline => "outline",
        StyleColourSlot::Back => "back",
    }
}

fn style_match_score(a: &StyleValues, b: &StyleValues) -> usize {
    ALL_COMPARE_FIELDS
        .iter()
        .filter(|&&f| !styles_differ_on(a, b, f))
        .count()
}

fn match_originals_to_current(
    originals: &[StyleValues],
    tracked_rows: &[usize],
    current: &[StyleValues],
) -> Option<Vec<usize>> {
    if originals.is_empty() {
        return None;
    }
    let mut used = BTreeSet::new();
    let mut matched = Vec::with_capacity(originals.len());
    for (k, orig) in originals.iter().enumerate() {
        let prev_row = tracked_rows.get(k).copied().unwrap_or(0);
        let candidates: Vec<usize> = current
            .iter()
            .enumerate()
            .filter(|(idx, s)| !used.contains(idx) && s.name == orig.name)
            .map(|(idx, _)| idx)
            .collect();
        if candidates.is_empty() {
            return None;
        }
        let best = candidates.into_iter().max_by_key(|&idx| {
            let exact = usize::from(&current[idx] == orig);
            let score = style_match_score(&current[idx], orig);
            let proximity = usize::MAX - idx.abs_diff(prev_row);
            (exact, score, proximity)
        })?;
        used.insert(best);
        matched.push(best);
    }
    matched.sort_unstable();
    Some(matched)
}

fn apply_editor_to_style_vec(
    editor: &StyleEditorState,
    inplace: &StyleInPlaceState,
    styles: &mut Vec<StyleValues>,
) -> bool {
    if inplace.pending_new {
        let edit = StyleEdit {
            row: None,
            style: editor.draft.clone(),
            old_name: Vec::new(),
            selected: Vec::new(),
            fields: u32::MAX,
        };
        return commit_style(styles, &edit).is_ok();
    }
    if editor.active && inplace.tracked_rows.len() > 1 {
        for &row in &inplace.tracked_rows {
            let Some(target) = styles.get_mut(row) else {
                continue;
            };
            for field in &inplace.edited_fields {
                copy_field(target, &editor.draft, field);
            }
        }
        return true;
    }
    let Some(row) = editor.row else {
        return false;
    };
    let Some(target) = styles.get_mut(row) else {
        return false;
    };
    if inplace.edited_fields.is_empty() {
        *target = editor.draft.clone();
    } else {
        for field in &inplace.edited_fields {
            copy_field(target, &editor.draft, field);
        }
    }
    true
}

fn sort_styles_tracking(styles: &mut Vec<StyleValues>, selected: &[usize]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..styles.len()).collect();
    order.sort_by(|&a, &b| styles[a].name.cmp(&styles[b].name));
    let mut new_pos = vec![0usize; styles.len()];
    for (dst, &src) in order.iter().enumerate() {
        new_pos[src] = dst;
    }
    let sorted: Vec<StyleValues> = order.iter().map(|&i| styles[i].clone()).collect();
    *styles = sorted;
    let mut next: Vec<usize> = selected
        .iter()
        .filter_map(|&idx| new_pos.get(idx).copied())
        .collect();
    next.sort_unstable();
    next
}

impl StyleManagerView {
    pub fn open_manager(&mut self, cx: &mut Context<Self>) {
        self.visible = true;
        if let Some(session_entity) = self.active_session(cx) {
            let doc_id = self.workspace.read(cx).active_document();
            let sess = session_entity.read(cx);
            let active_style = sess
                .selection()
                .active
                .and_then(|id| sess.document().line(id))
                .or_else(|| sess.document().lines().next())
                .map(|l| l.style.clone());
            let styles = document_styles(sess.session()).unwrap_or_default();
            let row = active_style
                .as_deref()
                .and_then(|name| styles.iter().position(|s| s.name == name))
                .unwrap_or(0);
            if row < styles.len() {
                self.load_selection(false, vec![row], doc_id, cx);
            }
        }
        cx.notify();
    }

    pub fn close_manager(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.inplace.prompt = None;
        let mut geom = self
            .settings
            .read(cx)
            .list("workspace.dialogGeometry", WindowId(0));
        if !geom.iter().any(|entry| entry.contains("styleManager")) {
            geom.push("styleManager=960x600".to_owned());
            let _ = self
                .settings
                .update(cx, |s, cx| s.set("workspace.dialogGeometry", geom, cx));
        }
        cx.notify();
    }

    pub fn is_dirty(&self) -> bool {
        self.inplace.pending_new || !self.inplace.edited_fields.is_empty()
    }

    pub fn is_multi(&self) -> bool {
        self.editor.active && self.inplace.tracked_rows.len() > 1
    }

    pub fn is_pending_new(&self) -> bool {
        self.inplace.pending_new
    }

    pub fn is_editing_store(&self) -> bool {
        self.editor.active && self.editor.in_store
    }

    pub fn mixed_fields(&self) -> Vec<String> {
        self.inplace.mixed.iter().cloned().collect()
    }

    pub fn resolved_fields(&self) -> Vec<String> {
        self.inplace.resolved.iter().cloned().collect()
    }

    pub fn mixed_mark_visible(&self, field: &str) -> bool {
        self.inplace.mixed.contains(field) && !self.inplace.resolved.contains(field)
    }

    pub fn field_display_text(&self, field: &str) -> String {
        if self.mixed_mark_visible(field) {
            return String::new();
        }
        match field {
            "name" => String::from_utf8_lossy(&self.editor.draft.name).into_owned(),
            "fontname" => String::from_utf8_lossy(&self.editor.draft.fontname).into_owned(),
            "fontsize" => String::from_utf8_lossy(&self.editor.draft.fontsize).into_owned(),
            "shadow" => String::from_utf8_lossy(&self.editor.draft.shadow).into_owned(),
            "spacing" => String::from_utf8_lossy(&self.editor.draft.spacing).into_owned(),
            "outline_width" => {
                String::from_utf8_lossy(&self.editor.draft.outline_width).into_owned()
            }
            "alignment" => String::from_utf8_lossy(&self.editor.draft.alignment).into_owned(),
            _ => String::new(),
        }
    }

    pub fn field_placeholder(&self, field: &str, cx: &App) -> String {
        if self.mixed_mark_visible(field) {
            return self
                .i18n
                .read(cx)
                .get("styles-multiple-values-7270da83")
                .into_owned();
        }
        String::new()
    }

    pub fn bold_checked(&self) -> bool {
        if self.mixed_mark_visible("bold") {
            return false;
        }
        self.editor.draft.bold
    }

    pub fn preview_note_visible(&self) -> bool {
        self.is_multi()
    }

    pub fn name_enabled(&self) -> bool {
        self.editor.active && !self.is_multi()
    }

    pub fn reset_visible(&self, field: &str) -> bool {
        if field == "emphasis" {
            return ["bold", "italic", "underline", "strike_out"]
                .iter()
                .any(|f| self.inplace.edited_fields.contains(*f));
        }
        self.inplace.edited_fields.contains(field)
    }

    pub fn unapplied_mark_count(&self) -> usize {
        if !self.editor.active || self.editor.in_store || !self.is_dirty() {
            return 0;
        }
        if self.inplace.pending_new {
            1
        } else {
            self.inplace.tracked_rows.len()
        }
    }

    pub fn prompt(&self) -> Option<&StylePrompt> {
        self.inplace.prompt.as_ref()
    }

    pub fn toasts(&self) -> &[StyleToast] {
        &self.inplace.toasts
    }

    pub fn latest_toast(&self) -> Option<&StyleToast> {
        self.inplace.toasts.first()
    }

    fn push_toast(&mut self, title: String, text: String, details: String) {
        self.inplace.toasts.insert(
            0,
            StyleToast {
                title,
                text,
                details,
            },
        );
    }

    pub fn style_filter(&self) -> &str {
        &self.inplace.filter_text
    }

    pub fn set_style_filter(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.inplace.filter_text = text.into();
        cx.notify();
    }

    pub fn filtered_document_style_rows(&self, cx: &App) -> Vec<(usize, String)> {
        let needle = self.inplace.filter_text.trim().to_ascii_lowercase();
        let names = self.document_styles_list(cx);
        let mut rows: Vec<(usize, String)> = names
            .iter()
            .enumerate()
            .filter(|(_, name)| needle.is_empty() || name.to_ascii_lowercase().contains(&needle))
            .map(|(i, name)| (i, name.clone()))
            .collect();
        if self.inplace.pending_new && !self.editor.in_store {
            let name = String::from_utf8_lossy(&self.editor.draft.name).into_owned();
            if needle.is_empty() || name.to_ascii_lowercase().contains(&needle) {
                rows.push((names.len(), name));
            }
        }
        rows
    }

    pub fn add_to_store_enabled(&self) -> bool {
        !self.doc_selected.is_empty() && !self.catalogs.read_only()
    }

    pub fn add_to_ass_enabled(&self) -> bool {
        !self.store_selected.is_empty()
    }

    pub fn focus_target(&self) -> StyleFocusTarget {
        self.inplace.focus_target
    }

    pub fn set_focus_target(&mut self, target: StyleFocusTarget, cx: &mut Context<Self>) {
        self.inplace.focus_target = target;
        self.editor.name_focused = target == StyleFocusTarget::StyleName;
        cx.notify();
    }

    pub fn press_f6(&mut self, cx: &mut Context<Self>) {
        let next = match self.inplace.focus_target {
            StyleFocusTarget::AssList => StyleFocusTarget::StyleName,
            StyleFocusTarget::StyleName => StyleFocusTarget::StoreList,
            StyleFocusTarget::StoreList => StyleFocusTarget::AssList,
        };
        self.set_focus_target(next, cx);
    }

    pub fn name_problem(&self, cx: &App) -> Option<String> {
        if !self.editor.active || self.is_multi() {
            return None;
        }
        let name_str = String::from_utf8_lossy(&self.editor.draft.name);
        let trimmed = name_str.trim();
        if trimmed.is_empty() {
            return Some(
                self.i18n
                    .read(cx)
                    .get("styles-a-style-needs-a-name")
                    .into_owned(),
            );
        }
        let orig_name = self.editor.original.as_ref().map(|o| o.name.as_slice());
        if orig_name == Some(self.editor.draft.name.as_slice()) {
            return None;
        }
        let current_row = self.editor.row;
        let existing: Vec<StyleValues> = if self.editor.in_store {
            self.catalogs.styles().to_vec()
        } else {
            self.active_session(cx)
                .and_then(|s| document_styles(s.read(cx).session()))
                .unwrap_or_default()
        };
        let dup = existing
            .iter()
            .enumerate()
            .any(|(i, s)| Some(i) != current_row && s.name == self.editor.draft.name);
        if dup {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(trimmed));
            let key = if self.editor.in_store {
                "styles-the-catalogue-already-has-a"
            } else {
                "styles-this-file-already-has-a"
            };
            return Some(self.i18n.read(cx).format(key, &args));
        }
        None
    }

    pub fn apply_enabled(&self, cx: &App) -> bool {
        self.editor.active && self.is_dirty() && self.name_problem(cx).is_none()
    }

    pub fn revert_enabled(&self) -> bool {
        self.editor.active && self.is_dirty()
    }

    pub fn ok_enabled(&self, cx: &App) -> bool {
        self.editor.active && self.name_problem(cx).is_none()
    }

    fn lines_using_original_style(&self, cx: &App) -> usize {
        if self.editor.in_store || self.is_multi() || self.inplace.pending_new {
            return 0;
        }
        let Some(orig) = self.editor.original.as_ref() else {
            return 0;
        };
        let Some(session_entity) = self.active_session(cx) else {
            return 0;
        };
        session_entity
            .read(cx)
            .document()
            .lines()
            .filter(|l| l.style == orig.name)
            .count()
    }

    pub fn rename_lines_visible(&self, cx: &App) -> bool {
        if self.editor.in_store
            || self.is_multi()
            || self.inplace.pending_new
            || self.name_problem(cx).is_some()
        {
            return false;
        }
        let Some(orig) = self.editor.original.as_ref() else {
            return false;
        };
        orig.name != self.editor.draft.name && self.lines_using_original_style(cx) > 0
    }

    pub fn rename_lines_checked(&self) -> bool {
        self.inplace.rename_lines
    }

    pub fn set_rename_lines_checked(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.inplace.rename_lines = checked;
        cx.notify();
    }

    pub fn rename_lines_label(&self, cx: &App) -> String {
        let count = self.lines_using_original_style(cx);
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(count as i64));
        self.i18n
            .read(cx)
            .format("styles-rename-it-in-the-lines", &args)
    }

    fn load_selection(
        &mut self,
        in_store: bool,
        rows: Vec<usize>,
        doc_id: Option<DocumentId>,
        cx: &mut Context<Self>,
    ) {
        let styles: Vec<StyleValues> = if in_store {
            self.catalogs.styles().to_vec()
        } else {
            self.session_for_doc(doc_id, cx)
                .and_then(|s| document_styles(s.read(cx).session()))
                .unwrap_or_default()
        };
        let valid: Vec<usize> = rows.into_iter().filter(|&r| r < styles.len()).collect();
        if in_store {
            self.store_selected = valid.clone();
            self.doc_selected.clear();
        } else {
            self.doc_selected = valid.clone();
            self.store_selected.clear();
        }
        self.inplace.pending_new = false;
        self.inplace.edited_fields.clear();
        self.inplace.resolved.clear();
        self.inplace.rename_lines = true;
        self.inplace.colour_before = None;
        self.editor.colour_popover.opened = false;

        if valid.is_empty() {
            self.editor.active = false;
            self.editor.row = None;
            self.editor.original = None;
            self.inplace.tracked_rows.clear();
            self.inplace.originals.clear();
            self.inplace.mixed.clear();
            self.inplace.editing_doc = None;
            self.inplace.editing_catalog = None;
            cx.notify();
            return;
        }

        let originals: Vec<StyleValues> = valid.iter().map(|&r| styles[r].clone()).collect();
        let mixed = compute_mixed_fields(&originals);
        self.editor.active = true;
        self.editor.in_store = in_store;
        self.editor.row = if valid.len() == 1 {
            Some(valid[0])
        } else {
            None
        };
        self.editor.original = Some(originals[0].clone());
        self.editor.draft = originals[0].clone();
        self.inplace.tracked_rows = valid;
        self.inplace.originals = originals;
        self.inplace.mixed = mixed;
        self.inplace.editing_doc = if in_store { None } else { doc_id };
        self.inplace.editing_catalog = if in_store {
            Some(self.catalog_name())
        } else {
            None
        };
        cx.notify();
    }

    fn session_for_doc(
        &self,
        doc_id: Option<DocumentId>,
        cx: &App,
    ) -> Option<gpui::Entity<hikari_shell::DocumentSessionEntity>> {
        let ws = self.workspace.read(cx);
        doc_id
            .and_then(|id| ws.session_entity(id))
            .or_else(|| ws.active_session_entity())
    }

    fn dirty_prompt_text(&self, cx: &App) -> String {
        if self.is_multi() {
            let mut args = FluentArgs::new();
            args.set(
                "count",
                FluentValue::from(self.inplace.tracked_rows.len() as i64),
            );
            self.i18n
                .read(cx)
                .format("styles-apply-the-changes-to-the", &args)
        } else {
            let name = self
                .editor
                .original
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.name).into_owned())
                .unwrap_or_else(|| String::from_utf8_lossy(&self.editor.draft.name).into_owned());
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name));
            self.i18n
                .read(cx)
                .format("styles-apply-the-changes-to", &args)
        }
    }

    pub fn pick(&mut self, in_store: bool, rows: Vec<usize>, cx: &mut Context<Self>) {
        if self.is_dirty() {
            let text = self.dirty_prompt_text(cx);
            self.inplace.prompt = Some(StylePrompt {
                text,
                detail: String::new(),
                default_button: "apply".to_owned(),
                kind: StylePromptKind::PendingPick { in_store, rows },
            });
            cx.notify();
            return;
        }
        let doc_id = self.workspace.read(cx).active_document();
        self.load_selection(in_store, rows, doc_id, cx);
    }

    pub fn begin_new_style(&mut self, in_store: bool, cx: &mut Context<Self>) {
        let base_name = b"New Style".to_vec();
        let existing: Vec<StyleValues> = if in_store {
            self.catalogs.styles().to_vec()
        } else {
            self.active_session(cx)
                .and_then(|s| document_styles(s.read(cx).session()))
                .unwrap_or_default()
        };
        let unique = if existing.iter().any(|s| s.name == base_name) {
            hikari_tools::style_manager::free_style_name(&existing, &base_name)
        } else {
            base_name
        };
        let style = default_style(unique);
        self.editor.active = true;
        self.editor.in_store = in_store;
        self.editor.row = None;
        self.editor.original = None;
        self.editor.draft = style;
        self.editor.name_focused = true;
        self.inplace.focus_target = StyleFocusTarget::StyleName;
        self.inplace.pending_new = true;
        self.inplace.tracked_rows.clear();
        self.inplace.originals.clear();
        self.inplace.mixed.clear();
        self.inplace.resolved.clear();
        self.inplace.edited_fields.clear();
        self.inplace.editing_doc = if in_store {
            None
        } else {
            self.workspace.read(cx).active_document()
        };
        self.inplace.editing_catalog = if in_store {
            Some(self.catalog_name())
        } else {
            None
        };
        cx.notify();
    }

    pub fn edit_field(&mut self, field: &str, value: &str, cx: &mut Context<Self>) {
        if !self.editor.active {
            return;
        }
        match field {
            "name" => {
                if self.is_multi() {
                    return;
                }
                self.editor.draft.name = value.as_bytes().to_vec();
            }
            "fontname" => self.editor.draft.fontname = value.as_bytes().to_vec(),
            "fontsize" => self.editor.draft.fontsize = value.as_bytes().to_vec(),
            "shadow" => self.editor.draft.shadow = value.as_bytes().to_vec(),
            "spacing" => self.editor.draft.spacing = value.as_bytes().to_vec(),
            "outline_width" => self.editor.draft.outline_width = value.as_bytes().to_vec(),
            "alignment" => self.editor.draft.alignment = value.as_bytes().to_vec(),
            _ => return,
        }
        self.mark_field_edited(field);
        cx.notify();
    }

    pub fn type_name_chars(&mut self, chars: &[char], cx: &mut Context<Self>) {
        if !self.editor.active || self.is_multi() {
            return;
        }
        let mut s = String::from_utf8_lossy(&self.editor.draft.name).into_owned();
        for &c in chars {
            if c != ',' {
                s.push(c);
            }
        }
        self.editor.draft.name = s.into_bytes();
        self.mark_field_edited("name");
        cx.notify();
    }

    pub fn toggle_bold(&mut self, cx: &mut Context<Self>) {
        if !self.editor.active {
            return;
        }
        let next = if self.mixed_mark_visible("bold") {
            true
        } else {
            !self.editor.draft.bold
        };
        self.editor.draft.bold = next;
        self.mark_field_edited("bold");
        cx.notify();
    }

    fn mark_field_edited(&mut self, field: &str) {
        if self.is_multi() {
            self.inplace.mixed.remove(field);
            self.inplace.resolved.insert(field.to_owned());
            self.inplace.edited_fields.insert(field.to_owned());
        } else if let Some(orig) = self.editor.original.as_ref() {
            if styles_differ_on(orig, &self.editor.draft, field) {
                self.inplace.edited_fields.insert(field.to_owned());
            } else {
                self.inplace.edited_fields.remove(field);
            }
        } else {
            self.inplace.edited_fields.insert(field.to_owned());
        }
    }

    pub fn reset_field(&mut self, field: &str, cx: &mut Context<Self>) {
        if !self.editor.active {
            return;
        }
        if field == "emphasis" {
            for f in ["bold", "italic", "underline", "strike_out"] {
                self.reset_single_field(f);
            }
        } else {
            self.reset_single_field(field);
        }
        cx.notify();
    }

    fn reset_single_field(&mut self, field: &str) {
        if let Some(orig) = self.editor.original.as_ref() {
            copy_field(&mut self.editor.draft, orig, field);
        }
        self.inplace.edited_fields.remove(field);
        self.inplace.resolved.remove(field);
        if self.is_multi() {
            let base_mixed = compute_mixed_fields(&self.inplace.originals);
            if base_mixed.contains(field) {
                self.inplace.mixed.insert(field.to_owned());
            }
        }
    }

    pub fn open_colour_popover_inplace(&mut self, slot: StyleColourSlot, cx: &mut Context<Self>) {
        let field = slot_field_name(slot);
        let was_mixed = self.inplace.mixed.contains(field);
        let was_resolved = self.inplace.resolved.contains(field);
        let prev_colour = self.editor.colour_of(slot);
        self.inplace.colour_before = Some((slot, prev_colour, was_mixed, was_resolved));
        self.open_colour_popover(slot, cx);
    }

    pub fn set_popover_rgb(&mut self, r: u8, g: u8, b: u8, cx: &mut Context<Self>) {
        let slot = self.editor.colour_popover.slot;
        let mut c = self.editor.colour_of(slot);
        c.r = i64::from(r);
        c.g = i64::from(g);
        c.b = i64::from(b);
        self.editor.colour_popover.colour = c;
        self.editor.set_colour(slot, c);
        self.mark_field_edited(slot_field_name(slot));
        cx.notify();
    }

    pub fn cancel_colour_popover(&mut self, cx: &mut Context<Self>) {
        self.editor.colour_popover.opened = false;
        if let Some((slot, prev, was_mixed, was_resolved)) = self.inplace.colour_before.take() {
            let field = slot_field_name(slot);
            self.editor.set_colour(slot, prev);
            if was_mixed {
                self.inplace.mixed.insert(field.to_owned());
            }
            if !was_resolved {
                self.inplace.resolved.remove(field);
                self.inplace.edited_fields.remove(field);
            }
        }
        cx.notify();
    }

    pub fn revert_edit(&mut self, cx: &mut Context<Self>) {
        if !self.editor.active {
            return;
        }
        if self.inplace.pending_new {
            self.inplace.pending_new = false;
            self.editor.active = false;
            self.editor.row = None;
            self.editor.original = None;
            self.inplace.edited_fields.clear();
            cx.notify();
            return;
        }
        if let Some(orig) = self.editor.original.clone() {
            self.editor.draft = orig;
        }
        self.inplace.edited_fields.clear();
        self.inplace.resolved.clear();
        self.inplace.mixed = compute_mixed_fields(&self.inplace.originals);
        cx.notify();
    }

    pub fn apply_edit(&mut self, cx: &mut Context<Self>) -> bool {
        self.apply_edit_inner(false, cx)
    }

    fn apply_edit_inner(&mut self, allow_keep_name_on_clash: bool, cx: &mut Context<Self>) -> bool {
        if !self.editor.active {
            return false;
        }
        let mut keep_name_warning: Option<(String, String)> = None;
        if let Some(problem) = self.name_problem(cx) {
            if !allow_keep_name_on_clash {
                return false;
            }
            if let Some(orig) = self.editor.original.as_ref() {
                let orig_name = String::from_utf8_lossy(&orig.name).into_owned();
                self.editor.draft.name = orig.name.clone();
                self.inplace.edited_fields.remove("name");
                keep_name_warning = Some((orig_name, problem));
            } else {
                return false;
            }
        }

        let in_store = self.editor.in_store;
        if in_store {
            let target_catalog = self
                .inplace
                .editing_catalog
                .clone()
                .unwrap_or_else(|| self.catalog_name());
            let prev_catalog = self.catalog_name();
            let switched = prev_catalog != target_catalog;
            if switched && !self.catalogs.choose(target_catalog.as_bytes()) {
                return false;
            }
            if self.catalogs.read_only() {
                if switched {
                    let _ = self.catalogs.choose(prev_catalog.as_bytes());
                }
                return false;
            }
            let ok =
                apply_editor_to_style_vec(&self.editor, &self.inplace, self.catalogs.styles_mut());
            if ok {
                self.catalogs.mark_changed();
                let _ = self.catalogs.save();
            }
            if switched {
                let _ = self.catalogs.choose(prev_catalog.as_bytes());
            }
            if ok {
                self.inplace.pending_new = false;
                self.inplace.edited_fields.clear();
                self.inplace.resolved.clear();
                let styles = self.catalogs.styles().to_vec();
                self.refresh_originals_after_apply(&styles);
                cx.notify();
            }
            return ok;
        }

        let target_doc = self.inplace.editing_doc;
        let Some(session_entity) = self.session_for_doc(target_doc, cx) else {
            return false;
        };
        let mut styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let old_len = styles.len();
        let old_name = self
            .editor
            .original
            .as_ref()
            .map(|o| o.name.clone())
            .unwrap_or_default();
        let new_name = self.editor.draft.name.clone();
        let do_rename = !self.is_multi()
            && !self.inplace.pending_new
            && self.inplace.rename_lines
            && !old_name.is_empty()
            && old_name != new_name;
        let ok = apply_editor_to_style_vec(&self.editor, &self.inplace, &mut styles);
        if !ok {
            return false;
        }
        let mut origin: Vec<Option<usize>> = (0..old_len).map(Some).collect();
        while origin.len() < styles.len() {
            origin.push(None);
        }
        let rename = if do_rename {
            Some((old_name, new_name))
        } else {
            None
        };
        let saved = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &styles, &origin, rename, None).is_ok()
            })
        });
        if !saved {
            return false;
        }
        if self.inplace.pending_new {
            let idx = styles.len().saturating_sub(1);
            self.inplace.tracked_rows = vec![idx];
            self.doc_selected = vec![idx];
            self.editor.row = Some(idx);
        }
        self.inplace.pending_new = false;
        self.inplace.edited_fields.clear();
        self.inplace.resolved.clear();
        self.inplace.rename_lines = true;
        self.refresh_originals_after_apply(&styles);
        if let Some((kept, problem)) = keep_name_warning {
            let title = self
                .i18n
                .read(cx)
                .get("styles-style-not-renamed")
                .into_owned();
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(kept));
            args.set("arg2", FluentValue::from(problem));
            let text = self
                .i18n
                .read(cx)
                .format("styles-keeps-its-name-the-other", &args);
            self.push_toast(title, text, String::new());
        }
        cx.notify();
        true
    }

    fn refresh_originals_after_apply(&mut self, styles: &[StyleValues]) {
        let originals: Vec<StyleValues> = self
            .inplace
            .tracked_rows
            .iter()
            .filter_map(|&r| styles.get(r).cloned())
            .collect();
        if let Some(first) = originals.first().cloned() {
            self.editor.original = Some(first.clone());
            self.editor.draft = first;
        }
        self.inplace.mixed = compute_mixed_fields(&originals);
        self.inplace.originals = originals;
    }

    pub fn ok_edit(&mut self, cx: &mut Context<Self>) -> bool {
        if self.is_dirty() && !self.apply_edit(cx) {
            return false;
        }
        self.close_manager(cx);
        true
    }

    pub fn answer_prompt(&mut self, choice: &str, cx: &mut Context<Self>) -> bool {
        let Some(prompt) = self.inplace.prompt.take() else {
            return false;
        };
        match prompt.kind {
            StylePromptKind::PendingPick { in_store, rows } => match choice {
                "cancel" => {
                    cx.notify();
                    true
                }
                "discard" => {
                    let doc_id = self.workspace.read(cx).active_document();
                    self.load_selection(in_store, rows, doc_id, cx);
                    true
                }
                "apply" => {
                    if !self.apply_edit(cx) {
                        return false;
                    }
                    let doc_id = self.workspace.read(cx).active_document();
                    self.load_selection(in_store, rows, doc_id, cx);
                    true
                }
                _ => false,
            },
            StylePromptKind::DeleteCatalog { name } => {
                if choice == "delete" {
                    let _ = self.delete_catalog(&name, "mine", cx);
                }
                cx.notify();
                true
            }
            StylePromptKind::ChooseCatalog { name } => match choice {
                "cancel" => {
                    cx.notify();
                    true
                }
                "discard" => {
                    let _ = self.choose_catalog_in(&name, "mine", true, cx);
                    self.revert_edit(cx);
                    true
                }
                "apply" => {
                    if self.apply_edit(cx) {
                        let _ = self.choose_catalog_in(&name, "mine", true, cx);
                    }
                    true
                }
                _ => false,
            },
            StylePromptKind::TabSwitch {
                target_doc,
                new_catalog,
                ..
            } => {
                if choice == "apply" {
                    let _ = self.apply_edit_inner(true, cx);
                } else {
                    self.inplace.edited_fields.clear();
                    self.inplace.pending_new = false;
                }
                if let Some(cat) = new_catalog {
                    let _ = self.choose_catalog_in(&cat, "mine", true, cx);
                }
                self.load_selection(false, vec![0], Some(target_doc), cx);
                true
            }
            StylePromptKind::ExternalCatalogChange { new_catalog, .. } => {
                if choice == "apply" {
                    let _ = self.apply_edit_inner(true, cx);
                } else {
                    self.inplace.edited_fields.clear();
                    self.inplace.pending_new = false;
                }
                let _ = self.choose_catalog_in(&new_catalog, "mine", false, cx);
                let first_store = if self.catalogs.styles().is_empty() {
                    Vec::new()
                } else {
                    vec![0]
                };
                self.load_selection(true, first_store, None, cx);
                true
            }
        }
    }

    pub fn request_choose_catalog(&mut self, name: &str, cx: &mut Context<Self>) {
        if self.is_dirty() {
            let text = self.dirty_prompt_text(cx);
            self.inplace.prompt = Some(StylePrompt {
                text,
                detail: String::new(),
                default_button: "apply".to_owned(),
                kind: StylePromptKind::ChooseCatalog {
                    name: name.to_owned(),
                },
            });
            cx.notify();
            return;
        }
        let _ = self.choose_catalog_in(name, "mine", true, cx);
    }

    pub fn open_new_catalog_popover(&mut self, cx: &mut Context<Self>) {
        self.inplace.new_catalog_popover_open = true;
        self.inplace.new_catalog_name.clear();
        cx.notify();
    }

    pub fn new_catalog_popover_open(&self) -> bool {
        self.inplace.new_catalog_popover_open
    }

    pub fn set_new_catalog_name(&mut self, name: impl Into<String>, cx: &mut Context<Self>) {
        self.inplace.new_catalog_name = name.into();
        cx.notify();
    }

    pub fn new_catalog_create_enabled(&self) -> bool {
        let name = self.inplace.new_catalog_name.trim();
        !name.is_empty()
            && !self
                .catalog_rows()
                .iter()
                .any(|c| c.name.eq_ignore_ascii_case(name))
    }

    pub fn confirm_new_catalog(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.new_catalog_create_enabled() {
            return false;
        }
        let name = self.inplace.new_catalog_name.trim().to_owned();
        if !self.create_catalog(&name, cx) {
            return false;
        }
        self.inplace.new_catalog_popover_open = false;
        self.inplace.new_catalog_name.clear();
        cx.notify();
        true
    }

    pub fn request_delete_catalog(&mut self, cx: &mut Context<Self>) {
        let name = self.catalog_name();
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(name.as_str()));
        let text = self
            .i18n
            .read(cx)
            .format("styles-delete-the-catalogue", &args);
        self.inplace.prompt = Some(StylePrompt {
            text,
            detail: String::new(),
            default_button: "cancel".to_owned(),
            kind: StylePromptKind::DeleteCatalog { name },
        });
        cx.notify();
    }

    pub fn move_selected_styles(&mut self, in_store: bool, dir: StyleMove, cx: &mut Context<Self>) {
        if in_store {
            if self.catalogs.read_only() || self.store_selected.is_empty() {
                return;
            }
            let next = move_styles(self.catalogs.styles_mut(), self.store_selected.clone(), dir);
            self.catalogs.mark_changed();
            let _ = self.catalogs.save();
            self.store_selected = next.clone();
            if self.editor.active && self.editor.in_store {
                self.inplace.tracked_rows = next.clone();
                if next.len() == 1 {
                    self.editor.row = Some(next[0]);
                }
            }
            cx.notify();
            return;
        }
        let Some(session_entity) = self.active_session(cx) else {
            return;
        };
        if self.doc_selected.is_empty() {
            return;
        }
        let mut styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let next = move_styles(&mut styles, self.doc_selected.clone(), dir);
        let origin: Vec<Option<usize>> = styles.iter().map(|_| None).collect();
        let _ = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &styles, &origin, None, None)
            })
        });
        self.doc_selected = next.clone();
        if self.editor.active && !self.editor.in_store {
            self.inplace.tracked_rows = next.clone();
            if next.len() == 1 {
                self.editor.row = Some(next[0]);
            }
        }
        cx.notify();
    }

    pub fn sort_list(&mut self, in_store: bool, cx: &mut Context<Self>) {
        if in_store {
            if self.catalogs.read_only() {
                return;
            }
            let next = sort_styles_tracking(self.catalogs.styles_mut(), &self.store_selected);
            self.catalogs.mark_changed();
            let _ = self.catalogs.save();
            self.store_selected = next.clone();
            if self.editor.active && self.editor.in_store {
                self.inplace.tracked_rows = next.clone();
                if next.len() == 1 {
                    self.editor.row = Some(next[0]);
                }
            }
            cx.notify();
            return;
        }
        let Some(session_entity) = self.active_session(cx) else {
            return;
        };
        let mut styles = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let next = sort_styles_tracking(&mut styles, &self.doc_selected);
        let origin: Vec<Option<usize>> = styles.iter().map(|_| None).collect();
        let _ = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &styles, &origin, None, None)
            })
        });
        self.doc_selected = next.clone();
        if self.editor.active && !self.editor.in_store {
            self.inplace.tracked_rows = next.clone();
            if next.len() == 1 {
                self.editor.row = Some(next[0]);
            }
        }
        cx.notify();
    }

    pub fn move_selection_down(&mut self, cx: &mut Context<Self>) {
        let len = self.document_styles_list(cx).len();
        if let Some(&last) = self.doc_selected.last()
            && last + 1 < len
        {
            self.pick(false, vec![last + 1], cx);
        }
    }

    pub fn delete_selected_styles(&mut self, in_store: bool, cx: &mut Context<Self>) {
        if in_store {
            if self.catalogs.read_only() || self.store_selected.is_empty() {
                return;
            }
            let drop: BTreeSet<usize> = self.store_selected.iter().copied().collect();
            let mut idx = 0usize;
            self.catalogs.styles_mut().retain(|_| {
                let keep = !drop.contains(&idx);
                idx += 1;
                keep
            });
            self.catalogs.mark_changed();
            let _ = self.catalogs.save();
            self.store_selected.clear();
            if self.editor.in_store {
                self.end_edit(cx);
            }
            cx.notify();
            return;
        }
        let Some(session_entity) = self.active_session(cx) else {
            return;
        };
        if self.doc_selected.is_empty() {
            return;
        }
        let drop: BTreeSet<usize> = self.doc_selected.iter().copied().collect();
        let old = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let mut kept = Vec::new();
        let mut origin = Vec::new();
        for (i, s) in old.into_iter().enumerate() {
            if !drop.contains(&i) {
                kept.push(s);
                origin.push(Some(i));
            }
        }
        let _ = session_entity.update(cx, |ent, cx| {
            ent.update_session(cx, |session| {
                set_document_styles(session, &kept, &origin, None, None)
            })
        });
        self.doc_selected.clear();
        self.end_edit(cx);
        cx.notify();
    }

    pub fn delete_unused_with_toast(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session_entity) = self.active_session(cx) else {
            return false;
        };
        let Ok(res) =
            session_entity.update(cx, |ent, cx| ent.update_session(cx, clean_document_styles))
        else {
            return false;
        };
        if res.deleted.is_empty() {
            return false;
        }
        let names: Vec<String> = res
            .deleted
            .iter()
            .map(|n| String::from_utf8_lossy(n).into_owned())
            .collect();
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(names.len() as i64));
        let title = self
            .i18n
            .read(cx)
            .format("styles-deleted-unused-styles", &args);
        let undo_hint = self
            .i18n
            .read(cx)
            .get("styles-undo-puts-them-back")
            .into_owned();
        let text = format!("{}\n{undo_hint}", names.join(", "));
        let mut details = String::from("Styles deleted:\n");
        for name in &names {
            details.push_str(name);
            details.push('\n');
        }
        self.push_toast(title, text, details);
        self.sync_after_document_change(cx);
        cx.notify();
        true
    }

    pub fn on_active_document_switched(
        &mut self,
        from_doc: Option<DocumentId>,
        target_doc: Option<DocumentId>,
        closed_previous: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(target_doc) = target_doc else {
            return;
        };
        let target_catalog = self
            .session_for_doc(Some(target_doc), cx)
            .and_then(|s| {
                s.read(cx)
                    .document()
                    .script_info(b"Last Style Storage")
                    .map(|b| String::from_utf8_lossy(b).into_owned())
            })
            .filter(|c| !c.is_empty() && c != &self.catalog_name());

        if closed_previous && self.is_dirty() && !self.editor.in_store {
            let name = self
                .editor
                .original
                .as_ref()
                .map(|o| String::from_utf8_lossy(&o.name).into_owned())
                .unwrap_or_default();
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(name));
            let title = self
                .i18n
                .read(cx)
                .format("styles-changes-to-not-applied", &args);
            let text = self
                .i18n
                .read(cx)
                .get("styles-its-file-was-closed")
                .into_owned();
            self.push_toast(title, text, String::new());
            self.inplace.prompt = None;
            self.load_selection(false, vec![0], Some(target_doc), cx);
            return;
        }

        if self.is_dirty() {
            if self.editor.in_store {
                if let Some(new_cat) = target_catalog {
                    let text = self.dirty_prompt_text(cx);
                    let mut args = FluentArgs::new();
                    args.set("arg1", FluentValue::from(new_cat.as_str()));
                    let detail = self
                        .i18n
                        .read(cx)
                        .format("styles-the-file-shown-now-uses", &args);
                    self.inplace.prompt = Some(StylePrompt {
                        text,
                        detail,
                        default_button: "apply".to_owned(),
                        kind: StylePromptKind::TabSwitch {
                            from_doc: from_doc.unwrap_or(target_doc),
                            target_doc,
                            new_catalog: Some(new_cat),
                        },
                    });
                    cx.notify();
                }
                return;
            }
            if from_doc != Some(target_doc) {
                let text = self.dirty_prompt_text(cx);
                let detail = self
                    .i18n
                    .read(cx)
                    .get("styles-you-edited-it-in-the")
                    .into_owned();
                self.inplace.prompt = Some(StylePrompt {
                    text,
                    detail,
                    default_button: "apply".to_owned(),
                    kind: StylePromptKind::TabSwitch {
                        from_doc: from_doc.unwrap_or(target_doc),
                        target_doc,
                        new_catalog: target_catalog,
                    },
                });
                cx.notify();
                return;
            }
        }

        if let Some(new_cat) = target_catalog {
            let _ = self.choose_catalog_in(&new_cat, "mine", true, cx);
        }
        self.load_selection(false, vec![0], Some(target_doc), cx);
    }

    pub fn on_external_catalog_setting_changed(
        &mut self,
        new_catalog: &str,
        cx: &mut Context<Self>,
    ) {
        let old_catalog = self.catalog_name();
        if old_catalog == new_catalog {
            return;
        }
        if self.is_dirty() && self.editor.in_store {
            let _ = self.choose_catalog_in(new_catalog, "mine", false, cx);
            let text = self.dirty_prompt_text(cx);
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(new_catalog));
            args.set("arg2", FluentValue::from(old_catalog.as_str()));
            let detail = self
                .i18n
                .read(cx)
                .format("styles-the-catalogue-is-shown-now", &args);
            self.inplace.prompt = Some(StylePrompt {
                text,
                detail,
                default_button: "apply".to_owned(),
                kind: StylePromptKind::ExternalCatalogChange {
                    old_catalog,
                    new_catalog: new_catalog.to_owned(),
                },
            });
            cx.notify();
            return;
        }
        let _ = self.choose_catalog_in(new_catalog, "mine", false, cx);
    }

    pub fn sync_after_document_change(&mut self, cx: &mut Context<Self>) {
        if self.inplace.prompt.is_some() || !self.editor.active || self.editor.in_store {
            return;
        }
        if self.inplace.pending_new {
            return;
        }
        let Some(session_entity) = self.session_for_doc(self.inplace.editing_doc, cx) else {
            return;
        };
        let current = document_styles(session_entity.read(cx).session()).unwrap_or_default();
        let Some(new_rows) = match_originals_to_current(
            &self.inplace.originals,
            &self.inplace.tracked_rows,
            &current,
        ) else {
            if self.is_dirty() {
                let name = self
                    .editor
                    .original
                    .as_ref()
                    .map(|o| String::from_utf8_lossy(&o.name).into_owned())
                    .unwrap_or_default();
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from(name));
                let title = self
                    .i18n
                    .read(cx)
                    .format("styles-changes-to-not-applied", &args);
                let text = self
                    .i18n
                    .read(cx)
                    .get("styles-the-style-is-gone")
                    .into_owned();
                self.push_toast(title, text, String::new());
            }
            self.doc_selected.clear();
            self.end_edit(cx);
            return;
        };

        let new_originals: Vec<StyleValues> =
            new_rows.iter().map(|&r| current[r].clone()).collect();
        let edited_snapshot = self.inplace.edited_fields.clone();
        let draft_before = self.editor.draft.clone();

        self.doc_selected = new_rows.clone();
        self.inplace.tracked_rows = new_rows.clone();
        self.editor.row = if new_rows.len() == 1 {
            Some(new_rows[0])
        } else {
            None
        };
        self.editor.original = new_originals.first().cloned();
        self.editor.draft = new_originals.first().cloned().unwrap_or_default();
        self.inplace.originals = new_originals.clone();
        let mut new_mixed = compute_mixed_fields(&new_originals);

        let mut still_edited = BTreeSet::new();
        for field in &edited_snapshot {
            copy_field(&mut self.editor.draft, &draft_before, field);
            if self.is_multi() {
                new_mixed.remove(field);
                self.inplace.resolved.insert(field.clone());
                still_edited.insert(field.clone());
            } else if let Some(orig) = self.editor.original.as_ref()
                && styles_differ_on(orig, &self.editor.draft, field)
            {
                still_edited.insert(field.clone());
            }
        }
        self.inplace.mixed = new_mixed;
        self.inplace.edited_fields = still_edited;
        cx.notify();
    }

    pub fn preview_key(&self) -> u64 {
        self.inplace.preview_key
    }

    pub fn preview_chip(&self) -> &str {
        &self.inplace.preview_chip
    }

    pub fn preview_scale(&self) -> f32 {
        if self.inplace.preview_scale > 0.0 {
            self.inplace.preview_scale
        } else {
            1.0
        }
    }

    pub fn last_preview(&self) -> Option<&RenderedStylePreview> {
        self.inplace.last_preview.as_ref()
    }

    pub fn render_style_preview(
        &mut self,
        renderer: &mut dyn SubtitleRenderer,
        frame: Option<&PreviewFrame>,
        media: Option<&Entity<MediaSessionEntity>>,
        target: PreviewTarget,
        sample_text: &str,
        cx: &mut Context<Self>,
    ) -> Option<PreviewChipLayout> {
        let s = if target.scale.is_finite() && target.scale > 0.0 {
            target.scale
        } else {
            1.0
        };
        let target = PreviewTarget { scale: s, ..target };
        self.inplace.preview_scale = s;
        self.inplace.preview_key += 1;

        let Some(frame) = frame else {
            self.inplace.preview_chip.clear();
            self.inplace.last_preview = None;
            cx.notify();
            return None;
        };

        let mut script_info_owned: Vec<(String, String)> = Vec::new();
        let mut active_line_number = 1usize;
        if let Some(session_entity) = self.active_session(cx) {
            let sess = session_entity.read(cx);
            let doc = sess.document();
            for key in ["PlayResX", "PlayResY", "LayoutResX", "LayoutResY"] {
                if let Some(val) = doc.script_info(key.as_bytes()) {
                    script_info_owned
                        .push((key.to_owned(), String::from_utf8_lossy(val).into_owned()));
                }
            }
            if let Some(active_id) = sess.selection().active
                && let Some(pos) = doc.lines().position(|l| l.id == active_id)
            {
                active_line_number = pos + 1;
            }
        }
        let info_refs: Vec<(&str, &str)> = script_info_owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();

        let rendered = render_style_on_frame(
            renderer,
            &self.editor.draft,
            frame,
            &info_refs,
            target,
            sample_text,
        );
        let text_box = rendered.text_box;
        self.inplace.last_preview = Some(rendered);

        if let Some(media_entity) = media
            && let Some(frame_idx) = media_entity.read(cx).current_frame()
            && let Some(start_ms) = media_entity.read(cx).timeline().ms_at_frame(frame_idx)
        {
            self.inplace.preview_chip = format_preview_chip(active_line_number, start_ms);
        } else {
            self.inplace.preview_chip.clear();
        }
        cx.notify();

        if self.inplace.preview_chip.is_empty() {
            None
        } else {
            Some(place_preview_chip(
                target.width as f32,
                target.height as f32,
                96.0,
                22.0,
                text_box,
            ))
        }
    }
}
