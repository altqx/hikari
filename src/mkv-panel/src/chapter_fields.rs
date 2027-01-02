use gpui::{
    App, AppContext as _, Context, Entity, Focusable as _, SharedString, Subscription, Window,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_matroska::mux::chapters::{ChapterDisplay, ChapterSet};
use hikari_matroska::mux::languages::canonical_language_tag;

use crate::chapter_tree::{
    ChapterFault, Place, change_chapter, change_names, chapter, fault_at, from_ms, names_at,
    parse_time, rename,
};
use crate::chapters::{ChaptersNotChanged, change_chapters, nearest_ms};
use crate::chapters_view::{ChaptersPanelView, chapter_time, why_not_changed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cell {
    Name,
    Start,
    End,
}

/// The cell of the list that is being typed in.
pub(crate) struct CellField {
    pub place: Place,
    pub cell: Cell,
    pub input: Entity<InputState>,
    pub refused: Option<SharedString>,
    opened_with: String,
    refused_text: SharedString,
    _sub: Subscription,
}

/// One name of the selected chapter or its edition, in the details.
pub(crate) struct NameField {
    pub place: Place,
    pub title: Entity<InputState>,
    pub language: Entity<InputState>,
    pub refused: Option<SharedString>,
    /// The document doesn't have it yet.
    pub is_new: bool,
    kept: ChapterDisplay,
    refused_name: Option<ChapterDisplay>,
    _subs: [Subscription; 2],
}

impl NameField {
    fn typed(&self, cx: &App) -> ChapterDisplay {
        let language = self.language.read(cx).value();
        let language = language.trim();
        let canonical = canonical_language_tag(language);
        ChapterDisplay {
            title: self.title.read(cx).value().trim().to_owned(),
            language_bcp47: canonical.unwrap_or_else(|| language.to_owned()),
            language_legacy: None,
        }
    }

    fn is_typed_in(&self, cx: &App) -> bool {
        let as_kept = self.title.read(cx).value() == self.kept.title
            && self.language.read(cx).value() == self.kept.language_bcp47;
        !as_kept && self.typed(cx) != self.kept
    }

    fn show(&mut self, kept: ChapterDisplay, window: &mut Window, cx: &mut App) {
        self.title.update(cx, |field, cx| {
            if *field.value() != kept.title {
                field.set_value(kept.title.clone(), window, cx);
            }
        });
        self.language.update(cx, |field, cx| {
            if *field.value() != kept.language_bcp47 {
                field.set_value(kept.language_bcp47.clone(), window, cx);
            }
        });
        self.kept = kept;
        self.refused = None;
    }
}

type Change = Box<dyn Fn(&mut ChapterSet)>;

pub(crate) struct Edit {
    pub name: SharedString,
    pub change: Change,
}

pub(crate) type RunEdit<'a> = &'a mut dyn FnMut(&Edit, &mut App) -> Result<(), ChaptersNotChanged>;

pub(crate) fn fault_text(fault: ChapterFault) -> &'static str {
    match fault {
        ChapterFault::EndsAtOrBeforeItsStart => "matroska-chapter-ends-before-start",
        ChapterFault::NoEndInOrderedEdition => "matroska-chapter-needs-end",
        ChapterFault::TwoNamesInOneLanguage => "matroska-chapter-two-names",
    }
}

impl ChaptersPanelView {
    /// `edit`, unless it would give `place` a fault that it doesn't have now.
    pub(crate) fn checked(&self, place: Place, edit: Edit) -> Result<Edit, &'static str> {
        let Some(before) = &self.set else {
            return Ok(edit);
        };
        let mut after = before.clone();
        (edit.change)(&mut after);
        let fault = fault_at(&after, place);
        match fault.filter(|fault| fault_at(before, place) != Some(*fault)) {
            Some(fault) => Err(fault_text(fault)),
            None => Ok(edit),
        }
    }

    pub(crate) fn edit_cell(
        &mut self,
        place: Place,
        cell: Cell,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keep_typed(window, cx) {
            return;
        }
        let Some(set) = &self.set else {
            return;
        };
        let text = match (place, cell) {
            (_, Cell::Name) => {
                let name = names_at(set, place).first();
                name.map(|name| name.title.clone())
            }
            (Place::Chapter(uid), Cell::Start | Cell::End) => {
                let Some(chapter) = chapter(set, uid) else {
                    return;
                };
                let time = match cell {
                    Cell::End => chapter.end_ns,
                    _ => Some(chapter.start_ns),
                };
                time.map(|ns| chapter_time(nearest_ms(ns)).to_string())
            }
            (Place::Edition(_), Cell::Start | Cell::End) => return,
        };
        let text = text.unwrap_or_default();
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx);
            input.set_value(text.clone(), window, cx);
            input.set_selected_range(0..text.len(), cx);
            input.focus(window, cx);
            input
        });
        let sub = cx.subscribe_in(&input, window, Self::on_field_event);
        self.cell = Some(CellField {
            place,
            cell,
            input,
            refused: None,
            opened_with: text,
            refused_text: SharedString::default(),
            _sub: sub,
        });
        cx.notify();
    }

    fn on_field_event(
        &mut self,
        input: &Entity<InputState>,
        event: &InputEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            InputEvent::Change => {
                let text = input.read(cx).value();
                if let Some(cell) = self.cell.as_mut().filter(|cell| cell.input == *input) {
                    cell.refused.take_if(|_| cell.refused_text != text);
                }
                let mut names = self.names.iter_mut();
                if let Some(name) = names.find(|n| n.title == *input || n.language == *input)
                    && name.refused_name.as_ref() != Some(&name.typed(cx))
                {
                    name.refused = None;
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if self.keep_typed(window, cx) {
                    window.focus(&self.focus_handle, cx);
                }
            }
            InputEvent::Blur => {
                self.settle(cx);
            }
            InputEvent::Focus => {}
        }
    }

    /// Puts what is typed into the document. `false` when a field holds a bad value, which then
    /// has the focus.
    pub(crate) fn keep_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.settle(cx) {
            return true;
        }
        let cell = self.cell.as_ref().filter(|cell| cell.refused.is_some());
        let name = self.names.iter().find(|name| name.refused.is_some());
        let field = cell
            .map(|cell| &cell.input)
            .or(name.map(|name| &name.title));
        if let Some(field) = field {
            let in_language = name.is_some_and(|name| {
                let language = name.language.read(cx).focus_handle(cx);
                cell.is_none() && language.is_focused(window)
            });
            if !in_language {
                field
                    .clone()
                    .update(cx, |field, cx| field.focus(window, cx));
            }
        }
        false
    }

    pub(crate) fn settle(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(session) = self.session.clone() else {
            return true;
        };
        let settled = self.settle_with(
            &mut |edit, cx| change_chapters(&session, &edit.name, &edit.change, cx),
            cx,
        );
        self.read_chapters(cx);
        settled
    }

    /// [`Self::settle`] through `run`, for when the document is already being updated.
    pub(crate) fn settle_with(&mut self, run: RunEdit<'_>, cx: &mut Context<Self>) -> bool {
        if let Some(mut cell) = self.cell.take() {
            let edit = self.edit_of_cell(&cell, cx);
            cell.refused = self.run_typed(edit, run, cx).err();
            cell.refused_text = cell.input.read(cx).value();
            if cell.refused.is_some() {
                self.cell = Some(cell);
            }
        }
        let typed = |name: &NameField| name.is_typed_in(cx);
        let typed: Vec<bool> = self.names.iter().map(typed).collect();
        for at in (0..typed.len()).rev().filter(|at| typed[*at]) {
            let edit = self.edit_of_name(&self.names[at], cx);
            let waits_for_a_title = matches!(edit, Ok(None));
            let refused = self.run_typed(edit, run, cx).err();
            let field = &mut self.names[at];
            field.refused = refused;
            field.refused_name = Some(field.typed(cx));
            if field.refused.is_some() || waits_for_a_title {
                continue;
            }
            field.kept = field.typed(cx);
            field.is_new = false;
            if field.kept.title.is_empty() {
                self.names.remove(at);
            }
        }
        cx.notify();
        let cell = self.cell.iter().map(|cell| &cell.refused);
        let mut refused = cell.chain(self.names.iter().map(|name| &name.refused));
        refused.all(Option::is_none)
    }

    fn run_typed(
        &self,
        edit: Result<Option<Edit>, &'static str>,
        run: RunEdit<'_>,
        cx: &mut Context<Self>,
    ) -> Result<(), SharedString> {
        match edit {
            Ok(None) => Ok(()),
            Ok(Some(edit)) => run(&edit, cx).map_err(|why| why_not_changed(&why, cx)),
            Err(why) => Err(self.t(why, cx)),
        }
    }

    fn edit_of_cell(&self, field: &CellField, cx: &App) -> Result<Option<Edit>, &'static str> {
        let text = field.input.read(cx).value().to_string();
        if text == field.opened_with {
            return Ok(None);
        }
        const BAD_TIME: &str = "matroska-chapter-time-not-read";
        let (name, change): (_, Change) = match (field.cell, field.place) {
            (Cell::Name, place) => {
                let language = self.language.clone();
                let change = move |set: &mut _| rename(set, place, &text, &language);
                let name = match place {
                    Place::Chapter(_) => "matroska-rename-chapter",
                    Place::Edition(_) => "matroska-rename-edition",
                };
                (name, Box::new(change))
            }
            (Cell::Start, Place::Chapter(uid)) => {
                let start_ns = from_ms(parse_time(&text).ok_or(BAD_TIME)?);
                let change = move |set: &mut _| change_chapter(set, uid, |c| c.start_ns = start_ns);
                ("matroska-edit-chapter-start", Box::new(change))
            }
            (Cell::End, Place::Chapter(uid)) => {
                let end_ns = if text.trim().is_empty() {
                    None
                } else {
                    Some(from_ms(parse_time(&text).ok_or(BAD_TIME)?))
                };
                let change = move |set: &mut _| change_chapter(set, uid, |c| c.end_ns = end_ns);
                ("matroska-edit-chapter-end", Box::new(change))
            }
            (Cell::Start | Cell::End, Place::Edition(_)) => return Ok(None),
        };
        let name = self.t(name, cx);
        self.checked(field.place, Edit { name, change }).map(Some)
    }

    fn edit_of_name(&self, field: &NameField, cx: &App) -> Result<Option<Edit>, &'static str> {
        let (place, typed) = (field.place, field.typed(cx));
        let kept = (!field.is_new).then(|| field.kept.clone());
        if typed.title.is_empty() && kept.is_none() {
            return Ok(None);
        }
        if canonical_language_tag(&typed.language_bcp47).is_none() {
            return Err("matroska-chapter-language-not-read");
        }
        let change = move |set: &mut ChapterSet| {
            change_names(set, place, |names| {
                let at = names.iter().position(|name| kept.as_ref() == Some(name));
                match at {
                    Some(at) if typed.title.is_empty() => {
                        names.remove(at);
                    }
                    Some(at) => names[at] = typed.clone(),
                    None => names.push(typed.clone()),
                }
            });
        };
        let edit = Edit {
            name: self.t("matroska-edit-chapter-names", cx),
            change: Box::new(change),
        };
        self.checked(place, edit).map(Some)
    }

    /// Takes back what is typed in the focused field. `false` when no field has the focus.
    pub(crate) fn revert_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let has_focus = |field: &Entity<InputState>, cx: &App| {
            field.read(cx).focus_handle(cx).is_focused(window)
        };
        let in_cell = |cell: &mut CellField| has_focus(&cell.input, cx);
        if self.cell.take_if(in_cell).is_none() {
            let mut names = self.names.iter();
            let focused = names.position(|n| has_focus(&n.title, cx) || has_focus(&n.language, cx));
            let refused = || self.names.iter().position(|name| name.refused.is_some());
            let Some(at) = focused.or_else(refused) else {
                return self.cell.take_if(|cell| cell.refused.is_some()).is_some();
            };
            if self.names[at].is_new {
                self.names.remove(at);
            } else {
                let kept = self.names[at].kept.clone();
                self.names[at].show(kept, window, cx);
            }
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
        true
    }

    /// Shows the names that the document has now, and keeps what is being typed.
    pub(crate) fn read_names(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut before = std::mem::take(&mut self.names);
        for place in self.detail_places() {
            let set = self.set.as_ref();
            let kept = set.map_or_else(Vec::new, |set| names_at(set, place).to_vec());
            for kept in kept {
                let same =
                    |field: &NameField| field.place == place && !field.is_new && field.kept == kept;
                let field = match before.iter().position(same) {
                    Some(at) => {
                        let mut field = before.remove(at);
                        if !field.is_typed_in(cx) {
                            field.show(kept, window, cx);
                        }
                        field
                    }
                    None => name_field(place, false, kept, window, cx),
                };
                self.names.push(field);
            }
            let is_new = |field: &mut NameField| field.place == place && field.is_new;
            self.names.extend(before.extract_if(.., is_new));
        }
    }

    pub(crate) fn add_language(
        &mut self,
        place: Place,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.keep_typed(window, cx) {
            return;
        }
        let waiting = self.names.iter();
        let mut waiting = waiting.filter(|name| name.place == place && name.is_new);
        let title = match waiting.next() {
            Some(name) => name.title.clone(),
            None => {
                let taken = self
                    .set
                    .as_ref()
                    .map_or(&[][..], |set| names_at(set, place));
                let free = |tag: &&str| !taken.iter().any(|name| name.language_bcp47 == **tag);
                let candidates = [self.language.as_str(), "en", "ja", "und"];
                let language = candidates.iter().copied().find(|tag| free(tag));
                let empty = ChapterDisplay {
                    title: String::new(),
                    language_bcp47: language.unwrap_or_default().to_owned(),
                    language_legacy: None,
                };
                let field = name_field(place, true, empty, window, cx);
                let title = field.title.clone();
                self.names.push(field);
                title
            }
        };
        title.update(cx, |title, cx| title.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn remove_language(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if at >= self.names.len() {
            return;
        }
        let field = self.names.remove(at);
        window.focus(&self.focus_handle, cx);
        if field.is_new {
            cx.notify();
            return;
        }
        let (place, kept) = (field.place, field.kept);
        let remove = move |set: &mut ChapterSet| {
            change_names(set, place, |names| {
                if let Some(at) = names.iter().position(|name| *name == kept) {
                    names.remove(at);
                }
            });
        };
        self.change("matroska-edit-chapter-names", remove, cx);
    }
}

fn name_field(
    place: Place,
    is_new: bool,
    kept: ChapterDisplay,
    window: &mut Window,
    cx: &mut Context<ChaptersPanelView>,
) -> NameField {
    let mut field = |text: &str| {
        let text = text.to_owned();
        cx.new(|cx| InputState::new(window, cx).default_value(text))
    };
    let (title, language) = (field(&kept.title), field(&kept.language_bcp47));
    let subs = [&title, &language]
        .map(|input| cx.subscribe_in(input, window, ChaptersPanelView::on_field_event));
    NameField {
        place,
        title,
        language,
        refused: None,
        is_new,
        kept,
        refused_name: None,
        _subs: subs,
    }
}
