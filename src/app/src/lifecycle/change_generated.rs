//! "Change only this line": one generated Line of an open `.hss` is made different, and its block stays.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable as _, Global,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    px,
};
use gpui_component::input::{InputState, TextareaState};
use hikari_ass::ass_time_text;
use hikari_document::DocumentId;
use hikari_hss::{GeneratedAssLine, HssId, parse_hss_time};
use hikari_hss_session::{
    EditableLine, GeneratedEditError, GeneratedView, HssBinding, SourceState,
    change_generated_line, editable_line, remove_changes, remove_generated_line,
};
use hikari_panel_grid::context_menu::UNDO_GENERATED_CHANGES as UNDO_CHANGES;
use hikari_shell::controls::{EditableComboBox, FooterRole, TextArea, TextField};
use hikari_shell::{
    CommandError, CommandRegistry, DialogContent, DialogWindowSpec, GeneratedLinesChanged,
    GeneratedLinesReady, GeneratedLinesStore, LogNoticeRequest, LogSeverity, Modality,
    current_generated_lines, generated_lines, post_notice,
};
use hikari_subtitle::{DocumentTime, LineId, Record, SectionKind};
use serde_json::{Value, json};

use super::dialog_window::{
    accept, body_text, close, default_button, footer, open_hosted, palette, plain_button, row, tr,
    tr_args, tr_count,
};
use super::generated_lines::{
    Open, change_or_tell, close_bar_in, index_in, line_in, open_in, revision_of,
};
use crate::generated_lines::{is_being_made, make_to_change};

const ID: &str = "changeGeneratedLine";
const CHANGE_LINE: &str = "hss.generated.change_line";
pub(super) const UNDO_CHANGE: &str = "hss.generated.undo_change";
const LEAVE_OUT: &str = "hss.generated.leave_out";
const REMOVE_LINES: &str = "GLOBAL_REMOVE_LINES";
const WIDTH: f32 = 520.0;
const TIME_WIDTH: f32 = 110.0;
const LAYER_WIDTH: f32 = 72.0;

#[derive(Clone, Copy)]
struct Place {
    document: DocumentId,
    source: LineId,
    index: usize,
    revision: u64,
}

struct ChangeGenerated {
    place: Place,
    row: usize,
    before: GeneratedAssLine,
    change: Option<HssId>,
    styles: Vec<SharedString>,
    text: Entity<TextareaState>,
    start: Entity<InputState>,
    end: Entity<InputState>,
    layer: Entity<InputState>,
    style: Entity<InputState>,
    default: FocusHandle,
}

fn milliseconds(time: DocumentTime) -> i64 {
    time.microseconds().div_euclid(1000)
}

fn shown_time(time: DocumentTime) -> String {
    ass_time_text(milliseconds(time))
}

fn styles_of(open: &Open, cx: &App) -> Vec<SharedString> {
    let session = open.session.read(cx);
    let sections = session.document().parts().sections.iter();
    let sections = sections.filter(|section| section.kind == SectionKind::Styles);
    let styles = sections.flat_map(|section| section.records.iter());
    let names = styles.filter_map(|record| match record {
        Record::Style(style) => Some(String::from_utf8_lossy(&style.name).into_owned().into()),
        _ => None,
    });
    names.collect()
}

fn place_in(args: &Value, open: &Open, cx: &App) -> Result<Place, CommandError> {
    Ok(Place {
        document: open.id,
        source: line_in(args)?,
        index: index_in(args).ok_or_else(|| CommandError::Execution("no generated line".into()))?,
        revision: revision_of(open, cx),
    })
}

fn tell(open: &Open, why: &GeneratedEditError, cx: &mut App) {
    let text = match why {
        GeneratedEditError::NotMade(_) => "hss-change-not-ready",
        GeneratedEditError::NoPlace(_) => "hss-change-no-place",
        _ => return super::generated_lines::tell_refused(open, why, cx),
    };
    tell_text(open, text, cx);
}

fn tell_text(open: &Open, text: &str, cx: &mut App) {
    let title = tr(cx, "hss-change-line");
    let mut notice = LogNoticeRequest::new(LogSeverity::Warning, title, tr(cx, text));
    notice.window = crate::document_commands::window_of(open.id, cx);
    post_notice(cx, notice);
}

fn leave_out(open: &Open, place: Place, cx: &mut App) {
    let view = view_now(open, cx);
    change_or_tell(open, "hss-change-step-leave-out", cx, tell, |doc| {
        remove_generated_line(doc, &view, place.source, place.index)
    });
}

fn undo_change(open: &Open, change_id: &HssId, cx: &mut App) {
    let ids = [change_id.clone()];
    change_or_tell(open, "hss-undo-this-change", cx, tell, |doc| {
        remove_changes(doc, &ids)
    });
}

fn undo_changes_of_active(open: &Open, cx: &mut App) {
    let ids: Vec<HssId> = {
        let session = open.session.read(cx);
        let binding = HssBinding::of(session.document());
        let source = binding.zip(session.selection().active);
        let source = source.and_then(|(binding, line)| binding.hss_id(line));
        let changes = binding.into_iter().flat_map(HssBinding::changes);
        let changes = changes.filter(|change| Some(&change.source) == source.as_ref());
        changes.map(|change| change.id.clone()).collect()
    };
    if ids.is_empty() {
        return;
    }
    change_or_tell(open, "hss-undo-its-changes", cx, tell, |doc| {
        remove_changes(doc, &ids)
    });
}

/// A change that was asked for while the Lines of the last edit were still being made.
#[derive(Default)]
struct Waiting {
    asked: Option<Asked>,
    _until_made: Vec<Subscription>,
}

impl Global for Waiting {}

/// What the bar for a generated Line offers besides its source and Bake, with the text of the button: after a Delete the
/// Line can only be left out.
pub(super) fn offered_after(asked: &Value) -> (&'static str, &'static str) {
    let is = |name: &str, wanted: &str| asked.get(name).and_then(Value::as_str) == Some(wanted);
    match is("then", REMOVE_LINES) || is("key", "delete") {
        true => (LEAVE_OUT, "hss-bake-bar-leave-out"),
        false => (CHANGE_LINE, "hss-bake-bar-change"),
    }
}

type Act = fn(&Open, Place, EditableLine, &mut App);

/// What was asked for a generated Line, with the Lines as the user saw them then.
struct Asked {
    place: Place,
    seen: GeneratedView,
    act: Act,
}

impl Asked {
    fn act(self, open: &Open, cx: &mut App) {
        let (now, place) = (view_now(open, cx), self.place);
        let document = open.session.read(cx).document();
        let source = HssBinding::of(document).and_then(|binding| binding.hss_id(place.source));
        let is_ready = |source: &HssId| now.sources.get(source) == Some(&SourceState::Ready);
        let index = match source.filter(is_ready) {
            Some(source) => self.seen.index_in(&now, &source, place.index),
            None => Some(place.index),
        };
        let Some(index) = index else {
            return tell_text(open, "hss-change-moved", cx);
        };
        let place = Place { index, ..place };
        match editable_line(document, &now, place.source, index) {
            Ok(line) => (self.act)(open, place, line, cx),
            Err(GeneratedEditError::NotMade(source)) => {
                if are_to_come(open.id, &source, cx) {
                    self.wait(open.id, cx);
                } else {
                    tell(open, &GeneratedEditError::NotMade(source), cx);
                }
            }
            Err(why) => tell(open, &why, cx),
        }
    }

    fn wait(self, id: DocumentId, cx: &mut App) {
        let store = GeneratedLinesStore::global(cx);
        let ready = cx.subscribe(&store, move |_, ready: &GeneratedLinesReady, cx| {
            if ready.document == id {
                act_after_waiting(id, cx);
            }
        });
        let changed = cx.subscribe(&store, move |_, changed: &GeneratedLinesChanged, cx| {
            if changed.document == id && !is_being_made(id, cx) {
                act_after_waiting(id, cx);
            }
        });
        cx.set_global(Waiting {
            asked: Some(self),
            _until_made: vec![ready, changed],
        });
    }
}

fn act_after_waiting(id: DocumentId, cx: &mut App) {
    let asked = std::mem::take(cx.default_global::<Waiting>()).asked;
    let (Some(asked), Some(open)) = (asked, Open::of(id, cx)) else {
        return;
    };
    if asked.place.revision == revision_of(&open, cx) {
        asked.act(&open, cx);
    } else {
        tell_text(&open, "hss-change-not-ready", cx);
    }
}

/// Whether Lines of `source` that can be changed are being made, or are now asked for.
fn are_to_come(id: DocumentId, source: &HssId, cx: &mut App) -> bool {
    match current_generated_lines(id, cx) {
        Some(_) => make_to_change(id, source.clone(), cx),
        None => is_being_made(id, cx),
    }
}

/// The generated Lines as they are for the Document now, or none.
fn view_now(open: &Open, cx: &App) -> GeneratedView {
    current_generated_lines(open.id, cx).unwrap_or_default()
}

fn line_at(open: &Open, place: Place, cx: &App) -> Result<EditableLine, GeneratedEditError> {
    let view = view_now(open, cx);
    let document = open.session.read(cx).document();
    editable_line(document, &view, place.source, place.index)
}

/// Does `act` with the Line at `place`. What was typed before is an edit of its own, as when the user leaves the Line.
fn act_on(open: &Open, place: Place, act: Act, cx: &mut App) {
    let seen = generated_lines(open.id, cx).unwrap_or_default();
    open.session.update(cx, |session, cx| {
        session.commit_pending_edits(cx);
        session.commit_draft(cx);
    });
    let place = Place {
        revision: revision_of(open, cx),
        ..place
    };
    let open = open.clone();
    cx.defer(move |cx| Asked { place, seen, act }.act(&open, cx));
}

fn show_window(open: &Open, place: Place, line: EditableLine, cx: &mut App) {
    let EditableLine { line, change } = line;
    let row = open.session.read(cx).document().row(place.source);
    let styles = styles_of(open, cx);
    let title = tr(cx, "hss-change-line");
    open_hosted(ID, cx, move |window, cx| {
        let default = cx.focus_handle().tab_stop(true);
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .default_value(line.text.clone())
        });
        let mut field = |value: String| {
            let value = SharedString::from(value);
            cx.new(|cx| InputState::new(window, cx).default_value(value))
        };
        let fields = [
            field(shown_time(line.start)),
            field(shown_time(line.end)),
            field(line.layer.to_string()),
            field(line.style.clone()),
        ];
        let [start, end, layer, style] = fields;
        let typing = text.read(cx).focus_handle(cx);
        let view = cx.new(|cx| {
            for field in [&start, &end, &layer, &style] {
                cx.observe(field, |_, _, cx| cx.notify()).detach();
            }
            ChangeGenerated {
                place,
                row: row.map_or(0, |row| row + 1),
                before: line,
                change,
                styles,
                text,
                start,
                end,
                layer,
                style,
                default: default.clone(),
            }
        });
        let mut spec = DialogWindowSpec::new(ID, title);
        spec.modality = Modality::Window;
        spec.initial_focus = Some(typing);
        spec.default_button = Some(default);
        let on_enter = view.clone();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            on_enter.update(cx, |view, cx| view.finish(cx));
        }));
        (view, spec)
    });
}

/// What the fields say, or `None` while one of them can't be used.
struct Typed {
    text: String,
    start: Option<DocumentTime>,
    end: Option<DocumentTime>,
    layer: i64,
    style: String,
}

impl ChangeGenerated {
    fn time(
        field: &Entity<InputState>,
        before: DocumentTime,
        cx: &App,
    ) -> Option<Option<DocumentTime>> {
        let typed = field.read(cx).value();
        let typed = typed.trim();
        if typed == shown_time(before) {
            return Some(None);
        }
        parse_hss_time(typed, false).ok().map(Some)
    }

    fn typed(&self, cx: &App) -> Option<Typed> {
        let start = Self::time(&self.start, self.before.start, cx)?;
        let end = Self::time(&self.end, self.before.end, cx)?;
        if end.unwrap_or(self.before.end) < start.unwrap_or(self.before.start) {
            return None;
        }
        let style = self.style.read(cx).value().trim().to_owned();
        Some(Typed {
            text: self.text.read(cx).value().replace('\n', "\\N"),
            start,
            end,
            layer: self.layer.read(cx).value().trim().parse().ok()?,
            style: (!style.is_empty()).then_some(style)?,
        })
    }

    /// The Document, while the Line is still the one that the window shows.
    fn open(&self, cx: &App) -> Option<Open> {
        let open = Open::of(self.place.document, cx)?;
        let line = line_at(&open, self.place, cx).ok()?;
        (line.line == self.before && line.change == self.change).then_some(open)
    }

    fn tell_stale(&self, cx: &mut App) {
        let title = tr(cx, "hss-change-line");
        let text = tr(cx, "hss-change-stale");
        let mut notice = LogNoticeRequest::new(LogSeverity::Warning, title, text);
        notice.window = crate::document_commands::window_of(self.place.document, cx);
        post_notice(cx, notice);
    }

    fn finish(&mut self, cx: &mut Context<Self>) {
        let Some(typed) = self.typed(cx) else {
            return;
        };
        let Some(open) = self.open(cx) else {
            return self.tell_stale(cx);
        };
        let place = self.place;
        cx.defer(move |cx| {
            accept(ID, cx);
            let view = view_now(&open, cx);
            change_or_tell(&open, "hss-change-line", cx, tell, |doc| {
                change_generated_line(doc, &view, place.source, place.index, |line| {
                    line.start = typed.start.unwrap_or(line.start);
                    line.end = typed.end.unwrap_or(line.end);
                    line.text = typed.text;
                    line.layer = typed.layer;
                    line.style = typed.style;
                })
            });
        });
    }

    fn end_with(&self, act: impl FnOnce(&Open, &mut App) + 'static, cx: &mut Context<Self>) {
        let Some(open) = self.open(cx) else {
            return self.tell_stale(cx);
        };
        cx.defer(move |cx| {
            accept(ID, cx);
            act(&open, cx);
        });
    }
}

impl Render for ChangeGenerated {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let line = [("line", self.row.to_string())];
        let named = |id: &str, field: AnyElement| {
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(tr(cx, id))
                .child(field)
        };
        let input = |id: &'static str, name: &str, state: &Entity<InputState>, width: f32| {
            let field = TextField::new(id, state).aria_label(tr(cx, name));
            named(name, div().w(px(width)).child(field).into_any_element())
        };
        let style = EditableComboBox::new("change-style", &self.style, self.styles.clone())
            .aria_label(tr(cx, "hss-change-style"));
        let fields = row(cx)
            .gap(px(12.0))
            .child(input(
                "change-start",
                "hss-change-start",
                &self.start,
                TIME_WIDTH,
            ))
            .child(input("change-end", "hss-change-end", &self.end, TIME_WIDTH))
            .child(input(
                "change-layer",
                "hss-change-layer",
                &self.layer,
                LAYER_WIDTH,
            ))
            .child(named("hss-change-style", style.into_any_element()).flex_1());
        let text = TextArea::new("change-text", &self.text).aria_label(tr(cx, "hss-change-text"));
        body_text(
            div()
                .w(px(WIDTH))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .text_color(p.muted)
                        .child(tr_args(cx, "hss-change-stays", &line)),
                )
                .child(named("hss-change-text", text.into_any_element()))
                .child(fields),
        )
    }
}

impl DialogContent for ChangeGenerated {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut actions = Vec::new();
        let place = self.place;
        let view = cx.entity();
        let leave = tr(cx, "hss-change-leave-out");
        actions.push(
            plain_button("change-leave-out", leave, true, cx, move |_, _, cx| {
                view.update(cx, |view, cx| {
                    view.end_with(move |open, cx| leave_out(open, place, cx), cx);
                });
            })
            .into_any_element(),
        );
        if let Some(change) = self.change.clone() {
            let view = cx.entity();
            let undo = tr(cx, "hss-undo-this-change");
            actions.push(
                plain_button("change-undo", undo, true, cx, move |_, _, cx| {
                    let change = change.clone();
                    view.update(cx, |view, cx| {
                        view.end_with(move |open, cx| undo_change(open, &change, cx), cx);
                    });
                })
                .into_any_element(),
            );
        }
        actions
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let view = cx.entity();
        let done = default_button(
            "change-apply",
            tr(cx, "hss-change-apply"),
            &self.default,
            move |_, _, cx| view.update(cx, |view, cx| view.finish(cx)),
        )
        .disabled(self.typed(cx).is_none());
        let cancel = tr(cx, "documents-cancel");
        let cancel = plain_button("change-cancel", cancel, true, cx, |_, _, cx| close(ID, cx));
        footer(vec![
            (FooterRole::Accept, done.into_any_element()),
            (FooterRole::Reject, cancel.into_any_element()),
        ])
    }
}

/// The last edit whose left-out changes the user heard of.
#[derive(Default)]
struct Told(u64);

impl Global for Told {}

/// Says that an edit took changes of generated Lines away with the Lines they were for.
pub(crate) fn tell_left_out_changes(document: DocumentId, cx: &mut App) {
    let Some(open) = Open::of(document, cx) else {
        return;
    };
    let binding = HssBinding::of(open.session.read(cx).document());
    let Some(left_out) = binding.and_then(HssBinding::left_out) else {
        return;
    };
    let told = cx.default_global::<Told>();
    if left_out.edit <= told.0 {
        return;
    }
    told.0 = left_out.edit;
    let count = i64::try_from(left_out.changes).unwrap_or(i64::MAX);
    let text = tr_count(cx, "hss-changes-left-out", count, &[]);
    let title = tr(cx, "hss-generated-lines");
    let mut notice = LogNoticeRequest::new(LogSeverity::Warning, title, text);
    notice.window = crate::document_commands::window_of(document, cx);
    post_notice(cx, notice);
}

pub(super) fn register(registry: &mut CommandRegistry) {
    registry.register_handler(CHANGE_LINE, |args, window, cx| {
        let open = open_in(window.as_deref(), cx)?;
        let place = place_in(args, &open, cx)?;
        close_bar_in(window.as_deref(), cx);
        act_on(&open, place, show_window, cx);
        Ok(json!({ "dialog": ID }))
    });
    registry.register_handler(LEAVE_OUT, |args, window, cx| {
        let open = open_in(window.as_deref(), cx)?;
        let place = place_in(args, &open, cx)?;
        close_bar_in(window.as_deref(), cx);
        let leave: Act = |open, place, _, cx| leave_out(open, place, cx);
        act_on(&open, place, leave, cx);
        Ok(Value::Null)
    });
    registry.register_handler(UNDO_CHANGES, |_, window, cx| {
        let open = open_in(window.as_deref(), cx)?;
        undo_changes_of_active(&open, cx);
        Ok(Value::Null)
    });
    registry.register_handler(UNDO_CHANGE, |args, window, cx| {
        let open = open_in(window.as_deref(), cx)?;
        if let Some(change) = args.get("change").and_then(Value::as_str) {
            let change = HssId::parse(change)
                .map_err(|_| CommandError::Execution("no such change".into()))?;
            undo_change(&open, &change, cx);
            return Ok(Value::Null);
        }
        let place = place_in(args, &open, cx)?;
        let undo: Act = |open, _, line, cx| {
            if let Some(change) = line.change {
                undo_change(open, &change, cx);
            }
        };
        act_on(&open, place, undo, cx);
        Ok(Value::Null)
    });
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::Duration;

    use gpui::TestAppContext;
    use hikari_shell::allow_hss_lua;

    use super::*;
    use crate::background_save::tests::Desk;

    const SONG: &str = "HikariSub Source 1\n\n[style Song]\nfont: 40 Arial\n\n\
        [karaoke kkkkkkkk] 0:01 0:03\nstyle: Song\n~ 0 hi\n~ 50 ka\n\n\
        [template tttttttt]\ntemplater: aegisub\nclass: syl\nstyle: Song\nbody:\n  {\\frz!syl.i!}\n";

    fn left_out(open: &Open, cx: &App) -> Vec<String> {
        let document = open.session.read(cx).document();
        let changes = HssBinding::of(document).unwrap().changes();
        let place = |place: &hikari_hss::ChangePlace| {
            let parts: Vec<String> = place.parts.iter().map(ToString::to_string).collect();
            format!("{} {}", parts.join(" "), place.unit.as_deref().unwrap())
        };
        changes.map(|change| place(&change.place)).collect()
    }

    #[gpui::test]
    fn a_line_asked_for_while_typing_is_the_one_the_user_saw(cx: &mut TestAppContext) {
        let settle = |cx: &mut TestAppContext| {
            cx.executor().advance_clock(Duration::from_millis(200));
            cx.run_until_parked();
        };
        let (_desk, open) = cx.update(|cx| {
            let desk = Desk::new("change-after-typing", cx);
            crate::generated_lines::install(cx);
            let file = desk.folder.join("song.hss");
            fs::write(&file, SONG).unwrap();
            let args = json!({ "file": file });
            CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
            let open = Open::of(desk.workspace.read(cx).active_document().unwrap(), cx).unwrap();
            allow_hss_lua(open.id, cx);
            (desk, open)
        });
        settle(cx);
        let (line, sung) = cx.update(|cx| {
            let line = open.session.read(cx).document().lines().next().unwrap();
            (line.id, line.text.to_vec())
        });
        let typed_and_deleted = [[&sung[..], b"x"].concat(), sung.clone()];
        let typed_before = [[b"{\\k20}fu", &sung[..]].concat()];
        for (typed, left) in [
            (&typed_and_deleted[..], "syl 2 ka"),
            (&typed_before, "syl 3 ka"),
        ] {
            cx.update(|cx| {
                let view = generated_lines(open.id, cx).unwrap();
                let lines = view.lines.values().next().unwrap();
                let index = lines.iter().position(|line| line.text.ends_with("ka"));
                open.session.update(cx, |session, cx| {
                    for text in typed {
                        session.edit_draft_text(line, text.clone(), cx);
                    }
                });
                let args = json!({ "line": line.0, "index": index.unwrap() });
                CommandRegistry::dispatch_global(LEAVE_OUT, &args, None, cx).unwrap();
            });
            settle(cx);
            cx.update(|cx| {
                assert_eq!(left_out(&open, cx), [left]);
                open.session.update(cx, |session, cx| session.undo(cx));
            });
            settle(cx);
        }
    }
}
