use std::collections::HashMap;
use std::path::Path;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, anchored,
    deferred, div, prelude::FluentBuilder as _, px,
};
use hikari_fonts::{FontFamilyFilter, LoadChoice, RenameClash};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    I18nEntity, I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _, active_theme,
    chevron, colour_to_rgba, control_colours, field_frame, panel_padding_px,
};

use crate::catalogs::{
    CatalogLoadPreview, FontCatalogsEntity, FontCatalogsEvent, FontsFromSubtitlesOutcome,
};

/// Notice emitted by the Font Catalogs window or Fonts from Subtitles dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogWindowNotice {
    pub text: String,
}

/// Controller state for the single-instance Font Catalogs manager window.
pub struct FontCatalogWindowState {
    visible: bool,
    open_count: u64,
    catalogs: Entity<FontCatalogsEntity>,
    i18n: Option<Entity<I18nEntity>>,
    current_font: String,
    selected_catalog: Option<String>,
    pending_load: Option<CatalogLoadPreview>,
    _sub: Subscription,
}

impl FontCatalogWindowState {
    pub fn new(
        catalogs: Entity<FontCatalogsEntity>,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = cx.subscribe(&catalogs, |this, cats, event: &FontCatalogsEvent, cx| {
            if matches!(event, FontCatalogsEvent::CatalogsChanged)
                && let Some(ref selected) = this.selected_catalog
                && cats.read(cx).catalogs().find(selected).is_none()
            {
                this.selected_catalog = cats.read(cx).catalog_names().into_iter().next();
            }
            cx.notify();
        });
        Self {
            visible: false,
            open_count: 0,
            catalogs,
            i18n,
            current_font: String::new(),
            selected_catalog: None,
            pending_load: None,
            _sub: sub,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    /// Counts how many distinct window instances have been created (always 1 for single-instance).
    pub fn window_instance_count(&self) -> u64 {
        u64::from(self.open_count > 0)
    }

    pub fn current_font(&self) -> &str {
        &self.current_font
    }

    pub fn selected_catalog(&self) -> Option<&str> {
        self.selected_catalog.as_deref()
    }

    pub fn resolved_for(&self, cx: &App) -> String {
        self.catalogs.read(cx).resolved_preview_text()
    }

    pub fn sample_text(&self, cx: &App) -> String {
        self.catalogs.read(cx).resolved_preview_text()
    }

    pub fn open_for(
        &mut self,
        family: impl Into<String>,
        catalog: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.current_font = family.into();
        if catalog.is_some() {
            self.selected_catalog = catalog;
        } else if self.selected_catalog.is_none() {
            self.selected_catalog = self.catalogs.read(cx).catalog_names().into_iter().next();
        }
        if !self.visible {
            self.open_count = self.open_count.saturating_add(1);
        }
        self.visible = true;
        self.catalogs
            .update(cx, |cats, _| cats.mark_window_opened());
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.pending_load = None;
        cx.notify();
    }

    pub fn select_catalog(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        self.selected_catalog = name;
        cx.notify();
    }

    pub fn create_catalog(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let created = self
            .catalogs
            .update(cx, |cats, cx| cats.add_catalog(name, cx));
        if created {
            self.selected_catalog = Some(name.trim().to_owned());
            cx.notify();
        }
        created
    }

    pub fn rename_catalog(&mut self, from: &str, to: &str, cx: &mut Context<Self>) -> bool {
        let ok = self
            .catalogs
            .update(cx, |cats, cx| cats.rename_catalog(from, to, cx));
        if ok && self.selected_catalog.as_deref() == Some(from) {
            self.selected_catalog = Some(to.trim().to_owned());
        }
        cx.notify();
        ok
    }

    pub fn rename_catalog_with_clash(
        &mut self,
        from: &str,
        to: &str,
        clash: RenameClash,
        cx: &mut Context<Self>,
    ) -> bool {
        let ok = self.catalogs.update(cx, |cats, cx| {
            cats.rename_catalog_with_clash(from, to, clash, cx)
        });
        if ok && self.selected_catalog.as_deref() == Some(from) {
            self.selected_catalog = Some(to.trim().to_owned());
        }
        cx.notify();
        ok
    }

    pub fn delete_catalog(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        let ok = self
            .catalogs
            .update(cx, |cats, cx| cats.remove_catalog(name, cx));
        if ok && self.selected_catalog.as_deref() == Some(name) {
            self.selected_catalog = self.catalogs.read(cx).catalog_names().into_iter().next();
        }
        cx.notify();
        ok
    }

    pub fn add_font(&mut self, catalog: &str, family: &str, cx: &mut Context<Self>) -> bool {
        self.catalogs
            .update(cx, |cats, cx| cats.add_font_to_catalog(catalog, family, cx))
    }

    pub fn remove_font(&mut self, catalog: &str, family: &str, cx: &mut Context<Self>) -> bool {
        self.catalogs.update(cx, |cats, cx| {
            cats.remove_font_from_catalog(catalog, family, cx)
        })
    }

    pub fn begin_load_file(
        &mut self,
        path: &Path,
        cx: &mut Context<Self>,
    ) -> Option<CatalogLoadPreview> {
        let preview = self.catalogs.read(cx).preview_load_file(path);
        self.pending_load = preview.clone();
        cx.notify();
        preview
    }

    pub fn pending_load(&self) -> Option<&CatalogLoadPreview> {
        self.pending_load.as_ref()
    }

    pub fn apply_pending_load(
        &mut self,
        choices: &HashMap<String, LoadChoice>,
        cx: &mut Context<Self>,
    ) -> usize {
        let Some(preview) = self.pending_load.take() else {
            return 0;
        };
        let count = self.catalogs.update(cx, |cats, cx| {
            cats.apply_load_preview(&preview, choices, cx)
        });
        cx.notify();
        count
    }

    pub fn status_text(&self, cx: &App) -> String {
        let state = self.catalogs.read(cx).autosave_state().clone();
        if state.failed {
            self.tr("fonts-not-saved-the-safety-copy", cx)
        } else {
            state.status
        }
    }

    pub fn is_status_visible(&self, cx: &App) -> bool {
        !self.status_text(cx).is_empty()
    }

    fn tr(&self, id: &str, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).get(id).into_owned()
        } else {
            I18n::bundled().get(id).into_owned()
        }
    }
}

/// GPUI view for [`FontCatalogWindowState`].
pub struct FontCatalogWindowView {
    state: Entity<FontCatalogWindowState>,
    _i18n_sub: Option<Subscription>,
}

impl FontCatalogWindowView {
    pub fn new(state: Entity<FontCatalogWindowState>) -> Self {
        Self {
            state,
            _i18n_sub: None,
        }
    }

    pub fn state(&self) -> &Entity<FontCatalogWindowState> {
        &self.state
    }
}

impl Render for FontCatalogWindowView {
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
        let (visible, current_font, sample, status) = {
            let st = self.state.read(cx);
            (
                st.is_visible(),
                st.current_font().to_owned(),
                st.sample_text(cx),
                st.status_text(cx),
            )
        };
        if !visible {
            return div().id("font-catalog-window-hidden");
        }
        div()
            .id("font-catalog-window")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(theme.roles.panel()))
            .text_color(colour_to_rgba(theme.roles.text()))
            .text_align_for(dir)
            .child(
                div()
                    .id("font-catalog-current-font")
                    .child(SharedString::from(current_font)),
            )
            .child(
                div()
                    .id("font-catalog-sample")
                    .child(SharedString::from(sample)),
            )
            .child(
                div()
                    .id("font-catalog-status")
                    .child(SharedString::from(status)),
            )
    }
}

/// Controller state for the "Add fonts from subtitles" dialog.
pub struct FontsFromSubtitlesState {
    visible: bool,
    catalogs: Entity<FontCatalogsEntity>,
    i18n: Option<Entity<I18nEntity>>,
    catalog_text: String,
    catalog_input_focused: bool,
    all_open_files: bool,
    replace: bool,
    active_file_name: String,
    open_file_count: usize,
    last_notice: Option<String>,
}

impl FontsFromSubtitlesState {
    pub fn new(catalogs: Entity<FontCatalogsEntity>, i18n: Option<Entity<I18nEntity>>) -> Self {
        Self {
            visible: false,
            catalogs,
            i18n,
            catalog_text: String::new(),
            catalog_input_focused: false,
            all_open_files: false,
            replace: false,
            active_file_name: String::new(),
            open_file_count: 1,
            last_notice: None,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
    }

    pub fn catalog_text(&self) -> &str {
        &self.catalog_text
    }

    pub fn is_catalog_input_focused(&self) -> bool {
        self.catalog_input_focused
    }

    pub fn all_open_files(&self) -> bool {
        self.all_open_files
    }

    pub fn replace(&self) -> bool {
        self.replace
    }

    pub fn last_notice(&self) -> Option<&str> {
        self.last_notice.as_deref()
    }

    pub fn open(
        &mut self,
        initial_catalog: impl Into<String>,
        active_file_name: impl Into<String>,
        open_file_count: usize,
        cx: &mut Context<Self>,
    ) {
        self.catalog_text = initial_catalog.into();
        self.active_file_name = active_file_name.into();
        self.open_file_count = open_file_count.max(1);
        self.all_open_files = false;
        self.replace = false;
        self.catalog_input_focused = false;
        self.visible = true;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.catalog_input_focused = false;
        cx.notify();
    }

    /// Clicks the catalog combobox so subsequent keystrokes edit the catalog name.
    pub fn click_catalog_box(&mut self, cx: &mut Context<Self>) {
        self.catalog_input_focused = true;
        cx.notify();
    }

    pub fn set_catalog_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.catalog_text = text.into();
        cx.notify();
    }

    /// Appends typed text when the catalog combobox has focus.
    pub fn type_into_catalog_box(&mut self, text: &str, cx: &mut Context<Self>) -> bool {
        if !self.catalog_input_focused {
            return false;
        }
        self.catalog_text.push_str(text);
        cx.notify();
        true
    }

    pub fn set_all_open_files(&mut self, all: bool, cx: &mut Context<Self>) {
        self.all_open_files = all;
        cx.notify();
    }

    pub fn set_replace(&mut self, replace: bool, cx: &mut Context<Self>) {
        self.replace = replace;
        cx.notify();
    }

    pub fn hint_text(&self, cx: &App) -> String {
        let mut base = if self.all_open_files {
            let mut args = FluentArgs::new();
            args.set("count", self.open_file_count as i64);
            args.set("arg1", "\\fn");
            self.tr_fmt("fonts-the-fonts-of-every-style-546ce4c1", &args, cx)
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", "\\fn");
            args.set("arg2", self.active_file_name.as_str());
            self.tr_fmt("fonts-the-fonts-of-every-style-da5e85b0", &args, cx)
        };
        if self.replace {
            let trimmed = self.catalog_text.trim();
            if let Some(existing) = self
                .catalogs
                .read(cx)
                .catalog_names()
                .into_iter()
                .find(|n| n.eq_ignore_ascii_case(trimmed))
            {
                let mut args = FluentArgs::new();
                args.set("arg1", existing.as_str());
                let suffix = self.tr_fmt("fonts-the-fonts-holds-now-are", &args, cx);
                base.push(' ');
                base.push_str(&suffix);
            }
        }
        base
    }

    pub fn accept(&mut self, cx: &mut Context<Self>) -> Option<FontsFromSubtitlesOutcome> {
        let name = self.catalog_text.clone();
        let all = self.all_open_files;
        let replace = self.replace;
        let outcome = self.catalogs.update(cx, |cats, cx| {
            cats.add_fonts_from_subtitles(&name, all, replace, cx)
        });
        if let Some(ref res) = outcome {
            self.last_notice = Some(res.notice.clone());
            self.visible = false;
            self.catalog_input_focused = false;
            cx.notify();
        }
        outcome
    }

    fn tr_fmt(&self, id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx).format(id, args)
        } else {
            I18n::bundled().format(id, args)
        }
    }
}

/// GPUI view for [`FontsFromSubtitlesState`].
pub struct FontsFromSubtitlesView {
    state: Entity<FontsFromSubtitlesState>,
    _i18n_sub: Option<Subscription>,
}

impl FontsFromSubtitlesView {
    pub fn new(state: Entity<FontsFromSubtitlesState>) -> Self {
        Self {
            state,
            _i18n_sub: None,
        }
    }

    pub fn state(&self) -> &Entity<FontsFromSubtitlesState> {
        &self.state
    }
}

impl Render for FontsFromSubtitlesView {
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
        let (visible, catalog_text, hint) = {
            let st = self.state.read(cx);
            (
                st.is_visible(),
                st.catalog_text().to_owned(),
                st.hint_text(cx),
            )
        };
        if !visible {
            return div().id("fonts-from-subtitles-hidden");
        }
        div()
            .id("fonts-from-subtitles-dialog")
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(panel_padding_px())
            .bg(colour_to_rgba(theme.roles.panel()))
            .text_color(colour_to_rgba(theme.roles.text()))
            .text_align_for(dir)
            .child(
                div()
                    .id("fonts-from-subtitles-catalog")
                    .child(SharedString::from(catalog_text)),
            )
            .child(
                div()
                    .id("fonts-from-subtitles-hint")
                    .child(SharedString::from(hint)),
            )
    }
}

/// Reusable type-to-filter font family combobox state backed by [`FontFamilyFilter`].
pub struct FontFamilyBoxState {
    filter: FontFamilyFilter,
    text: String,
    popup_open: bool,
    highlighted_index: Option<usize>,
    browsed_family: String,
    picked_history: Vec<String>,
    i18n: Option<Entity<I18nEntity>>,
}

impl EventEmitter<String> for FontFamilyBoxState {}

impl FontFamilyBoxState {
    pub fn new(families: Vec<String>, i18n: Option<Entity<I18nEntity>>) -> Self {
        let mut filter = FontFamilyFilter::new();
        filter.set_families(families);
        Self {
            filter,
            text: String::new(),
            popup_open: false,
            highlighted_index: None,
            browsed_family: String::new(),
            picked_history: Vec::new(),
            i18n,
        }
    }

    pub fn set_families(&mut self, families: Vec<String>, cx: &mut Context<Self>) {
        self.filter.set_families(families);
        self.sync_highlight();
        cx.notify();
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.browsed_family = self.text.clone();
        cx.notify();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn popup_open(&self) -> bool {
        self.popup_open
    }

    pub fn shown(&self) -> &[String] {
        self.filter.matches()
    }

    pub fn highlighted_index(&self) -> Option<usize> {
        self.highlighted_index
    }

    pub fn browsed_family(&self) -> &str {
        &self.browsed_family
    }

    pub fn picked_history(&self) -> &[String] {
        &self.picked_history
    }

    pub fn shows_no_match(&self) -> bool {
        self.popup_open && self.filter.matches().is_empty()
    }

    pub fn no_match_label(&self, cx: &App) -> String {
        if let Some(ref i18n) = self.i18n {
            i18n.read(cx)
                .get("fonts-no-installed-font-matches")
                .into_owned()
        } else {
            I18n::bundled()
                .get("fonts-no-installed-font-matches")
                .into_owned()
        }
    }

    pub fn open_all(&mut self, cx: &mut Context<Self>) {
        self.filter.set_text("");
        self.popup_open = true;
        self.highlighted_index = self.filter.row(&self.text).or_else(|| {
            if self.filter.matches().is_empty() {
                None
            } else {
                Some(0)
            }
        });
        if let Some(idx) = self.highlighted_index
            && let Some(name) = self.filter.matches().get(idx)
        {
            self.browsed_family = name.clone();
        }
        cx.notify();
    }

    pub fn type_text(&mut self, input: &str, cx: &mut Context<Self>) {
        self.text.push_str(input);
        self.filter.set_text(self.text.clone());
        self.popup_open = true;
        self.sync_highlight();
        cx.notify();
    }

    pub fn clear_text(&mut self, cx: &mut Context<Self>) {
        self.text.clear();
        self.filter.set_text("");
        self.popup_open = true;
        self.sync_highlight();
        cx.notify();
    }

    pub fn step(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = self.filter.matches().len();
        if len == 0 {
            self.highlighted_index = None;
            return;
        }
        let next = match self.highlighted_index {
            Some(cur) => (cur as isize + delta).clamp(0, (len - 1) as isize) as usize,
            None => 0,
        };
        self.highlighted_index = Some(next);
        self.browsed_family = self.filter.matches()[next].clone();
        cx.notify();
    }

    pub fn backspace(&mut self, cx: &mut Context<Self>) {
        self.text.pop();
        self.filter.set_text(self.text.clone());
        self.popup_open = true;
        self.sync_highlight();
        cx.notify();
    }

    pub fn pick(&mut self, family: String, cx: &mut Context<Self>) {
        self.text = family.clone();
        self.browsed_family = family.clone();
        self.popup_open = false;
        self.picked_history.push(family.clone());
        cx.emit(family);
        cx.notify();
    }

    pub fn press_escape(&mut self, cx: &mut Context<Self>) {
        self.popup_open = false;
        cx.notify();
    }

    pub fn press_return(&mut self, cx: &mut Context<Self>) -> String {
        let picked = self
            .highlighted_index
            .and_then(|idx| self.filter.matches().get(idx).cloned())
            .unwrap_or_else(|| self.text.clone());
        self.text = picked.clone();
        self.browsed_family = picked.clone();
        self.popup_open = false;
        self.picked_history.push(picked.clone());
        cx.emit(picked.clone());
        cx.notify();
        picked
    }

    fn sync_highlight(&mut self) {
        if self.filter.matches().is_empty() {
            self.highlighted_index = None;
        } else {
            self.highlighted_index = Some(0);
            self.browsed_family = self.filter.matches()[0].clone();
        }
    }
}

/// GPUI view for [`FontFamilyBoxState`]: a type-to-filter field whose list shows each family in its face.
pub struct FontFamilyBoxView {
    state: Entity<FontFamilyBoxState>,
    focus: FocusHandle,
    width: Pixels,
    _subs: Vec<Subscription>,
}

const FAMILY_ROW_HEIGHT: f32 = 26.0;
const FAMILY_ROWS_SHOWN: usize = 12;

impl FontFamilyBoxView {
    pub fn new(state: Entity<FontFamilyBoxState>, cx: &mut Context<Self>) -> Self {
        let mut subs = vec![cx.observe(&state, |_, _, cx| cx.notify())];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        Self {
            state,
            focus: cx.focus_handle(),
            width: px(260.0),
            _subs: subs,
        }
    }

    pub fn with_width(mut self, width: Pixels) -> Self {
        self.width = width;
        self
    }

    pub fn state(&self) -> &Entity<FontFamilyBoxState> {
        &self.state
    }

    fn key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        self.state.update(cx, |st, cx| match ks.key.as_str() {
            "up" => st.step(-1, cx),
            "down" if !st.popup_open() => st.open_all(cx),
            "down" => st.step(1, cx),
            "enter" => {
                st.press_return(cx);
            }
            "escape" => st.press_escape(cx),
            "backspace" => st.backspace(cx),
            _ if !ks.modifiers.control && !ks.modifiers.platform => {
                if let Some(typed) = ks.key_char.as_deref().filter(|t| !t.is_empty()) {
                    st.type_text(typed, cx);
                }
            }
            _ => {}
        });
    }
}

impl Focusable for FontFamilyBoxView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for FontFamilyBoxView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let c = control_colours(cx);
        let (text, popup_open, shown, highlighted, no_match) = {
            let st = self.state.read(cx);
            (
                st.text().to_owned(),
                st.popup_open(),
                st.shown().to_vec(),
                st.highlighted_index(),
                st.no_match_label(cx),
            )
        };
        let focused = self.focus.is_focused(window);
        let state = self.state.clone();
        let face = field_frame(focused || popup_open, true, cx)
            .id("font-family-box")
            .track_focus(&self.focus)
            .w(self.width)
            .pl(px(8.0))
            .pr(px(24.0))
            .flex()
            .items_center()
            .text_align_for(dir)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| this.key_down(event, cx)))
            .on_click(cx.listener(|this, _, window, cx| {
                window.focus(&this.focus);
                this.state.update(cx, |st, cx| {
                    if st.popup_open() {
                        st.press_escape(cx);
                    } else {
                        st.open_all(cx);
                    }
                });
            }))
            .child(div().flex_1().truncate().child(SharedString::from(text)))
            .child(
                div()
                    .absolute()
                    .right(px(7.0))
                    .top(px(9.0))
                    .child(chevron(false, 10.0, 5.0, c.muted)),
            );
        let mut root = div().relative().child(face);
        if popup_open {
            let mut list = div()
                .id("font-family-box-popup")
                .flex()
                .flex_col()
                .w(self.width)
                .max_h(px(FAMILY_ROW_HEIGHT * FAMILY_ROWS_SHOWN as f32 + 2.0))
                .overflow_y_scroll()
                .p(px(1.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(c.line)
                .bg(c.field)
                .shadow_md();
            if shown.is_empty() {
                list = list.child(
                    div()
                        .id("font-family-box-no-match")
                        .h(px(FAMILY_ROW_HEIGHT))
                        .flex()
                        .items_center()
                        .px(px(8.0))
                        .text_color(c.muted)
                        .child(SharedString::from(no_match)),
                );
            }
            for (idx, family) in shown.into_iter().enumerate() {
                let on = highlighted == Some(idx);
                let pick = state.clone();
                let picked = family.clone();
                list = list.child(
                    div()
                        .id(("font-family-box-item", idx))
                        .h(px(FAMILY_ROW_HEIGHT))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .px(px(8.0))
                        .text_size(px(15.0))
                        .font_family(SharedString::from(family.clone()))
                        .when(on, |el| el.bg(c.select))
                        .hover(move |s| s.bg(c.hover))
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            pick.update(cx, |st, cx| st.pick(picked.clone(), cx));
                        })
                        .child(SharedString::from(family)),
                );
            }
            let dismiss = state.clone();
            root = root.child(
                deferred(
                    anchored().snap_to_window_with_margin(px(8.0)).child(
                        div()
                            .pt(px(26.0))
                            .on_mouse_down_out(move |_, _, cx| {
                                dismiss.update(cx, |st, cx| st.press_escape(cx));
                            })
                            .child(list),
                    ),
                )
                .with_priority(1),
            );
        }
        root
    }
}
