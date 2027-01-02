use std::borrow::Cow;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    ScrollHandle, SharedString, Subscription, Window, accesskit, canvas, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_document::NativeSource;
use hikari_hss_mux::ChaptersRefusal;
use hikari_hss_session::HssEditError;
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::ChapterSet;
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, ScrollBar, TextField, scroll_area, theme_icon};
use hikari_shell::status_bar::tabular_figures;
use hikari_shell::{
    CommandAvailability, CommandRegistry, ContextMenuSpec, DocumentSessionChanged,
    DocumentSessionEntity, EmptyStateView, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, LogSeverity, MediaSessionChanged, MenuItem, PanelDescriptor,
    PanelRegistration, WindowDocumentChanged, WorkspaceEntity, WorkspaceHandle, active_theme,
    colour_to_rgba, log_notice, media_session_in, panel_padding_px, panel_window,
    show_context_menu,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled};
use serde_json::Value;

use crate::chapters::{
    ChapterRow, ChaptersNotChanged, change_chapters, chapter_rows, chapter_source, chapters_in,
    delete_chapter, names_language, rename_chapter, same_source, set_chapter_hidden,
};

pub const PANEL_CHAPTERS: &str = "Chapters";
pub const ADD_CHAPTER_COMMAND: &str = "VIDEO_ADD_CHAPTER";
pub const EDIT_CHAPTERS_COMMAND: &str = "chapters.edit";
const CONVERT_TO_HSS_COMMAND: &str = "GLOBAL_CONVERT_TO_HSS";

const ROW_HEIGHT: f32 = 26.0;
const NESTED_INDENT: f32 = 16.0;
const TIME_WIDTH: f32 = 88.0;

pub type SeekVideo = Arc<dyn Fn(WindowId, i64, &mut App) + Send + Sync>;

struct NameField {
    uid: u64,
    input: Entity<InputState>,
    _sub: Subscription,
}

/// The Chapters panel: the default edition's chapters of the `.hss` that its window shows.
pub struct ChaptersPanelView {
    window: WindowId,
    session: Option<Entity<DocumentSessionEntity>>,
    i18n: Entity<I18nEntity>,
    seek: SeekVideo,
    /// `None` when the open file can't hold chapters.
    rows: Option<Vec<ChapterRow>>,
    read_from: Option<NativeSource>,
    selected: Option<u64>,
    name_field: Option<NameField>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    selected_bounds: Rc<Cell<Bounds<Pixels>>>,
    session_sub: Option<Subscription>,
    media_sub: Option<Subscription>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<PanelEvent> for ChaptersPanelView {}

impl Focusable for ChaptersPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ChaptersPanelView {
    fn new(
        workspace: &Entity<WorkspaceEntity>,
        window: WindowId,
        i18n: Entity<I18nEntity>,
        seek: SeekVideo,
        cx: &mut Context<Self>,
    ) -> Self {
        let document_sub = cx.subscribe(
            workspace,
            move |this, _, event: &WindowDocumentChanged, cx| {
                if event.window == window {
                    this.show_document(event.session.clone(), cx);
                }
            },
        );
        let i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify());
        let session = workspace.read(cx).active_session_in(window);
        let mut view = Self {
            window,
            session: None,
            i18n,
            seek,
            rows: None,
            read_from: None,
            selected: None,
            name_field: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            selected_bounds: Rc::default(),
            session_sub: None,
            media_sub: None,
            _subscriptions: [document_sub, i18n_sub],
        };
        view.show_document(session, cx);
        view
    }

    fn t(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    fn show_document(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        self.keep_name(cx);
        self.follow_media(cx);
        self.session_sub = session.as_ref().map(|session| {
            cx.subscribe(session, |this, _, event: &DocumentSessionChanged, cx| {
                if event.diff.document {
                    this.read_chapters(cx);
                }
            })
        });
        self.session = session;
        self.rows = None;
        self.read_from = None;
        self.selected = None;
        self.name_field = None;
        self.read_chapters(cx);
    }

    fn follow_media(&mut self, cx: &mut Context<Self>) {
        if self.media_sub.is_none()
            && let Some(media) = media_session_in(self.window, cx)
        {
            let follow = |_: &mut Self, _, event: &MediaSessionChanged, cx: &mut Context<Self>| {
                if event.timeline_changed {
                    cx.notify();
                }
            };
            self.media_sub = Some(cx.subscribe(&media, follow));
        }
    }

    fn read_chapters(&mut self, cx: &mut Context<Self>) {
        let session = self.session.as_ref().map(|session| session.read(cx));
        let source = session.and_then(chapter_source);
        if self.read_from.is_some() && same_source(self.read_from.as_ref(), source.as_ref()) {
            return;
        }
        let rows = session.and_then(chapters_in).as_ref().map(chapter_rows);
        self.read_from = source;
        if let Some((before, now)) = self.rows.as_ref().zip(rows.as_ref()) {
            let was_here = |row: &&ChapterRow| before.iter().any(|old| old.uid == row.uid);
            let mut added = now.iter().filter(|row| !was_here(row));
            if let (Some(row), None) = (added.next(), added.next()) {
                self.selected = row.uid;
            }
        }
        let known = |uid: u64| rows.iter().flatten().any(|row| row.uid == Some(uid));
        self.selected = self.selected.filter(|&uid| known(uid));
        self.name_field.take_if(|field| !known(field.uid));
        self.rows = rows;
        if let Some(row) = self.selected_row() {
            self.scroll.scroll_to_item(row);
        }
        cx.notify();
    }

    fn selected_row(&self) -> Option<usize> {
        let selected = self.selected?;
        let mut rows = self.rows.iter().flatten();
        rows.position(|row| row.uid == Some(selected))
    }

    fn select_row(&mut self, row: usize, cx: &mut Context<Self>) {
        if let Some(chapter) = self.rows.iter().flatten().nth(row) {
            self.selected = chapter.uid;
            self.scroll.scroll_to_item(row);
            cx.notify();
        }
    }

    fn go_to_selected(&mut self, cx: &mut Context<Self>) {
        let row = self.selected_row().zip(self.rows.as_ref());
        if let Some(start_ms) = row.map(|(row, rows)| rows[row].start_ms) {
            let (seek, window) = (Arc::clone(&self.seek), self.window);
            cx.defer(move |cx| seek(window, start_ms, cx));
        }
    }

    fn change(&mut self, name: &str, change: impl FnOnce(&mut ChapterSet), cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        let name = self.t(name, cx);
        if let Err(why) = change_chapters(&session, &name, change, cx) {
            chapters_not_changed(&why, cx);
        }
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        let row = self.selected_row().zip(self.rows.as_ref());
        let Some((row, rows)) = row else {
            return;
        };
        let (Some(uid), depth) = (rows[row].uid, rows[row].depth) else {
            return;
        };
        let after = rows[row + 1..].iter().find(|next| next.depth <= depth);
        let beside = after.or_else(|| rows[..row].last());
        self.selected = beside.and_then(|row| row.uid);
        let delete = |set: &mut ChapterSet| delete_chapter(set, uid);
        self.change("matroska-delete-chapter", delete, cx);
    }

    fn rename_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.selected_row().zip(self.rows.as_ref());
        let Some((uid, name)) = row.and_then(|(row, rows)| {
            let row = &rows[row];
            Some((row.uid?, row.name.clone().unwrap_or_default()))
        }) else {
            return;
        };
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            let end = name.len();
            input.set_value(name, window, cx);
            input.set_selected_range(0..end, cx);
            input.focus(window, cx);
            input
        });
        let sub = cx.subscribe_in(&input, window, Self::on_name_event);
        self.name_field = Some(NameField {
            uid,
            input,
            _sub: sub,
        });
        cx.notify();
    }

    fn on_name_event(
        &mut self,
        _: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let entered = matches!(event, InputEvent::PressEnter { .. });
        if entered || matches!(event, InputEvent::Blur) {
            self.keep_name(cx);
        }
        if entered {
            window.focus(&self.focus_handle, cx);
        }
    }

    fn keep_name(&mut self, cx: &mut Context<Self>) {
        let (Some(field), Some(session)) = (self.name_field.take(), self.session.as_ref()) else {
            return;
        };
        let name = field.input.read(cx).value().to_string();
        let language = names_language(session.read(cx));
        let rename = |set: &mut ChapterSet| rename_chapter(set, field.uid, &name, &language);
        self.change("matroska-rename-chapter", rename, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.name_field.is_some() {
            if event.keystroke.key == "escape" {
                self.name_field = None;
                window.focus(&self.focus_handle, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let last = self.rows.as_ref().map_or(0, Vec::len).saturating_sub(1);
        let row = self.selected_row();
        match event.keystroke.key.as_str() {
            "up" => self.select_row(row.map_or(last, |row| row.saturating_sub(1)), cx),
            "down" => self.select_row(row.map_or(0, |row| (row + 1).min(last)), cx),
            "home" => self.select_row(0, cx),
            "end" => self.select_row(last, cx),
            "enter" => self.go_to_selected(cx),
            "f2" => self.rename_selected(window, cx),
            "delete" => self.delete_selected(cx),
            "f10" if event.keystroke.modifiers.shift => self.open_selected_menu(window, cx),
            "menu" => self.open_selected_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_selected_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.selected_bounds.get();
        self.open_menu(bounds.origin, Some(bounds), window, cx);
    }

    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let row = self.selected_row().zip(self.rows.as_ref());
        let Some(hidden) = row.map(|(row, rows)| rows[row].hidden) else {
            return;
        };
        let item = |id: &'static str, label: &str| MenuItem::literal(id, self.t(label, cx));
        let items = vec![
            item("chapterGoTo", "matroska-go-to-chapter")
                .icon("video-seek")
                .shortcut("Enter")
                .into(),
            item("chapterRename", "matroska-rename-chapter")
                .icon("edit")
                .shortcut("F2")
                .into(),
            item("chapterHidden", "matroska-mux-chapter-hidden")
                .toggle(hidden)
                .into(),
            MenuItem::Separator,
            item("chapterDelete", "matroska-delete-chapter")
                .icon("delete")
                .shortcut("Del")
                .into(),
        ];
        let panel = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(at, items).on_activate(move |id, _, window, cx| {
            let ran = panel.update(cx, |this, cx| this.run_menu_row(id, !hidden, window, cx));
            ran.is_ok()
        });
        let spec = match below {
            Some(bounds) => spec.below(bounds),
            None => spec,
        };
        cx.defer_in(window, move |_, window, cx| {
            show_context_menu(window, cx, spec);
        });
    }

    fn run_menu_row(&mut self, id: &str, hide: bool, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        match (id, self.selected) {
            ("chapterGoTo", _) => self.go_to_selected(cx),
            ("chapterRename", _) => self.rename_selected(window, cx),
            ("chapterDelete", _) => self.delete_selected(cx),
            ("chapterHidden", Some(uid)) => {
                let name = if hide {
                    "matroska-hide-chapter"
                } else {
                    "matroska-show-chapter"
                };
                self.change(name, |set| set_chapter_hidden(set, uid, hide), cx);
            }
            _ => {}
        }
    }

    fn render_row(
        &self,
        index: usize,
        row: &ChapterRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let selected = row.uid.is_some() && row.uid == self.selected;
        let hover = colour_to_rgba(roles.hover());
        let time = chapter_time(row.start_ms);
        let name = match &row.name {
            Some(name) => SharedString::from(name.clone()),
            None => {
                let mut args = FluentArgs::new();
                args.set("arg1", index + 1);
                let i18n = self.i18n.read(cx).runtime();
                i18n.format("matroska-mux-chapter-number", &args).into()
            }
        };
        let hidden = row
            .hidden
            .then(|| self.t("matroska-mux-chapter-hidden", cx));
        let spoken = match &hidden {
            Some(hidden) => format!("{time}, {name}, {hidden}"),
            None => format!("{time}, {name}"),
        };
        let field = self
            .name_field
            .as_ref()
            .filter(|field| Some(field.uid) == row.uid);
        let label = match field {
            Some(field) => div()
                .flex_1()
                .min_w_0()
                .child(
                    TextField::new("chapter-name", &field.input)
                        .aria_label(self.t("matroska-chapter-name", cx)),
                )
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
                .into_any_element(),
            None => div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(name)
                .into_any_element(),
        };
        let indent = px(ThemeMetrics::SPACING[1] + NESTED_INDENT * row.depth as f32);
        let selected_bounds = Rc::clone(&self.selected_bounds);
        div()
            .id(("chapter", index))
            .role(accesskit::Role::ListItem)
            .aria_label(spoken)
            .aria_selected(selected)
            .when(selected, |row| {
                row.aria_active_descendant()
                    .bg(colour_to_rgba(roles.select()))
                    .child(
                        canvas(
                            move |bounds, _, _| selected_bounds.set(bounds),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
            })
            .when(!selected, |row| row.hover(move |row| row.bg(hover)))
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .flex_none()
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .gap(px(ThemeMetrics::SPACING[1]))
            .px(px(ThemeMetrics::SPACING[1]))
            .when(dir.is_rtl(), |row| row.pr(indent))
            .when(!dir.is_rtl(), |row| row.pl(indent))
            .child(
                div()
                    .w(px(TIME_WIDTH))
                    .flex_none()
                    .font_features(tabular_figures())
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(time),
            )
            .child(label)
            .when(hidden.is_some(), |row| {
                row.child(theme_icon("hide", 16.0, true, window, cx))
            })
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.select_row(index, cx);
                if this.name_field.is_none() {
                    window.focus(&this.focus_handle, cx);
                }
                if event.click_count() == 2 {
                    this.go_to_selected(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.select_row(index, cx);
                    window.focus(&this.focus_handle, cx);
                    this.open_menu(event.position, None, window, cx);
                }),
            )
            .into_any_element()
    }
}

fn run(command: &str, window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx);
}

pub fn chapters_not_changed(why: &ChaptersNotChanged, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) else {
        return;
    };
    let i18n = i18n.read(cx);
    let title = i18n.get("matroska-chapters-not-changed").into_owned();
    let reason = match why {
        ChaptersNotChanged::NotHss => i18n.get("matroska-mux-chapters-need-hss").into_owned(),
        ChaptersNotChanged::ReadOnly => {
            i18n.get("matroska-chapters-file-is-read-only").into_owned()
        }
        ChaptersNotChanged::Refused(HssEditError::Edit(ChaptersRefusal::ChapterNotKept {
            name,
            start_ns,
        })) => {
            let ms = i64::try_from(start_ns / 1_000_000).unwrap_or(i64::MAX);
            let mut args = FluentArgs::new();
            args.set("name", name.clone().unwrap_or_default());
            args.set("time", chapter_time(ms).to_string());
            i18n.runtime()
                .format("matroska-chapter-cant-be-kept", &args)
        }
        ChaptersNotChanged::Refused(_) | ChaptersNotChanged::NotRun(_) => {
            i18n.get("matroska-chapters-cant-be-kept").into_owned()
        }
    };
    log_notice(cx, LogSeverity::Warning, title, reason);
}

/// A chapter's time to the millisecond, as the panel and the editor show it.
pub fn chapter_time(ms: i64) -> SharedString {
    let ms = ms.max(0);
    let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60);
    let (seconds, thousandths) = (ms / 1_000 % 60, ms % 1_000);
    format!("{hours}:{minutes:02}:{seconds:02}.{thousandths:03}").into()
}

impl BasePanel for ChaptersPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_CHAPTERS
    }
}

impl Panel for ChaptersPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.t("matroska-mux-chapters-title", cx)
    }
}

impl Render for ChaptersPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let can_add = cx
            .try_global::<CommandRegistry>()
            .map(|registry| registry.availability(ADD_CHAPTER_COMMAND, cx));
        let why_not = match can_add {
            Some(CommandAvailability::Disabled(why)) => why.map(|why| self.t(why, cx)),
            _ => None,
        };
        let add = Button::new("add-chapter", self.t("matroska-mux-add-chapter-here", cx))
            .icon("chapter-add")
            .disabled(!matches!(can_add, Some(CommandAvailability::Enabled)))
            .when_some(why_not, |button, why| button.tooltip(why))
            .on_click(|_: &ClickEvent, window, cx| run(ADD_CHAPTER_COMMAND, window, cx));
        let edit = Button::new("edit-chapters", self.t("matroska-mux-edit-chapters", cx))
            .disabled(self.rows.is_none())
            .on_click(|_: &ClickEvent, window, cx| run(EDIT_CHAPTERS_COMMAND, window, cx));
        let empty = match &self.rows {
            None if self.session.is_some() => Some("matroska-mux-chapters-need-hss"),
            Some(rows) if !rows.is_empty() => None,
            _ => Some("matroska-mux-chapters-empty"),
        };
        let convert = (self.rows.is_none() && self.session.is_some()).then(|| {
            Button::new("chapters-convert-to-hss", self.t("hss-offer-convert", cx))
                .icon("convert-to-hss")
                .on_click(|_: &ClickEvent, window, cx| run(CONVERT_TO_HSS_COMMAND, window, cx))
        });
        let body = match empty {
            Some(text) => div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    EmptyStateView::new(self.t(text, cx))
                        .with_icon("chapters")
                        .when_some(convert, EmptyStateView::with_button),
                )
                .into_any_element(),
            None => {
                let rows: Vec<_> = self
                    .rows
                    .iter()
                    .flatten()
                    .enumerate()
                    .map(|(index, row)| self.render_row(index, row, window, cx))
                    .collect();
                let list = div()
                    .id("chapters-list")
                    .role(accesskit::Role::List)
                    .aria_label(self.t("matroska-mux-chapters-title", cx))
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .children(rows);
                scroll_area(
                    div().flex_1().min_h_0(),
                    list,
                    ScrollBar::vertical("chapters-scroll-bar", &self.scroll),
                )
                .into_any_element()
            }
        };
        div()
            .id("chapters-panel")
            .key_context("ChaptersPanel")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .p(panel_padding_px())
            .text_align_for(dir)
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .child(add)
                    .child(edit),
            )
            .child(body)
    }
}

/// Registers the Chapters panel; `seek` moves its window's video.
pub struct ChaptersPanelRegistration {
    pub seek: SeekVideo,
}

impl PanelRegistration for ChaptersPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_CHAPTERS, "matroska-mux-chapters-title");
        desc.icon = Some(Cow::Borrowed("chapters"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let workspace = cx.global::<WorkspaceHandle>().0.clone();
        let (i18n, seek) = (i18n.clone(), Arc::clone(&self.seek));
        let window = panel_window(window, cx);
        let entity = cx.new(|cx| ChaptersPanelView::new(&workspace, window, i18n, seek, cx));
        DockPanelEntry::new(meta, entity)
    }
}
