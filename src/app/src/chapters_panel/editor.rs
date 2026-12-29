use std::rc::Rc;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, ClickEvent, Context, Div, Entity,
    FocusHandle, Global, KeyDownEvent, Render, ScrollHandle, SharedString, Subscription,
    WeakEntity, Window, accesskit, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::{ChapterDisplay, ChapterSet};
use hikari_matroska::mux::languages::canonical_language_tag;
use hikari_mkv_panel::chapter_draft::{
    ChapterDraft, DraftFault, DraftRow, Place, from_ms, parse_time,
};
use hikari_mkv_panel::chapters::{
    change_chapters, chapters_in, drop_empty_names, names_language, nearest_ms,
};
use hikari_mkv_panel::{chapter_time, chapters_not_changed};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, CheckBox, FooterRole, ScrollBar, TextField};
use hikari_shell::{
    DocumentSessionEntity, FramedView, I18nHandle, LocaleChanged, MediaSessionChanged,
    UnappliedWork, WorkspaceChanged, WorkspaceHandle, active_theme, ask_before_close,
    media_session_in, program_direction, set_window_title,
};

use super::import::{counted, nearest_end, nearest_start, video_timeline_in};
use super::tr;
use crate::lifecycle::dialog_window::{
    self, DialogChrome, DialogSpec, check_box, close_window, danger_button, dialog_chrome,
    field_box, footer, icon_text_button, open_dialog, palette, plain_button, primary_button, row,
    scroll_list, section_label, tr_args,
};
use crate::mux::language_box;

const TREE_WIDTH: f32 = 340.0;
const TREE_INDENT: f32 = 16.0;
const TREE_ROW_HEIGHT: f32 = 26.0;
const FIELD_LABEL_WIDTH: f32 = 90.0;
const TIME_FIELD_WIDTH: f32 = 140.0;

struct NameFields {
    title: Entity<InputState>,
    language: Entity<InputState>,
}

#[derive(Default)]
struct Fields {
    start: Option<Entity<InputState>>,
    end: Option<Entity<InputState>>,
    names: Vec<NameFields>,
    subscriptions: Vec<Subscription>,
}

struct Asking {
    what: Bulk,
    value: Entity<InputState>,
    _changed: Subscription,
}

enum Question {
    Leave(Next),
    Replace(Next),
    DeleteEdition,
}

#[derive(Clone)]
enum Next {
    Close,
    Edit(WindowId, Entity<DocumentSessionEntity>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bulk {
    Renumber,
    Shift,
}

#[derive(Clone)]
struct DraggedChapter {
    uid: u64,
    name: SharedString,
}

impl Render for DraggedChapter {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        div()
            .px(px(8.0))
            .py(px(4.0))
            .bg(p.raised)
            .text_color(p.text)
            .child(self.name.clone())
    }
}

pub(super) struct ChapterEditor {
    window: WindowId,
    host: AnyWindowHandle,
    session: Entity<DocumentSessionEntity>,
    opened: ChapterSet,
    draft: ChapterDraft,
    language: String,
    selected: Place,
    fields: Fields,
    asking: Option<Asking>,
    question: Option<Question>,
    titled: SharedString,
    media_changed: Option<Subscription>,
    focus: FocusHandle,
    tree_focus: FocusHandle,
    scroll: ScrollHandle,
}

const WINDOW_ID: &str = "chapterEditor";

struct OpenEditor(WeakEntity<ChapterEditor>);

impl Global for OpenEditor {}

pub(super) struct EditedChapters;

impl EditedChapters {
    fn editor_of(document: DocumentId, cx: &App) -> Option<Entity<ChapterEditor>> {
        let editor = cx.try_global::<OpenEditor>()?.0.upgrade()?;
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let session = workspace.session_entity(document)?;
        (editor.read(cx).session == session).then_some(editor)
    }
}

impl UnappliedWork for EditedChapters {
    fn has_pending(&self, document: DocumentId, cx: &App) -> bool {
        Self::editor_of(document, cx).is_some_and(|editor| editor.read(cx).is_changed(cx))
    }

    fn apply(&self, document: DocumentId, cx: &mut App) -> bool {
        Self::editor_of(document, cx)
            .is_none_or(|editor| editor.update(cx, ChapterEditor::apply_before_closing))
    }

    fn discard(&self, document: DocumentId, cx: &mut App) {
        if let Some(editor) = Self::editor_of(document, cx) {
            editor.update(cx, ChapterEditor::start_over);
        }
    }
}

pub(crate) fn open(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let opened = dialog_window::handle(WINDOW_ID, cx)
        .and_then(|opened| FramedView::<ChapterEditor>::in_window(opened, cx));
    if let Some(opened) = opened {
        let _ = opened.update(cx, |editor, gpui_window, cx| {
            gpui_window.activate_window();
            editor.show_for(window, session, gpui_window, cx);
        });
        return;
    }
    let spec = DialogSpec {
        id: WINDOW_ID,
        title: window_title(&session, cx).unwrap_or_default(),
        width: 860.0,
        height: 560.0,
        resizable: true,
        closable: true,
        activate: true,
    };
    open_dialog(spec, cx, move |gpui_window, cx| {
        ChapterEditor::new(window, session, gpui_window, cx)
    });
}

fn window_title(session: &Entity<DocumentSessionEntity>, cx: &App) -> Option<SharedString> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let name = workspace.name(workspace.document_of(session)?);
    let name = name.unwrap_or_else(|| tr("documents-untitled", cx).to_string());
    Some(tr_args(
        cx,
        "matroska-edit-chapters-title-of",
        &[("name", name)],
    ))
}

impl ChapterEditor {
    fn new(
        window: WindowId,
        session: Entity<DocumentSessionEntity>,
        gpui_window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let editor = cx.entity().downgrade();
        ask_before_close(gpui_window, cx, move |window, cx| {
            let may_close = editor.update(cx, |this, cx| this.may_close(window, cx));
            may_close.unwrap_or(true)
        });
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) {
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify())
                .detach();
        }
        if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) {
            cx.subscribe_in(
                &workspace,
                gpui_window,
                |this, _, _: &WorkspaceChanged, window, cx| {
                    if this.is_open(cx) || this.is_changed(cx) {
                        cx.notify();
                    } else {
                        close_window(window);
                    }
                },
            )
            .detach();
        }
        cx.set_global(OpenEditor(cx.weak_entity()));
        let mut editor = Self {
            window,
            host: gpui_window.window_handle(),
            session: session.clone(),
            opened: ChapterSet::default(),
            draft: ChapterDraft::new(ChapterSet::default()),
            language: String::new(),
            selected: Place::Edition(0),
            fields: Fields::default(),
            asking: None,
            question: None,
            titled: SharedString::default(),
            media_changed: None,
            focus: cx.focus_handle(),
            tree_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
        };
        editor.show(window, session, gpui_window, cx);
        editor
    }

    fn show(
        &mut self,
        window: WindowId,
        session: Entity<DocumentSessionEntity>,
        gpui_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.follow_video_of(window, cx);
        self.language = names_language(session.read(cx));
        self.session = session;
        self.read_file(cx);
        gpui_window.focus(&self.tree_focus, cx);
        let first = self.draft.rows().get(1).map(|row| row.place);
        self.select(first.unwrap_or(Place::Edition(0)), gpui_window, cx);
    }

    fn read_file(&mut self, cx: &App) {
        self.opened = chapters_in(self.session.read(cx)).unwrap_or_default();
        self.draft = ChapterDraft::new(self.opened.clone());
        self.selected = Place::Edition(0);
        self.fields = Fields::default();
        self.asking = None;
        self.question = None;
    }

    fn start_over(&mut self, cx: &mut Context<Self>) {
        self.read_file(cx);
        let (host, editor) = (self.host, cx.weak_entity());
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, gpui_window, cx| {
                editor.update(cx, |this, cx| {
                    this.show(this.window, this.session.clone(), gpui_window, cx);
                })
            });
        });
    }

    fn apply_before_closing(&mut self, cx: &mut Context<Self>) -> bool {
        self.asking = None;
        if self.is_changed(cx) && self.file_has_newer(cx) {
            self.question = Some(Question::Replace(Next::Close));
        } else if self.store(cx) {
            self.start_over(cx);
            return true;
        }
        cx.notify();
        let host = self.host;
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, gpui_window, _| gpui_window.activate_window());
        });
        false
    }

    fn follow_video_of(&mut self, window: WindowId, cx: &mut Context<Self>) {
        self.window = window;
        self.media_changed = media_session_in(window, cx).map(|media| {
            cx.subscribe(&media, |_, _, event: &MediaSessionChanged, cx| {
                if event.timeline_changed {
                    cx.notify();
                }
            })
        });
    }

    fn show_for(
        &mut self,
        window: WindowId,
        session: Entity<DocumentSessionEntity>,
        gpui_window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if session == self.session && self.is_changed(cx) {
            self.follow_video_of(window, cx);
            cx.notify();
        } else {
            self.leave(Next::Edit(window, session), gpui_window, cx);
        }
    }

    fn is_changed(&self, cx: &App) -> bool {
        self.draft.is_changed() || self.has_unread_time(cx)
    }

    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let changed = self.is_changed(cx);
        if changed {
            self.put_question(Question::Leave(Next::Close), window, cx);
        }
        !changed
    }

    fn leave(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_changed(cx) {
            self.put_question(Question::Leave(next), window, cx);
        } else {
            self.go_on(next, window, cx);
        }
    }

    fn go_on(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        match next {
            Next::Close => close_window(window),
            Next::Edit(of, session) => self.show(of, session, window, cx),
        }
    }

    fn put_question(&mut self, question: Question, window: &mut Window, cx: &mut Context<Self>) {
        self.asking = None;
        self.question = Some(question);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn select(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = place;
        if matches!(self.question, Some(Question::DeleteEdition)) {
            self.question = None;
        }
        self.read_fields(window, cx);
        let rows = self.draft.rows();
        if let Some(at) = rows.iter().position(|row| row.place == place) {
            self.scroll.scroll_to_item(at);
        }
        cx.notify();
    }

    fn read_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut fields = Fields::default();
        let mut field = |text: String, cx: &mut Context<Self>| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(text));
            let changed = cx.subscribe(&input, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.write_fields(cx);
                }
            });
            fields.subscriptions.push(changed);
            input
        };
        let (mut start, mut end) = (None, None);
        if let Place::Chapter(uid) = self.selected
            && let Some(chapter) = self.draft.chapter(uid)
        {
            let time = |ns| chapter_time(nearest_ms(ns)).to_string();
            start = Some(field(time(chapter.start_ns), cx));
            end = Some(field(chapter.end_ns.map(time).unwrap_or_default(), cx));
        }
        let names: Vec<NameFields> = self
            .draft
            .names(self.selected)
            .iter()
            .map(|name| NameFields {
                title: field(name.title.clone(), cx),
                language: field(name.language_bcp47.clone(), cx),
            })
            .collect();
        (fields.start, fields.end, fields.names) = (start, end, names);
        self.fields = fields;
    }

    fn write_fields(&mut self, cx: &mut Context<Self>) {
        let time = |field: &Option<Entity<InputState>>| {
            let text = field.as_ref()?.read(cx).value().to_string();
            Some((text.trim().is_empty(), parse_time(&text)))
        };
        let (start, end) = (time(&self.fields.start), time(&self.fields.end));
        let names: Vec<ChapterDisplay> = self
            .fields
            .names
            .iter()
            .map(|name| {
                let raw = name.language.read(cx).value();
                let tag = raw.trim();
                let language_bcp47 = canonical_language_tag(tag).unwrap_or_else(|| tag.to_owned());
                ChapterDisplay {
                    title: name.title.read(cx).value().to_string(),
                    language_bcp47,
                    language_legacy: None,
                }
            })
            .collect();
        self.draft.names_mut(self.selected, |kept| *kept = names);
        if let Place::Chapter(uid) = self.selected {
            self.draft.change_chapter(uid, |chapter| {
                if let Some((_, Some(start))) = start {
                    chapter.start_ns = from_ms(start);
                }
                match end {
                    Some((true, _)) => chapter.end_ns = None,
                    Some((_, Some(end))) => chapter.end_ns = Some(from_ms(end)),
                    _ => {}
                }
            });
        }
        cx.notify();
    }

    fn has_unread_time(&self, cx: &App) -> bool {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let no_time = |field: &Option<Entity<InputState>>, may_be_empty: bool| {
            field.as_ref().is_some_and(|field| {
                let text = text(field);
                !(may_be_empty && text.trim().is_empty()) && parse_time(&text).is_none()
            })
        };
        no_time(&self.fields.start, false) || no_time(&self.fields.end, true)
    }

    fn unread_field(&self, cx: &App) -> Option<&'static str> {
        if self.has_unread_time(cx) {
            return Some("matroska-chapter-time-not-read");
        }
        let bad_tag = |name: &NameFields| {
            let tag = name.language.read(cx).value();
            canonical_language_tag(tag.trim()).is_none()
        };
        let bad = self.fields.names.iter().any(bad_tag);
        bad.then_some("matroska-chapter-language-not-read")
    }

    fn fault(&self, cx: &App) -> Option<(Option<Place>, SharedString)> {
        if let Some(why) = self.unread_field(cx) {
            return Some((None, tr(why, cx)));
        }
        let (place, fault) = self.draft.fault()?;
        let text = match fault {
            DraftFault::EndsAtOrBeforeItsStart => "matroska-chapter-ends-before-start",
            DraftFault::NoEndInOrderedEdition => "matroska-chapter-needs-end",
            DraftFault::TwoNamesInOneLanguage => "matroska-chapter-two-names",
        };
        Some((Some(place), tr(text, cx)))
    }

    fn change(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Self) -> Option<Place>,
    ) {
        if self.unread_field(cx).is_some() {
            return;
        }
        let place = change(self).unwrap_or(self.selected);
        self.select(place, window, cx);
    }

    fn add_chapter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let beside = match self.selected {
            Place::Chapter(uid) => self.draft.chapter(uid).map(|c| nearest_ms(c.start_ns)),
            Place::Edition(_) => None,
        };
        let here = crate::window_media::for_window(self.window, cx, |cx| {
            crate::window_media::window_video_panel(cx)
                .is_some()
                .then(|| i64::from(super::position_ms(cx)))
        });
        let here = here.flatten();
        let mut start = here.or(beside).unwrap_or(0);
        while let Some(there) = self.draft.starting_at(self.selected, start) {
            if here.is_some() {
                self.change(window, cx, |_| Some(there));
                return;
            }
            start += 1_000;
        }
        let edition = self.selected_edition();
        let rows = self.draft.rows();
        let in_edition = rows
            .iter()
            .skip_while(|row| row.place != Place::Edition(edition))
            .skip(1)
            .take_while(|row| matches!(row.place, Place::Chapter(_)));
        let mut args = FluentArgs::new();
        args.set("arg1", in_edition.count() + 1);
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        let name = ChapterDisplay {
            title: i18n.format("matroska-mux-chapter-number", &args),
            language_bcp47: self.language.clone(),
            language_legacy: None,
        };
        self.change(window, cx, |this| {
            Some(this.draft.add_chapter(this.selected, start, name))
        });
    }

    fn ask_or_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chapters_in_selected_edition() > 0 && self.draft.set().editions.len() > 1 {
            self.put_question(Question::DeleteEdition, window, cx);
        } else {
            self.delete(window, cx);
        }
    }

    fn chapters_in_selected_edition(&self) -> usize {
        let after = self.draft.rows().into_iter();
        let after = after.skip_while(|row| row.place != self.selected).skip(1);
        let is_edition = matches!(self.selected, Place::Edition(_));
        after
            .take_while(|row| is_edition && matches!(row.place, Place::Chapter(_)))
            .count()
    }

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.draft.rows();
        let at = rows.iter().position(|row| row.place == self.selected);
        if !self.draft.delete(self.selected) {
            return;
        }
        let rows = self.draft.rows();
        let next = at.map(|at| at.min(rows.len().saturating_sub(1)));
        let next = next.and_then(|at| rows.get(at)).map(|row| row.place);
        window.focus(&self.tree_focus, cx);
        self.select(next.unwrap_or(Place::Edition(0)), window, cx);
    }

    fn move_selected(&mut self, out: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Place::Chapter(uid) = self.selected else {
            return;
        };
        let into = if out {
            self.draft.moves_out_to(uid)
        } else {
            self.draft.nests_into(uid)
        };
        if let Some(into) = into {
            self.change(window, cx, |this| {
                this.draft.move_into(uid, into);
                None
            });
        }
    }

    fn selected_edition(&self) -> usize {
        let mut edition = 0;
        for row in self.draft.rows() {
            if let Place::Edition(index) = row.place {
                edition = index;
            }
            if row.place == self.selected {
                break;
            }
        }
        edition
    }

    fn ask(&mut self, what: Bulk, window: &mut Window, cx: &mut Context<Self>) {
        let text = match what {
            Bulk::Renumber => {
                let mut args = FluentArgs::new();
                args.set("arg1", "{n}");
                let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
                i18n.format("matroska-mux-chapter-number", &args)
            }
            Bulk::Shift => "0:00:00.000".to_owned(),
        };
        let value = cx.new(|cx| {
            let mut value = InputState::new(window, cx).default_value(text);
            value.focus(window, cx);
            value.select_all(window, cx);
            value
        });
        let changed = cx.subscribe(&value, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.asking = Some(Asking {
            what,
            value,
            _changed: changed,
        });
        cx.notify();
    }

    fn shift_fault(&self, cx: &App) -> Option<&'static str> {
        let asking = self.asking.as_ref()?;
        if asking.what != Bulk::Shift {
            return None;
        }
        match signed_time(&asking.value.read(cx).value()) {
            None => Some("matroska-chapter-time-not-read"),
            Some(by) if !self.draft.can_shift(by) => Some("matroska-chapters-shift-too-far"),
            Some(_) => None,
        }
    }

    fn cannot_apply(&self, cx: &App) -> bool {
        self.shift_fault(cx).is_some() || self.unread_field(cx).is_some()
    }

    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asking) = &self.asking else {
            return;
        };
        if self.cannot_apply(cx) {
            return;
        }
        let text = asking.value.read(cx).value().to_string();
        let shift = signed_time(&text);
        let what = asking.what;
        let edition = self.selected_edition();
        self.asking = None;
        window.focus(&self.tree_focus, cx);
        self.change(window, cx, |this| {
            match (what, shift) {
                (Bulk::Renumber, _) => this.draft.renumber(edition, &text, &this.language),
                (Bulk::Shift, Some(by)) => this.draft.shift(by),
                (Bulk::Shift, None) => {}
            }
            None
        });
    }

    fn snap(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let timeline = video_timeline_in(self.window, cx);
        self.change(window, cx, |this| {
            if let Some(timeline) = timeline {
                let start_of = |ms| nearest_start(&timeline, ms);
                this.draft.snap(start_of, |ms| nearest_end(&timeline, ms));
            }
            None
        });
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.question.take().is_some() || self.asking.take().is_some() {
            window.focus(&self.tree_focus, cx);
            cx.notify();
        } else {
            self.leave(Next::Close, window, cx);
        }
    }

    fn enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match &self.question {
            Some(Question::Leave(next)) => {
                let next = next.clone();
                self.save(next, window, cx);
            }
            Some(Question::Replace(_) | Question::DeleteEdition) => {}
            None if self.asking.is_some() => self.answer(window, cx),
            None => self.save(Next::Close, window, cx),
        }
    }

    fn can_save(&self, cx: &App) -> bool {
        self.asking.is_none() && self.fault(cx).is_none() && self.is_open(cx)
    }

    fn save(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_save(cx) {
            return;
        }
        if !self.draft.is_changed() {
            self.go_on(next, window, cx);
        } else if self.file_has_newer(cx) {
            self.put_question(Question::Replace(next), window, cx);
        } else {
            self.write(next, window, cx);
        }
    }

    fn file_has_newer(&self, cx: &App) -> bool {
        chapters_in(self.session.read(cx)).unwrap_or_default() != self.opened
    }

    fn write(&mut self, next: Next, window: &mut Window, cx: &mut Context<Self>) {
        if self.store(cx) {
            self.go_on(next, window, cx);
        }
    }

    fn store(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_save(cx) {
            return false;
        }
        let mut set = self.draft.clone().into_set();
        drop_empty_names(&mut set);
        let name = tr("matroska-edit-chapters-title", cx);
        let stored = change_chapters(&self.session, &name, |open| *open = set, cx);
        if let Err(why) = &stored {
            self.question = None;
            chapters_not_changed(why, cx);
            cx.notify();
        }
        stored.is_ok()
    }

    fn is_open(&self, cx: &App) -> bool {
        cx.try_global::<WorkspaceHandle>().is_some_and(|workspace| {
            let workspace = workspace.0.read(cx);
            workspace.document_of(&self.session).is_some()
        })
    }

    fn on_tree_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.draft.rows();
        let at = rows.iter().position(|row| row.place == self.selected);
        let at = at.unwrap_or(0);
        let to = match (event.keystroke.key.as_str(), event.keystroke.modifiers.alt) {
            ("right", true) => return self.move_selected(false, window, cx),
            ("left", true) => return self.move_selected(true, window, cx),
            ("delete", _) => return self.ask_or_delete(window, cx),
            ("up", _) => at.saturating_sub(1),
            ("down", _) => at + 1,
            ("home", _) => 0,
            ("end", _) => rows.len() - 1,
            _ => return,
        };
        if let Some(row) = rows.get(to) {
            self.change(window, cx, |_| Some(row.place));
        }
        cx.stop_propagation();
    }

    fn row_name(&self, item: &DraftRow, cx: &App) -> SharedString {
        if let Some(name) = item.name.clone().filter(|name| !name.is_empty()) {
            return name.into();
        }
        let id = match item.place {
            Place::Edition(_) => "matroska-edition-number",
            Place::Chapter(_) => "matroska-mux-chapter-number",
        };
        let mut args = FluentArgs::new();
        args.set("arg1", item.number);
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        i18n.format(id, &args).into()
    }

    fn tree_row(
        &self,
        index: usize,
        item: &DraftRow,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = palette(cx);
        let place = item.place;
        let selected = place == self.selected;
        let chosen = active_theme(cx).roles.select().to_hsla();
        let name = self.row_name(item, cx);
        let time = item.start_ms.map(chapter_time);
        let spoken = match &time {
            Some(time) => SharedString::from(format!("{time}, {name}")),
            None => name.clone(),
        };
        let indent = px(8.0 + TREE_INDENT * item.depth as f32);
        let rtl = program_direction(cx).is_rtl();
        let accepts = cx.entity().downgrade();
        let line = row(cx)
            .id(("chapter-tree-row", index))
            .role(accesskit::Role::TreeItem)
            .aria_label(spoken)
            .aria_level(item.depth + 1)
            .aria_selected(selected)
            .when(selected && self.tree_focus.is_focused(window), |line| {
                line.aria_active_descendant()
            })
            .when(selected, |line| line.bg(chosen))
            .when(!selected, |line| line.hover(move |line| line.bg(p.hover)))
            .items_center()
            .gap(px(8.0))
            .w_full()
            .h(px(TREE_ROW_HEIGHT))
            .when(rtl, |line| line.pr(indent).pl(px(8.0)))
            .when(!rtl, |line| line.pl(indent).pr(px(8.0)))
            .children(time.map(|time| div().flex_none().text_color(p.muted).child(time)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(item.hidden, |label| label.text_color(p.muted))
                    .child(name.clone()),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.tree_focus, cx);
                this.change(window, cx, |_| Some(place));
            }))
            .can_drop(move |dragged, _, cx| {
                let dragged = dragged.downcast_ref::<DraggedChapter>();
                dragged
                    .zip(accepts.upgrade())
                    .is_some_and(|(dragged, editor)| {
                        editor.read(cx).draft.can_move(dragged.uid, place)
                    })
            })
            .drag_over::<DraggedChapter>(move |line, _, _, _| line.bg(p.hover))
            .on_drop(
                cx.listener(move |this, dragged: &DraggedChapter, window, cx| {
                    let uid = dragged.uid;
                    this.change(window, cx, |this| {
                        let moved = this.draft.move_into(uid, place);
                        moved.then_some(Place::Chapter(uid))
                    });
                }),
            );
        match place {
            Place::Chapter(uid) => line
                .on_drag(DraggedChapter { uid, name }, |dragged, _, _, cx| {
                    let dragged = dragged.clone();
                    cx.new(|_| dragged)
                })
                .into_any_element(),
            Place::Edition(_) => line.into_any_element(),
        }
    }

    fn tree(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let rows: Vec<_> = self
            .draft
            .rows()
            .iter()
            .enumerate()
            .map(|(index, item)| self.tree_row(index, item, window, cx))
            .collect();
        let list = scroll_list(
            field_box(cx).relative().size_full(),
            "chapter-tree-list",
            &self.scroll,
            ScrollBar::vertical("chapter-tree-bar", &self.scroll),
            0.0,
            rows,
        );
        let tree = div()
            .id("chapter-tree")
            .role(accesskit::Role::Tree)
            .aria_label(tr("matroska-mux-chapters-title", cx))
            .track_focus(&self.tree_focus)
            .on_key_down(cx.listener(Self::on_tree_key))
            .flex_1()
            .min_h_0()
            .child(list);
        let (nests, moves_out) = match self.selected {
            Place::Chapter(uid) => (
                self.draft.nests_into(uid).is_some(),
                self.draft.moves_out_to(uid).is_some(),
            ),
            Place::Edition(_) => (false, false),
        };
        let deletes = match self.selected {
            Place::Chapter(_) => true,
            Place::Edition(_) => self.draft.set().editions.len() > 1,
        };
        let reads = self.unread_field(cx).is_none();
        let button = |id: &'static str, label: &str, enabled: bool, cx: &mut Context<Self>| {
            Button::new(id, tr(label, cx)).disabled(!enabled)
        };
        let add = button("add-chapter", "matroska-add-chapter", reads, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add_chapter(window, cx)));
        let edition = button("add-edition", "matroska-add-edition", reads, cx).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| {
                this.change(window, cx, |this| Some(this.draft.add_edition()));
            }),
        );
        let nest = button("nest", "matroska-nest-chapter", reads && nests, cx).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.move_selected(false, window, cx)),
        );
        let out = button(
            "move-out",
            "matroska-move-chapter-out",
            reads && moves_out,
            cx,
        )
        .on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.move_selected(true, window, cx)),
        );
        let delete = button("delete", "matroska-delete", deletes, cx).on_click(
            cx.listener(|this, _: &ClickEvent, window, cx| this.ask_or_delete(window, cx)),
        );
        div()
            .w(px(TREE_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(tree)
            .child(row(cx).gap(px(8.0)).child(add).child(edition))
            .child(row(cx).gap(px(8.0)).child(nest).child(out).child(delete))
    }

    fn labelled(label: SharedString, cx: &App) -> Div {
        let label = div().w(px(FIELD_LABEL_WIDTH)).flex_none().child(label);
        row(cx).items_center().gap(px(8.0)).child(label)
    }

    fn switch(
        &self,
        id: &'static str,
        label: &str,
        on: bool,
        change: impl Fn(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) -> CheckBox {
        let editor = cx.entity().downgrade();
        let change = Rc::new(change);
        check_box(id, on, tr(label, cx), move |_, cx| {
            let _ = editor.update(cx, |this, cx| {
                change(this);
                cx.notify();
            });
        })
    }

    fn details(&self, cx: &mut Context<Self>) -> Div {
        let mut form = div().flex_1().min_w_0().flex().flex_col().gap(px(10.0));
        match self.selected {
            Place::Edition(index) => {
                let Some(edition) = self.draft.edition(index) else {
                    return form;
                };
                let (default, hidden, ordered) = (edition.default, edition.hidden, edition.ordered);
                let make_default = move |this: &mut Self| this.draft.make_default(index);
                let hide = move |this: &mut Self| {
                    this.draft.change_edition(index, |e| e.hidden = !hidden);
                };
                let order = move |this: &mut Self| {
                    this.draft.set_ordered(index, !ordered);
                };
                form = form
                    .child(self.switch(
                        "edition-default",
                        "matroska-edition-default",
                        default,
                        make_default,
                        cx,
                    ))
                    .child(self.switch(
                        "edition-hidden",
                        "matroska-mux-chapter-hidden",
                        hidden,
                        hide,
                        cx,
                    ))
                    .child(self.switch(
                        "edition-ordered",
                        "matroska-edition-ordered",
                        ordered,
                        order,
                        cx,
                    ));
            }
            Place::Chapter(uid) => {
                let Some(chapter) = self.draft.chapter(uid) else {
                    return form;
                };
                let (hidden, enabled) = (chapter.hidden, chapter.enabled);
                let times = [
                    (
                        "chapter-start",
                        "matroska-chapter-start",
                        &self.fields.start,
                    ),
                    ("chapter-end", "matroska-chapter-end", &self.fields.end),
                ];
                for (id, label, field) in times {
                    let label = tr(label, cx);
                    form = form.children(field.as_ref().map(|field| {
                        Self::labelled(label.clone(), cx).child(
                            div()
                                .w(px(TIME_FIELD_WIDTH))
                                .child(TextField::new(id, field).aria_label(label)),
                        )
                    }));
                }
                let hide = move |this: &mut Self| {
                    this.draft.change_chapter(uid, |c| c.hidden = !hidden);
                };
                let enable = move |this: &mut Self| {
                    this.draft.change_chapter(uid, |c| c.enabled = !enabled);
                };
                form = form
                    .child(self.switch(
                        "chapter-hidden",
                        "matroska-mux-chapter-hidden",
                        hidden,
                        hide,
                        cx,
                    ))
                    .child(self.switch(
                        "chapter-enabled",
                        "matroska-chapter-enabled",
                        enabled,
                        enable,
                        cx,
                    ));
            }
        }
        form.child(section_label(tr("matroska-chapters-names", cx), cx))
            .children(self.name_rows(cx))
            .child(
                row(cx).child(
                    Button::new("add-language", tr("matroska-add-language", cx))
                        .disabled(self.unread_field(cx).is_some())
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.add_language(window, cx);
                        })),
                ),
            )
    }

    fn name_rows(&self, cx: &mut Context<Self>) -> Vec<Div> {
        let names = self.fields.names.iter().enumerate();
        names
            .map(|(index, name)| {
                let title = TextField::new(("chapter-title", index), &name.title)
                    .aria_label(tr("matroska-chapter-name", cx));
                let language = language_box(("chapter-language", index), &name.language, cx);
                let remove = Button::new(
                    ("remove-language", index),
                    tr("matroska-remove-language", cx),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let place = this.selected;
                    this.draft.names_mut(place, |names| {
                        names.remove(index);
                    });
                    this.select(place, window, cx);
                }));
                row(cx)
                    .items_center()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(title))
                    .child(div().w(px(170.0)).flex_none().child(language))
                    .child(remove)
            })
            .collect()
    }

    fn add_language(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let taken = self.draft.names(self.selected);
        let free = |tag: &&str| !taken.iter().any(|name| name.language_bcp47 == **tag);
        let candidates = [self.language.as_str(), "en", "ja", "und"];
        let language = candidates.iter().copied().find(|tag| free(tag));
        let language = language.unwrap_or_default().to_owned();
        self.change(window, cx, |this| {
            this.draft.names_mut(this.selected, |names| {
                names.push(ChapterDisplay {
                    title: String::new(),
                    language_bcp47: language,
                    language_legacy: None,
                });
            });
            None
        });
    }

    fn bulk_form(&self, cx: &mut Context<Self>) -> Option<Div> {
        let asking = self.asking.as_ref()?;
        let (label, help) = match asking.what {
            Bulk::Renumber => ("matroska-chapters-names", "matroska-chapters-renumber-help"),
            Bulk::Shift => ("matroska-chapters-shift-by", "matroska-chapters-shift-help"),
        };
        let label = tr(label, cx);
        let field = TextField::new("chapters-bulk", &asking.value).aria_label(label.clone());
        let apply = Button::new("chapters-apply", tr("matroska-chapters-apply", cx))
            .disabled(self.cannot_apply(cx))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.answer(window, cx)));
        let cancel = Button::new("chapters-bulk-cancel", tr("matroska-cancel", cx))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.escape(window, cx)));
        Some(
            Self::labelled(label, cx)
                .child(div().w(px(220.0)).child(field))
                .child(apply)
                .child(cancel)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(palette(cx).muted)
                        .child(tr(help, cx)),
                ),
        )
    }

    fn news(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let warning = |text| {
            div()
                .text_color(palette(cx).raw_warning.to_hsla())
                .child(text)
        };
        if !self.is_open(cx) {
            return Some(warning(tr("matroska-chapters-file-closed", cx)).into_any_element());
        }
        if let Some(why) = self.shift_fault(cx) {
            return Some(warning(tr(why, cx)).into_any_element());
        }
        let (place, text) = self.fault(cx)?;
        let Some(place) = place.filter(|place| *place != self.selected) else {
            return Some(warning(text).into_any_element());
        };
        let show = Button::new("show-fault", tr("matroska-show-chapter-fault", cx)).on_click(
            cx.listener(move |this, _: &ClickEvent, window, cx| this.select(place, window, cx)),
        );
        let line = row(cx).items_center().gap(px(8.0));
        Some(line.child(warning(text)).child(show).into_any_element())
    }

    fn question_text(&self, cx: &App) -> Option<Div> {
        let text = match self.question.as_ref()? {
            Question::Leave(_) => tr("matroska-chapters-save-changes", cx),
            Question::Replace(_) => tr("matroska-chapters-changed-since", cx),
            Question::DeleteEdition => {
                let count = self.chapters_in_selected_edition();
                counted("matroska-chapters-delete-edition", count, cx).into()
            }
        };
        let warning = palette(cx).raw_warning.to_hsla();
        Some(div().text_color(warning).child(text))
    }

    fn answers(&self, cx: &mut Context<Self>) -> Vec<(FooterRole, AnyElement)> {
        let editor = cx.entity().downgrade();
        let act = |act: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let editor = editor.clone();
            move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
                let is_second_of_a_double_click = event.click_count() > 1;
                if !is_second_of_a_double_click {
                    let _ = editor.update(cx, |this, cx| act(this, window, cx));
                }
            }
        };
        let cancel = plain_button(
            "chapters-cancel",
            tr("matroska-cancel", cx),
            true,
            cx,
            act(Self::escape),
        );
        let cancel = (FooterRole::Reject, cancel.into_any_element());
        let save = |cx: &App| {
            let save = primary_button(
                "chapters-save",
                tr("matroska-chapters-save", cx),
                self.can_save(cx),
                cx,
                act(Self::enter),
            );
            (FooterRole::Accept, save.into_any_element())
        };
        match self.question {
            None => vec![save(cx), cancel],
            Some(Question::Leave(_)) => {
                let discard = danger_button(
                    "chapters-discard",
                    tr("matroska-chapters-discard", cx),
                    cx,
                    act(Self::discard),
                );
                let discard = (FooterRole::Destructive, discard.into_any_element());
                vec![save(cx), discard, cancel]
            }
            Some(Question::Replace(_)) => {
                let replace = danger_button(
                    "chapters-replace",
                    tr("matroska-chapters-replace", cx),
                    cx,
                    act(Self::replace_newer),
                );
                vec![(FooterRole::Accept, replace.into_any_element()), cancel]
            }
            Some(Question::DeleteEdition) => {
                let delete = danger_button(
                    "chapters-delete-edition",
                    tr("matroska-delete", cx),
                    cx,
                    act(Self::delete),
                );
                vec![(FooterRole::Accept, delete.into_any_element()), cancel]
            }
        }
    }

    fn discard(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Question::Leave(next)) = self.question.take() {
            self.go_on(next, window, cx);
        }
    }

    fn replace_newer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Question::Replace(next)) = &self.question {
            let next = next.clone();
            self.write(next, window, cx);
        }
    }

    fn bulk_buttons(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let editor = cx.entity().downgrade();
        let reads = self.unread_field(cx).is_none();
        let asks = |what: Bulk, editor: &WeakEntity<Self>| {
            let editor = editor.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = editor.update(cx, |this, cx| this.ask(what, window, cx));
            }
        };
        let snaps = video_timeline_in(self.window, cx).is_some();
        let snap = editor.clone();
        let label = |id: &str| tr(id, cx);
        vec![
            icon_text_button(
                "renumber",
                "edit",
                label("matroska-chapters-renumber"),
                reads,
                window,
                cx,
                asks(Bulk::Renumber, &editor),
            )
            .into_any_element(),
            icon_text_button(
                "shift",
                "timing-assistant",
                label("matroska-chapters-shift"),
                reads,
                window,
                cx,
                asks(Bulk::Shift, &editor),
            )
            .into_any_element(),
            icon_text_button(
                "snap",
                "video-seek",
                label("matroska-chapters-snap"),
                reads && snaps,
                window,
                cx,
                move |_, window, cx| {
                    let _ = snap.update(cx, |this, cx| this.snap(window, cx));
                },
            )
            .into_any_element(),
        ]
    }
}

fn signed_time(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix(['-', '\u{2212}']) {
        Some(time) => parse_time(time).map(|ms| -ms),
        None => parse_time(text.strip_prefix('+').unwrap_or(text)),
    }
}

impl Render for ChapterEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(title) = window_title(&self.session, cx).filter(|title| *title != self.titled) {
            set_window_title(title.clone(), window, cx);
            self.titled = title;
        }
        let columns = row(cx)
            .flex_1()
            .min_h_0()
            .gap(px(24.0))
            .child(self.tree(window, cx))
            .child(
                div()
                    .id("chapter-details")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .child(self.details(cx)),
            );
        let mut body = vec![columns.into_any_element()];
        body.extend(self.bulk_form(cx).map(IntoElement::into_any_element));
        body.extend(self.question_text(cx).map(IntoElement::into_any_element));
        body.extend(self.news(cx));
        let leading = match self.question {
            Some(_) => Vec::new(),
            None => self.bulk_buttons(window, cx),
        };
        let chrome = DialogChrome {
            body,
            leading,
            buttons: footer(self.answers(cx)),
        };
        let editor = cx.entity().downgrade();
        let entering = editor.clone();
        dialog_chrome(
            chrome,
            &self.focus,
            window,
            cx,
            move |window, cx| {
                let _ = editor.update(cx, |this, cx| this.escape(window, cx));
            },
            move |window, cx| {
                let _ = entering.update(cx, |this, cx| this.enter(window, cx));
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui::{TestAppContext, VisualTestContext, WindowHandle};
    use hikari_document::SubtitleDocument;
    use hikari_hss_session::open_hss_file;
    use hikari_shell::{
        I18nEntity, WorkspaceEntity, apply_unapplied_work, discard_unapplied_work,
        has_unapplied_work, install_shell_globals, register_shell_window, register_unapplied_work,
    };

    use super::*;
    use crate::mux::pick_language;

    fn workspace_with_a_window(cx: &mut TestAppContext) -> (Entity<WorkspaceEntity>, WindowId) {
        let workspace = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            workspace
        });
        let shell = cx
            .add_window(|_, _| gpui::Empty)
            .update(cx, |_, window, cx| register_shell_window(window, cx));
        (workspace, shell.unwrap())
    }

    fn open_episode(
        workspace: &Entity<WorkspaceEntity>,
        cx: &mut TestAppContext,
    ) -> (DocumentId, Entity<DocumentSessionEntity>) {
        let source = "HikariSub Source 1\nlanguage: en\n\n[style Default]\nfont: 72 Arial\n\n\
            @aaaaaaaa 1 2\nstyle: Default\n> Own\n\n[chapter dddddddd] 1:00\nname: Opening\n";
        let file = open_hss_file(source.as_bytes(), Path::new("ep01.hss"), None);
        let document = SubtitleDocument::new(file.document);
        workspace.update(cx, |workspace, cx| {
            let id = workspace.create_unsaved(document, cx);
            (id, workspace.session_entity(id).unwrap())
        })
    }

    fn pick(
        picked: usize,
        editor: &WindowHandle<ChapterEditor>,
        cx: &mut TestAppContext,
    ) -> String {
        let picked = editor.update(cx, |editor, window, cx| {
            let field = editor.fields.names[0].language.clone();
            pick_language(&field, picked, window, cx);
            field.read(cx).value().to_string()
        });
        cx.run_until_parked();
        picked.unwrap()
    }

    fn language_in(session: &Entity<DocumentSessionEntity>, cx: &mut TestAppContext) -> String {
        let set = session.read_with(cx, |session, _| chapters_in(session));
        set.unwrap().editions[0].atoms[0].displays[0]
            .language_bcp47
            .clone()
    }

    #[gpui::test]
    fn a_picked_language_is_saved_and_no_edit_is_dropped_unasked(cx: &mut TestAppContext) {
        let (workspace, shell) = workspace_with_a_window(cx);
        let (_, first) = open_episode(&workspace, cx);
        let (other_id, other) = open_episode(&workspace, cx);
        let editor =
            cx.add_window(|window, cx| ChapterEditor::new(shell, first.clone(), window, cx));
        let german = pick(1, &editor, cx);
        assert_eq!(german, "de");
        editor
            .update(cx, |editor, window, cx| {
                assert!(!editor.may_close(window, cx));
                editor.escape(window, cx);
                editor.show_for(shell, other.clone(), window, cx);
                assert!(editor.session == first);
                editor.enter(window, cx);
                assert!(editor.session == other);
            })
            .unwrap();
        assert_eq!(language_in(&first, cx), german);
        assert_eq!(language_in(&other, cx), "en");

        pick(1, &editor, cx);
        workspace.update(cx, |workspace, cx| workspace.close(other_id, cx));
        let asks = editor.update(cx, |editor, window, cx| {
            editor.enter(window, cx);
            !editor.may_close(window, cx)
        });
        assert_eq!(asks.ok(), Some(true));
    }

    #[gpui::test]
    fn closing_the_opened_window_asks_about_edited_chapters(cx: &mut TestAppContext) {
        let (workspace, shell) = workspace_with_a_window(cx);
        let (_, session) = open_episode(&workspace, cx);
        cx.update(|cx| open(shell, session, cx));
        cx.run_until_parked();
        let (window, editor) = cx.update(|cx| {
            let window = dialog_window::handle(WINDOW_ID, cx).unwrap();
            (window, cx.global::<OpenEditor>().0.upgrade().unwrap())
        });
        let mut cx = VisualTestContext::from_window(window, cx);
        assert!(cx.simulate_close());

        cx.update(|window, cx| {
            let field = editor.read(cx).fields.names[0].language.clone();
            pick_language(&field, 1, window, cx);
        });
        cx.run_until_parked();
        assert!(!cx.simulate_close());
        assert!(editor.read_with(&cx, |editor, _| editor.question.is_some()));
    }

    #[gpui::test]
    fn closing_the_file_asks_about_its_edited_chapters(cx: &mut TestAppContext) {
        let (workspace, shell) = workspace_with_a_window(cx);
        cx.update(|cx| register_unapplied_work(EditedChapters, cx));
        let (id, session) = open_episode(&workspace, cx);
        let (other, _) = open_episode(&workspace, cx);
        let editor =
            cx.add_window(|window, cx| ChapterEditor::new(shell, session.clone(), window, cx));
        assert!(!cx.update(|cx| has_unapplied_work(id, cx)));

        pick(1, &editor, cx);
        assert!(cx.update(|cx| has_unapplied_work(id, cx) && !has_unapplied_work(other, cx)));
        cx.update(|cx| discard_unapplied_work(id, cx));
        assert!(!cx.update(|cx| has_unapplied_work(id, cx)));
        assert_eq!(language_in(&session, cx), "en");
        cx.run_until_parked();

        let german = pick(1, &editor, cx);
        assert!(cx.update(|cx| apply_unapplied_work(id, cx)));
        assert_eq!(language_in(&session, cx), german);
        cx.run_until_parked();

        pick(0, &editor, cx);
        let rename = |set: &mut ChapterSet| {
            set.editions[0].atoms[0].displays[0].title = "Newer".into();
        };
        cx.update(|cx| change_chapters(&session, "Rename", rename, cx).unwrap());
        assert!(!cx.update(|cx| apply_unapplied_work(id, cx)));
        assert_eq!(language_in(&session, cx), german);
        assert!(cx.update(|cx| has_unapplied_work(id, cx)));

        cx.update(|cx| discard_unapplied_work(id, cx));
        workspace.update(cx, |workspace, cx| workspace.close(id, cx));
        cx.run_until_parked();
        assert!(editor.update(cx, |_, _, _| ()).is_err());
    }

    #[test]
    fn a_shift_goes_both_ways() {
        assert_eq!(signed_time("-0:00:01.5"), Some(-1_500));
        assert_eq!(signed_time("+2"), Some(2_000));
        assert_eq!(signed_time("--2"), None);
    }
}
