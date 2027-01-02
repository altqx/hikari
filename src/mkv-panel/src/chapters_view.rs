use std::borrow::Cow;
use std::cell::Cell as Shared;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, KeyContext, KeyDownEvent, MouseButton, MouseDownEvent,
    Pixels, Point, Render, ScrollHandle, SharedString, Subscription, Window, accesskit, canvas,
    div, prelude::*, px, relative,
};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_document::{DocumentSession, NativeSource};
use hikari_hss_mux::ChaptersRefusal;
use hikari_hss_session::HssEditError;
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::{ChapterDisplay, ChapterSet};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, CheckBox, FieldError, FocusNext, FocusPrevious, ScrollBar, TextField, ToolButton,
    control_scope, scroll_area, theme_icon,
};
use hikari_shell::status_bar::tabular_figures;
use hikari_shell::{
    CommandRegistry, ContextMenuSpec, DocumentSessionChanged, DocumentSessionEntity,
    DraftFlushHook, EmptyStateView, I18nEntity, I18nHandle, LocaleChanged, LocaleDirectionExt as _,
    LogSeverity, MediaSessionChanged, MenuItem, PanelDescriptor, PanelRegistration,
    TAKES_ESCAPE_KEY_CONTEXT, WindowDocumentChanged, WorkspaceEntity, WorkspaceHandle,
    active_theme, colour_to_rgba, log_notice, media_session_in, panel_padding_px, panel_window,
    post_undo_notice, show_context_menu,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled};
use serde_json::{Value, json};

use crate::chapter_commands::{OpenPanels, shown_edition, video_timeline_in};
use crate::chapter_fields::{Cell, CellField, NameField, fault_text};
use crate::chapter_tree::{
    Place, Step, TreeRow, add_chapter_at, can_delete, can_move, change_chapter, change_edition,
    chapter, chapters_within, default_place, delete_at, edition_of, make_default, move_into,
    moves_out_to, nests_into, playing_at, set_ordered, starting_at, stepped, tree_rows,
};
use crate::chapters::{
    ChaptersNotChanged, change_chapters, change_chapters_of, chapter_source, chapters_in,
    names_language, nearest_ms, same_source,
};
use crate::languages::language_box;

pub const PANEL_CHAPTERS: &str = "Chapters";
pub const ADD_CHAPTER_COMMAND: &str = "VIDEO_ADD_CHAPTER";
pub const EDIT_CHAPTERS_COMMAND: &str = "chapters.edit";
const CONVERT_TO_HSS_COMMAND: &str = "GLOBAL_CONVERT_TO_HSS";

const ROW_HEIGHT: f32 = 26.0;
const NESTED_INDENT: f32 = 16.0;
const TIME_WIDTH: f32 = 80.0;
const TIME_FIELD_WIDTH: f32 = 104.0;
const MOST_DETAILS: f32 = 0.5;

pub type SeekVideo = Arc<dyn Fn(WindowId, i64, &mut App) + Send + Sync>;
pub type ShownVideoTime = Arc<dyn Fn(WindowId, &mut App) -> Option<i64> + Send + Sync>;

/// The video of a window.
#[derive(Clone)]
pub struct ChapterVideo {
    pub seek: SeekVideo,
    /// The start of the frame shown, `None` without a video.
    pub shown_ms: ShownVideoTime,
}

#[derive(Clone)]
struct DraggedChapter {
    uid: u64,
    name: SharedString,
}

impl Render for DraggedChapter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .px(px(ThemeMetrics::SPACING[1]))
            .py(px(ThemeMetrics::SPACING[0]))
            .bg(colour_to_rgba(roles.raised()))
            .text_color(colour_to_rgba(roles.text()))
            .child(self.name.clone())
    }
}

/// The Chapters panel: the chapters of the `.hss` that its window shows, edited in place.
pub struct ChaptersPanelView {
    window: WindowId,
    pub(crate) session: Option<Entity<DocumentSessionEntity>>,
    i18n: Entity<I18nEntity>,
    video: ChapterVideo,
    /// `None` when the open file can't hold chapters.
    pub(crate) set: Option<ChapterSet>,
    rows: Vec<TreeRow>,
    pub(crate) language: String,
    read_from: Option<NativeSource>,
    pub(crate) selected: Option<Place>,
    pub(crate) cell: Option<CellField>,
    pub(crate) names: Vec<NameField>,
    names_are_old: bool,
    pub(crate) focus_handle: FocusHandle,
    scroll: ScrollHandle,
    details_scroll: ScrollHandle,
    selected_bounds: Rc<Shared<Bounds<Pixels>>>,
    session_sub: Option<Subscription>,
    flush_hook: Option<u64>,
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
    pub(crate) fn new(
        workspace: &Entity<WorkspaceEntity>,
        window: WindowId,
        i18n: Entity<I18nEntity>,
        video: ChapterVideo,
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
        let this = cx.weak_entity();
        cx.default_global::<OpenPanels>().0.insert(window, this);
        let mut view = Self {
            window,
            session: None,
            i18n,
            video,
            set: None,
            rows: Vec::new(),
            language: String::new(),
            read_from: None,
            selected: None,
            cell: None,
            names: Vec::new(),
            names_are_old: false,
            focus_handle: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            details_scroll: ScrollHandle::new(),
            selected_bounds: Rc::default(),
            session_sub: None,
            flush_hook: None,
            media_sub: None,
            _subscriptions: [document_sub, i18n_sub],
        };
        view.show_document(session, cx);
        view
    }

    pub(crate) fn t(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    fn with_arg(&self, id: &str, name: &'static str, value: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set(name, value.to_owned());
        self.i18n.read(cx).format(id, &args).into()
    }

    fn show_document(
        &mut self,
        session: Option<Entity<DocumentSessionEntity>>,
        cx: &mut Context<Self>,
    ) {
        self.settle(cx);
        self.follow_media(cx);
        if let Some((old, hook)) = self.session.as_ref().zip(self.flush_hook.take()) {
            old.update(cx, |old, _| old.remove_before_history_move_hook(hook));
        }
        self.session_sub = session.as_ref().map(|session| {
            cx.subscribe(session, |this, _, event: &DocumentSessionChanged, cx| {
                if event.diff.document {
                    this.read_chapters(cx);
                }
            })
        });
        self.flush_hook = session.as_ref().map(|session| {
            let this = cx.weak_entity();
            let keep: DraftFlushHook = Arc::new(move |session, cx| {
                let _ = this.update(cx, |this, cx| this.settle_in(session, cx));
            });
            session.update(cx, |session, _| session.add_before_history_move_hook(keep))
        });
        self.session = session;
        self.set = None;
        self.rows = Vec::new();
        self.read_from = None;
        self.selected = None;
        self.cell = None;
        self.names = Vec::new();
        self.read_chapters(cx);
    }

    fn settle_in(&mut self, session: &mut DocumentSession, cx: &mut Context<Self>) {
        self.settle_with(
            &mut |edit, _| change_chapters_of(session, &edit.name, &edit.change),
            cx,
        );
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

    pub(crate) fn read_chapters(&mut self, cx: &mut Context<Self>) {
        let session = self.session.as_ref().map(|session| session.read(cx));
        let source = session.and_then(chapter_source);
        if self.read_from.is_some() && same_source(self.read_from.as_ref(), source.as_ref()) {
            return;
        }
        self.language = session.map(names_language).unwrap_or_default();
        let set = session.and_then(chapters_in);
        let rows = set.as_ref().map(tree_rows).unwrap_or_default();
        self.read_from = source;
        if let Some((before, now)) = self.set.as_ref().zip(set.as_ref()) {
            let old: Vec<Place> = self.rows.iter().map(|row| row.place).collect();
            let is_new = |row: &&TreeRow| {
                matches!(row.place, Place::Chapter(_)) && !old.contains(&row.place)
            };
            let mut added = rows.iter().filter(is_new);
            if now.editions.len() > before.editions.len().max(1) {
                self.selected = Some(Place::Edition(now.editions.len() - 1));
            } else if let (Some(row), None) = (added.next(), added.next()) {
                self.selected = Some(row.place);
            }
        }
        let known = |place: Place| rows.iter().any(|row| row.place == place);
        self.selected = self.selected.filter(|&place| known(place));
        self.cell.take_if(|cell| !known(cell.place));
        self.set = set;
        self.rows = rows;
        self.names_are_old = true;
        self.reveal_selected();
        cx.notify();
    }

    fn reveal_selected(&self) {
        if let Some(row) = self.selected_row() {
            self.scroll.scroll_to_item(row);
        }
    }

    fn selected_row(&self) -> Option<usize> {
        let selected = self.selected?;
        self.rows.iter().position(|row| row.place == selected)
    }

    fn selected_uid(&self) -> Option<u64> {
        match self.selected? {
            Place::Chapter(uid) => Some(uid),
            Place::Edition(_) => None,
        }
    }

    fn edition_shown(&self) -> Option<usize> {
        shown_edition(self.set.as_ref()?, self.selected)
    }

    /// Whose names the details show: the selected chapter's, and its edition's.
    pub(crate) fn detail_places(&self) -> Vec<Place> {
        let chapter = self.selected_uid().map(Place::Chapter);
        let edition = self.edition_shown().map(Place::Edition);
        chapter.into_iter().chain(edition).collect()
    }

    fn select(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let keeps = self.selected == Some(place) || self.keep_typed(window, cx);
        if keeps && self.selected != Some(place) {
            self.selected = Some(place);
            self.names_are_old = true;
            self.reveal_selected();
            cx.notify();
        }
        keeps
    }

    fn select_row(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.rows.get(row).map(|row| row.place) {
            self.select(place, window, cx);
        }
    }

    /// Selects the chapter that the video is in, or the first one, if nothing is selected.
    pub(crate) fn select_one(&mut self, cx: &mut Context<Self>) {
        self.read_chapters(cx);
        if self.selected.is_none() {
            let shown_ms = Arc::clone(&self.video.shown_ms);
            let shown_ms = shown_ms(self.window, cx);
            let playing = self.set.as_ref().zip(shown_ms);
            let playing = playing.and_then(|(set, ms)| playing_at(set, ms));
            let chapters = self.rows.iter().map(|row| row.place);
            let first = chapters
                .filter(|place| matches!(place, Place::Chapter(_)))
                .min_by_key(|place| {
                    let set = self.set.as_ref();
                    set.and_then(|set| edition_of(set, *place)) != self.edition_shown()
                });
            self.selected = playing.or(first);
            self.names_are_old = true;
        }
        self.reveal_selected();
        cx.notify();
    }

    fn go_to_selected(&mut self, cx: &mut Context<Self>) {
        let row = self.selected_row().map(|row| &self.rows[row]);
        if let Some(start_ms) = row.and_then(|row| row.start_ms) {
            let (seek, window) = (Arc::clone(&self.video.seek), self.window);
            cx.defer(move |cx| seek(window, start_ms, cx));
        }
    }

    pub(crate) fn change(
        &mut self,
        name: &str,
        change: impl FnOnce(&mut ChapterSet),
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(session) = self.session.clone() else {
            return false;
        };
        let changed = change_chapters(&session, &self.t(name, cx), change, cx);
        if let Err(why) = &changed {
            chapters_not_changed(why, cx);
        }
        changed.is_ok()
    }

    fn set_start_to_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown_ms = Arc::clone(&self.video.shown_ms);
        let Some((uid, ms)) = self.selected_uid().zip(shown_ms(self.window, cx)) else {
            return;
        };
        self.edit_cell(Place::Chapter(uid), Cell::Start, window, cx);
        if let Some(field) = self.cell.as_ref().filter(|cell| cell.cell == Cell::Start) {
            field.input.update(cx, |input, cx| {
                input.set_value(chapter_time(ms), window, cx);
            });
            if self.keep_typed(window, cx) {
                window.focus(&self.focus_handle, cx);
            }
        }
    }

    fn add_chapter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.keep_typed(window, cx) {
            return;
        }
        let shown_ms = Arc::clone(&self.video.shown_ms);
        let here = shown_ms(self.window, cx);
        let Some(set) = &self.set else {
            return;
        };
        let place = self.selected.unwrap_or_else(|| default_place(set));
        let beside = self.selected_uid().and_then(|uid| chapter(set, uid));
        let mut start = here
            .or(beside.map(|chapter| nearest_ms(chapter.start_ns)))
            .unwrap_or(0);
        while let Some(there) = starting_at(set, place, start) {
            if here.is_some() {
                self.select(there, window, cx);
                return;
            }
            start += 1_000;
        }
        let edition = edition_of(set, place).unwrap_or(0);
        let number = chapters_within(set, Place::Edition(edition)) + 1;
        let number = number.to_string();
        let name = ChapterDisplay {
            title: self
                .with_arg("matroska-mux-chapter-number", "arg1", &number, cx)
                .to_string(),
            language_bcp47: self.language.clone(),
            language_legacy: None,
        };
        let video_end = self.video_end_ms(cx);
        let add = |set: &mut ChapterSet| {
            add_chapter_at(set, place, start, name);
            if set.editions[edition].ordered {
                set_ordered(set, edition, true, video_end);
            }
        };
        self.change("matroska-add-chapter", add, cx);
        window.focus(&self.focus_handle, cx);
    }

    fn video_end_ms(&self, cx: &App) -> Option<i64> {
        let timeline = video_timeline_in(self.window, cx)?;
        let last = timeline.video()?.frame_count - 1;
        timeline.frame_bounds_ms(last).map(|(_, end)| end)
    }

    fn delete_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((at, set)) = self.selected_row().zip(self.set.as_ref()) else {
            return;
        };
        let row = &self.rows[at];
        let place = row.place;
        if !can_delete(set, place) {
            return;
        }
        let within = chapters_within(set, place);
        let after = self.rows[at + 1..].iter();
        let mut after = after.filter(|next| next.depth <= row.depth);
        let beside = after.next().or_else(|| self.rows[..at].last());
        let beside = beside.map(|row| row.place);
        let (name, deleted) = match place {
            Place::Chapter(_) => ("matroska-delete-chapter", "matroska-deleted-chapter"),
            Place::Edition(_) => ("matroska-delete-edition", "matroska-deleted-edition"),
        };
        let deleted = self.with_arg(deleted, "name", &self.row_name(row, cx), cx);
        self.cell = None;
        self.names = Vec::new();
        self.names_are_old = true;
        if !self.change(name, |set| delete_at(set, place), cx) {
            return;
        }
        self.selected = match (place, beside) {
            (Place::Edition(gone), Some(Place::Edition(next))) if next > gone => {
                Some(Place::Edition(next - 1))
            }
            _ => beside,
        };
        window.focus(&self.focus_handle, cx);
        let text = if within > 0 {
            let mut args = FluentArgs::new();
            args.set("count", within);
            let i18n = self.i18n.read(cx);
            i18n.format("matroska-deleted-with-chapters", &args)
        } else {
            String::new()
        };
        if let Some(session) = self.session.clone() {
            post_undo_notice(&session, deleted, text, cx);
        }
    }

    fn move_to(
        &mut self,
        uid: u64,
        into: Option<Place>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(into) = into.filter(|_| self.keep_typed(window, cx)) {
            self.change("matroska-move-chapter", |set| move_into(set, uid, into), cx);
            self.select(Place::Chapter(uid), window, cx);
        }
    }

    fn nest_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((uid, set)) = self.selected_uid().zip(self.set.as_ref()) {
            self.move_to(uid, nests_into(set, uid), window, cx);
        }
    }

    fn move_selected_out(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((uid, set)) = self.selected_uid().zip(self.set.as_ref()) {
            self.move_to(uid, moves_out_to(set, uid), window, cx);
        }
    }

    fn step_selected(&mut self, step: Step, window: &mut Window, cx: &mut Context<Self>) {
        let uid = self.selected_uid().filter(|_| self.keep_typed(window, cx));
        let moved = uid.zip(self.set.as_ref());
        if let Some(moved) = moved.and_then(|(uid, set)| stepped(set, uid, step)) {
            self.change("matroska-move-chapter", |set| *set = moved, cx);
        }
    }

    fn edit_selected(&mut self, cell: Cell, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(place) = self.selected {
            self.edit_cell(place, cell, window, cx);
        }
    }

    fn edit_beside(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((place, cell)) = self.cell.as_ref().map(|cell| (cell.place, cell.cell)) else {
            return;
        };
        let to = match (place, cell, forward) {
            (Place::Edition(_), ..) => Cell::Name,
            (_, Cell::Start, true) | (_, Cell::Name, false) => Cell::End,
            (_, Cell::End, true) | (_, Cell::Start, false) => Cell::Name,
            (_, Cell::Name, true) | (_, Cell::End, false) => Cell::Start,
        };
        self.edit_cell(place, to, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        if keystroke.key == "escape" {
            if self.revert_typed(window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if !self.focus_handle.is_focused(window) {
            return;
        }
        let rtl = self.i18n.read(cx).right_to_left();
        let (deeper, shallower) = if rtl {
            ("left", "right")
        } else {
            ("right", "left")
        };
        let last = self.rows.len().saturating_sub(1);
        let row = self.selected_row();
        let (alt, shift) = (keystroke.modifiers.alt, keystroke.modifiers.shift);
        match keystroke.key.as_str() {
            "up" if alt => self.step_selected(Step::Up, window, cx),
            "down" if alt => self.step_selected(Step::Down, window, cx),
            key if alt && key == deeper => self.nest_selected(window, cx),
            key if alt && key == shallower => self.move_selected_out(window, cx),
            "up" => self.select_row(row.map_or(last, |row| row.saturating_sub(1)), window, cx),
            "down" => self.select_row(row.map_or(0, |row| (row + 1).min(last)), window, cx),
            "home" => self.select_row(0, window, cx),
            "end" => self.select_row(last, window, cx),
            "enter" => self.go_to_selected(cx),
            "insert" => self.add_chapter(window, cx),
            "f2" => self.edit_selected(Cell::Name, window, cx),
            "delete" => self.delete_selected(window, cx),
            "f10" if shift => self.open_selected_menu(window, cx),
            "menu" => self.open_selected_menu(window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_selected_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bounds = self.selected_bounds.get();
        self.open_menu(bounds.origin, Some(bounds), window, cx);
    }

    fn menu_rows(&self, cx: &App) -> Vec<MenuItem> {
        let item = |id: &'static str, label: &str| MenuItem::literal(id, self.t(label, cx));
        let Some((place, set)) = self.selected.zip(self.set.as_ref()) else {
            return Vec::new();
        };
        let Place::Chapter(uid) = place else {
            return vec![
                item("chapterRename", "matroska-rename-edition")
                    .icon("edit")
                    .shortcut("F2")
                    .into(),
                MenuItem::Separator,
                item("chapterDelete", "matroska-delete-edition")
                    .icon("delete")
                    .shortcut("Del")
                    .into(),
            ];
        };
        let hidden = chapter(set, uid).is_some_and(|chapter| chapter.hidden);
        let rtl = self.i18n.read(cx).right_to_left();
        let (deeper, shallower) = if rtl {
            (("move-left", "Alt+Left"), ("move-right", "Alt+Right"))
        } else {
            (("move-right", "Alt+Right"), ("move-left", "Alt+Left"))
        };
        let mut rows = vec![
            item("chapterGoTo", "matroska-go-to-chapter")
                .icon("video-seek")
                .shortcut("Enter")
                .into(),
            item("chapterStartToVideo", "matroska-chapter-start-to-video")
                .icon("video-to-start-time")
                .enabled(video_timeline_in(self.window, cx).is_some())
                .into(),
            MenuItem::Separator,
            item("chapterRename", "matroska-rename-chapter")
                .icon("edit")
                .shortcut("F2")
                .into(),
            item("chapterEditStart", "matroska-edit-chapter-start").into(),
            item("chapterEditEnd", "matroska-edit-chapter-end").into(),
            item("chapterHidden", "matroska-mux-chapter-hidden")
                .toggle(hidden)
                .into(),
            MenuItem::Separator,
            item("chapterNest", "matroska-nest-chapter")
                .icon(deeper.0)
                .shortcut(deeper.1)
                .enabled(nests_into(set, uid).is_some())
                .into(),
            item("chapterMoveOut", "matroska-move-chapter-out")
                .icon(shallower.0)
                .shortcut(shallower.1)
                .enabled(moves_out_to(set, uid).is_some())
                .into(),
            item("chapterMoveUp", "matroska-move-chapter-up")
                .icon("move-up")
                .shortcut("Alt+Up")
                .enabled(stepped(set, uid, Step::Up).is_some())
                .into(),
            item("chapterMoveDown", "matroska-move-chapter-down")
                .icon("move-down")
                .shortcut("Alt+Down")
                .enabled(stepped(set, uid, Step::Down).is_some())
                .into(),
        ];
        let editions = self.rows.iter().filter_map(|row| match row.place {
            Place::Edition(index) => Some((index, row)),
            Place::Chapter(_) => None,
        });
        let here = edition_of(set, place);
        let editions: Vec<MenuItem> = editions
            .map(|(index, row)| {
                MenuItem::literal("chapterToEdition", self.row_name(row, cx))
                    .args(json!(index))
                    .radio(here == Some(index))
                    .into()
            })
            .collect();
        if !editions.is_empty() {
            let label = "matroska-move-chapter-to-edition";
            rows.push(MenuItem::submenu("chapterEditions", label, editions));
        }
        rows.extend([
            MenuItem::Separator,
            item("chapterDelete", "matroska-delete-chapter")
                .icon("delete")
                .shortcut("Del")
                .into(),
        ]);
        rows
    }

    fn open_menu(
        &mut self,
        at: Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = self.menu_rows(cx);
        if items.is_empty() {
            return;
        }
        let panel = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(at, items).on_activate(move |id, args, window, cx| {
            let ran = panel.update(cx, |this, cx| this.run_menu_row(id, args, window, cx));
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

    fn run_menu_row(
        &mut self,
        id: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        match (id, self.selected_uid()) {
            ("chapterGoTo", _) => self.go_to_selected(cx),
            ("chapterStartToVideo", _) => self.set_start_to_video(window, cx),
            ("chapterRename", _) => self.edit_selected(Cell::Name, window, cx),
            ("chapterEditStart", _) => self.edit_selected(Cell::Start, window, cx),
            ("chapterEditEnd", _) => self.edit_selected(Cell::End, window, cx),
            ("chapterDelete", _) => self.delete_selected(window, cx),
            ("chapterNest", _) => self.nest_selected(window, cx),
            ("chapterMoveOut", _) => self.move_selected_out(window, cx),
            ("chapterMoveUp", _) => self.step_selected(Step::Up, window, cx),
            ("chapterMoveDown", _) => self.step_selected(Step::Down, window, cx),
            ("chapterHidden", Some(uid)) => self.toggle_hidden(uid, cx),
            ("chapterToEdition", Some(uid)) => {
                let edition = args.as_u64().and_then(|at| usize::try_from(at).ok());
                self.move_to(uid, edition.map(Place::Edition), window, cx);
            }
            _ => {}
        }
    }

    fn toggle_hidden(&mut self, uid: u64, cx: &mut Context<Self>) {
        let set = self.set.as_ref();
        let hidden = set
            .and_then(|set| chapter(set, uid))
            .is_some_and(|c| c.hidden);
        let name = if hidden {
            "matroska-show-chapter"
        } else {
            "matroska-hide-chapter"
        };
        let change = |set: &mut ChapterSet| change_chapter(set, uid, |c| c.hidden = !hidden);
        self.change(name, change, cx);
    }

    fn row_name(&self, row: &TreeRow, cx: &App) -> SharedString {
        if let Some(name) = &row.name {
            return name.clone().into();
        }
        let id = match row.place {
            Place::Edition(_) => "matroska-edition-number",
            Place::Chapter(_) => "matroska-mux-chapter-number",
        };
        self.with_arg(id, "arg1", &row.number.to_string(), cx)
    }

    fn cell_at(&self, place: Place, cell: Cell) -> Option<&CellField> {
        let field = self.cell.as_ref()?;
        ((field.place, field.cell) == (place, cell)).then_some(field)
    }

    fn cell_editor(&self, field: &CellField, label: &str, cx: &mut Context<Self>) -> AnyElement {
        let width = match field.cell {
            Cell::Name => None,
            Cell::Start | Cell::End => Some(px(TIME_FIELD_WIDTH)),
        };
        let editor = TextField::new("chapter-cell", &field.input)
            .aria_label(self.t(label, cx))
            .aria_description(field.refused.clone().unwrap_or_default())
            .error(field.refused.is_some());
        div()
            .when_some(width, |cell, width| cell.w(width).flex_none())
            .when(width.is_none(), |cell| cell.flex_1().min_w_0())
            .child(editor)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .capture_action(cx.listener(|this, _: &FocusNext, window, cx| {
                this.edit_beside(true, window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &FocusPrevious, window, cx| {
                this.edit_beside(false, window, cx);
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn time_cell(
        &self,
        row: &TreeRow,
        cell: Cell,
        ms: Option<i64>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let place = row.place;
        let (id, label) = match cell {
            Cell::End => ("chapter-end", "matroska-chapter-end"),
            _ => ("chapter-start", "matroska-chapter-start"),
        };
        if let Some(field) = self.cell_at(place, cell) {
            return self.cell_editor(field, label, cx);
        }
        div()
            .id(id)
            .w(px(TIME_WIDTH))
            .h_full()
            .flex()
            .items_center()
            .flex_none()
            .whitespace_nowrap()
            .font_features(tabular_figures())
            .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
            .children(ms.map(chapter_time))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if this.select(place, window, cx) && event.click_count() == 2 {
                    this.edit_cell(place, cell, window, cx);
                }
                cx.stop_propagation();
            }))
            .into_any_element()
    }

    fn render_row(
        &self,
        index: usize,
        row: &TreeRow,
        shows_ends: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let place = row.place;
        let selected = self.selected == Some(place);
        let hover = colour_to_rgba(roles.hover());
        let name = self.row_name(row, cx);
        let fault = row.fault.map(|fault| self.t(fault_text(fault), cx));
        let hidden = row
            .hidden
            .then(|| self.t("matroska-mux-chapter-hidden", cx));
        let times = [row.start_ms, row.end_ms];
        let times = times.into_iter().flatten().map(chapter_time);
        let spoken: Vec<String> = times
            .chain([name.clone()])
            .chain(hidden.clone())
            .chain(fault.clone())
            .map(Into::into)
            .collect();
        let label = match self.cell_at(place, Cell::Name) {
            Some(field) => self.cell_editor(field, "matroska-chapter-name", cx),
            None => div()
                .flex_1()
                .min_w_0()
                .truncate()
                .when(matches!(place, Place::Edition(_)), |label| {
                    label.font_weight(FontWeight::SEMIBOLD)
                })
                .child(name.clone())
                .into_any_element(),
        };
        let is_chapter = matches!(place, Place::Chapter(_));
        let indent = px(ThemeMetrics::SPACING[1] + NESTED_INDENT * row.depth as f32);
        let selected_bounds = Rc::clone(&self.selected_bounds);
        let refused = self.cell.as_ref().filter(|cell| cell.place == place);
        let refused = refused.and_then(|cell| cell.refused.clone());
        let panel = cx.entity().downgrade();
        let line = div()
            .relative()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .gap(px(ThemeMetrics::SPACING[1]))
            .px(px(ThemeMetrics::SPACING[1]))
            .ps_for(dir, indent)
            .when(is_chapter, |line| {
                line.child(self.time_cell(row, Cell::Start, row.start_ms, cx))
            })
            .when(is_chapter && shows_ends, |line| {
                line.child(self.time_cell(row, Cell::End, row.end_ms, cx))
            })
            .child(label)
            .when(fault.is_some(), |line| {
                line.child(theme_icon("notice-warning", 16.0, true, window, cx))
            })
            .when(hidden.is_some(), |line| {
                line.child(theme_icon("hide", 16.0, true, window, cx))
            });
        let item = div()
            .id(("chapter", index))
            .role(accesskit::Role::TreeItem)
            .aria_label(spoken.join(", "))
            .aria_level(row.depth + 1)
            .aria_selected(selected)
            .flex_none()
            .w_full()
            .relative()
            .when(selected, |item| {
                item.bg(colour_to_rgba(roles.select())).child(
                    canvas(
                        move |bounds, _, _| selected_bounds.set(bounds),
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
            })
            .when(selected && self.focus_handle.is_focused(window), |item| {
                item.aria_active_descendant()
            })
            .when(!selected, |item| item.hover(move |item| item.bg(hover)))
            .child(line)
            .children(refused.map(|why| {
                div()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .pb(px(ThemeMetrics::SPACING[0]))
                    .child(FieldError::new("chapter-cell-error", why))
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if this.select(place, window, cx) && event.click_count() == 2 {
                    this.edit_cell(place, Cell::Name, window, cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus_handle, cx);
                    if this.select(place, window, cx) {
                        this.open_menu(event.position, None, window, cx);
                    }
                }),
            )
            .can_drop(move |dragged, _, cx| {
                let dragged = dragged.downcast_ref::<DraggedChapter>();
                let set = panel
                    .upgrade()
                    .and_then(|panel| panel.read(cx).set.as_ref());
                dragged
                    .zip(set)
                    .is_some_and(|(dragged, set)| can_move(set, dragged.uid, place))
            })
            .drag_over::<DraggedChapter>(move |item, _, _, _| item.bg(hover))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedChapter, window, cx| {
                    this.move_to(dragged.uid, Some(place), window, cx);
                }),
            );
        match place {
            Place::Chapter(uid) if self.cell.as_ref().is_none_or(|cell| cell.place != place) => {
                item.on_drag(DraggedChapter { uid, name }, |dragged, _, _, cx| {
                    let dragged = dragged.clone();
                    cx.new(|_| dragged)
                })
                .into_any_element()
            }
            _ => item.into_any_element(),
        }
    }

    fn render_tools(&self, cx: &mut Context<Self>) -> Div {
        let has_video = video_timeline_in(self.window, cx).is_some();
        let is_chapter = self.selected_uid().is_some();
        let chapters = self.set.as_ref();
        let deletes = self
            .selected
            .zip(chapters)
            .is_some_and(|(place, set)| can_delete(set, place));
        let delete = match self.selected {
            Some(Place::Edition(_)) => "matroska-delete-edition",
            _ => "matroska-delete-chapter",
        };
        let tool = |id: &'static str, icon: &'static str, label: &str, enabled: bool| {
            ToolButton::new(id, icon, self.t(label, cx)).disabled(!enabled)
        };
        let to_video = tool(
            "chapter-start-to-video",
            "video-to-start-time",
            "matroska-chapter-start-to-video",
            is_chapter && has_video,
        );
        let go_to = tool(
            "go-to-chapter",
            "video-seek",
            "matroska-go-to-chapter",
            is_chapter && has_video,
        );
        let delete = tool("delete-chapter", "delete", delete, deletes);
        let add = Button::new("add-chapter", self.t("matroska-add-chapter", cx))
            .icon("chapter-add")
            .disabled(chapters.is_none());
        div()
            .flex()
            .flex_wrap()
            .flex_row_for(self.i18n.read(cx).direction())
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                add.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.add_chapter(window, cx);
                })),
            )
            .child(
                to_video.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.set_start_to_video(window, cx);
                })),
            )
            .child(go_to.on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.go_to_selected(cx);
            })))
            .child(
                delete.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.delete_selected(window, cx);
                })),
            )
    }

    fn switch(
        &self,
        id: &'static str,
        label: &str,
        on: bool,
        change: impl Fn(&mut Self, bool, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> CheckBox {
        let panel = cx.entity().downgrade();
        CheckBox::new(id, self.t(label, cx))
            .checked(on)
            .on_toggle(move |on, _, cx| {
                let _ = panel.update(cx, |this, cx| change(this, on, cx));
            })
    }

    fn flags(&self, place: Place, cx: &mut Context<Self>) -> Div {
        let flags = div()
            .flex()
            .flex_wrap()
            .flex_row_for(self.i18n.read(cx).direction())
            .gap_x(px(ThemeMetrics::SPACING[2]));
        let Some(set) = &self.set else {
            return flags;
        };
        match place {
            Place::Chapter(uid) => {
                let Some(chapter) = chapter(set, uid) else {
                    return flags;
                };
                let (hidden, enabled) = (chapter.hidden, chapter.enabled);
                flags
                    .child(self.switch(
                        "chapter-hidden",
                        "matroska-mux-chapter-hidden",
                        hidden,
                        move |this, _, cx| this.toggle_hidden(uid, cx),
                        cx,
                    ))
                    .child(self.switch(
                        "chapter-enabled",
                        "matroska-chapter-enabled",
                        enabled,
                        move |this, on, cx| {
                            let enable = |set: &mut ChapterSet| {
                                change_chapter(set, uid, |chapter| chapter.enabled = on);
                            };
                            this.change("matroska-change-chapter-settings", enable, cx);
                        },
                        cx,
                    ))
            }
            Place::Edition(index) => {
                let Some(edition) = set.editions.get(index) else {
                    return flags;
                };
                let (default, hidden, ordered) = (edition.default, edition.hidden, edition.ordered);
                const SETTINGS: &str = "matroska-change-edition-settings";
                flags
                    .child(
                        self.switch(
                            "edition-default",
                            "matroska-edition-default",
                            default,
                            move |this, _, cx| {
                                this.change(SETTINGS, |set| make_default(set, index), cx);
                            },
                            cx,
                        )
                        .disabled(default),
                    )
                    .child(self.switch(
                        "edition-hidden",
                        "matroska-mux-chapter-hidden",
                        hidden,
                        move |this, on, cx| {
                            let hide = |set: &mut ChapterSet| {
                                change_edition(set, index, |edition| edition.hidden = on);
                            };
                            this.change(SETTINGS, hide, cx);
                        },
                        cx,
                    ))
                    .child(self.switch(
                        "edition-ordered",
                        "matroska-edition-ordered",
                        ordered,
                        move |this, on, cx| {
                            let end = this.video_end_ms(cx);
                            let order = |set: &mut ChapterSet| set_ordered(set, index, on, end);
                            this.change(SETTINGS, order, cx);
                        },
                        cx,
                    ))
            }
        }
    }

    fn render_name(&self, at: usize, field: &NameField, cx: &mut Context<Self>) -> Div {
        let dir = self.i18n.read(cx).direction();
        let title = TextField::new(("chapter-title", at), &field.title)
            .aria_label(self.t("matroska-chapter-name", cx))
            .aria_description(field.refused.clone().unwrap_or_default());
        let language = language_box(("chapter-language", at), &field.language, cx);
        let remove = ToolButton::new(
            ("remove-language", at),
            "remove",
            self.t("matroska-remove-language", cx),
        )
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            this.remove_language(at, window, cx);
        }));
        div()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[0]))
            .child(title)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(ThemeMetrics::SPACING[0]))
                    .child(div().flex_1().min_w_0().child(language))
                    .child(remove),
            )
            .children(
                field
                    .refused
                    .clone()
                    .map(|why| FieldError::new(format!("chapter-name-error-{at}"), why)),
            )
    }

    fn render_details_of(&self, place: Place, cx: &mut Context<Self>) -> Div {
        let names = self.names.iter().enumerate();
        let names: Vec<_> = names
            .filter(|(_, field)| field.place == place)
            .map(|(at, field)| self.render_name(at, field, cx))
            .collect();
        let row = self.rows.iter().find(|row| row.place == place);
        let title = match (place, row) {
            (_, Some(row)) => self.row_name(row, cx),
            (Place::Edition(index), None) => {
                let number = (index + 1).to_string();
                self.with_arg("matroska-edition-number", "arg1", &number, cx)
            }
            (Place::Chapter(_), None) => SharedString::default(),
        };
        let fault = row.and_then(|row| row.fault);
        let (add_id, error_id) = match place {
            Place::Chapter(_) => ("add-chapter-language", "chapter-fault"),
            Place::Edition(_) => ("add-edition-language", "edition-fault"),
        };
        let add = Button::new(add_id, self.t("matroska-add-language", cx))
            .icon("add")
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.add_language(place, window, cx);
            }));
        div()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                div()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                    .child(title),
            )
            .children(fault.map(|fault| FieldError::new(error_id, self.t(fault_text(fault), cx))))
            .child(self.flags(place, cx))
            .children(names)
            .child(
                div()
                    .flex()
                    .flex_row_for(self.i18n.read(cx).direction())
                    .child(add),
            )
    }

    fn render_details(&self, cx: &mut Context<Self>) -> Option<Div> {
        let parts: Vec<_> = self
            .detail_places()
            .into_iter()
            .map(|place| self.render_details_of(place, cx))
            .collect();
        if parts.is_empty() {
            return None;
        }
        let content = div()
            .id("chapter-details")
            .max_h_full()
            .overflow_y_scroll()
            .track_scroll(&self.details_scroll)
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .pt(px(ThemeMetrics::SPACING[1]))
            .children(parts);
        let area = div()
            .flex()
            .flex_col()
            .flex_none()
            .max_h(relative(MOST_DETAILS))
            .border_t_1()
            .border_color(colour_to_rgba(active_theme(cx).roles.line()));
        let bar = ScrollBar::vertical("chapter-details-bar", &self.details_scroll);
        Some(scroll_area(area, content, bar))
    }

    fn render_list(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let has_end = self.rows.iter().any(|row| row.end_ms.is_some());
        let edits_end = self.cell.as_ref().is_some_and(|c| c.cell == Cell::End);
        let rows: Vec<_> = self
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_row(index, row, has_end || edits_end, window, cx))
            .collect();
        let list = div()
            .id("chapters-list")
            .role(accesskit::Role::Tree)
            .aria_label(self.t("matroska-mux-chapters-title", cx))
            .track_focus(&self.focus_handle)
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
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> Div {
        let needs_hss = self.set.is_none() && self.session.is_some();
        let text = if needs_hss {
            "matroska-mux-chapters-need-hss"
        } else {
            "matroska-mux-chapters-empty"
        };
        let convert = needs_hss.then(|| {
            Button::new("chapters-convert-to-hss", self.t("hss-offer-convert", cx))
                .icon("convert-to-hss")
                .on_click(|_: &ClickEvent, window, cx| run(CONVERT_TO_HSS_COMMAND, window, cx))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .items_center()
            .justify_center()
            .track_focus(&self.focus_handle)
            .child(
                EmptyStateView::new(self.t(text, cx))
                    .with_icon("chapters")
                    .when_some(convert, EmptyStateView::with_button),
            )
    }
}

fn run(command: &str, window: &mut Window, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx);
}

pub fn chapters_not_changed(why: &ChaptersNotChanged, cx: &mut App) {
    let i18n = cx.try_global::<I18nHandle>();
    let title = i18n.map(|i18n| {
        i18n.0
            .read(cx)
            .get("matroska-chapters-not-changed")
            .into_owned()
    });
    let reason = why_not_changed(why, cx);
    log_notice(cx, LogSeverity::Warning, title.unwrap_or_default(), reason);
}

pub(crate) fn why_not_changed(why: &ChaptersNotChanged, cx: &App) -> SharedString {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return SharedString::default();
    };
    let i18n = i18n.0.read(cx);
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
    reason.into()
}

/// A chapter's time to the millisecond, as the panel shows it.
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
        if std::mem::take(&mut self.names_are_old) {
            self.read_names(window, cx);
        }
        let mut key_context = KeyContext::default();
        key_context.add("ChaptersPanel");
        if self.cell.is_some() {
            key_context.add(TAKES_ESCAPE_KEY_CONTEXT);
        }
        let body = if self.rows.is_empty() {
            self.render_empty(cx)
        } else {
            self.render_list(window, cx)
        };
        let content = div()
            .id("chapters-panel")
            .key_context(key_context)
            .on_key_down(cx.listener(Self::on_key_down))
            .size_full()
            .p(panel_padding_px())
            .text_align_for(self.i18n.read(cx).direction())
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(active_theme(cx).roles.text()))
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(self.render_tools(cx))
            .child(body)
            .children(self.render_details(cx));
        control_scope(div()).size_full().child(content)
    }
}

/// Registers the Chapters panel.
pub struct ChaptersPanelRegistration {
    pub video: ChapterVideo,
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
        let (i18n, video) = (i18n.clone(), self.video.clone());
        let window = panel_window(window, cx);
        let entity = cx.new(|cx| ChaptersPanelView::new(&workspace, window, i18n, video, cx));
        DockPanelEntry::new(meta, entity)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui::{TestAppContext, VisualTestContext};
    use hikari_document::SubtitleDocument;
    use hikari_hss_session::open_hss_file;
    use hikari_shell::{install_shell_globals, register_shell_window};

    use super::*;
    use crate::chapters::all_chapter_rows;

    const SOURCE: &str = "HikariSub Source 1\nlanguage: en\n\n[style Default]\nfont: 72 Arial\n\n\
        @aaaaaaaa 1 2\nstyle: Default\n> Own\n\n[chapter dddddddd] 1:00\nname: Opening\n\n\
        [chapter eeeeeeee] 2:00\nname: Part A\n";

    struct Opened<'a> {
        seeks: Arc<AtomicUsize>,
        panel: Entity<ChaptersPanelView>,
        session: Entity<DocumentSessionEntity>,
        cx: &'a mut VisualTestContext,
    }

    impl Opened<'_> {
        fn press(&mut self, keys: &str) {
            self.cx.simulate_keystrokes(keys);
            self.cx.run_until_parked();
        }

        fn type_over(&mut self, text: &str) {
            self.cx.simulate_input(text);
            self.cx.run_until_parked();
        }

        fn chapters(&self) -> Vec<(i64, usize, String)> {
            let set = self
                .session
                .read_with(self.cx, |session, _| chapters_in(session));
            let rows = all_chapter_rows(&set.expect("a .hss")).into_iter();
            rows.map(|row| (row.start_ms, row.depth, row.name.unwrap_or_default()))
                .collect()
        }

        fn undo(&mut self) {
            let undone = self.session.update(self.cx, |session, cx| session.undo(cx));
            assert!(undone);
            self.cx.run_until_parked();
        }

        fn refused(&self) -> bool {
            self.panel.read_with(self.cx, |panel, _| {
                panel
                    .cell
                    .as_ref()
                    .is_some_and(|cell| cell.refused.is_some())
            })
        }
    }

    fn open(cx: &mut TestAppContext) -> Opened<'_> {
        let (workspace, i18n) = cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
            hikari_shell::controls::bind_control_keys(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            (workspace, i18n)
        });
        let seeks = Arc::new(AtomicUsize::new(0));
        let sought = Arc::clone(&seeks);
        let video = ChapterVideo {
            seek: Arc::new(move |_, _, _| {
                sought.fetch_add(1, Ordering::Relaxed);
            }),
            shown_ms: Arc::new(|_, _| Some(90_000)),
        };
        let shown = workspace.clone();
        let (panel, cx) = cx.add_window_view(|window, cx| {
            let window = register_shell_window(window, cx);
            ChaptersPanelView::new(&shown, window, i18n, video, cx)
        });
        let file = open_hss_file(SOURCE.as_bytes(), Path::new("ep01.hss"), None);
        let session = workspace.update(cx, |workspace, cx| {
            let id = workspace.create_unsaved(SubtitleDocument::new(file.document), cx);
            workspace.session_entity(id).expect("the document")
        });
        cx.update(|window, cx| {
            panel.update(cx, |panel, cx| {
                panel.show_document(Some(session.clone()), cx);
                panel.select_row(0, window, cx);
                window.focus(&panel.focus_handle, cx);
            });
        });
        cx.run_until_parked();
        Opened {
            seeks,
            panel,
            session,
            cx,
        }
    }

    fn row(start: i64, depth: usize, name: &str) -> (i64, usize, String) {
        (start, depth, name.to_owned())
    }

    #[gpui::test]
    fn a_chapter_is_edited_in_its_row_and_a_bad_time_stays_out(cx: &mut TestAppContext) {
        let mut open = open(cx);
        let opened = [row(60_000, 0, "Opening"), row(120_000, 0, "Part A")];
        assert_eq!(open.chapters(), opened);

        open.press("f2");
        open.type_over("Song");
        open.press("tab");
        open.type_over("1:99");
        open.press("enter");
        assert!(open.refused());
        let renamed = [row(60_000, 0, "Song"), row(120_000, 0, "Part A")];
        assert_eq!(open.chapters(), renamed);
        open.press("escape");
        assert!(!open.refused());
        assert_eq!(open.chapters(), renamed);

        open.press("f2");
        open.type_over("Opening theme");
        open.press("enter");
        assert_eq!(open.chapters()[0].2, "Opening theme");
        assert_eq!(open.seeks.load(Ordering::Relaxed), 0);
        open.press("enter");
        assert_eq!(open.seeks.load(Ordering::Relaxed), 1);
        open.undo();

        open.press("down alt-right");
        let nested = [row(60_000, 0, "Song"), row(120_000, 1, "Part A")];
        assert_eq!(open.chapters(), nested);
        open.press("insert");
        let added = open.chapters();
        assert_eq!(added.len(), 3);
        assert_eq!((added[1].0, added[1].1), (90_000, 1));
        open.press("delete");
        assert_eq!(open.chapters(), nested);
        open.press("home delete");
        assert_eq!(open.chapters(), []);

        for _ in 0..4 {
            open.undo();
        }
        assert_eq!(open.chapters(), renamed);
        open.undo();
        assert_eq!(open.chapters(), opened);
    }

    #[gpui::test]
    fn the_video_time_is_refused_where_the_chapter_would_end_first(cx: &mut TestAppContext) {
        let mut open = open(cx);
        let set_start = |open: &mut Opened<'_>| {
            open.panel.clone().update_in(open.cx, |panel, window, cx| {
                panel.set_start_to_video(window, cx);
            });
            open.cx.run_until_parked();
        };
        open.press("f2 shift-tab");
        open.type_over("1:20");
        open.press("enter");
        set_start(&mut open);
        assert!(open.refused());
        assert_eq!(open.chapters()[0].0, 60_000);
        open.press("escape down");
        set_start(&mut open);
        assert!(!open.refused());
        assert_eq!(open.chapters()[1], row(90_000, 0, "Part A"));
    }

    #[gpui::test]
    fn a_name_that_was_only_looked_at_stays_as_the_file_has_it(cx: &mut TestAppContext) {
        let mut open = open(cx);
        let untidy = |set: &mut ChapterSet| {
            set.editions[0].atoms[0].displays[0].language_bcp47 = "EN-us".to_owned();
        };
        let session = open.session.clone();
        open.cx
            .update(|_, cx| change_chapters(&session, "Untidy", untidy, cx).unwrap());
        open.cx.run_until_parked();
        let before = open
            .session
            .read_with(open.cx, |session, _| session.session().content_id());
        open.press("down up");
        let after = open
            .session
            .read_with(open.cx, |session, _| session.session().content_id());
        assert_eq!(after, before);
    }

    #[gpui::test]
    fn typed_names_are_kept_before_a_save_and_added_to_the_right_language(cx: &mut TestAppContext) {
        let mut open = open(cx);
        open.press("f2");
        open.type_over("Typed");
        open.session
            .update(open.cx, |session, cx| session.commit_pending_edits(cx));
        open.cx.run_until_parked();
        assert_eq!(open.chapters()[0].2, "Typed");

        let place = open.panel.read_with(open.cx, |panel, _| panel.selected);
        let place = place.expect("a chapter");
        open.panel.clone().update_in(open.cx, |panel, window, cx| {
            panel.add_language(place, window, cx);
        });
        open.type_over("オープニング");
        open.panel.clone().update_in(open.cx, |panel, window, cx| {
            let language = panel.names[1].language.clone();
            language.update(cx, |language, cx| language.set_value("en", window, cx));
            assert!(!panel.keep_typed(window, cx), "English has a name");
            language.update(cx, |language, cx| language.set_value("JA", window, cx));
            assert!(panel.keep_typed(window, cx));
        });
        open.cx.run_until_parked();
        let names = |open: &Opened<'_>| {
            let set = open
                .session
                .read_with(open.cx, |session, _| chapters_in(session));
            let atoms = set.expect("a .hss").editions.remove(0).atoms;
            let names = atoms[0].displays.iter();
            names
                .map(|name| (name.language_bcp47.clone(), name.title.clone()))
                .collect::<Vec<_>>()
        };
        let name = |language: &str, title: &str| (language.to_owned(), title.to_owned());
        let both = [name("en", "Typed"), name("ja", "オープニング")];
        assert_eq!(names(&open), both);

        open.panel.clone().update_in(open.cx, |panel, window, cx| {
            let english = panel.names[0].title.clone();
            english.update(cx, |english, cx| english.set_value("", window, cx));
            assert!(panel.keep_typed(window, cx));
        });
        open.cx.run_until_parked();
        assert_eq!(names(&open), both[1..]);
    }
}
