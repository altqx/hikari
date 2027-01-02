use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FocusHandle, Focusable,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    ScrollStrategy, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, UniformListScrollHandle, Window, accesskit, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::LineId;
use hikari_editor_core::{
    EditorText, FontValues, NonAssFormat, apply_steps, font_in_effect, font_steps, project,
    to_utf8, to_utf16,
};
use hikari_fonts::PickerResolution;
use hikari_i18n::FluentArgs;
use hikari_override_tags::{TokenKind, tokenize};
use hikari_shell::{
    AppDialog, DialogContent, DialogWindowSpec, DocumentSessionChanged, DocumentSessionEntity,
    EditboxSelection, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, WorkspaceEntity,
    controls::{
        Button, ControlColours, FieldLook, FooterRole, ToolButton, field_frame, footer_buttons,
        icon_element, rgba,
    },
    dialog_body, dialog_window_handle, editbox_selection, show_dialog_window, with_text_menu,
};
use hikari_subtitle::{StyleValues, SubtitleFormat};

use crate::catalogs::{FontCatalogsEntity, FontCatalogsEvent, moved_choice};
use crate::style_font_values;
use crate::widgets::{
    SMALL_TEXT_PX, add_to_catalogue_menu, body_input, chip, font_preview_style, font_sample,
    font_sample_preview, menu_icon_row, menu_row, menu_separator, popup_below, popup_frame,
    radio_mark, resolution_note, small_label, tr_arg,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FontPickerSampleSource {
    SelectedText,
    LineText,
    #[default]
    Sample,
}

pub struct FontPickerState {
    visible: bool,
    catalogs: Entity<FontCatalogsEntity>,
    workspace: Option<Entity<WorkspaceEntity>>,
    i18n: Option<Entity<I18nEntity>>,
    target_session: Option<Entity<DocumentSessionEntity>>,
    target_line: Option<LineId>,
    text_last_seen: Vec<u8>,
    has_drafted: bool,
    is_following: bool,
    target_change: u64,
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
    chosen_catalog: String,
    resolve_request: u64,
    resolution: Option<PickerResolution>,
    session_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl FontPickerState {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        workspace: Option<Entity<WorkspaceEntity>>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = vec![cx.subscribe(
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
                        cx.notify();
                    }
                }
                FontCatalogsEvent::CatalogsChanged
                | FontCatalogsEvent::FacesUpdated
                | FontCatalogsEvent::PreviewChanged => {
                    let names = catalogs.read(cx).catalog_names();
                    let choice = moved_choice(this.catalog_choice, &this.chosen_catalog, &names);
                    this.choose_catalog_of(&names, choice);
                    cx.notify();
                }
                _ => {}
            },
        )];
        if let Some(workspace) = &workspace {
            subs.push(cx.observe(workspace, |this, _, cx| this.follow_active_line(cx)));
        }

        Self {
            visible: false,
            catalogs,
            workspace,
            i18n,
            target_session: None,
            target_line: None,
            text_last_seen: Vec::new(),
            has_drafted: false,
            is_following: false,
            target_change: 0,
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
            chosen_catalog: String::new(),
            resolve_request: 0,
            resolution: None,
            session_sub: None,
            _subs: subs,
        }
    }

    pub fn catalogs(&self) -> &Entity<FontCatalogsEntity> {
        &self.catalogs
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

    pub fn sample_source_label(&self, cx: &App) -> String {
        match self.sample_source {
            FontPickerSampleSource::SelectedText => self.tr("fonts-selected-text", cx),
            FontPickerSampleSource::LineText => self.tr("fonts-line-text", cx),
            FontPickerSampleSource::Sample => self.tr("fonts-sample-text", cx),
        }
    }

    pub fn resolved_for(&self, cx: &App) -> String {
        if !self.sample_text.is_empty() {
            self.sample_text.clone()
        } else {
            self.catalogs.read(cx).resolved_preview_text()
        }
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

    pub fn listed_families(&self, cx: &App) -> Vec<String> {
        let cats = self.catalogs.read(cx);
        let installed = cats.families_matching_characters(&self.character_filter);
        cats.catalog_view(self.catalog_choice, &installed)
    }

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
        let Some(session_entity) = self.active_session(cx) else {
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
        self.catalogs.update(cx, |c, cx| c.scan_fonts_once(cx));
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

        self.session_sub = Some(cx.subscribe(
            &session_entity,
            |this, _, _: &DocumentSessionChanged, cx| this.follow_active_line(cx),
        ));
        self.target_session = Some(session_entity);
        self.target_line = Some(line_id);
        self.target_change += 1;
        self.text_last_seen = raw_bytes;
        self.has_drafted = false;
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
        cx.notify();
        true
    }

    pub fn set_search(&mut self, term: impl Into<String>, cx: &mut Context<Self>) {
        self.search = term.into();
        cx.notify();
    }

    pub fn set_character_filter(&mut self, filter: impl Into<String>, cx: &mut Context<Self>) {
        self.character_filter = filter.into();
        cx.notify();
    }

    pub fn choose_catalog(&mut self, choice: usize, cx: &mut Context<Self>) {
        let names = self.catalogs.read(cx).catalog_names();
        self.choose_catalog_of(&names, choice);
        cx.notify();
    }

    fn choose_catalog_of(&mut self, names: &[String], choice: usize) {
        self.catalog_choice = choice.min(names.len() + 1);
        self.chosen_catalog = self
            .catalog_choice
            .checked_sub(2)
            .map(|at| names[at].clone())
            .unwrap_or_default();
    }

    pub fn set_family(&mut self, family: impl Into<String>, cx: &mut Context<Self>) {
        self.current_values.name = to_utf16(&family.into());
        self.apply_live_draft(cx);
        let catalogs = self.catalogs.clone();
        self.request_resolution(&catalogs, cx);
    }

    pub fn set_size(&mut self, size: impl Into<String>, cx: &mut Context<Self>) {
        let size = to_utf16(&size.into());
        if size == self.current_values.size {
            return;
        }
        self.current_values.size = size;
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

    pub fn accept(&mut self, cx: &mut Context<Self>) {
        self.let_go(cx);
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.target_session = None;
        self.target_line = None;
        self.session_sub = None;
        cx.notify();
    }

    pub fn target_change(&self) -> u64 {
        self.target_change
    }

    fn line_is_as_left(&self, session: &DocumentSessionEntity) -> bool {
        let Some(line) = self.target_line else {
            return false;
        };
        let draft = session
            .draft_text()
            .filter(|_| session.draft_line() == Some(line));
        let text = draft.or_else(|| Some(session.document().line(line)?.text.as_slice()));
        text == Some(self.text_last_seen.as_slice())
    }

    fn follow_active_line(&mut self, cx: &mut Context<Self>) {
        if !self.visible || self.is_following {
            return;
        }
        let active = self.active_session(cx);
        let is_here = active.as_ref() == self.target_session.as_ref()
            && active.as_ref().is_some_and(|session| {
                let session = session.read(cx);
                session.selection().active == self.target_line && self.line_is_as_left(session)
            });
        if is_here {
            return;
        }
        self.is_following = true;
        let this = cx.weak_entity();
        cx.defer(move |cx| {
            let selection = editbox_selection(cx).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.is_following = false;
                let has_line = this.visible
                    && this.open_for_active(
                        selection.start_utf16,
                        selection.end_utf16,
                        selection.tags_hidden,
                        cx,
                    );
                if !has_line {
                    this.let_go(cx);
                    close_font_picker(cx);
                }
            });
        });
    }

    fn active_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        self.workspace.as_ref()?.read(cx).active_session_entity()
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        if !self.visible {
            return;
        }
        let session = self.target_session.take();
        let is_ours = |session: &Entity<DocumentSessionEntity>| {
            let session = session.read(cx);
            self.has_drafted
                && session.draft_line() == self.target_line
                && self.line_is_as_left(session)
        };
        if let Some(session_entity) = session.filter(is_ours) {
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
        self.let_go(cx);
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
        self.text_last_seen.clone_from(&updated);
        self.has_drafted = true;
        session_entity.update(cx, |session, cx| {
            session.edit_draft_text(line_id, updated, cx);
        });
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
        let id = catalogs.update(cx, |cats, cx| {
            cats.resolve_family(family, bold, italic, text, cx)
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

pub const FONT_PICKER_DIALOG_ID: &str = "fontPicker";

const LIST_ROW_HEIGHT: f32 = 28.0;
const NATURAL_WIDTH: f32 = 526.0;
const FAMILY_TEXT_PX: f32 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerPopup {
    Catalogue,
    Add,
    Characters,
}

pub struct FontPickerView {
    state: Entity<FontPickerState>,
    search: Entity<InputState>,
    size: Entity<InputState>,
    characters: Entity<InputState>,
    list_scroll: UniformListScrollHandle,
    popup: Option<PickerPopup>,
    shown_target: u64,
    _subs: Vec<Subscription>,
}

impl FontPickerView {
    pub fn new(
        state: Entity<FontPickerState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let tr = |id: &str, cx: &App| crate::collector_view::tr(cx, id);
        state.update(cx, |st, cx| st.set_search("", cx));
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr("fonts-search-fonts", cx)));
        let size_text = state.read(cx).size_text();
        let shown_target = state.read(cx).target_change();
        let size = cx.new(|cx| InputState::new(window, cx).default_value(size_text));
        let characters = cx.new(|cx| InputState::new(window, cx));
        let mut subs = vec![
            cx.observe_in(&state, window, |this, _, window, cx| {
                this.show_new_target(window, cx);
                cx.notify();
            }),
            cx.subscribe_in(&search, window, |this, input, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    this.state.update(cx, |st, cx| st.set_search(text, cx));
                    this.pick_typed(cx);
                }
            }),
            cx.subscribe(&size, |this, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().trim().to_owned();
                    if text
                        .parse::<f64>()
                        .is_ok_and(|v| (1.0..=10000.0).contains(&v))
                    {
                        this.state.update(cx, |st, cx| st.set_size(text, cx));
                    }
                }
            }),
            cx.subscribe_in(
                &characters,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.apply_characters(window, cx);
                    }
                },
            ),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(
                cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, window, cx| {
                    let text = crate::collector_view::tr(cx, "fonts-search-fonts");
                    this.search
                        .update(cx, |field, cx| field.set_placeholder(text, window, cx));
                    cx.notify();
                }),
            );
        }
        let catalogs = state.read(cx).catalogs().clone();
        subs.push(cx.observe(&catalogs, |_, _, cx| cx.notify()));
        subs.push(
            cx.subscribe(&catalogs, |this, _, event: &FontCatalogsEvent, cx| {
                if matches!(event, FontCatalogsEvent::FacesUpdated) {
                    this.show_family(cx);
                }
            }),
        );
        let view = Self {
            state,
            search,
            size,
            characters,
            list_scroll: UniformListScrollHandle::new(),
            popup: None,
            shown_target,
            _subs: subs,
        };
        view.show_family(cx);
        view
    }

    fn show_new_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let target = state.target_change();
        if self.shown_target == target {
            return;
        }
        self.shown_target = target;
        let size = state.size_text();
        if self.size.read(cx).value().as_ref() != size {
            self.size
                .update(cx, |field, cx| field.set_value(size, window, cx));
        }
        self.show_family(cx);
    }

    fn family_index(&self, shown: &[String], cx: &App) -> Option<usize> {
        let family = self.state.read(cx).family();
        same_name_index(shown, &family)
    }

    fn show_family(&self, cx: &App) {
        let shown = self.state.read(cx).shown_families(cx);
        if let Some(at) = self.family_index(&shown, cx) {
            self.list_scroll.scroll_to_item(at, ScrollStrategy::Nearest);
        }
    }

    fn pick(&mut self, family: String, cx: &mut Context<Self>) {
        if self.state.read(cx).family() == family {
            return;
        }
        self.state.update(cx, |st, cx| st.set_family(family, cx));
        self.show_family(cx);
    }

    fn pick_typed(&mut self, cx: &mut Context<Self>) {
        let st = self.state.read(cx);
        if st.search().trim().is_empty() {
            return;
        }
        if let Some(first) = st.shown_families(cx).into_iter().next() {
            self.pick(first, cx);
        }
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let shown = self.state.read(cx).shown_families(cx);
        if shown.is_empty() {
            return;
        }
        let at = match self.family_index(&shown, cx) {
            None => 0,
            Some(at) => at.saturating_add_signed(by).min(shown.len() - 1),
        };
        self.pick(shown[at].clone(), cx);
    }

    fn accept(&self, cx: &mut Context<Self>) {
        if let Some(handle) = dialog_window_handle(FONT_PICKER_DIALOG_ID, cx) {
            handle.accept(cx);
        }
    }

    fn reject(&self, cx: &mut Context<Self>) {
        if let Some(handle) = dialog_window_handle(FONT_PICKER_DIALOG_ID, cx) {
            handle.reject(cx);
        }
    }

    fn toggle_popup(&mut self, popup: PickerPopup, window: &mut Window, cx: &mut Context<Self>) {
        self.popup = (self.popup != Some(popup)).then_some(popup);
        if self.popup == Some(PickerPopup::Characters) {
            let text = self.state.read(cx).character_filter().to_owned();
            self.characters.update(cx, |s, cx| {
                s.set_value(text, window, cx);
                s.focus(window, cx);
            });
        }
        cx.notify();
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        if self.popup.take().is_some() {
            cx.notify();
        }
    }

    fn apply_characters(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let text = self.characters.read(cx).value().to_string();
        self.state
            .update(cx, |st, cx| st.set_character_filter(text, cx));
        self.close_popup(cx);
        self.show_family(cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let plain = !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform;
        match ks.key.as_str() {
            "up" if plain && self.popup.is_none() => {
                cx.stop_propagation();
                self.step(-1, cx);
            }
            "down" if plain && self.popup.is_none() => {
                cx.stop_propagation();
                self.step(1, cx);
            }
            "escape" => {
                cx.stop_propagation();
                if self.popup.is_some() {
                    self.close_popup(cx);
                } else {
                    self.reject(cx);
                }
            }
            "f" if ks.modifiers.control || ks.modifiers.platform => {
                cx.stop_propagation();
                self.search.update(cx, |s, cx| s.focus(window, cx));
            }
            _ => {}
        }
    }
}

fn same_name_index(list: &[String], name: &str) -> Option<usize> {
    list.iter()
        .position(|n| n == name)
        .or_else(|| list.iter().position(|n| n.eq_ignore_ascii_case(name)))
}

impl FontPickerView {
    fn catalogue_menu(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let st = self.state.read(cx);
        let choices = st.choices(cx);
        let chosen = st.catalog_choice();
        let catalogs = st.catalogs().read(cx);
        let installed = catalogs.all_fonts();
        let c = ControlColours::active(cx);
        let mut menu = popup_frame("font-picker-catalogue-menu", cx).min_w(px(206.0));
        for (index, name) in choices.iter().enumerate() {
            let count = if index < 2 {
                catalogs.catalog_view(index, &installed).len()
            } else {
                catalogs.fonts_in_catalog(name).len()
            };
            menu = menu.child(
                menu_row(("font-picker-catalogue-item", index), true, cx)
                    .child(radio_mark(chosen == index, cx))
                    .child(div().flex_1().pl(px(12.0)).child(name.clone()))
                    .child(
                        div()
                            .pl(px(16.0))
                            .italic()
                            .text_color(rgba(c.muted))
                            .child(count.to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.update(cx, |st, cx| st.choose_catalog(index, cx));
                        this.close_popup(cx);
                        this.show_family(cx);
                    })),
            );
        }
        menu.child(menu_separator(cx)).child(
            menu_row("font-picker-catalogue-manage", true, cx)
                .pl(px(32.0))
                .when_some(
                    icon_element("font-catalogs", 16.0, c.text, false, window, cx),
                    |el, i| el.child(i),
                )
                .child(crate::collector_view::tr(
                    cx,
                    "fonts-manage-font-catalogues",
                ))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.close_popup(cx);
                    let family = this.state.read(cx).family();
                    crate::catalog_window_view::open_font_catalogs(Some(family), cx);
                })),
        )
    }

    fn add_menu(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let st = self.state.read(cx);
        let family = st.family();
        let catalogs = st.catalogs().clone();
        add_to_catalogue_menu(
            [
                "font-picker-add-menu",
                "font-picker-no-catalogues",
                "font-picker-add-item",
            ],
            &catalogs,
            &family,
            Self::close_popup,
            cx,
        )
        .child(
            menu_icon_row(
                "font-picker-new-catalogue",
                "add",
                "fonts-new-catalogue-90b076cb",
                window,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_popup(cx);
                let family = this.state.read(cx).family();
                crate::catalog_window_view::start_new_font_catalog(family, cx);
            })),
        )
        .child(
            menu_icon_row(
                "font-picker-from-subtitles",
                "fonts-from-subtitles",
                "fonts-add-fonts-from-subtitles-4fbe3f2c",
                window,
                cx,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.close_popup(cx);
                let st = this.state.read(cx);
                let chosen = st.catalog_choice();
                let catalogue = if chosen > 1 {
                    st.choices(cx).get(chosen).cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                crate::from_subtitles_view::open_fonts_from_subtitles(catalogue, cx);
            })),
        )
    }

    fn characters_popover(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let focused = self.characters.read(cx).focus_handle(cx).is_focused(window);
        popup_frame("font-picker-characters", cx)
            .w(px(284.0))
            .p(px(12.0))
            .gap(px(8.0))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(crate::collector_view::tr(
                        cx,
                        "fonts-only-fonts-that-have-these",
                    )),
            )
            .child(
                with_text_menu(
                    field_frame(
                        FieldLook {
                            editing: focused,
                            ..FieldLook::default()
                        },
                        &c,
                    ),
                    &self.characters,
                    window,
                    cx,
                )
                .w(px(260.0))
                .child(body_input(&self.characters, cx)),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .justify_between()
                    .child(
                        Button::new(
                            "font-picker-characters-clear",
                            crate::collector_view::tr(cx, "fonts-clear"),
                        )
                        .icon("clear")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.state
                                .update(cx, |st, cx| st.set_character_filter("", cx));
                            this.close_popup(cx);
                        })),
                    )
                    .child(
                        Button::new(
                            "font-picker-characters-apply",
                            crate::collector_view::tr(cx, "fonts-apply"),
                        )
                        .primary()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_characters(window, cx);
                        })),
                    ),
            )
    }

    fn render_list(
        &self,
        shown: Vec<String>,
        unlisted: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let current = self.family_index(&shown, cx);
        let family = self.state.read(cx).family();
        let catalogs = self.state.read(cx).catalogs().clone();
        let count = shown.len();
        let shown = Rc::new(shown);
        let rows = {
            let shown = shown.clone();
            uniform_list(
                "font-picker-list",
                count,
                cx.processor(move |_this, range: std::ops::Range<usize>, _window, cx| {
                    let c = ControlColours::active(cx);
                    range
                        .map(|index| {
                            let name = shown[index].clone();
                            let on = current == Some(index);
                            let catalogs = catalogs.read(cx);
                            let mut notes = catalogs.catalogs_of(&name);
                            if catalogs.is_from_video(&name) {
                                notes.insert(
                                    0,
                                    crate::collector_view::tr(cx, "fonts-from-the-video"),
                                );
                            }
                            let note = notes.join(", ");
                            let picked = name.clone();
                            div()
                                .id(("font-picker-row", index))
                                .role(accesskit::Role::ListItem)
                                .aria_label(name.clone())
                                .w_full()
                                .h(px(LIST_ROW_HEIGHT))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(12.0))
                                .px(px(6.0))
                                .overflow_hidden()
                                .when(on, |el| el.bg(rgba(c.accent)))
                                .when(!on, |el| el.hover(move |s| s.bg(rgba(c.hover))))
                                .cursor_pointer()
                                .on_click(cx.listener(
                                    move |this: &mut FontPickerView, event: &ClickEvent, _, cx| {
                                        this.pick(picked.clone(), cx);
                                        if event.click_count() >= 2 {
                                            this.accept(cx);
                                        }
                                    },
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(FAMILY_TEXT_PX))
                                        .font_family(SharedString::from(name.clone()))
                                        .text_color(rgba(if on { c.on_accent } else { c.text }))
                                        .child(name),
                                )
                                .when(!note.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .max_w(px(120.0))
                                            .truncate()
                                            .text_size(px(SMALL_TEXT_PX))
                                            .text_color(rgba(if on {
                                                c.on_accent
                                            } else {
                                                c.muted
                                            }))
                                            .child(note),
                                    )
                                })
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.list_scroll)
            .flex_1()
        };
        let mut frame = div()
            .id("font-picker-list-frame")
            .role(accesskit::Role::List)
            .aria_label(crate::collector_view::tr(cx, "fonts-fonts-fd226a15"))
            .flex_1()
            .min_h(px(160.0))
            .flex()
            .flex_col()
            .p(px(1.0))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line));
        if count == 0 {
            frame = frame.child(
                div()
                    .p(px(10.0))
                    .text_color(rgba(c.muted))
                    .child(self.empty_text(&unlisted, cx)),
            );
        } else {
            frame = frame.child(rows);
        }
        if !unlisted.is_empty() {
            let picked = unlisted.clone();
            frame = frame.child(
                div()
                    .id("font-picker-use-unlisted")
                    .h(px(LIST_ROW_HEIGHT))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .px(px(6.0))
                    .when(family == unlisted, |el| el.bg(rgba(c.select)))
                    .hover(move |s| s.bg(rgba(c.hover)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(picked.clone(), cx)))
                    .child(div().min_w_0().truncate().child(tr_arg(
                        cx,
                        "fonts-use-anyway",
                        &unlisted,
                    ))),
            );
        }
        frame.into_any_element()
    }

    fn empty_text(&self, unlisted: &str, cx: &App) -> String {
        let st = self.state.read(cx);
        let term = st.search().trim().to_owned();
        let left_out = !term.is_empty()
            && same_name_index(&st.catalogs().read(cx).all_fonts(), &term).is_some();
        let chosen = st.catalog_choice();
        if !unlisted.is_empty() {
            tr_arg(cx, "fonts-no-installed-font-is-called", unlisted)
        } else if left_out {
            tr_arg(cx, "fonts-is-installed-but-not-in", &term)
        } else if chosen > 1 {
            let name = st.choices(cx).get(chosen).cloned().unwrap_or_default();
            tr_arg(cx, "fonts-no-installed-font-is-in", &name)
        } else {
            crate::collector_view::tr(cx, "fonts-no-fonts-match")
        }
    }

    fn preview(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let st = self.state.read(cx);
        let size = st.size_text().trim().parse::<f32>().unwrap_or(48.0);
        let style = StyleValues {
            fontsize: size.clamp(6.0, 64.0).to_string().into_bytes(),
            bold: st.bold(),
            italic: st.italic(),
            underline: st.underline(),
            strike_out: st.strike_out(),
            ..font_preview_style()
        };
        let sample = font_sample(&st.family(), &st.resolved_for(cx), style);
        font_sample_preview("font-picker-preview", sample, 96.0, window, cx).into_any_element()
    }
}

impl Focusable for FontPickerView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.search.read(cx).focus_handle(cx)
    }
}

impl Render for FontPickerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let (shown, unlisted, total, chosen_label, chosen_on, filter, family, toggles, source) = {
            let st = self.state.read(cx);
            let shown = st.shown_families(cx);
            let installed = st.catalogs().read(cx).all_fonts();
            let term = st.search().trim().to_owned();
            let unlisted = if !term.is_empty()
                && same_name_index(&shown, &term).is_none()
                && same_name_index(&installed, &term).is_none()
            {
                term
            } else {
                String::new()
            };
            let choices = st.choices(cx);
            let source = st.sample_source_label(cx);
            (
                shown,
                unlisted,
                installed.len(),
                choices
                    .get(st.catalog_choice())
                    .cloned()
                    .unwrap_or_default(),
                st.catalog_choice() > 0,
                st.character_filter().to_owned(),
                st.family(),
                [st.bold(), st.italic(), st.underline(), st.strike_out()],
                source,
            )
        };
        let shown_count = shown.len();
        let count_text = if shown_count != total {
            let mut args = FluentArgs::new();
            args.set("count", total as i64);
            args.set("arg1", shown_count as i64);
            cx.try_global::<I18nHandle>()
                .map(|h| h.0.read(cx).runtime().format("fonts-of-fonts", &args))
                .unwrap_or_default()
        } else if total == 1 {
            crate::collector_view::tr(cx, "fonts-1-font")
        } else {
            crate::collector_view::tr_count(cx, "fonts-fonts-18e561e9", total)
        };
        let search_focused = self.search.read(cx).focus_handle(cx).is_focused(window);
        let size_focused = self.size.read(cx).focus_handle(cx).is_focused(window);

        let search = with_text_menu(
            field_frame(
                FieldLook {
                    editing: search_focused,
                    ..FieldLook::default()
                },
                &c,
            ),
            &self.search,
            window,
            cx,
        )
        .flex_1()
        .min_w(px(140.0))
        .max_w(px(260.0))
        .pl(px(28.0))
        .child(div().absolute().left(px(7.0)).top(px(4.0)).when_some(
            icon_element("search", 14.0, c.muted, false, window, cx),
            |el, i| el.child(i),
        ))
        .child(body_input(&self.search, cx));

        let catalogue_name = tr_arg(cx, "fonts-font-catalogue", &chosen_label);
        let catalogue_chip =
            chip(
                "font-picker-catalogue",
                "styles",
                chosen_label,
                chosen_on,
                window,
                cx,
            )
            .role(accesskit::Role::Button)
            .aria_label(catalogue_name)
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_popup(PickerPopup::Catalogue, window, cx)
            }));
        let characters_on = !filter.is_empty();
        let characters_name = if characters_on {
            tr_arg(cx, "fonts-only-fonts-that-have", &filter)
        } else {
            crate::collector_view::tr(cx, "fonts-characters-filter")
        };
        let characters_chip =
            chip(
                "font-picker-characters-chip",
                "filter",
                if characters_on {
                    tr_arg(cx, "fonts-has", &filter)
                } else {
                    crate::collector_view::tr(cx, "fonts-characters")
                },
                characters_on,
                window,
                cx,
            )
            .role(accesskit::Role::Button)
            .aria_label(characters_name)
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_popup(PickerPopup::Characters, window, cx)
            }));
        let add_tip = tr_arg(cx, "fonts-add-to-a-catalogue-3b803e36", &family);
        let add_name = crate::collector_view::tr(cx, "fonts-add-to-a-catalogue-87535488");
        let add_button = ToolButton::new("font-picker-add", "add", add_name)
            .tip(add_tip)
            .disabled(family.is_empty())
            .on_click(
                cx.listener(|this, _, window, cx| this.toggle_popup(PickerPopup::Add, window, cx)),
            );

        let popup = self.popup;
        let catalogue_menu =
            (popup == Some(PickerPopup::Catalogue)).then(|| self.catalogue_menu(window, cx));
        let characters_menu =
            (popup == Some(PickerPopup::Characters)).then(|| self.characters_popover(window, cx));
        let add_menu = (popup == Some(PickerPopup::Add)).then(|| self.add_menu(window, cx));

        let toolbar = div()
            .mt(px(6.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .child(search)
            .child(popup_below(
                catalogue_chip.into_any_element(),
                catalogue_menu,
                cx.listener(|this, _, _, cx| this.close_popup(cx)),
            ))
            .child(popup_below(
                characters_chip.into_any_element(),
                characters_menu,
                cx.listener(|this, _, _, cx| this.close_popup(cx)),
            ))
            .child(div().flex_1())
            .child(popup_below(
                add_button.into_any_element(),
                add_menu,
                cx.listener(|this, _, _, cx| this.close_popup(cx)),
            ));

        let style_ids = [
            "font-picker-bold",
            "font-picker-italic",
            "font-picker-underline",
            "font-picker-strike-out",
        ];
        let style_icons = ["tag-bold", "tag-italic", "tag-underline", "tag-strikeout"];
        let style_tips = [
            "fonts-bold",
            "fonts-italic",
            "fonts-underline",
            "fonts-strikethrough",
        ];
        let mut styles = div().flex().flex_row().gap(px(2.0));
        for index in 0..4 {
            let on = toggles[index];
            styles = styles.child(
                ToolButton::new(
                    style_ids[index],
                    style_icons[index],
                    crate::collector_view::tr(cx, style_tips[index]),
                )
                .checked(on)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.update(cx, |st, cx| match index {
                        0 => st.set_bold(!on, cx),
                        1 => st.set_italic(!on, cx),
                        2 => st.set_underline(!on, cx),
                        _ => st.set_strike_out(!on, cx),
                    });
                })),
            );
        }
        let side = div()
            .w(px(150.0))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(small_label(
                crate::collector_view::tr(cx, "fonts-size"),
                rgba(c.muted),
            ))
            .child(
                with_text_menu(
                    field_frame(
                        FieldLook {
                            editing: size_focused,
                            ..FieldLook::default()
                        },
                        &c,
                    ),
                    &self.size,
                    window,
                    cx,
                )
                .w(px(96.0))
                .px(px(4.0))
                .child(
                    body_input(&self.size, cx)
                        .aria_label(crate::collector_view::tr(cx, "fonts-font-size")),
                ),
            )
            .child(
                small_label(crate::collector_view::tr(cx, "fonts-style"), rgba(c.muted))
                    .mt(px(8.0)),
            )
            .child(styles);

        let main_row = div()
            .h(px(280.0))
            .flex_grow_1()
            .min_h(px(160.0))
            .flex()
            .flex_row()
            .gap(px(16.0))
            .child(self.render_list(shown, unlisted, cx))
            .child(side);

        let body = div()
            .id("font-picker-dialog")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(rgba(c.text))
            .text_size(px(crate::collector_view::BODY_TEXT_PX))
            .text_align_for(dir)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.on_key_down(event, window, cx)
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if this.popup.is_some() && event.keystroke.key == "enter" {
                    cx.stop_propagation();
                }
            }))
            .child(toolbar)
            .child(main_row)
            .child(small_label(count_text, rgba(c.muted)).mt(px(-4.0)))
            .child(self.preview(window, cx))
            .children(resolution_note(
                self.state.read(cx).resolution(),
                window,
                cx,
            ))
            .child(small_label(source, rgba(c.muted)).mt(px(-4.0)));
        dialog_body(NATURAL_WIDTH, body)
    }
}

impl AppDialog for FontPickerView {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.accept(cx);
    }
}

impl DialogContent for FontPickerView {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        vec![
            Button::new(
                "font-picker-manage",
                crate::collector_view::tr(cx, "fonts-manage-font-catalogues"),
            )
            .icon("font-catalogs")
            .on_click(cx.listener(|this, _, _, cx| {
                let family = this.state.read(cx).family();
                crate::catalog_window_view::open_font_catalogs(Some(family), cx);
            }))
            .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ok = Button::new("font-picker-ok", crate::collector_view::tr(cx, "fonts-ok"))
            .primary()
            .on_click(cx.listener(|this, _, _, cx| this.accept(cx)));
        let cancel = Button::new(
            "font-picker-cancel",
            crate::collector_view::tr(cx, "fonts-cancel"),
        )
        .on_click(cx.listener(|this, _, _, cx| this.reject(cx)));
        footer_buttons(vec![
            (FooterRole::Accept, ok.into_any_element()),
            (FooterRole::Reject, cancel.into_any_element()),
        ])
    }
}

fn close_font_picker(cx: &mut App) {
    if let Some(open) = dialog_window_handle(FONT_PICKER_DIALOG_ID, cx) {
        cx.defer(move |cx| open.accept(cx));
    }
}

/// Opens Choose font on the edit box's line at its selection, as `EDITBOX_CHANGE_FONT` does.
pub fn open_font_picker(selection: Option<EditboxSelection>, cx: &mut App) -> bool {
    let Some(state) = cx
        .try_global::<crate::FontPickerHandle>()
        .map(|h| h.0.clone())
    else {
        return false;
    };
    let selection = selection.unwrap_or_default();
    let opened = state.update(cx, |st, cx| {
        st.open_for_active(
            selection.start_utf16,
            selection.end_utf16,
            selection.tags_hidden,
            cx,
        )
    });
    if !opened {
        return false;
    }
    let mut spec = DialogWindowSpec::titled(FONT_PICKER_DIALOG_ID, "fonts-choose-font");
    spec.resizable = true;
    let accepted = state.clone();
    spec.on_accept = Some(Rc::new(move |_, cx| {
        accepted.update(cx, |st, cx| st.accept(cx));
    }));
    let rejected = state.clone();
    spec.on_reject = Some(Rc::new(move |_, cx| {
        rejected.update(cx, |st, cx| st.cancel(cx));
    }));
    show_dialog_window(
        spec,
        move |window, cx| cx.new(|cx| FontPickerView::new(state.clone(), window, cx)),
        cx,
    );
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use gpui::TestAppContext;
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_shell::install_shell_globals;

    use super::*;
    use crate::FallbackFontService;

    #[gpui::test]
    fn a_picked_font_never_costs_text_typed_meanwhile_or_reaches_another_line(
        cx: &mut TestAppContext,
    ) {
        let (picker, session, lines) = cx.update(|cx| {
            install_shell_globals(cx);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            let script = b"[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
                Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,one\n\
                Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,two\n";
            let document = SubtitleDocument::new(load_ass(script).document);
            let lines: Vec<_> = document.lines().map(|line| line.id).collect();
            let session = workspace.update(cx, |workspace, cx| {
                workspace.create_unsaved(document, cx);
                workspace.active_session_entity().expect("open")
            });
            session.update(cx, |session, cx| session.navigate_to(lines[0], cx));
            let folder = std::env::temp_dir().join(format!("hk-picker-{}", std::process::id()));
            let service = Arc::new(FallbackFontService);
            let catalogs =
                cx.new(|cx| FontCatalogsEntity::new(folder, service, None, None, None, cx));
            let picker = cx.new(|cx| FontPickerState::new(catalogs, Some(workspace), None, cx));
            picker.update(cx, |picker, cx| {
                assert!(picker.open_for_active(0, 0, false, cx));
            });
            (picker, session, lines)
        });
        let pick = |family: &str, cx: &mut TestAppContext| {
            picker.update(cx, |picker, cx| picker.set_family(family, cx));
            cx.run_until_parked();
        };
        let text = |at: usize, cx: &mut TestAppContext| {
            session.read_with(cx, |session, _| {
                let draft = session
                    .draft_text()
                    .filter(|_| session.draft_line() == Some(lines[at]));
                let text = draft.map(<[u8]>::to_vec);
                let text = text.unwrap_or_else(|| {
                    session
                        .document()
                        .line(lines[at])
                        .expect("line")
                        .text
                        .clone()
                });
                String::from_utf8(text).expect("text")
            })
        };

        pick("Impact", cx);
        assert_eq!(text(0, cx), "{\\fnImpact}one");
        session.update(cx, |session, cx| {
            session.edit_draft_text(lines[0], b"{\\fnImpact}one more".to_vec(), cx);
        });
        cx.run_until_parked();
        pick("Verdana", cx);
        let typed = text(0, cx);
        assert!(
            typed.contains("Verdana") && typed.ends_with("one more"),
            "{typed}"
        );

        session.update(cx, |session, cx| session.navigate_to(lines[1], cx));
        cx.run_until_parked();
        pick("Tahoma", cx);
        assert_eq!(text(1, cx), "{\\fnTahoma}two");
        picker.update(cx, |picker, cx| picker.cancel(cx));
        assert_eq!([text(0, cx), text(1, cx)], [typed, "two".to_owned()]);
    }
}
