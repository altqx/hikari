use std::borrow::Cow;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, FontFeatures, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Pixels, Render, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, TextRun, Window, canvas, div, px,
};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use hikari_document::{DocumentId, LineId, SubtitleDocument};
use hikari_shell::controls::{
    Button, CONTROL_HEIGHT, CheckBox, ControlColours, EditableComboBox, LinkButton, TextField,
    over, rgba,
};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, LastDirMemory,
    OpenFileRequest, QcMarks, SaveFileRequest, active_theme, ensure_default_extension,
};
use hikari_theme::{Colour, IconBridge, TypeRole, UiFont, UiFontStyled as _};
use hikari_tools::qc_notes::{QcNote, document_qc_notes, qc_note_line, qc_note_time_text};

/// qt-final's `QcNotesController::parseTime`: `[h:]m:s[.fff]`, or `None` when it does not match.
pub fn parse_qc_time(text: &str) -> Option<i64> {
    let digits = |part: &str, most: usize| -> Option<i64> {
        (!part.is_empty() && part.len() <= most && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse::<i64>().ok())
            .flatten()
    };
    let text = text.trim();
    let (clock, fraction) = match text.split_once('.') {
        Some((clock, fraction)) => (clock, digits(fraction, 3).map(|_| fraction)?),
        None => (text, ""),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [m, s] => (0, digits(m, 2)?, digits(s, 2)?),
        [h, m, s] => (digits(h, usize::MAX)?, digits(m, 2)?, digits(s, 2)?),
        _ => return None,
    };
    let fraction = if fraction.is_empty() {
        0
    } else {
        format!("{fraction:0<3}").parse::<i64>().ok()?
    };
    let ms = hours
        .checked_mul(3_600_000)?
        .checked_add(minutes * 60_000 + seconds * 1000 + fraction)?;
    (ms <= i64::from(i32::MAX)).then_some(ms)
}

pub(crate) fn qc_time_text(ms: i64) -> String {
    String::from_utf8_lossy(&qc_note_time_text(ms)).into_owned()
}

fn shown_text(text: &[u8]) -> String {
    String::from_utf8_lossy(text).replace("\\N", "\n")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QcSection {
    pub name: String,
    pub count: usize,
    pub open: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QcRow {
    pub index: usize,
    pub ms: i64,
    pub time_text: String,
    pub section: String,
    pub done: bool,
    pub text: String,
    pub row: usize,
}

/// The note state qt-final's `QcNotesController` keeps for the editing document.
#[derive(Default)]
pub(crate) struct QcModel {
    notes: Vec<QcNote>,
    lines: Vec<Option<LineId>>,
    spans: Vec<(i64, i64)>,
    rows: Vec<usize>,
    current: Option<QcNote>,
    pub section: String,
    read_from: Option<(DocumentId, u64)>,
}

impl QcModel {
    pub fn read(&mut self, target: Option<(DocumentId, u64, &SubtitleDocument)>) {
        let key = target.map(|(id, revision, _)| (id, revision));
        if key.is_some() && key == self.read_from {
            return;
        }
        if key.map(|k| k.0) != self.read_from.map(|k| k.0) {
            self.current = None;
        }
        self.read_from = key;
        self.notes.clear();
        self.lines.clear();
        self.spans.clear();
        self.rows.clear();
        let Some((_, _, document)) = target else {
            return;
        };
        let lines: Vec<_> = document.lines().collect();
        self.notes = document_qc_notes(document);
        for note in &self.notes {
            let line = qc_note_line(lines.iter().map(|l| &***l), note.ms);
            let at = line.and_then(|id| lines.iter().position(|l| l.id == id));
            self.lines.push(line);
            match at {
                Some(i) => {
                    let l = &lines[i];
                    self.spans.push((
                        l.start.value.microseconds() / 1000,
                        l.end.value.microseconds() / 1000,
                    ));
                    self.rows.push(i + 1);
                }
                None => {
                    self.spans.push((0, 0));
                    self.rows.push(0);
                }
            }
        }
    }

    /// qt-final's `publishMarks`: the shown notes on each line, and the current note's line.
    pub fn marks(&self, hide_done: bool, describe: impl Fn(&str, &str, &str) -> String) -> QcMarks {
        let mut marks = QcMarks::default();
        for (index, line) in self.lines.iter().enumerate() {
            let Some(line) = line.filter(|_| self.shown(index, hide_done)) else {
                continue;
            };
            let note = &self.notes[index];
            marks.notes.entry(line).or_default().push(describe(
                &qc_time_text(note.ms),
                &String::from_utf8_lossy(&note.section),
                &String::from_utf8_lossy(&note.text).replace("\\N", " "),
            ));
        }
        marks.current = self.current(hide_done).and_then(|index| self.lines[index]);
        marks
    }

    pub fn notes(&self) -> &[QcNote] {
        &self.notes
    }

    pub fn total(&self) -> usize {
        self.notes.len()
    }

    pub fn shown(&self, index: usize, hide_done: bool) -> bool {
        let note = &self.notes[index];
        (self.section.is_empty() || String::from_utf8_lossy(&note.section) == self.section)
            && !(note.done && hide_done)
    }

    pub fn rows(&self, hide_done: bool) -> Vec<QcRow> {
        (0..self.notes.len())
            .filter(|&i| self.shown(i, hide_done))
            .map(|i| {
                let note = &self.notes[i];
                QcRow {
                    index: i,
                    ms: note.ms,
                    time_text: qc_time_text(note.ms),
                    section: String::from_utf8_lossy(&note.section).into_owned(),
                    done: note.done,
                    text: shown_text(&note.text),
                    row: self.rows[i],
                }
            })
            .collect()
    }

    pub fn sections(&self) -> Vec<QcSection> {
        let mut out: Vec<QcSection> = Vec::new();
        for note in &self.notes {
            let name = String::from_utf8_lossy(&note.section).into_owned();
            let at = match out.iter().position(|s| s.name == name) {
                Some(at) => at,
                None => {
                    out.push(QcSection {
                        name,
                        count: 0,
                        open: 0,
                    });
                    out.len() - 1
                }
            };
            out[at].count += 1;
            if !note.done {
                out[at].open += 1;
            }
        }
        out
    }

    fn index_of_current(&self) -> Option<usize> {
        let current = self.current.as_ref()?;
        self.notes.iter().position(|n| n == current)
    }

    pub fn current(&self, hide_done: bool) -> Option<usize> {
        self.index_of_current()
            .filter(|&i| self.shown(i, hide_done))
    }

    pub fn set_current(&mut self, note: Option<QcNote>) {
        self.current = note;
    }

    /// Where qt-final's `goTo` moves: the note's line, and the time to seek, kept inside that line.
    pub fn target_of(&mut self, index: usize) -> Option<(Option<LineId>, i64)> {
        let note = self.notes.get(index)?.clone();
        let mut seek = note.ms;
        if self.lines[index].is_some() {
            let (start, end) = self.spans[index];
            if seek < start || seek >= end {
                seek = start;
            }
        }
        self.current = Some(note);
        Some((self.lines[index], seek))
    }

    /// qt-final's `step`: the next shown note after the current one, or after `from_ms` with none.
    pub fn step(&self, forward: bool, from_ms: i64, hide_done: bool) -> Option<usize> {
        let from = self.index_of_current();
        let n = self.notes.len();
        (0..n)
            .map(|k| if forward { k } else { n - 1 - k })
            .find(|&i| {
                self.shown(i, hide_done)
                    && match from {
                        Some(f) => {
                            if forward {
                                i > f
                            } else {
                                i < f
                            }
                        }
                        None => {
                            if forward {
                                self.notes[i].ms >= from_ms
                            } else {
                                self.notes[i].ms <= from_ms
                            }
                        }
                    }
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum QcEditing {
    None,
    New,
    Note(usize),
}

pub(crate) enum QcEditorEvent {
    Save {
        ms: i64,
        section: String,
        text: String,
        done: bool,
    },
    Cancel,
    Remove,
}

/// qt-final's `QcNoteEditor`: time, section and note fields on a raised pane, with Done and
/// Delete when editing an existing note.
pub(crate) struct QcNoteEditor {
    adding: bool,
    time: Entity<InputState>,
    section: Entity<InputState>,
    note: Entity<TextareaState>,
    done: bool,
    sections: Vec<SharedString>,
    video_ms: Option<i64>,
    line_ms: Option<i64>,
    tr: QcEditorText,
    hint_room: Rc<Cell<Pixels>>,
    _subs: Vec<Subscription>,
}

#[derive(Clone, Default)]
pub(crate) struct QcEditorText {
    pub time: SharedString,
    pub video_time: SharedString,
    pub line_start: SharedString,
    pub section: SharedString,
    pub note: SharedString,
    pub done: SharedString,
    pub delete: SharedString,
    pub hint: SharedString,
    pub cancel: SharedString,
    pub add_note: SharedString,
    pub save: SharedString,
    pub cancel_tip: SharedString,
    pub add_tip: SharedString,
    pub save_tip: SharedString,
}

impl EventEmitter<QcEditorEvent> for QcNoteEditor {}

impl QcNoteEditor {
    pub fn new(
        adding: bool,
        tr: QcEditorText,
        placeholder: SharedString,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let time = cx.new(|cx| InputState::new(window, cx));
        let section = cx.new(|cx| InputState::new(window, cx));
        let note = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder(placeholder)
        });
        let mut subs: Vec<_> = [&time, &section]
            .into_iter()
            .map(|input| cx.subscribe(input, |_, _, _: &InputEvent, cx| cx.notify()))
            .collect();
        subs.push(cx.subscribe(&note, |_, _, _: &InputEvent, cx| cx.notify()));
        Self {
            adding,
            time,
            section,
            note,
            done: false,
            sections: Vec::new(),
            video_ms: None,
            line_ms: None,
            tr,
            hint_room: Rc::default(),
            _subs: subs,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn load(
        &mut self,
        ms: i64,
        section: &str,
        text: &str,
        done: bool,
        sections: Vec<String>,
        line_ms: Option<i64>,
        video_ms: Option<i64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.video_ms = video_ms;
        self.line_ms = line_ms;
        let mut names = sections;
        if !names.iter().any(|n| n == section) {
            names.push(section.to_owned());
        }
        self.sections = names.into_iter().map(SharedString::from).collect();
        let time = qc_time_text(ms);
        self.time.update(cx, |s, cx| s.set_value(time, window, cx));
        let section = section.to_owned();
        self.section
            .update(cx, |s, cx| s.set_value(section, window, cx));
        let text = text.to_owned();
        self.note.update(cx, |s, cx| {
            s.set_value(text, window, cx);
            s.focus(window, cx);
        });
        self.done = done;
        cx.notify();
    }

    fn ms(&self, cx: &App) -> Option<i64> {
        parse_qc_time(&self.time.read(cx).value())
    }

    fn can_save(&self, cx: &App) -> bool {
        self.ms(cx).is_some() && !self.note.read(cx).value().trim().is_empty()
    }

    fn try_save(&mut self, cx: &mut Context<Self>) {
        let Some(ms) = self.ms(cx).filter(|_| self.can_save(cx)) else {
            return;
        };
        cx.emit(QcEditorEvent::Save {
            ms,
            section: self.section.read(cx).value().to_string(),
            text: self.note.read(cx).value().to_string(),
            done: self.done,
        });
    }

    fn set_time(&mut self, ms: i64, window: &mut Window, cx: &mut Context<Self>) {
        let text = qc_time_text(ms);
        self.time.update(cx, |s, cx| s.set_value(text, window, cx));
    }
}

fn caption(text: SharedString, c: &ControlColours, cx: &App) -> Div {
    div()
        .type_role(TypeRole::SMALL, cx)
        .text_color(rgba(c.muted))
        .child(text)
}

impl Render for QcNoteEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let tr = self.tr.clone();
        let ms = self.ms(cx);
        let can_save = self.can_save(cx);
        let small = UiFont::current(cx).role_size(TypeRole::SMALL);
        let time_width = {
            let style = window.text_style();
            let mut font = style.font();
            font.features = tnum();
            let run = gpui::TextRun {
                len: "0:00:00.00".len(),
                font,
                ..Default::default()
            };
            f32::from(
                window
                    .text_system()
                    .shape_line("0:00:00.00".into(), small, &[run], None)
                    .width,
            )
            .ceil()
                + 16.0
                + 2.0
        };
        let video = self.video_ms;
        let line = self.line_ms;
        let time_row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(time_width))
                    .type_role(TypeRole::SMALL, cx)
                    .when(ms.is_none(), |d| d.text_color(rgba(c.danger)))
                    .child(TextField::new("qcNoteTime", &self.time).aria_label(tr.time.clone())),
            )
            .child(
                LinkButton::new("qcNoteVideoTime", tr.video_time.clone())
                    .icon("video-seek")
                    .when_some(video, |b, ms| {
                        b.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.set_time(ms, window, cx)
                        }))
                    }),
            )
            .child(
                LinkButton::new("qcNoteLineStart", tr.line_start.clone())
                    .icon("set-start-time")
                    .when_some(line, |b, ms| {
                        b.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                            this.set_time(ms, window, cx)
                        }))
                    }),
            );
        let note_box = div()
            .min_h(px(56.0))
            .max_h(px(140.0))
            .px(px(7.0))
            .py(px(5.0))
            .rounded(px(4.0))
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(
                if self.note.read(cx).focus_handle(cx).is_focused(window) {
                    c.accent
                } else {
                    c.control
                },
            ))
            .child(Textarea::new(&self.note).appearance(false).p_0().h_full());
        let adding = self.adding;
        let hint_fits = adding && {
            let run = TextRun {
                len: tr.hint.len(),
                font: window.text_style().font(),
                ..Default::default()
            };
            let width = window
                .text_system()
                .shape_line(tr.hint.clone(), small, &[run], None)
                .width;
            width <= self.hint_room.get()
        };
        let hint_room = self.hint_room.clone();
        let mut buttons = div().flex().flex_row().items_center().gap(px(8.0));
        if !adding {
            let done = self.done;
            buttons = buttons
                .child(
                    CheckBox::new("qcNoteDoneBox", tr.done.clone())
                        .checked(done)
                        .on_toggle(toggle_listener(cx, |this, on, _, cx| {
                            this.done = on;
                            cx.notify();
                        })),
                )
                .child(
                    Button::new("qcNoteDelete", tr.delete.clone())
                        .danger()
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(QcEditorEvent::Remove))),
                );
        }
        buttons = buttons
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                if hint_room.get() != bounds.size.width {
                                    hint_room.set(bounds.size.width);
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    )
                    .when(hint_fits, |d| {
                        d.child(caption(tr.hint.clone(), &c, cx).whitespace_nowrap())
                    }),
            )
            .child(
                Button::new("qcNoteCancel", tr.cancel.clone())
                    .tooltip(tr.cancel_tip.clone())
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(QcEditorEvent::Cancel))),
            )
            .child(
                Button::new(
                    "qcNoteSave",
                    if adding {
                        tr.add_note.clone()
                    } else {
                        tr.save.clone()
                    },
                )
                .primary()
                .disabled(!can_save)
                .tooltip(if adding {
                    tr.add_tip.clone()
                } else {
                    tr.save_tip.clone()
                })
                .on_click(cx.listener(|this, _, _, cx| this.try_save(cx))),
            );
        div()
            .id("qcNoteEditor")
            .p(px(8.0))
            .bg(rgba(c.raised))
            .border_1()
            .border_color(rgba(c.line))
            .rounded(px(4.0))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let ks = &event.keystroke;
                if ks.key == "enter" && ks.modifiers.control {
                    this.try_save(cx);
                    cx.stop_propagation();
                } else if ks.key == "escape" {
                    cx.emit(QcEditorEvent::Cancel);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .grid()
                    .grid_cols_max_content(2)
                    .gap(px(8.0))
                    .child(caption(tr.time.clone(), &c, cx).self_center())
                    .child(time_row)
                    .child(caption(tr.section.clone(), &c, cx).self_center())
                    .child(
                        EditableComboBox::new(
                            "qcNoteSection",
                            &self.section,
                            self.sections.clone(),
                        )
                        .aria_label(tr.section.clone()),
                    )
                    .child(caption(tr.note.clone(), &c, cx).pt(px(6.0)))
                    .child(note_box)
                    .child(div())
                    .child(buttons),
            )
    }
}

fn icon(role: &str, size: f32, tint: Colour, window: &Window, cx: &App) -> AnyElement {
    let accent = active_theme(cx).roles.accent();
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size), tint, accent, false, window))
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size)).into_any_element())
}

/// Opens qt-final's "Import notes file" chooser and hands the picked file to `then`.
pub(crate) fn choose_notes_file(prompt: String, cx: &mut App, then: fn(PathBuf, &mut App)) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
    else {
        return;
    };
    let role = FileDialogRole::Custom("qcNotes");
    let initial_dir = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(role))
        .map(PathBuf::from)
        .unwrap_or_default();
    let request = OpenFileRequest {
        role,
        prompt_ftl: Cow::Borrowed("qc-notes-import-notes-file-f0b2023f"),
        filters: vec![
            FileFilter::new("qc-notes-qc-notes-txt", ["txt"]),
            hikari_shell::all_files_filter(),
        ],
        multiple: false,
        initial_dir: None,
    };
    backend.open_files(
        request,
        initial_dir,
        prompt.into(),
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            if let Some(dir) = path.parent() {
                cx.default_global::<LastDirMemory>()
                    .remember_directory(role, dir.to_path_buf());
            }
            then(path, cx);
        }),
    );
}

/// Opens qt-final's "Export QC notes" chooser and hands the picked path to `then`.
pub(crate) fn save_notes_file(prompt: String, cx: &mut App, then: fn(PathBuf, &mut App)) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
    else {
        return;
    };
    let role = FileDialogRole::Custom("qcNotes");
    let initial_dir = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(role))
        .map(PathBuf::from)
        .unwrap_or_default();
    let filters = vec![FileFilter::new("qc-notes-qc-notes-txt", ["txt"])];
    let request = SaveFileRequest {
        role,
        prompt_ftl: Cow::Borrowed("qc-notes-export-qc-notes"),
        filters: filters.clone(),
        suggested_name: None,
        default_extension: Some("txt".to_owned()),
        initial_dir: None,
    };
    backend.save_file(
        request,
        initial_dir,
        prompt.into(),
        cx,
        Box::new(move |outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let path = ensure_default_extension(path, &filters, Some("txt"));
            if let Some(dir) = path.parent() {
                cx.default_global::<LastDirMemory>()
                    .remember_directory(role, dir.to_path_buf());
            }
            then(path, cx);
        }),
    );
}

pub(crate) fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

pub(crate) fn toggle_listener<T: 'static>(
    cx: &Context<T>,
    f: impl Fn(&mut T, bool, &mut Window, &mut Context<T>) + 'static,
) -> impl Fn(bool, &mut Window, &mut App) + 'static {
    let this = cx.entity().downgrade();
    move |on, window, cx| {
        let _ = this.update(cx, |t, cx| f(t, on, window, cx));
    }
}

/// qt-final's `FilterChip`: a pill with the label and a chevron, semibold and accent-bordered when on.
pub(crate) fn filter_chip(
    id: impl Into<ElementId>,
    text: SharedString,
    on: bool,
    c: &ControlColours,
    dot: Option<Colour>,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> FilterChip {
    FilterChip {
        id: id.into(),
        text,
        on,
        base: if on { c.select } else { c.raised },
        dot,
        on_click: Rc::new(on_click),
    }
}

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(crate) struct FilterChip {
    id: ElementId,
    text: SharedString,
    on: bool,
    base: Colour,
    dot: Option<Colour>,
    on_click: ClickHandler,
}

impl RenderOnce for FilterChip {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let hover = over(c.hover, Some(self.base));
        let pressed = over(c.pressed, Some(self.base));
        let on_click = self.on_click;
        div()
            .id(self.id)
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(5.0))
            .h(px(CONTROL_HEIGHT))
            .pl(px(8.0))
            .pr(px(6.0))
            .rounded(px(CONTROL_HEIGHT / 2.0))
            .bg(rgba(self.base))
            .border_1()
            .border_color(rgba(if self.on { c.accent } else { c.control }))
            .hover(move |s| s.bg(rgba(hover)))
            .active(move |s| s.bg(rgba(pressed)))
            .on_click(move |event, window, cx| on_click(event, window, cx))
            .when_some(self.dot, |d, dot| {
                d.child(
                    div()
                        .absolute()
                        .left(px(3.0))
                        .top(px((CONTROL_HEIGHT - 4.0) / 2.0 - 1.0))
                        .size(px(4.0))
                        .rounded_full()
                        .bg(rgba(dot)),
                )
            })
            .child(
                div()
                    .max_w(px(200.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .when(self.on, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(self.text),
            )
            .child(icon("chevron-down", 14.0, c.text, window, cx))
    }
}

impl Focusable for QcNoteEditor {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.note.read(cx).focus_handle(cx)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_qc_time;

    #[test]
    fn qc_times_parse_like_qt_final() {
        assert_eq!(parse_qc_time("3:24"), Some(204_000));
        assert_eq!(parse_qc_time(" 0:03:24.5 "), Some(204_500));
        assert_eq!(parse_qc_time("1:02:03.04"), Some(3_723_040));
        assert_eq!(parse_qc_time("12:00:00.123"), Some(43_200_123));
        assert_eq!(parse_qc_time("3:4"), Some(184_000));
        assert_eq!(parse_qc_time("3:240"), None);
        assert_eq!(parse_qc_time("3:24.1234"), None);
        assert_eq!(parse_qc_time("abc"), None);
        assert_eq!(parse_qc_time("600:00:00"), None);
    }
}
