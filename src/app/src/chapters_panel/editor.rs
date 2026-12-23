use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FocusHandle, KeyDownEvent,
    Render, ScrollHandle, SharedString, Subscription, WeakEntity, Window, accesskit, div,
    prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_matroska::mux::chapters::{ChapterDisplay, ChapterSet};
use hikari_mkv_panel::chapter_draft::{
    ChapterDraft, DraftFault, DraftRow, Place, from_ms, parse_time, to_ms,
};
use hikari_mkv_panel::chapters::{change_chapters, chapters_in, names_language};
use hikari_mkv_panel::{chapter_time, chapters_not_changed};
use hikari_settings::WindowId;
use hikari_shell::controls::{Button, CheckBox, FooterRole, ScrollBar, TextField};
use hikari_shell::{
    DocumentSessionEntity, I18nHandle, LocaleDirectionExt as _, WorkspaceHandle, active_theme,
    program_direction,
};
use hikari_tools_ui::is_valid_language_tag;

use super::import::snap_start_in;
use super::tr;
use crate::lifecycle::dialog_window::{
    DialogChrome, DialogSpec, check_box, close_window, dialog_chrome, field_box, footer,
    icon_text_button, open_dialog, palette, plain_button, primary_button, retitle_with_language,
    row, scroll_list, section_label,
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

/// The text fields for what is selected in the tree.
#[derive(Default)]
struct Fields {
    start: Option<Entity<InputState>>,
    end: Option<Entity<InputState>>,
    names: Vec<NameFields>,
    subscriptions: Vec<Subscription>,
}

/// A change to many chapters that asks for one value first.
struct Asking {
    what: Bulk,
    value: Entity<InputState>,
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

/// The chapter editor: a copy of the open `.hss`'s editions and chapters, saved as one undo step.
pub(super) struct ChapterEditor {
    window: WindowId,
    session: Entity<DocumentSessionEntity>,
    opened: ChapterSet,
    draft: ChapterDraft,
    language: String,
    selected: Place,
    fields: Fields,
    asking: Option<Asking>,
    replaces_newer: bool,
    focus: FocusHandle,
    tree_focus: FocusHandle,
    scroll: ScrollHandle,
}

pub(super) fn open(window: WindowId, session: Entity<DocumentSessionEntity>, cx: &mut App) {
    let title = |cx: &App| tr("matroska-edit-chapters-title", cx);
    let spec = DialogSpec {
        id: "chapterEditor",
        title: title(cx),
        width: 860.0,
        height: 560.0,
        resizable: true,
        activate: true,
    };
    open_dialog(
        spec,
        cx,
        move |gpui_window, cx: &mut Context<ChapterEditor>| {
            retitle_with_language(title, gpui_window, cx);
            let opened = chapters_in(session.read(cx)).unwrap_or_default();
            let language = names_language(session.read(cx));
            let focus = cx.focus_handle();
            let tree_focus = cx.focus_handle().tab_stop(true);
            gpui_window.focus(&tree_focus, cx);
            let mut editor = ChapterEditor {
                window,
                session,
                draft: ChapterDraft::new(opened.clone()),
                opened,
                language,
                selected: Place::Edition(0),
                fields: Fields::default(),
                asking: None,
                replaces_newer: false,
                focus,
                tree_focus,
                scroll: ScrollHandle::new(),
            };
            let first = editor.draft.rows().get(1).map(|row| row.place);
            editor.select(first.unwrap_or(Place::Edition(0)), gpui_window, cx);
            editor
        },
    );
}

impl ChapterEditor {
    fn select(&mut self, place: Place, window: &mut Window, cx: &mut Context<Self>) {
        self.selected = place;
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
            let time = |ns| chapter_time(to_ms(ns)).to_string();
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
            .map(|name| ChapterDisplay {
                title: name.title.read(cx).value().to_string(),
                language_bcp47: name.language.read(cx).value().trim().to_owned(),
                language_legacy: None,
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

    /// Text in a field that the draft can't take, which is then not what is shown.
    fn unread_field(&self, cx: &App) -> Option<&'static str> {
        let text = |field: &Entity<InputState>| field.read(cx).value().to_string();
        let no_time = |field: &Option<Entity<InputState>>, may_be_empty: bool| {
            field.as_ref().is_some_and(|field| {
                let text = text(field);
                !(may_be_empty && text.trim().is_empty()) && parse_time(&text).is_none()
            })
        };
        if no_time(&self.fields.start, false) || no_time(&self.fields.end, true) {
            return Some("matroska-chapter-time-not-read");
        }
        let bad_tag = |name: &NameFields| {
            let tag = text(&name.language);
            tag.trim().is_empty() || !is_valid_language_tag(tag.trim())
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
            DraftFault::EndsBeforeItStarts => "matroska-chapter-ends-before-start",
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
            Place::Chapter(uid) => self.draft.chapter(uid).map(|c| to_ms(c.start_ns)),
            Place::Edition(_) => None,
        };
        let here = crate::window_media::for_window(self.window, cx, |cx| {
            crate::window_media::window_video_panel(cx)
                .is_some()
                .then(|| i64::from(super::position_ms(cx)))
        });
        let start = here.flatten().or(beside).unwrap_or(0);
        let mut args = FluentArgs::new();
        let rows = self.draft.rows();
        let count = rows.iter().filter(|row| row.start_ms.is_some()).count();
        args.set("arg1", count + 1);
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

    fn delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rows = self.draft.rows();
        let at = rows.iter().position(|row| row.place == self.selected);
        if !self.draft.delete(self.selected) {
            return;
        }
        let rows = self.draft.rows();
        let next = at.map(|at| at.min(rows.len().saturating_sub(1)));
        let next = next.and_then(|at| rows.get(at)).map(|row| row.place);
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
        self.asking = Some(Asking { what, value });
        cx.notify();
    }

    fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(asking) = &self.asking else {
            return;
        };
        let text = asking.value.read(cx).value().to_string();
        let shift = signed_time(&text);
        if asking.what == Bulk::Shift && shift.is_none() {
            return;
        }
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
        let start_of = snap_start_in(self.window, cx);
        self.change(window, cx, |this| {
            if let Some(start_of) = start_of {
                this.draft.snap(start_of);
            }
            None
        });
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.asking.take().is_some() {
            window.focus(&self.tree_focus, cx);
            cx.notify();
        } else {
            close_window(window);
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fault(cx).is_some() {
            return;
        }
        let now = chapters_in(self.session.read(cx)).unwrap_or_default();
        if now != self.opened && !self.replaces_newer {
            self.replaces_newer = true;
            cx.notify();
            return;
        }
        let set = self.draft.clone().into_set();
        let name = tr("matroska-edit-chapters-title", cx);
        match change_chapters(&self.session, &name, |open| *open = set, cx) {
            Ok(()) => close_window(window),
            Err(why) => chapters_not_changed(&why, cx),
        }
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
            ("delete", _) => return self.delete(window, cx),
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

    fn row_name(&self, index: usize, item: &DraftRow, cx: &App) -> SharedString {
        if let Some(name) = item.name.clone().filter(|name| !name.is_empty()) {
            return name.into();
        }
        let (id, number) = match item.place {
            Place::Edition(at) => ("matroska-edition-number", at + 1),
            Place::Chapter(_) => ("matroska-mux-chapter-number", index),
        };
        let mut args = FluentArgs::new();
        args.set("arg1", number);
        let i18n = cx.global::<I18nHandle>().0.read(cx).runtime();
        i18n.format(id, &args).into()
    }

    fn tree_row(&self, index: usize, item: &DraftRow, cx: &mut Context<Self>) -> AnyElement {
        let p = palette(cx);
        let place = item.place;
        let selected = place == self.selected;
        let chosen = active_theme(cx).roles.select().to_hsla();
        let name = self.row_name(index, item, cx);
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
            .when(selected, |line| line.aria_active_descendant().bg(chosen))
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

    fn tree(&self, cx: &mut Context<Self>) -> Div {
        let rows: Vec<_> = self
            .draft
            .rows()
            .iter()
            .enumerate()
            .map(|(index, item)| self.tree_row(index, item, cx))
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
        let delete = button("delete", "matroska-delete", deletes, cx)
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.delete(window, cx)));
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
                    this.draft.change_edition(index, |e| e.ordered = !ordered);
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

    fn question(&self, cx: &mut Context<Self>) -> Option<Div> {
        let asking = self.asking.as_ref()?;
        let (label, help) = match asking.what {
            Bulk::Renumber => ("matroska-chapters-names", "matroska-chapters-names-help"),
            Bulk::Shift => ("matroska-chapters-shift-by", "matroska-chapters-shift-help"),
        };
        let label = tr(label, cx);
        let field = TextField::new("chapters-bulk", &asking.value).aria_label(label.clone());
        let apply = Button::new("chapters-apply", tr("matroska-chapters-apply", cx))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.answer(window, cx)));
        Some(
            Self::labelled(label, cx)
                .child(div().w(px(220.0)).child(field))
                .child(apply)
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
        if self.replaces_newer {
            return Some(warning(tr("matroska-chapters-changed-since", cx)).into_any_element());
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

    fn bulk_buttons(&self, window: &Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let editor = cx.entity().downgrade();
        let reads = self.unread_field(cx).is_none();
        let asks = |what: Bulk, editor: &WeakEntity<Self>| {
            let editor = editor.clone();
            move |_: &ClickEvent, window: &mut Window, cx: &mut App| {
                let _ = editor.update(cx, |this, cx| this.ask(what, window, cx));
            }
        };
        let snaps = snap_start_in(self.window, cx).is_some();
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

/// [`parse_time`] with a `-` or `+` before it.
fn signed_time(text: &str) -> Option<i64> {
    let text = text.trim();
    match text.strip_prefix(['-', '\u{2212}']) {
        Some(time) => parse_time(time).map(|ms| -ms),
        None => parse_time(text.strip_prefix('+').unwrap_or(text)),
    }
}

impl Render for ChapterEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let can_save = self.fault(cx).is_none() && self.is_open(cx);
        let columns = row(cx)
            .flex_1()
            .min_h_0()
            .gap(px(24.0))
            .child(self.tree(cx))
            .child(
                div()
                    .id("chapter-details")
                    .flex_1()
                    .min_w_0()
                    .overflow_y_scroll()
                    .child(self.details(cx)),
            );
        let mut body = vec![columns.into_any_element()];
        body.extend(self.question(cx).map(IntoElement::into_any_element));
        body.extend(self.news(cx));
        let editor = cx.entity().downgrade();
        let save_label = if self.replaces_newer {
            "matroska-chapters-replace"
        } else {
            "matroska-chapters-save"
        };
        let saving = editor.clone();
        let save = primary_button(
            "chapters-save",
            tr(save_label, cx),
            can_save,
            cx,
            move |_, window, cx| {
                let _ = saving.update(cx, |this, cx| this.save(window, cx));
            },
        );
        let cancel = plain_button(
            "chapters-cancel",
            tr("matroska-cancel", cx),
            true,
            cx,
            |_, window, _| close_window(window),
        );
        let chrome = DialogChrome {
            body,
            leading: self.bulk_buttons(window, cx),
            buttons: footer(vec![
                (FooterRole::Accept, save.into_any_element()),
                (FooterRole::Reject, cancel.into_any_element()),
            ]),
            flush: false,
        };
        let answering = editor.clone();
        dialog_chrome(
            chrome,
            &self.focus,
            cx,
            move |window, cx| {
                let _ = editor.update(cx, |this, cx| this.escape(window, cx));
            },
            move |window, cx| {
                let _ = answering.update(cx, |this, cx| {
                    if this.asking.is_some() {
                        this.answer(window, cx);
                    } else {
                        this.save(window, cx);
                    }
                });
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shift_goes_both_ways() {
        assert_eq!(signed_time("-0:00:01.5"), Some(-1_500));
        assert_eq!(signed_time("+2"), Some(2_000));
        assert_eq!(signed_time("--2"), None);
    }
}
