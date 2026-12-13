use gpui::{
    App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px,
};
use hikari_document::LineId;
use hikari_editor_core::{
    EditorText, FontValues, NonAssFormat, apply_steps, font_in_effect, font_steps, project,
    to_utf8, to_utf16,
};
use hikari_fonts::PickerResolution;
use hikari_override_tags::{TokenKind, tokenize};
use hikari_shell::{
    DocumentSessionEntity, EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, WorkspaceEntity, active_theme, colour_to_rgba, panel_padding_px,
};
use hikari_subtitle::SubtitleFormat;

use crate::catalogs::{FontCatalogsEntity, FontCatalogsEvent};
use crate::style_font_values;

/// Source of the text displayed and resolved in the Font Picker preview.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontPickerSampleSource {
    SelectedText,
    LineText,
    #[default]
    Sample,
}

/// Events emitted by [`FontPickerState`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontPickerEvent {
    Opened,
    Accepted,
    Cancelled,
    Changed,
}

/// Controller state for the Font Picker dialog.
pub struct FontPickerState {
    visible: bool,
    catalogs: Entity<FontCatalogsEntity>,
    workspace: Option<Entity<WorkspaceEntity>>,
    i18n: Option<Entity<I18nEntity>>,
    target_session: Option<Entity<DocumentSessionEntity>>,
    target_line: Option<LineId>,
    original_line_text: Vec<u8>,
    had_draft_before: bool,
    original_draft_text: Option<Vec<u8>>,
    original_editor_text: EditorText,
    is_ass: bool,
    format: NonAssFormat,
    style_values: FontValues,
    initial_values: FontValues,
    current_values: FontValues,
    caret_position: isize,
    sample_source: FontPickerSampleSource,
    sample_text: String,
    search: String,
    character_filter: String,
    catalog_choice: usize,
    resolve_request: u64,
    resolution: Option<PickerResolution>,
    _sub: Subscription,
}

impl EventEmitter<FontPickerEvent> for FontPickerState {}

impl FontPickerState {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        workspace: Option<Entity<WorkspaceEntity>>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(
            &catalogs,
            |this, catalogs, event: &FontCatalogsEvent, cx| match event {
                FontCatalogsEvent::FontsChanged(_) => {
                    if this.visible {
                        this.resolution = None;
                        this.request_resolution(&catalogs, cx);
                    }
                    cx.notify();
                }
                FontCatalogsEvent::ResolutionReady {
                    request_id,
                    resolution,
                } => {
                    if *request_id == this.resolve_request {
                        this.resolution = Some(resolution.clone());
                        cx.emit(FontPickerEvent::Changed);
                        cx.notify();
                    }
                }
                FontCatalogsEvent::CatalogsChanged
                | FontCatalogsEvent::FacesUpdated
                | FontCatalogsEvent::PreviewChanged { .. } => {
                    if this.visible {
                        let max_choice = catalogs.read(cx).catalog_names().len() + 1;
                        if this.catalog_choice > max_choice {
                            this.catalog_choice = 0;
                        }
                    }
                    cx.notify();
                }
                _ => {}
            },
        );

        Self {
            visible: false,
            catalogs,
            workspace,
            i18n,
            target_session: None,
            target_line: None,
            original_line_text: Vec::new(),
            had_draft_before: false,
            original_draft_text: None,
            original_editor_text: EditorText::default(),
            is_ass: true,
            format: NonAssFormat::Srt,
            style_values: hikari_editor_core::default_font_values(),
            initial_values: hikari_editor_core::default_font_values(),
            current_values: hikari_editor_core::default_font_values(),
            caret_position: 0,
            sample_source: FontPickerSampleSource::Sample,
            sample_text: String::new(),
            search: String::new(),
            character_filter: String::new(),
            catalog_choice: 0,
            resolve_request: 0,
            resolution: None,
            _sub: sub,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn title(&self, cx: &App) -> String {
        self.tr("fonts-choose-font", cx)
    }

    pub fn family(&self) -> String {
        to_utf8(&self.current_values.name)
    }

    pub fn size_text(&self) -> String {
        to_utf8(&self.current_values.size)
    }

    pub fn bold(&self) -> bool {
        self.current_values.bold
    }

    pub fn italic(&self) -> bool {
        self.current_values.italic
    }

    pub fn underline(&self) -> bool {
        self.current_values.underline
    }

    pub fn strike_out(&self) -> bool {
        self.current_values.strike_out
    }

    pub fn sample_source(&self) -> FontPickerSampleSource {
        self.sample_source
    }

    pub fn sample_source_label(&self, cx: &App) -> String {
        match self.sample_source {
            FontPickerSampleSource::SelectedText => self.tr("fonts-selected-text", cx),
            FontPickerSampleSource::LineText => self.tr("fonts-line-text", cx),
            FontPickerSampleSource::Sample => self.tr("fonts-style-editor-sample", cx),
        }
    }

    pub fn sample_text(&self) -> &str {
        &self.sample_text
    }

    pub fn resolved_for(&self, cx: &App) -> String {
        if !self.sample_text.is_empty() {
            self.sample_text.clone()
        } else {
            self.catalogs.read(cx).resolved_preview_text()
        }
    }

    pub fn resolve_request(&self) -> u64 {
        self.resolve_request
    }

    pub fn resolution(&self) -> Option<&PickerResolution> {
        self.resolution.as_ref()
    }

    pub fn search(&self) -> &str {
        &self.search
    }

    pub fn character_filter(&self) -> &str {
        &self.character_filter
    }

    pub fn catalog_choice(&self) -> usize {
        self.catalog_choice
    }

    pub fn choices(&self, cx: &App) -> Vec<String> {
        self.catalogs.read(cx).catalog_choices(cx)
    }

    pub fn total_fonts(&self, cx: &App) -> usize {
        self.catalogs.read(cx).all_fonts().len()
    }

    /// Returns all families in the active catalog & character filter before substring search.
    pub fn listed_families(&self, cx: &App) -> Vec<String> {
        let cats = self.catalogs.read(cx);
        let installed = cats.families_matching_characters(&self.character_filter);
        cats.catalog_view(
            self.catalog_choice,
            &self.character_filter,
            Some(&installed),
        )
    }

    /// Returns families after catalog, character-coverage, and case-insensitive substring filtering.
    pub fn shown_families(&self, cx: &App) -> Vec<String> {
        let listed = self.listed_families(cx);
        let needle = self.search.trim().to_lowercase();
        if needle.is_empty() {
            return listed;
        }
        listed
            .into_iter()
            .filter(|name| name.to_lowercase().contains(&needle))
            .collect()
    }

    /// Opens the picker on the active workspace session's active line.
    ///
    /// When `selection_in_display` is `true`, `sel_start`/`sel_end` are UTF-16 offsets into the
    /// tag-hidden projected display text; otherwise they are UTF-16 offsets into raw line text.
    pub fn open_for_active(
        &mut self,
        sel_start_utf16: usize,
        sel_end_utf16: usize,
        selection_in_display: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session_entity) = self
            .workspace
            .as_ref()
            .and_then(|ws| ws.read(cx).active_session_entity())
        else {
            return false;
        };
        self.open_for_session(
            session_entity,
            sel_start_utf16,
            sel_end_utf16,
            selection_in_display,
            cx,
        )
    }

    pub fn open_for_session(
        &mut self,
        session_entity: Entity<DocumentSessionEntity>,
        sel_start_utf16: usize,
        sel_end_utf16: usize,
        selection_in_display: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let (line_id, raw_bytes, style_values, is_ass, format, had_draft, orig_draft) = {
            let sess = session_entity.read(cx);
            let doc = sess.document();
            let Some(line_id) = sess
                .selection()
                .active
                .or_else(|| doc.lines().next().map(|l| l.as_arc().id))
            else {
                return false;
            };
            let Some(line) = doc.line(line_id) else {
                return false;
            };
            let had_draft = sess.draft_line() == Some(line_id);
            let orig_draft = sess.draft_text().map(|b| b.to_vec());
            let raw_bytes = if had_draft {
                orig_draft.clone().unwrap_or_else(|| line.text.clone())
            } else {
                line.text.clone()
            };
            let style_name = String::from_utf8_lossy(&line.style).into_owned();
            let style_values = style_font_values(doc, &style_name);
            let is_ass = doc.parts().format == SubtitleFormat::Ass;
            let format = match doc.parts().format {
                SubtitleFormat::MicroDvd => NonAssFormat::MicroDvd,
                SubtitleFormat::Mpl2 => NonAssFormat::Mpl2,
                SubtitleFormat::TmPlayer => NonAssFormat::TmPlayer,
                _ => NonAssFormat::Srt,
            };
            (
                line_id,
                raw_bytes,
                style_values,
                is_ass,
                format,
                had_draft,
                orig_draft,
            )
        };

        let raw_str = String::from_utf8_lossy(&raw_bytes).into_owned();
        let raw_utf16 = to_utf16(&raw_str);
        let (raw_start, raw_end) = if selection_in_display {
            let proj = project(&raw_str);
            let s = hikari_editor_core::raw_offset(&proj, sel_start_utf16, true);
            let e = hikari_editor_core::raw_offset(&proj, sel_end_utf16, false);
            (s.min(raw_utf16.len()), e.min(raw_utf16.len()))
        } else {
            (
                sel_start_utf16.min(raw_utf16.len()),
                sel_end_utf16.min(raw_utf16.len()),
            )
        };
        let (sel_a, sel_b) = if raw_start <= raw_end {
            (raw_start, raw_end)
        } else {
            (raw_end, raw_start)
        };

        let editor_text = EditorText {
            text: raw_utf16.clone(),
            selection_start: sel_a as isize,
            selection_end: sel_b as isize,
        };
        let (initial, caret_pos) = font_in_effect(&editor_text, style_values.clone());

        let (sample_source, sample_text) = extract_sample_text(&raw_str, sel_a, sel_b);

        self.target_session = Some(session_entity);
        self.target_line = Some(line_id);
        self.original_line_text = raw_bytes;
        self.had_draft_before = had_draft;
        self.original_draft_text = orig_draft;
        self.original_editor_text = editor_text;
        self.is_ass = is_ass;
        self.format = format;
        self.style_values = style_values;
        self.initial_values = initial.clone();
        self.current_values = initial;
        self.caret_position = caret_pos;
        self.sample_source = sample_source;
        self.sample_text = sample_text;
        self.visible = true;
        self.resolution = None;

        let catalogs = self.catalogs.clone();
        self.request_resolution(&catalogs, cx);
        cx.emit(FontPickerEvent::Opened);
        cx.notify();
        true
    }

    pub fn set_search(&mut self, term: impl Into<String>, cx: &mut Context<Self>) {
        self.search = term.into();
        cx.emit(FontPickerEvent::Changed);
        cx.notify();
    }

    pub fn set_character_filter(&mut self, filter: impl Into<String>, cx: &mut Context<Self>) {
        self.character_filter = filter.into();
        cx.emit(FontPickerEvent::Changed);
        cx.notify();
    }

    pub fn choose_catalog(&mut self, choice: usize, cx: &mut Context<Self>) {
        let max_choice = self.catalogs.read(cx).catalog_names().len() + 1;
        self.catalog_choice = choice.min(max_choice);
        cx.emit(FontPickerEvent::Changed);
        cx.notify();
    }

    pub fn set_family(&mut self, family: impl Into<String>, cx: &mut Context<Self>) {
        self.current_values.name = to_utf16(&family.into());
        self.apply_live_draft(cx);
        let catalogs = self.catalogs.clone();
        self.request_resolution(&catalogs, cx);
    }

    pub fn set_size(&mut self, size: impl Into<String>, cx: &mut Context<Self>) {
        self.current_values.size = to_utf16(&size.into());
        self.apply_live_draft(cx);
    }

    pub fn set_bold(&mut self, bold: bool, cx: &mut Context<Self>) {
        self.current_values.bold = bold;
        self.apply_live_draft(cx);
        let catalogs = self.catalogs.clone();
        self.request_resolution(&catalogs, cx);
    }

    pub fn set_italic(&mut self, italic: bool, cx: &mut Context<Self>) {
        self.current_values.italic = italic;
        self.apply_live_draft(cx);
        let catalogs = self.catalogs.clone();
        self.request_resolution(&catalogs, cx);
    }

    pub fn set_underline(&mut self, underline: bool, cx: &mut Context<Self>) {
        self.current_values.underline = underline;
        self.apply_live_draft(cx);
    }

    pub fn set_strike_out(&mut self, strike_out: bool, cx: &mut Context<Self>) {
        self.current_values.strike_out = strike_out;
        self.apply_live_draft(cx);
    }

    pub fn add_current_family_to_catalog(&mut self, catalog: &str, cx: &mut Context<Self>) -> bool {
        let family = self.family();
        if family.trim().is_empty() {
            return false;
        }
        self.catalogs.update(cx, |cats, cx| {
            cats.add_font_to_catalog(catalog, &family, cx)
        })
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        self.visible = false;
        self.target_session = None;
        self.target_line = None;
        cx.emit(FontPickerEvent::Accepted);
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        if let Some(session_entity) = self.target_session.take() {
            if self.had_draft_before {
                if let (Some(line_id), Some(orig)) =
                    (self.target_line, self.original_draft_text.clone())
                {
                    session_entity.update(cx, |s, cx| {
                        s.edit_draft_text(line_id, orig, cx);
                    });
                }
            } else {
                session_entity.update(cx, |s, cx| {
                    s.discard_draft(cx);
                });
            }
        }
        self.target_line = None;
        self.visible = false;
        cx.emit(FontPickerEvent::Cancelled);
        cx.notify();
    }

    fn apply_live_draft(&mut self, cx: &mut Context<Self>) {
        let Some(ref session_entity) = self.target_session else {
            return;
        };
        let Some(line_id) = self.target_line else {
            return;
        };
        let steps = font_steps(
            &self.initial_values,
            &self.current_values,
            &self.style_values,
            self.is_ass,
        );
        let result = apply_steps(
            self.original_editor_text.clone(),
            &steps,
            self.format,
            self.caret_position,
        );
        let updated = to_utf8(&result.state.text).into_bytes();
        session_entity.update(cx, |session, cx| {
            session.edit_draft_text(line_id, updated, cx);
        });
        cx.emit(FontPickerEvent::Changed);
        cx.notify();
    }

    fn request_resolution(
        &mut self,
        catalogs: &Entity<FontCatalogsEntity>,
        cx: &mut Context<Self>,
    ) {
        let family = self.family();
        let bold = self.current_values.bold;
        let italic = self.current_values.italic;
        let text = self.resolved_for(cx);
        let id = catalogs.update(cx, |cats, _| {
            cats.resolve_family(family, bold, italic, text)
        });
        self.resolve_request = id;
    }

    fn tr(&self, id: &str, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).get(id).into_owned()
        } else {
            hikari_i18n::I18n::bundled().get(id).into_owned()
        }
    }
}

/// Extracts visible non-drawing preview text for the Font Picker.
fn extract_sample_text(
    raw: &str,
    sel_start_utf16: usize,
    sel_end_utf16: usize,
) -> (FontPickerSampleSource, String) {
    if sel_end_utf16 > sel_start_utf16 {
        let slice = slice_utf16(raw, sel_start_utf16, sel_end_utf16);
        let visible = visible_non_drawing_text(&slice);
        if !visible.trim().is_empty() {
            return (FontPickerSampleSource::SelectedText, visible);
        }
    }
    let line_visible = visible_non_drawing_text(raw);
    if !line_visible.trim().is_empty() {
        return (FontPickerSampleSource::LineText, line_visible);
    }
    (FontPickerSampleSource::Sample, String::new())
}

fn slice_utf16(text: &str, start_u16: usize, end_u16: usize) -> String {
    let u16s = to_utf16(text);
    let a = start_u16.min(u16s.len());
    let b = end_u16.min(u16s.len()).max(a);
    to_utf8(&u16s[a..b])
}

fn visible_non_drawing_text(raw: &str) -> String {
    let mut out = String::new();
    let mut drawing = false;
    for token in tokenize(raw) {
        match token.kind {
            TokenKind::Tag {
                name: hikari_override_tags::TagName::P,
                value_span,
                ..
            } => {
                let val = value_span.as_str(raw).trim();
                drawing = val.parse::<i32>().map(|n| n > 0).unwrap_or(false);
            }
            TokenKind::PlainText if !drawing => {
                out.push_str(token.span.as_str(raw));
            }
            _ => {}
        }
    }
    out
}

/// GPUI view rendering [`FontPickerState`].
pub struct FontPickerView {
    state: Entity<FontPickerState>,
    _i18n_sub: Option<Subscription>,
}

impl FontPickerView {
    pub fn new(state: Entity<FontPickerState>) -> Self {
        Self {
            state,
            _i18n_sub: None,
        }
    }

    pub fn state(&self) -> &Entity<FontPickerState> {
        &self.state
    }
}

impl Render for FontPickerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self._i18n_sub.is_none()
            && let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone())
        {
            self._i18n_sub = Some(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let (visible, title, family, size_text, sample, source_label, shown, empty_msg) = {
            let st = self.state.read(cx);
            let title = st.title(cx);
            let source_label = st.sample_source_label(cx);
            let shown = st.shown_families(cx);
            let empty_msg = st
                .i18n
                .as_ref()
                .map(|e| e.read(cx).get("fonts-no-fonts-match").into_owned())
                .unwrap_or_default();
            (
                st.is_visible(),
                title,
                st.family(),
                st.size_text(),
                st.resolved_for(cx),
                source_label,
                shown,
                empty_msg,
            )
        };
        if !visible {
            return div().id("font-picker-hidden");
        }
        let mut list = div()
            .id("font-picker-list")
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .text_align_for(dir)
            .gap(px(2.0));
        if shown.is_empty() {
            list = list.child(EmptyStateView::new(empty_msg).with_icon("font-catalogs"));
        } else {
            for (idx, name) in shown.into_iter().take(64).enumerate() {
                let state_click = self.state.clone();
                let chosen = name.clone();
                list = list.child(
                    div()
                        .id(("font-picker-row", idx))
                        .px(px(6.0))
                        .py(px(2.0))
                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                            state_click.update(cx, |s, cx| s.set_family(chosen.clone(), cx));
                        })
                        .child(SharedString::from(name)),
                );
            }
        }
        div()
            .id("font-picker-dialog")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(theme.roles.panel()))
            .text_color(colour_to_rgba(theme.roles.text()))
            .child(
                div()
                    .id("font-picker-title")
                    .child(SharedString::from(title)),
            )
            .child(
                div()
                    .id("font-picker-meta")
                    .flex()
                    .gap(px(8.0))
                    .child(SharedString::from(family))
                    .child(SharedString::from(size_text))
                    .child(SharedString::from(source_label)),
            )
            .child(
                div()
                    .id("font-picker-sample")
                    .child(SharedString::from(sample)),
            )
            .child(list)
    }
}
