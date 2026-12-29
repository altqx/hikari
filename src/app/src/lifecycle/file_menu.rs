use std::cell::RefCell;
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{
    AnyElement, App, AppContext as _, BorrowAppContext as _, Context, FocusHandle, FontWeight,
    Global, IntoElement, ParentElement, Pixels, Render, ScrollHandle, SharedString, Styled,
    WeakEntity, Window, div, prelude::*, px,
};
use hikari_document::DocumentId;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{FooterRole, ScrollBar, Segment, SegmentedButtons};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DialogContent, DialogWindowSpec, Modality,
    Need, SettingsHandle, TabId, ViewTabId, WorkspaceHandle, apply_unapplied_work, command_window,
    commit_pending_edits, dialog_text_size, discard_unapplied_work, has_unapplied_work,
    next_shell_window, set_save_document, shell_window_of,
};
use hikari_tools_ui::{translation_mode_on, turn_off_translation_mode_of};
use serde_json::{Value, json};

use super::ai_files::ask_about_ai_files;
use super::dialog_window::{
    body_text, danger_button, default_button, field_box, footer, open_hosted, palette,
    plain_button, scroll_list, tr, tr_args, tr_count,
};
use super::message_box::{Severity, message_body, spoken_message};
use super::saving::{
    ask_for_encoding, confirm_over_disk, confirm_script_info, pick_save_path, save_all, save_as,
    save_then, tab_title,
};
use super::still_saving::offer_to_close_anyway;
use super::{RestartOnXWayland, view_close};
use crate::background_save::{Awaited, after_saves, are_over, is_left_to_its_autosave};
use crate::document_commands::{
    SaveFailure, close_document, document_to_save, mixes_encodings, save_and_then,
};
use crate::launch_handover::started_program;
use crate::tab_media::carry_tab_media;

const QUESTION: &str = "closeQuestion";
const REVIEW: &str = "unsavedChanges";
const REVIEW_GAP: Pixels = px(12.0);
const ROW_HEIGHT: f32 = 48.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CloseKind {
    Quit,
    Tab(DocumentId),
    New(DocumentId),
    Session,
    Window(WindowId),
    Command(Wording),
}

/// The `UnsavedChanges.qml` wording for a review another command asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wording {
    All,
    Files,
    Open,
    Tab,
}

type Step = Box<dyn FnOnce(&mut App)>;

type Listed<T> = Rc<dyn Fn(&App) -> Vec<T>>;

struct PendingStep {
    step: Step,
    listed: Listed<DocumentId>,
}

impl Global for PendingStep {}

#[derive(Default)]
struct WaitingSteps(VecDeque<Step>);

impl Global for WaitingSteps {}

/// The close whose chosen saves still run, by number: a cancelled one closes nothing when they end.
struct SavingToClose(u64);

impl Global for SavingToClose {}

static NEXT_CLOSE: AtomicU64 = AtomicU64::new(1);

/// The documents the user chose not to save, for when a close asks again about others.
#[derive(Default)]
struct NotToSave(Vec<DocumentId>);

impl Global for NotToSave {}

fn is_reviewing(cx: &App) -> bool {
    cx.has_global::<PendingStep>()
        || cx.has_global::<SavingToClose>()
        || view_close::is_asking(cx)
        || super::dialog_window::is_open(QUESTION, cx)
        || super::dialog_window::is_open(REVIEW, cx)
}

/// Whether a close waits for saves the user chose, or for an answer.
pub(crate) fn is_close_under_way(cx: &App) -> bool {
    is_reviewing(cx)
}

/// Runs `step` now, or once the open question about unsaved files is answered.
pub(crate) fn after_review(step: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    if is_reviewing(cx) {
        let waiting = &mut cx.default_global::<WaitingSteps>().0;
        waiting.push_back(Box::new(step));
    } else {
        step(cx);
    }
}

fn run_waiting(cx: &mut App) {
    cx.defer(|cx| {
        while !is_reviewing(cx) {
            let Some(step) = cx.default_global::<WaitingSteps>().0.pop_front() else {
                return;
            };
            step(cx);
        }
    });
}

/// Runs `step` once no awaited save runs and no question about unsaved files is open.
fn once_saved(
    awaited: impl Fn(&App) -> Awaited + 'static,
    step: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let now = awaited(cx);
    if !are_over(&now, cx) {
        offer_to_close_anyway(now.clone(), cx);
        after_saves(now, move |cx| once_saved(awaited, step, cx), cx);
    } else if is_reviewing(cx) {
        after_review(move |cx| once_saved(awaited, step, cx), cx);
    } else {
        step(cx);
    }
}

/// Asks about the listed documents with unsaved changes once their saves are over, then runs `then`; Cancel drops it.
/// `listed` is asked again after every wait.
pub(crate) fn review_then(
    listed: impl Fn(&App) -> Vec<DocumentId> + 'static,
    wording: Wording,
    then: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let listed: Listed<DocumentId> = Rc::new(listed);
    let awaited = Rc::clone(&listed);
    once_saved(
        move |cx| Awaited::Of(awaited(cx)),
        move |cx| review_saved(listed, wording, then, cx),
        cx,
    );
}

fn review_saved(
    listed: Listed<DocumentId>,
    wording: Wording,
    then: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let wanted = listed(cx);
    let docs: Vec<Unsaved> = unsaved_documents(cx)
        .into_iter()
        .filter(|doc| wanted.contains(&doc.id))
        .collect();
    if docs.is_empty() {
        then(cx);
    } else {
        cx.set_global(PendingStep {
            step: Box::new(then),
            listed,
        });
        review(CloseKind::Command(wording), docs, cx);
    }
}

/// [`review_then`] over the documents among `tabs`, after the view tabs among them agreed to close.
pub(crate) fn review_tabs_then(
    tabs: impl Fn(&App) -> Vec<TabId> + 'static,
    wording: Wording,
    then: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    let views: Vec<ViewTabId> = tabs(cx).iter().filter_map(|tab| tab.view()).collect();
    let documents = move |cx: &App| {
        let tabs = tabs(cx).into_iter();
        tabs.filter_map(TabId::document).collect()
    };
    let review = move |cx: &mut App| review_then(documents, wording, then, cx);
    if view_close::any_changed(&views, cx) {
        ask_views(views, review, cx);
    } else {
        review(cx);
    }
}

/// Runs `then` once the view tabs agreed to close; a refusal is a cancelled close.
fn ask_views(views: Vec<ViewTabId>, then: impl FnOnce(&mut App) + 'static, cx: &mut App) {
    let then = |cx: &mut App| {
        then(cx);
        run_waiting(cx);
    };
    view_close::ask_views(views, then, cancel_close, cx);
}

#[cfg(test)]
pub(crate) fn answer_review(lets_through: bool, cx: &mut App) {
    if lets_through {
        let kind = open_question(cx).unwrap_or(CloseKind::Command(Wording::Open));
        finish_close(kind, cx);
    } else {
        cancel_close(cx);
    }
}

#[derive(Clone)]
pub(super) struct Unsaved {
    pub(super) id: DocumentId,
    pub(super) title: String,
    folder: String,
    pub(super) untitled: bool,
}

#[derive(Clone)]
struct Choice {
    doc: Unsaved,
    save: bool,
    path: Option<PathBuf>,
}

impl Choice {
    fn save(doc: Unsaved) -> Self {
        Self {
            doc,
            save: true,
            path: None,
        }
    }
}

struct Words {
    title: SharedString,
    many: SharedString,
    one: SharedString,
    save: SharedString,
    discard: SharedString,
}

fn words(kind: CloseKind, n: usize, name: &str, cx: &App) -> Words {
    let name = [("arg1", name.to_owned())];
    let count = i64::try_from(n).unwrap_or(i64::MAX);
    match kind {
        CloseKind::Quit => Words {
            title: tr(cx, "documents-quit"),
            many: tr_count(
                cx,
                "documents-save-the-changes-to-documents-81da8443",
                count,
                &[],
            ),
            one: tr_args(cx, "documents-save-the-changes-to-before-6f9b955f", &name),
            save: tr(cx, "documents-save-and-quit"),
            discard: tr(cx, "documents-quit-without-saving"),
        },
        CloseKind::Tab(_) | CloseKind::Command(Wording::Tab) => Words {
            title: tr(cx, "documents-close-tab"),
            many: SharedString::default(),
            one: tr_args(cx, "documents-save-the-changes-to-before-395937c7", &name),
            save: tr(cx, "documents-save-and-close"),
            discard: tr(cx, "documents-close-without-saving"),
        },
        CloseKind::New(_) => Words {
            title: tr(cx, "documents-remove-subtitles-from-the-editor"),
            many: SharedString::default(),
            one: tr_args(cx, "documents-save-the-changes-to-before-9de95384", &name),
            save: tr(cx, "documents-save-and-remove"),
            discard: tr(cx, "documents-remove-without-saving"),
        },
        CloseKind::Session => Words {
            title: tr(cx, "documents-load-session"),
            many: tr_count(
                cx,
                "documents-save-the-changes-to-documents-ff52c29c",
                count,
                &[],
            ),
            one: tr_args(cx, "documents-save-the-changes-to-before-0237ffbd", &name),
            save: tr(cx, "documents-save-and-load"),
            discard: tr(cx, "documents-load-without-saving"),
        },
        CloseKind::Window(_) | CloseKind::Command(Wording::All) => Words {
            title: tr(
                cx,
                if matches!(kind, CloseKind::Window(_)) {
                    "documents-close-window"
                } else {
                    "documents-close-all-tabs"
                },
            ),
            many: tr_count(
                cx,
                "documents-save-the-changes-to-documents-c7156dc9",
                count,
                &[],
            ),
            one: tr_args(cx, "documents-save-the-changes-to-before-395937c7", &name),
            save: tr(cx, "documents-save-and-close"),
            discard: tr(cx, "documents-close-without-saving"),
        },
        CloseKind::Command(wording) => Words {
            title: tr(
                cx,
                if wording == Wording::Files {
                    "documents-open-files"
                } else {
                    "documents-open-subtitles"
                },
            ),
            many: SharedString::default(),
            one: tr_args(cx, "documents-save-the-changes-to-before-7fe85f60", &name),
            save: tr(cx, "documents-save-and-open"),
            discard: tr(cx, "documents-open-without-saving"),
        },
    }
}

/// The open documents Save all writes.
pub(super) fn edited_documents(cx: &mut App) -> Vec<Unsaved> {
    commit_pending_edits(cx);
    describe(&open_documents_where(is_edited, cx), cx)
}

/// The open documents a close asks about.
fn unsaved_documents(cx: &mut App) -> Vec<Unsaved> {
    commit_pending_edits(cx);
    describe(&open_documents_where(would_lose_work, cx), cx)
}

fn is_edited(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session(id, cx))
        .is_some_and(|session| session.is_dirty())
}

fn would_lose_work(id: DocumentId, cx: &App) -> bool {
    (is_edited(id, cx) && !is_left_to_its_autosave(id, cx)) || has_unapplied_work(id, cx)
}

fn open_documents_where(wanted: fn(DocumentId, &App) -> bool, cx: &App) -> Vec<DocumentId> {
    cx.try_global::<WorkspaceHandle>()
        .map(|ws| ws.0.read(cx).open_documents().to_vec())
        .unwrap_or_default()
        .into_iter()
        .filter(|&id| wanted(id, cx))
        .collect()
}

fn describe(documents: &[DocumentId], cx: &App) -> Vec<Unsaved> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return Vec::new();
    };
    documents
        .iter()
        .map(|&id| {
            let destination = ws.destination(id);
            Unsaved {
                id,
                title: tab_title(id, cx),
                folder: destination
                    .and_then(|p| p.parent())
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
                untitled: destination.is_none(),
            }
        })
        .collect()
}

fn shown_tab(window: Option<&Window>, cx: &mut App) -> Option<TabId> {
    let shell = command_window(window, cx)?;
    let ws = cx.try_global::<WorkspaceHandle>()?;
    ws.0.read(cx).current_tab(shell)
}

fn shown_document(window: Option<&Window>, cx: &mut App) -> Result<DocumentId, CommandError> {
    shown_tab(window, cx)
        .and_then(TabId::document)
        .ok_or_else(|| CommandError::Execution("no active document to close".into()))
}

type ChosenSaved = Box<dyn FnOnce(Result<(), SharedString>, &mut App)>;

struct ChosenSaves {
    running: usize,
    kept: Vec<String>,
    stopped: Option<SharedString>,
    done: Option<ChosenSaved>,
}

fn save_chosen(choices: &[Choice], done: ChosenSaved, cx: &mut App) {
    let saves = Rc::new(RefCell::new(ChosenSaves {
        running: 1,
        kept: Vec::new(),
        stopped: None,
        done: Some(done),
    }));
    for Choice { doc, path, .. } in choices.iter().filter(|c| c.save).cloned() {
        if !apply_unapplied_work(doc.id, cx) {
            saves.borrow_mut().stopped = Some(tr(cx, "documents-a-document-could-not-be"));
        }
        if saves.borrow().stopped.is_some() {
            break;
        }
        saves.borrow_mut().running += 1;
        let state = Rc::clone(&saves);
        let saved = move |saved: Result<Value, SaveFailure>, cx: &mut App| {
            match saved {
                Ok(_) | Err(SaveFailure::GivenUp) => {}
                Err(SaveFailure::Refused(_) | SaveFailure::NotConverted(_)) => {
                    let why = tr(cx, "documents-a-document-could-not-be");
                    state.borrow_mut().stopped = Some(why);
                }
                Err(SaveFailure::NotWritten(_)) => state.borrow_mut().kept.push(doc.title),
            }
            chosen_save_is_over(&state, cx);
        };
        save_and_then(doc.id, path, Box::new(saved), cx);
    }
    chosen_save_is_over(&saves, cx);
}

fn chosen_save_is_over(saves: &RefCell<ChosenSaves>, cx: &mut App) {
    let (kept, stopped, done) = {
        let mut saves = saves.borrow_mut();
        saves.running -= 1;
        if saves.running > 0 {
            return;
        }
        let kept = std::mem::take(&mut saves.kept);
        (kept, saves.stopped.take(), saves.done.take())
    };
    let saved = match stopped {
        Some(why) => Err(why),
        None if kept.is_empty() => Ok(()),
        None => {
            let kept = [("arg1", kept.join(", "))];
            Err(tr_args(
                cx,
                "documents-not-closed-because-saving-failed",
                &kept,
            ))
        }
    };
    if let Some(done) = done {
        done(saved, cx);
    }
}

/// What `kind` would lose although the user chose to save.
fn edited_while_saving(kind: CloseKind, choices: &[Choice], cx: &mut App) -> Vec<Unsaved> {
    let mut edited = unsaved_documents(cx);
    let listed = listed_documents(cx);
    let not_to_save = cx.default_global::<NotToSave>().0.clone();
    let workspace = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx));
    edited.retain(|doc| {
        if not_to_save.contains(&doc.id) {
            return false;
        }
        let choice = choices.iter().find(|choice| choice.doc.id == doc.id);
        match (choice, kind) {
            (Some(choice), _) => choice.save,
            (None, CloseKind::Quit | CloseKind::Session) => true,
            (None, CloseKind::Window(window)) => {
                workspace.and_then(|ws| ws.window_of(doc.id)) == Some(window)
            }
            (None, CloseKind::Command(_)) => listed.contains(&doc.id),
            (None, CloseKind::Tab(_) | CloseKind::New(_)) => false,
        }
    });
    edited
}

fn listed_documents(cx: &App) -> Vec<DocumentId> {
    cx.try_global::<PendingStep>()
        .map_or_else(Vec::new, |pending| (pending.listed)(cx))
}

/// Closes without `documents`, unless another one that closes too has got unsaved work meanwhile.
fn close_without_saving(kind: CloseKind, documents: Vec<Unsaved>, cx: &mut App) {
    let dropped = |doc| Choice {
        save: false,
        ..Choice::save(doc)
    };
    let choices: Vec<Choice> = documents.into_iter().map(dropped).collect();
    close_saved(kind, &choices, cx);
}

fn finish_close(kind: CloseKind, cx: &mut App) {
    cx.default_global::<NotToSave>().0.clear();
    cx.defer(move |cx| {
        if open_question(cx) == Some(kind) {
            super::dialog_window::accept(QUESTION, cx);
            super::dialog_window::accept(REVIEW, cx);
        }
        match kind {
            CloseKind::Tab(id) => {
                if let Err(err) = close_document(id, cx) {
                    eprintln!("closing tab {id:?}: {err}");
                }
            }
            CloseKind::New(id) => replace_with_new(id, cx),
            CloseKind::Session => super::session::apply_pending(cx),
            CloseKind::Window(shell) => discard_window(shell, cx),
            CloseKind::Command(_) => run_pending_step(cx),
            CloseKind::Quit => {
                crate::windows::begin_quit(cx);
                super::quit(cx);
                return;
            }
        }
        run_waiting(cx);
    });
}

fn discard_window(shell: WindowId, cx: &mut App) {
    discard_documents_of(shell, cx);
    crate::windows::remove(shell, cx);
}

fn discard_documents_of(shell: WindowId, cx: &mut App) {
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        crate::projects::forget_window(shell, cx);
        let heir = next_shell_window(shell, cx);
        ws.update(cx, |ws, cx| ws.discard_window(shell, heir, cx));
    }
}

fn run_pending_step(cx: &mut App) {
    if cx.has_global::<PendingStep>() {
        let PendingStep { step, .. } = cx.remove_global::<PendingStep>();
        step(cx);
    }
}

/// Whether the question about unsaved files before a quit is open.
pub(crate) fn is_quit_review_open(cx: &App) -> bool {
    open_question(cx) == Some(CloseKind::Quit)
}

fn open_question(cx: &App) -> Option<CloseKind> {
    use super::dialog_window::{hosted_view, is_open};
    let question = || hosted_view::<CloseQuestion>(QUESTION, cx).map(|v| v.read(cx).kind);
    let review = || hosted_view::<CloseReview>(REVIEW, cx).map(|v| v.read(cx).kind);
    is_open(QUESTION, cx)
        .then(question)
        .or_else(|| is_open(REVIEW, cx).then(review))
        .flatten()
}

pub(super) fn cancel_close(cx: &mut App) {
    crate::launch_handover::quit_cancelled(cx);
    cx.default_global::<NotToSave>().0.clear();
    if cx.has_global::<SavingToClose>() {
        cx.remove_global::<SavingToClose>();
    }
    if cx.has_global::<PendingStep>() {
        cx.remove_global::<PendingStep>();
    }
    if cx.has_global::<RestartOnXWayland>() {
        cx.remove_global::<RestartOnXWayland>();
    }
    run_waiting(cx);
    if let Some(ui) = super::updates_ui::updates(cx) {
        ui.update(cx, |ui, cx| ui.cancel_restart(cx));
    }
}

type PickedAll = Box<dyn FnOnce(Option<Vec<Choice>>, &mut App)>;

fn pick_untitled(mut choices: Vec<Choice>, done: PickedAll, cx: &mut App) {
    let Some(i) = choices
        .iter()
        .position(|c| c.save && c.doc.untitled && c.path.is_none())
    else {
        done(Some(choices), cx);
        return;
    };
    let id = choices[i].doc.id;
    pick_save_path(
        id,
        Box::new(move |path, cx| match path {
            Some(path) => {
                choices[i].path = Some(path);
                pick_untitled(choices, done, cx);
            }
            None => done(None, cx),
        }),
        cx,
    );
}

fn show_problem(kind: CloseKind, choices: Vec<Choice>, problem: SharedString, cx: &mut App) {
    match super::dialog_window::hosted_view::<CloseReview>(REVIEW, cx) {
        Some(review) => review.update(cx, |review, cx| {
            review.problem = problem;
            cx.notify();
        }),
        None => open_review(kind, choices, problem, cx),
    }
}

fn cancel_unless_reviewing(cx: &mut App) {
    if !super::dialog_window::is_open(REVIEW, cx) {
        cancel_close(cx);
    }
}

fn close_saved(kind: CloseKind, choices: &[Choice], cx: &mut App) {
    let edited = edited_while_saving(kind, choices, cx);
    let not_to_save = &mut cx.default_global::<NotToSave>().0;
    not_to_save.extend(choices.iter().filter(|c| !c.save).map(|c| c.doc.id));
    if edited.is_empty() {
        for id in std::mem::take(not_to_save) {
            discard_unapplied_work(id, cx);
        }
        finish_close(kind, cx);
    } else {
        super::dialog_window::accept(REVIEW, cx);
        cx.defer(move |cx| review(kind, edited, cx));
    }
}

fn is_still_closing(close: u64, cx: &App) -> bool {
    let saving = cx.try_global::<SavingToClose>();
    saving.is_some_and(|saving| saving.0 == close)
}

fn close_once_saved(kind: CloseKind, choices: Vec<Choice>, close: u64, cx: &mut App) {
    if !is_still_closing(close, cx) {
        return;
    }
    let awaited = awaited_by(kind, cx);
    if are_over(&awaited, cx) {
        cx.remove_global::<SavingToClose>();
        if kind_now(kind, cx) == kind {
            close_saved(kind, &choices, cx);
        } else {
            super::dialog_window::accept(REVIEW, cx);
            cx.defer(move |cx| {
                request_close(kind_now(kind, cx), cx);
                run_waiting(cx);
            });
        }
    } else {
        after_saves(
            awaited,
            move |cx| close_once_saved(kind, choices, close, cx),
            cx,
        );
    }
}

fn save_and_close(kind: CloseKind, choices: Vec<Choice>, cx: &mut App) {
    let close = NEXT_CLOSE.fetch_add(1, Ordering::Relaxed);
    cx.set_global(SavingToClose(close));
    let listed = choices.clone();
    let saved = move |saved, cx: &mut App| match saved {
        Ok(()) => close_once_saved(kind, choices, close, cx),
        Err(problem) if is_still_closing(close, cx) => {
            cx.remove_global::<SavingToClose>();
            show_problem(kind, choices, problem, cx);
        }
        Err(_) => {}
    };
    save_chosen(&listed, Box::new(saved), cx);
    let chosen = listed.iter().filter(|c| c.save).map(|c| c.doc.id);
    let chosen = Awaited::Of(chosen.collect());
    if !are_over(&chosen, cx) {
        offer_to_close_anyway(chosen, cx);
    }
}

/// Ends the close with the question Save asks about a file whose encoding hasn't been chosen.
fn ask_for_encoding_instead(id: DocumentId, cx: &mut App) {
    super::dialog_window::accept(REVIEW, cx);
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        ws.update(cx, |ws, cx| ws.set_active(id, cx));
    }
    ask_for_encoding(id, Box::new(|_, cx| cancel_close(cx)), cx);
}

fn resolve(kind: CloseKind, choices: Vec<Choice>, cx: &mut App) {
    if cx.has_global::<SavingToClose>() {
        return;
    }
    let mut saving = choices.iter().filter(|c| c.save).map(|c| c.doc.id);
    if let Some(id) = saving.find(|&id| mixes_encodings(id, cx)) {
        ask_for_encoding_instead(id, cx);
        return;
    }
    let single = (choices.len() == 1).then(|| choices[0].doc.clone());
    pick_untitled(
        choices,
        Box::new(move |picked, cx| {
            let Some(choices) = picked else {
                if let Some(doc) = single
                    && !super::dialog_window::is_open(REVIEW, cx)
                {
                    review(kind, vec![doc], cx);
                }
                return;
            };
            if let Some(review) = super::dialog_window::hosted_view::<CloseReview>(REVIEW, cx) {
                let kept = choices.clone();
                review.update(cx, |review, cx| {
                    review.choices = kept;
                    cx.notify();
                });
            }
            let saving: Vec<DocumentId> = choices
                .iter()
                .filter(|c| c.save)
                .map(|c| c.doc.id)
                .collect();
            let asked = saving.clone();
            confirm_over_disk(
                &asked,
                Box::new(move |cx| {
                    confirm_script_info(
                        saving,
                        Box::new(move |cx| {
                            save_and_close(kind, choices, cx);
                        }),
                        Box::new(cancel_unless_reviewing),
                        cx,
                    );
                }),
                Box::new(cancel_unless_reviewing),
                cx,
            );
        }),
        cx,
    );
}

/// Qt's single-document `MessageBox` question.
struct CloseQuestion {
    default: FocusHandle,
    kind: CloseKind,
    doc: Unsaved,
}

fn answer_save(question: &WeakEntity<CloseQuestion>, cx: &mut App) {
    let Some(question) = question.upgrade() else {
        return;
    };
    let (kind, doc) = {
        let q = question.read(cx);
        (q.kind, q.doc.clone())
    };
    super::dialog_window::accept(QUESTION, cx);
    resolve(kind, vec![Choice::save(doc)], cx);
}

impl CloseQuestion {
    fn message(&self, cx: &App) -> (SharedString, Vec<SharedString>) {
        let text = words(self.kind, 1, &self.doc.title, cx).one;
        (text, vec![tr(cx, "documents-changes-you-don-t-save")])
    }
}

impl Render for CloseQuestion {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (text, detail) = self.message(cx);
        message_body(Severity::Warning, text, detail, window, cx)
    }
}

impl DialogContent for CloseQuestion {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let kind = self.kind;
        let doc = self.doc.clone();
        let save_label = if self.doc.untitled {
            tr(cx, "documents-save-as-094d6161")
        } else {
            tr(cx, "documents-save-b54d7141")
        };
        let on_save = cx.entity().downgrade();
        footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "close-question-save",
                    save_label,
                    &self.default,
                    move |_, _, cx| answer_save(&on_save, cx),
                )
                .into_any_element(),
            ),
            (
                FooterRole::Destructive,
                danger_button(
                    "close-question-discard",
                    tr(cx, "documents-don-t-save"),
                    cx,
                    move |_, _, cx| {
                        super::dialog_window::accept(QUESTION, cx);
                        close_without_saving(kind, vec![doc.clone()], cx);
                    },
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                plain_button(
                    "close-question-cancel",
                    tr(cx, "documents-cancel"),
                    true,
                    cx,
                    |_, _, cx| super::dialog_window::close(QUESTION, cx),
                )
                .into_any_element(),
            ),
        ])
    }
}

/// Qt's `closeReview` window for several unsaved documents.
struct CloseReview {
    default: FocusHandle,
    scroll: ScrollHandle,
    kind: CloseKind,
    choices: Vec<Choice>,
    problem: SharedString,
    /// Height the window has for `problem`; `None` until a window that opened with one is laid out.
    problem_room: Option<Pixels>,
}

/// Makes the window taller for a problem that came up while it was open.
fn make_room_for_problem(
    review: &WeakEntity<CloseReview>,
    needed: Pixels,
    window: &mut Window,
    cx: &mut App,
) {
    if super::dialog_window::handle(REVIEW, cx) != Some(window.window_handle()) {
        return;
    }
    let had = review.update(cx, |review, _| review.problem_room.replace(needed));
    if let Ok(Some(had)) = had
        && had < needed
    {
        window.defer(cx, move |window, cx| {
            let size = window.bounds().size;
            let size = gpui::size(size.width, size.height + needed - had);
            hikari_dock::resize_on_screen(window, size, cx);
        });
    }
}

fn proceed(review: &WeakEntity<CloseReview>, cx: &mut App) {
    let Some(review) = review.upgrade() else {
        return;
    };
    let (kind, choices) = {
        let r = review.read(cx);
        (r.kind, r.choices.clone())
    };
    resolve(kind, choices, cx);
}

impl CloseReview {
    fn choose_file(&self, index: usize, cx: &Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let weak = cx.entity().downgrade();
        let id = self.choices[index].doc.id;
        div()
            .id(("close-choose-file", index))
            .px(px(8.0))
            .h(px(24.0))
            .flex()
            .items_center()
            .rounded(px(4.0))
            .text_size(dialog_text_size(12.0, cx))
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .child(tr(cx, "documents-choose-file"))
            .on_click(move |_, _, cx| {
                let weak = weak.clone();
                pick_save_path(
                    id,
                    Box::new(move |path, cx| {
                        if let (Some(path), Some(this)) = (path, weak.upgrade()) {
                            this.update(cx, |this, cx| {
                                this.choices[index].path = Some(path);
                                cx.notify();
                            });
                        }
                    }),
                    cx,
                );
            })
    }

    fn row(&self, index: usize, cx: &Context<Self>) -> AnyElement {
        let p = palette(cx);
        let choice = &self.choices[index];
        let pending = choice.doc.untitled && choice.path.is_none();
        let folder: SharedString = match &choice.path {
            Some(path) => path.display().to_string().into(),
            None if choice.doc.untitled => tr(cx, "documents-not-saved-yet"),
            None => choice.doc.folder.clone().into(),
        };
        let folder_label = div()
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis_middle()
            .text_size(dialog_text_size(12.0, cx))
            .text_color(p.muted)
            .when(pending, |s| s.italic())
            .child(folder);
        let info = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(folder_label)
            .when(choice.doc.untitled, |s| {
                s.child(self.choose_file(index, cx))
            });
        let weak = cx.entity().downgrade();
        let toggle = SegmentedButtons::new(
            ("close-choice", index),
            vec![
                Segment::new(tr(cx, "documents-save-b54d7141")),
                Segment::new(tr(cx, "documents-don-t-save")),
            ],
            usize::from(!choice.save),
        )
        .aria_label(tr_args(
            cx,
            "documents-save-f3589bd0",
            &[("arg1", choice.doc.title.clone())],
        ))
        .on_activate(move |segment, _, cx| {
            if let Some(this) = weak.upgrade() {
                this.update(cx, |this, cx| {
                    this.choices[index].save = segment == 0;
                    cx.notify();
                });
            }
        });
        div()
            .h(px(ROW_HEIGHT))
            .flex()
            .items_center()
            .gap(px(12.0))
            .pl(px(10.0))
            .pr(px(14.0))
            .when(index > 0, |s| s.border_t_1().border_color(p.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .truncate()
                            .child(choice.doc.title.clone()),
                    )
                    .child(info),
            )
            .child(toggle)
            .into_any_element()
    }
}

impl Render for CloseReview {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let n = self.choices.len();
        let first = self
            .choices
            .first()
            .map(|c| c.doc.title.clone())
            .unwrap_or_default();
        let w = words(self.kind, n, &first, cx);
        let question = if w.many.is_empty() { w.one } else { w.many };
        let saving = self.choices.iter().filter(|c| c.save).count();
        let rows: Vec<_> = (0..n).map(|i| self.row(i, cx)).collect();
        let list_height = (n.min(5) as f32) * ROW_HEIGHT + 2.0;
        body_text(
            div()
                .flex()
                .flex_col()
                .gap(REVIEW_GAP)
                .flex_1()
                .min_h_0()
                .w(px(560.0))
                .min_w_full()
                .child(
                    div()
                        .mt(px(6.0))
                        .text_size(dialog_text_size(14.0, cx))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(question),
                )
                .child(
                    div()
                        .mt(px(-6.0))
                        .text_color(p.muted)
                        .child(tr(cx, "documents-changes-you-don-t-save")),
                )
                .child(scroll_list(
                    field_box(cx)
                        .flex_grow(1.0)
                        .flex_shrink(1.0)
                        .flex_basis(px(list_height))
                        .min_h(px((n.min(2) as f32) * ROW_HEIGHT + 2.0)),
                    "close-review-rows",
                    &self.scroll,
                    ScrollBar::vertical("close-review-rows-scroll-bar", &self.scroll),
                    0.0,
                    rows,
                ))
                .child(
                    div()
                        .text_size(dialog_text_size(12.0, cx))
                        .text_color(p.muted)
                        .child(tr_args(
                            cx,
                            "documents-saves-discards",
                            &[
                                ("arg1", saving.to_string()),
                                ("arg2", (n - saving).to_string()),
                            ],
                        )),
                )
                .when(!self.problem.is_empty(), |body| {
                    let review = cx.entity().downgrade();
                    body.child(
                        div()
                            .text_color(p.raw_danger.to_hsla())
                            .on_children_prepainted(move |children, window, cx| {
                                if let Some(text) = children.first() {
                                    let needed = text.size.height + REVIEW_GAP;
                                    make_room_for_problem(&review, needed, window, cx);
                                }
                            })
                            .child(self.problem.clone()),
                    )
                }),
        )
    }
}

impl DialogContent for CloseReview {
    fn leading_actions(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let n = self.choices.len();
        let first = self
            .choices
            .first()
            .map(|c| c.doc.title.clone())
            .unwrap_or_default();
        let w = words(self.kind, n, &first, cx);
        let kind = self.kind;
        let documents: Vec<Unsaved> = self.choices.iter().map(|c| c.doc.clone()).collect();
        vec![
            danger_button("close-without-saving", w.discard, cx, move |_, _, cx| {
                super::dialog_window::accept(REVIEW, cx);
                close_without_saving(kind, documents.clone(), cx);
            })
            .into_any_element(),
        ]
    }

    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let n = self.choices.len();
        let first = self
            .choices
            .first()
            .map(|c| c.doc.title.clone())
            .unwrap_or_default();
        let w = words(self.kind, n, &first, cx);
        let on_save = cx.entity().downgrade();
        footer(vec![
            (
                FooterRole::Accept,
                default_button(
                    "close-save-and-close",
                    w.save,
                    &self.default,
                    move |_, _, cx| proceed(&on_save, cx),
                )
                .into_any_element(),
            ),
            (
                FooterRole::Reject,
                plain_button(
                    "close-cancel",
                    tr(cx, "documents-cancel"),
                    true,
                    cx,
                    |_, _, cx| super::dialog_window::close(REVIEW, cx),
                )
                .into_any_element(),
            ),
        ])
    }
}

fn review(kind: CloseKind, docs: Vec<Unsaved>, cx: &mut App) {
    let n = docs.len();
    let first = docs.first().map(|d| d.title.clone()).unwrap_or_default();
    if n == 1 {
        let title = words(kind, n, &first, cx).title;
        let doc = docs.into_iter().next().expect("one document");
        open_hosted(QUESTION, cx, move |_, cx| {
            let view = cx.new(|cx| CloseQuestion {
                default: cx.focus_handle().tab_stop(true),
                kind,
                doc,
            });
            let default = view.read(cx).default.clone();
            let (text, detail) = view.read(cx).message(cx);
            let on_enter = view.downgrade();
            let mut spec = DialogWindowSpec::new("", title);
            spec.modality = Modality::Window;
            spec.spoken_message = Some(spoken_message(&text, &detail));
            spec.default_button = Some(default);
            spec.on_enter = Some(Rc::new(move |_, cx| answer_save(&on_enter, cx)));
            spec.on_reject = Some(Rc::new(|_, cx| cancel_close(cx)));
            (view, spec)
        });
    } else {
        let choices = docs.into_iter().map(Choice::save).collect();
        open_review(kind, choices, SharedString::default(), cx);
    }
}

fn open_review(kind: CloseKind, choices: Vec<Choice>, problem: SharedString, cx: &mut App) {
    let n = choices.len();
    let first = choices
        .first()
        .map(|c| c.doc.title.clone())
        .unwrap_or_default();
    let title = words(kind, n, &first, cx).title;
    open_hosted(REVIEW, cx, move |_, cx| {
        let view = cx.new(|cx| CloseReview {
            default: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            kind,
            choices,
            problem_room: problem.is_empty().then(Pixels::default),
            problem,
        });
        let default = view.read(cx).default.clone();
        let on_enter = view.downgrade();
        let mut spec = DialogWindowSpec::new(REVIEW, title);
        spec.modality = Modality::Window;
        spec.resizable = true;
        spec.shrink.height = px((n.min(5) - n.min(2)) as f32 * ROW_HEIGHT);
        spec.default_button = Some(default);
        spec.on_enter = Some(Rc::new(move |_, cx| proceed(&on_enter, cx)));
        spec.on_reject = Some(Rc::new(|_, cx| cancel_close(cx)));
        (view, spec)
    });
}

/// Qt's "new" close: the editing target is dropped and an untitled document takes its place.
fn replace_with_new(id: DocumentId, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let fresh = ws.update(cx, |ws, cx| {
        let window = ws.window_of(id).unwrap_or_else(|| ws.active_window());
        ws.close(id, cx);
        let fresh = ws.create_new_in(window, cx);
        ws.set_active(fresh, cx);
        fresh
    });
    carry_tab_media(id, fresh, cx);
}

fn request_close_active(
    kind: fn(DocumentId) -> CloseKind,
    window: Option<&Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let id = shown_document(window, cx)?;
    Ok(json!({ "unsaved": close_documents(kind(id), cx) }))
}

fn toggle_setting(id: &'static str, cx: &mut App) -> Result<Value, CommandError> {
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("settings are not installed".into()))?;
    let on = !settings.read(cx).boolean(id, WindowId(0));
    settings
        .update(cx, |s, cx| s.set(id, on, cx))
        .map_err(|e| CommandError::Execution(format!("{e:?}")))?;
    Ok(json!({ id: on }))
}

pub(super) fn documents_with_unsaved_work(cx: &mut App) -> Vec<DocumentId> {
    commit_pending_edits(cx);
    open_documents_where(would_lose_work, cx)
}

/// Qt's "session" review before a session replaces every open tab.
pub(super) fn review_then_load_session(cx: &mut App) {
    request_close(CloseKind::Session, cx);
}

fn is_document_open(id: DocumentId, cx: &App) -> bool {
    let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
    workspace.is_some_and(|ws| ws.session(id, cx).is_some())
}

/// Closing the last window quits, also when others closed while this close waited.
fn kind_now(kind: CloseKind, cx: &App) -> CloseKind {
    match kind {
        CloseKind::Window(shell) if crate::windows::shells(cx) == [shell] => CloseKind::Quit,
        kind => kind,
    }
}

fn request_close(kind: CloseKind, cx: &mut App) -> Value {
    if kind == CloseKind::Quit && ask_about_ai_files(cx) {
        return json!({ "asks_ai_files": true });
    }
    let views = match kind {
        CloseKind::Quit | CloseKind::Session => view_close::view_tabs(None, cx),
        CloseKind::Window(shell) => view_close::view_tabs(Some(shell), cx),
        CloseKind::Tab(_) | CloseKind::New(_) | CloseKind::Command(_) => Vec::new(),
    };
    if view_close::any_changed(&views, cx) {
        ask_views(
            views,
            move |cx| {
                close_documents(kind, cx);
            },
            cx,
        );
        return json!({ "asks_views": true });
    }
    json!({ "unsaved": close_documents(kind, cx) })
}

#[derive(Default)]
struct WaitingCloses(Vec<CloseKind>);

impl Global for WaitingCloses {}

fn awaited_by(kind: CloseKind, cx: &App) -> Awaited {
    match kind {
        CloseKind::Tab(id) | CloseKind::New(id) => Awaited::Of(vec![id]),
        CloseKind::Window(shell) => {
            let workspace = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx));
            let documents = workspace.map(|ws| {
                let documents = ws.documents().into_iter();
                documents
                    .filter(|&id| ws.window_of(id) == Some(shell))
                    .collect()
            });
            Awaited::Of(documents.unwrap_or_default())
        }
        CloseKind::Quit | CloseKind::Session => Awaited::All,
        CloseKind::Command(_) => Awaited::Of(listed_documents(cx)),
    }
}

/// Puts the close off while a save of what it closes runs, so that only what isn't saved is asked about.
fn waits_for_saves(kind: CloseKind, cx: &mut App) -> bool {
    let awaited = awaited_by(kind, cx);
    let is_saved = are_over(&awaited, cx);
    if is_saved && !cx.has_global::<SavingToClose>() {
        return false;
    }
    if cx.default_global::<WaitingCloses>().0.contains(&kind) {
        if !is_saved {
            offer_to_close_anyway(awaited, cx);
        }
        return true;
    }
    cx.default_global::<WaitingCloses>().0.push(kind);
    let close = move |cx: &mut App| {
        let waiting = &mut cx.default_global::<WaitingCloses>().0;
        waiting.retain(|&other| other != kind);
        request_close(kind_now(kind, cx), cx);
    };
    once_saved(move |cx| awaited_by(kind, cx), close, cx);
    true
}

/// Closes, after asking about unsaved documents if there are any. Gives how many it asks about.
fn close_documents(kind: CloseKind, cx: &mut App) -> usize {
    if waits_for_saves(kind, cx) {
        return 0;
    }
    let docs = match kind {
        CloseKind::Window(shell) => unsaved_documents_in(shell, cx),
        CloseKind::Tab(id) | CloseKind::New(id) => {
            if !is_document_open(id, cx) {
                return 0;
            }
            let mut docs = unsaved_documents(cx);
            docs.retain(|doc| doc.id == id);
            docs
        }
        _ => unsaved_documents(cx),
    };
    let count = docs.len();
    if count == 0 {
        finish_close(kind, cx);
    } else {
        review(kind, docs, cx);
    }
    count
}

/// The documents closing `shell` asks about, a reference outside the tabs included.
fn unsaved_documents_in(shell: WindowId, cx: &mut App) -> Vec<Unsaved> {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return Vec::new();
    };
    commit_pending_edits(cx);
    let unsaved: Vec<DocumentId> = {
        let ws = ws.read(cx);
        ws.documents()
            .into_iter()
            .filter(|&id| ws.window_of(id) == Some(shell) && would_lose_work(id, cx))
            .collect()
    };
    describe(&unsaved, cx)
}

/// Qt's `admitClose`: a window with unsaved documents asks before it closes. The last one quits, so
/// it asks about every document; another one takes its own documents with it.
pub(crate) fn admit_window_close(closing: gpui::WindowId, cx: &mut App) -> bool {
    let shell = if crate::windows::places(cx).len() > 1 {
        let Some(shell) = shell_window_of(closing, cx) else {
            return true;
        };
        Some(shell)
    } else {
        if ask_about_ai_files(cx) {
            return false;
        }
        None
    };
    let kind = shell.map_or(CloseKind::Quit, CloseKind::Window);
    let views = view_close::view_tabs(shell, cx);
    if view_close::any_changed(&views, cx) {
        ask_views(
            views,
            move |cx| {
                close_documents(kind, cx);
            },
            cx,
        );
        return false;
    }
    if waits_for_saves(kind, cx) {
        return false;
    }
    let docs = match shell {
        Some(shell) => unsaved_documents_in(shell, cx),
        None => unsaved_documents(cx),
    };
    if !docs.is_empty() {
        review(kind, docs, cx);
        return false;
    }
    if let Some(shell) = shell {
        discard_documents_of(shell, cx);
    }
    true
}

pub(crate) fn register(cx: &mut App) {
    set_save_document(save_then, cx);
    super::generated_lines::register(cx);
    super::copy_effect::register(cx);
    super::reroll_window::register(cx);
    super::template_gallery::register(cx);
    super::hss_bars::register(cx);
    super::hss_convert::register(cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_SAVE_SUBS_AS", |_, window, cx| {
            save_as(
                document_to_save(window.as_deref(), cx)?,
                Box::new(|_, _| {}),
                cx,
            );
            Ok(json!({ "picker": true }))
        });
        reg.register_handler("GLOBAL_SAVE_TRANSLATION", |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            let picker = turn_off_translation_mode_of(id, cx);
            if picker {
                save_as(id, Box::new(|_, _| {}), cx);
            }
            Ok(json!({ "picker": picker }))
        });
        reg.set_availability("GLOBAL_SAVE_TRANSLATION", |cx| {
            if translation_mode_on(cx) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
        reg.register_handler("GLOBAL_SAVE_ALL_SUBS", |_, _, cx| Ok(save_all(cx)));
        reg.register_handler("GLOBAL_QUIT", |_, _, cx| {
            Ok(request_close(CloseKind::Quit, cx))
        });
        reg.register_handler("app.restart_on_xwayland", |_, _, cx| {
            let program = started_program(cx)
                .ok_or_else(|| CommandError::Execution("the running program is unknown".into()))?;
            cx.set_global(RestartOnXWayland(program));
            Ok(request_close(CloseKind::Quit, cx))
        });
        reg.register_handler("GLOBAL_CLOSE_PAGE", |_, window, cx| {
            let shown = shown_tab(window.as_deref(), cx);
            if let Some(TabId::View(_)) = shown {
                crate::tab_menu::close_tabs(shown.into_iter().collect(), Wording::Tab, cx);
                return Ok(Value::Null);
            }
            request_close_active(CloseKind::Tab, window.as_deref(), cx)
        });
        reg.set_needs("GLOBAL_SAVE_SUBS_AS", &[Need::Document]);
        reg.set_needs("GLOBAL_SAVE_ALL_SUBS", &[Need::OpenDocument]);
        reg.set_needs("GLOBAL_CLOSE_PAGE", &[Need::Tab]);
        reg.register_handler("GLOBAL_REMOVE_SUBS", |_, window, cx| {
            request_close_active(CloseKind::New, window.as_deref(), cx)
        });
        reg.register_handler("GLOBAL_SAVE_WITH_VIDEO_NAME", |_, _, cx| {
            toggle_setting(ids::SUBTITLES_SAVE_WITH_VIDEO_NAME, cx)
        });
        reg.set_checked("GLOBAL_SAVE_WITH_VIDEO_NAME", |cx| {
            cx.try_global::<SettingsHandle>().is_some_and(|s| {
                s.0.read(cx)
                    .boolean(ids::SUBTITLES_SAVE_WITH_VIDEO_NAME, WindowId(0))
            })
        });
        reg.register_handler("GLOBAL_REOPEN_WITH_ENCODING", |_, window, cx| {
            CommandRegistry::dispatch_global(
                "app.file_bars.choose_encoding",
                &Value::Null,
                window,
                cx,
            )
        });
        reg.set_availability("GLOBAL_REOPEN_WITH_ENCODING", |cx| {
            let saved = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|ws| {
                    let ws = ws.0.read(cx);
                    ws.active_document().and_then(|id| ws.destination(id))
                })
                .is_some_and(|path| !path.as_os_str().is_empty());
            if saved {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(Some("main-window-open-a-saved-file-first"))
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use crate::background_save::drain;
    use crate::background_save::tests::Desk;
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeSet;
    use std::fs;
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use gpui::{Entity, Task, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::{DocumentSession, SubtitleDocument};
    use hikari_shell::{
        DocumentSessionEntity, FileDialogBackend, FileDialogCallback, FileDialogOutcome,
        FileDialogService, I18nEntity, I18nHandle, OpenFileRequest, OpenFolderRequest,
        SaveFileRequest, TabView, UnappliedWork, ViewTabState, WorkspaceEntity,
        install_shell_globals, open_view_tab, register_unapplied_work, save_document_then,
    };

    use super::*;

    struct Picks(Option<PathBuf>);

    impl FileDialogBackend for Picks {
        fn open_files(
            &self,
            _: OpenFileRequest,
            _: PathBuf,
            _: SharedString,
            _: &mut App,
            _: FileDialogCallback,
        ) {
            unreachable!("saving opens no file");
        }

        fn open_folders(
            &self,
            _: OpenFolderRequest,
            _: PathBuf,
            _: SharedString,
            _: &mut App,
            _: FileDialogCallback,
        ) {
            unreachable!("saving opens no folder");
        }

        fn save_file(
            &self,
            _: SaveFileRequest,
            _: PathBuf,
            _: SharedString,
            cx: &mut App,
            done: FileDialogCallback,
        ) {
            let outcome = match &self.0 {
                Some(path) => FileDialogOutcome::Selected(vec![path.clone()]),
                None => FileDialogOutcome::Cancelled,
            };
            done(outcome, cx);
        }
    }

    const TRANSLATED: &str = "[Script Info]\nScriptType: v4.00+\nTLMode: Yes\nTLMode Style: O\n\n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,O,,0,0,0,,Gate\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Brama\n";

    fn save_translation(cx: &mut App) -> Result<Value, CommandError> {
        CommandRegistry::dispatch_global("GLOBAL_SAVE_TRANSLATION", &Value::Null, None, cx)
    }

    #[gpui::test]
    fn save_translation_writes_a_new_file_and_leaves_the_original(cx: &mut TestAppContext) {
        let folder =
            std::env::temp_dir().join(format!("hikari-save-translation-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).expect("create the test folder");
        let (original, new) = (folder.join("both.ass"), folder.join("pl.ass"));
        fs::write(&original, TRANSLATED).expect("write the original");
        let read = |path: &Path| fs::read_to_string(path).expect("read a saved file");

        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            register(cx);
            let document = SubtitleDocument::new(load_ass(TRANSLATED.as_bytes()).document);
            ws.update(cx, |ws, cx| {
                let id = ws.create_unsaved(document, cx);
                ws.set_destination(id, Some(original.clone()), cx);
            });
            let session = ws.read(cx).active_session_entity().expect("a session");

            cx.set_global(FileDialogService::new(Arc::new(Picks(None))));
            save_translation(cx).expect("asks where to save");
            assert!(!translation_mode_on(cx));
            assert_eq!(read(&original), TRANSLATED);
            assert!(!new.exists());
            assert!(
                save_translation(cx).is_err(),
                "greyed outside Translation mode"
            );

            session.update(cx, |doc, cx| {
                doc.update_session(cx, |session| assert!(session.undo()));
            });
            assert!(translation_mode_on(cx));

            cx.set_global(FileDialogService::new(Arc::new(Picks(Some(new.clone())))));
            save_translation(cx).expect("saves the translation");
        });

        assert_eq!(read(&original), TRANSLATED);
        let saved = read(&new);
        assert!(saved.contains("Default,,0,0,0,,Brama"));
        assert!(!saved.contains("Gate") && !saved.contains("TLMode"));
        let _ = fs::remove_dir_all(&folder);
    }

    fn type_into_first_line(session: &mut DocumentSession, text: &[u8]) {
        let line = session.document().lines().next().expect("a line").id;
        assert!(session.edit_draft_text(line, text.to_vec()));
    }

    fn hold_edit(session: &Entity<DocumentSessionEntity>, cx: &mut App) {
        let waiting = AtomicBool::new(true);
        session.update(cx, |session, _| {
            session.add_before_history_move_hook(Arc::new(move |session, _| {
                if waiting.swap(false, Ordering::Relaxed) {
                    type_into_first_line(session, b"late edit");
                    assert!(session.commit_draft());
                }
            }))
        });
    }

    #[gpui::test]
    fn an_edit_still_on_its_way_is_asked_about_and_saved(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-late-edit-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("saved.ass");
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::document_commands::register_document_commands(cx);
            register(cx);
            let run = |command: &str, cx: &mut App| {
                CommandRegistry::dispatch_global(command, &Value::Null, None, cx).expect(command)
            };
            let open = |cx: &mut App| {
                let id = ws.update(cx, |ws, cx| ws.create_new(cx));
                (id, ws.read(cx).session_entity(id).expect("open"))
            };

            let (saved, session) = open(cx);
            ws.update(cx, |ws, cx| {
                ws.set_destination(saved, Some(path.clone()), cx)
            });
            hold_edit(&session, cx);
            run("GLOBAL_SAVE_SUBS", cx);
            let written = std::fs::read_to_string(&path).expect("saved");
            assert!(written.contains("late edit"));

            let (_, session) = open(cx);
            hold_edit(&session, cx);
            assert_eq!(run("GLOBAL_CLOSE_PAGE", cx)["unsaved"], 1);
            assert_eq!(ws.read(cx).open_documents().len(), 2);

            let (_, session) = open(cx);
            session.update(cx, |session, cx| {
                session.update_session(cx, |s| type_into_first_line(s, b"unfinished"));
            });
            let (_, edited) = open(cx);
            edited.update(cx, |session, cx| {
                session.update_session(cx, |s| {
                    type_into_first_line(s, b"early edit");
                    assert!(s.commit_draft());
                });
            });
            hold_edit(&edited, cx);
            assert_eq!(run("GLOBAL_QUIT", cx)["unsaved"], 3);
            let first = edited
                .read(cx)
                .document()
                .lines()
                .next()
                .expect("a line")
                .text
                .clone();
            assert_eq!(first.as_slice(), b"late edit");
            assert!(
                session.read(cx).draft_line().is_some(),
                "the line stays unfinished until the answer"
            );

            cancel_close(cx);
            assert_eq!(run("app.restart_on_xwayland", cx)["unsaved"], 3);
            assert!(cx.has_global::<RestartOnXWayland>());
            cancel_close(cx);
            assert!(!cx.has_global::<RestartOnXWayland>());
        });
        std::fs::remove_dir_all(&folder).expect("clean up");
    }

    #[gpui::test]
    fn tab_commands_stay_in_their_window(cx: &mut TestAppContext) {
        let ws = cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::document_commands::register_document_commands(cx);
            register(cx);
            ws
        });
        let [first, second] = std::array::from_fn(|_| crate::windows::tests::shell_window(cx));
        let [one, two] =
            cx.update(|cx| [first, second].map(|w| shell_window_of(w.window_id(), cx)));
        let (one, two) = (one.expect("first"), two.expect("second"));
        let [_, b, c] = cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                let documents = [one, two, two].map(|window| ws.create_new_in(window, cx));
                ws.set_active(documents[0], cx);
                documents
            })
        });

        for expected in [b, c, b] {
            second
                .update(cx, |_, window, cx| {
                    CommandRegistry::dispatch_global(
                        "GLOBAL_NEXT_TAB",
                        &Value::Null,
                        Some(window),
                        cx,
                    )
                    .expect("next tab");
                })
                .expect("window");
            ws.read_with(cx, |ws, _| assert_eq!(ws.active_in(two), Some(expected)));
        }
    }

    #[gpui::test]
    fn a_save_for_another_command_answers_once(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-save-then-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("saved.ass");
        let ws = cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::document_commands::register_document_commands(cx);
            register(cx);
            ws
        });
        let answers = Rc::new(RefCell::new(Vec::new()));
        let save = |cx: &mut TestAppContext| {
            let answers = Rc::clone(&answers);
            cx.update(|cx| {
                let id = ws.update(cx, |ws, cx| ws.create_new(cx));
                save_document_then(id, move |saved, _| answers.borrow_mut().push(saved), cx);
                id
            })
        };

        save(cx);
        cx.run_until_parked();
        assert!(answers.borrow().is_empty(), "still choosing a file");
        cx.simulate_new_path_selection(|_| None);
        cx.run_until_parked();
        assert_eq!(answers.take(), [false], "cancelled");

        let closed = save(cx);
        cx.update(|cx| ws.update(cx, |ws, cx| ws.close(closed, cx)));
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        cx.run_until_parked();
        assert_eq!(answers.take(), [false], "closed in the meantime");
        assert!(!path.exists());

        save(cx);
        cx.simulate_new_path_selection(|_| Some(path.clone()));
        cx.run_until_parked();
        assert_eq!(answers.take(), [true]);
        assert!(path.exists());

        cx.update(|cx| set_save_document(|_, answer, _| drop(answer), cx));
        save(cx);
        cx.run_until_parked();
        assert_eq!(answers.take(), [false], "the question went away unanswered");
        std::fs::remove_dir_all(&folder).expect("clean up");
    }

    #[derive(Clone, Default)]
    struct FakeTimer {
        held: Rc<RefCell<BTreeSet<DocumentId>>>,
        refuses: Rc<Cell<bool>>,
    }

    impl FakeTimer {
        fn holds(&self, id: DocumentId) -> bool {
            self.held.borrow().contains(&id)
        }
    }

    impl UnappliedWork for FakeTimer {
        fn has_pending(&self, document: DocumentId, _: &App) -> bool {
            self.holds(document)
        }

        fn apply(&self, document: DocumentId, cx: &mut App) -> bool {
            if self.refuses.get() {
                return false;
            }
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            let session = ws.read(cx).session_entity(document).expect("open");
            session.update(cx, |session, cx| {
                session.update_session(cx, |s| {
                    type_into_first_line(s, b"timed");
                    assert!(s.commit_draft());
                });
            });
            self.held.borrow_mut().remove(&document)
        }

        fn discard(&self, document: DocumentId, _: &mut App) {
            self.held.borrow_mut().remove(&document);
        }
    }

    #[gpui::test]
    fn unapplied_work_is_written_dropped_or_kept_as_the_close_is_answered(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-unapplied-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("timed.ass");
        let timer = FakeTimer::default();
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            register(cx);
            register_unapplied_work(timer.clone(), cx);
        });
        let ask = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let id = ws.update(cx, |ws, cx| {
                    let id = ws.create_new(cx);
                    ws.set_destination(id, Some(path.clone()), cx);
                    id
                });
                timer.held.borrow_mut().insert(id);
                assert!(edited_documents(cx).is_empty(), "Save all leaves it alone");
                let asked =
                    CommandRegistry::dispatch_global("GLOBAL_CLOSE_PAGE", &Value::Null, None, cx);
                assert_eq!(asked.expect("close")["unsaved"], 1);
                id
            })
        };
        let answer = |id: DocumentId, save: bool, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let doc = describe(&[id], cx).remove(0);
                let choice = Choice {
                    save,
                    ..Choice::save(doc)
                };
                resolve(CloseKind::Tab(id), vec![choice], cx);
            });
            ws.read_with(cx, |ws, _| ws.open_documents().contains(&id))
        };

        let id = ask(cx);
        assert!(!answer(id, false, cx) && !timer.holds(id));
        assert!(!path.exists(), "Don't save writes nothing");

        let id = ask(cx);
        cx.update(cancel_close);
        assert!(timer.holds(id), "Cancel keeps it");

        timer.refuses.set(true);
        assert!(answer(id, true, cx), "a refused apply closes nothing");
        assert!(timer.holds(id) && !path.exists());

        timer.refuses.set(false);
        assert!(!answer(id, true, cx));
        let written = std::fs::read_to_string(&path).expect("saved");
        assert!(written.contains("timed"));
        std::fs::remove_dir_all(&folder).expect("clean up");
    }

    struct Merge {
        focus: FocusHandle,
        agrees: Rc<Cell<bool>>,
        asked: Rc<Cell<usize>>,
    }

    impl Render for Merge {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::Empty
        }
    }

    impl gpui::Focusable for Merge {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl TabView for Merge {
        fn tab_key(&self) -> SharedString {
            "merge".into()
        }

        fn tab_state(&self, _: &App) -> ViewTabState {
            ViewTabState {
                changed: true,
                ..Default::default()
            }
        }

        fn may_close(&mut self, _: &mut Window, _: &mut Context<Self>) -> Task<bool> {
            self.asked.set(self.asked.get() + 1);
            Task::ready(self.agrees.get())
        }
    }

    #[gpui::test]
    fn a_changed_view_tab_is_asked_before_the_documents_and_can_stop_the_close(
        cx: &mut TestAppContext,
    ) {
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            register(cx);
        });
        cx.add_window(|window, cx| {
            hikari_shell::register_shell_window(window, cx);
            gpui::Empty
        });
        let (agrees, asked) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
        let edited = ws.update(cx, |ws, cx| ws.create_new(cx));
        let other = ws.update(cx, |ws, cx| ws.create_new(cx));
        cx.update(|cx| {
            let session = ws.read(cx).session_entity(edited).expect("open");
            session.update(cx, |session, cx| {
                session.update_session(cx, |s| type_into_first_line(s, b"unsaved"));
            });
            let merge = cx.new(|cx| Merge {
                focus: cx.focus_handle(),
                agrees: agrees.clone(),
                asked: asked.clone(),
            });
            open_view_tab(merge, WindowId(0), cx);
        });
        let tabs = ws.read_with(cx, |ws, _| ws.tabs().to_vec());
        let close_all = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                ws.update(cx, |ws, cx| ws.set_active(other, cx));
                crate::tab_menu::close_tabs(tabs.clone(), Wording::All, cx);
            });
            cx.run_until_parked();
            cx.update(|cx| (asked.get(), cx.has_global::<PendingStep>()))
        };

        assert_eq!(close_all(cx), (1, false), "a refusal asks nothing more");
        assert!(ws.read_with(cx, |ws, _| ws.active_document().is_none()));

        agrees.set(true);
        assert_eq!(close_all(cx), (2, true), "the unsaved document is next");
        cx.update(cancel_close);
        cx.run_until_parked();
        assert_eq!(ws.read_with(cx, |ws, _| ws.tabs().to_vec()), tabs);

        assert_eq!(close_all(cx), (3, true), "asked again after a cancel");
        cx.update(|cx| answer_review(true, cx));
        cx.run_until_parked();
        assert!(ws.read_with(cx, |ws, _| ws.tabs().is_empty()));
    }

    fn save_answers(desk: &Desk, id: DocumentId, cx: &mut App) {
        let choice = Choice::save(describe(&[id], cx).remove(0));
        resolve(CloseKind::Command(Wording::All), vec![choice], cx);
        let _ = desk.start.send(());
        drain(cx);
    }

    #[gpui::test]
    fn text_typed_in_another_listed_tab_during_the_saves_is_asked_about(cx: &mut TestAppContext) {
        let (desk, edited, clean) = cx.update(|cx| {
            let desk = Desk::new("second-tab", cx);
            let (edited, clean) = (desk.open(cx), desk.open(cx));
            for (id, name) in [(edited, "a.ass"), (clean, "b.ass")] {
                let file = Some(desk.folder.join(name));
                desk.workspace
                    .update(cx, |ws, cx| ws.set_destination(id, file, cx));
            }
            desk.type_text(edited, "to save", cx);
            let tabs = desk.workspace.read(cx).tabs().to_vec();
            crate::tab_menu::close_tabs(tabs, Wording::All, cx);
            let choice = Choice::save(describe(&[edited], cx).remove(0));
            resolve(CloseKind::Command(Wording::All), vec![choice], cx);
            desk.type_text(clean, "typed during the save", cx);
            desk.start.send(()).unwrap();
            drain(cx);
            (desk, edited, clean)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(desk.text("a.ass").contains("to save"));
            assert_eq!(desk.workspace.read(cx).open_documents(), [edited, clean]);
            assert!(cx.has_global::<PendingStep>(), "asked about the second tab");
            save_answers(&desk, clean, cx);
        });
        cx.run_until_parked();
        assert!(desk.text("b.ass").contains("typed during the save"));
        desk.workspace
            .read_with(cx, |ws, _| assert!(ws.open_documents().is_empty()));
    }

    #[gpui::test]
    fn a_close_that_waited_leaves_the_open_question_to_its_own_tab(cx: &mut TestAppContext) {
        let (desk, waiting, asked) = cx.update(|cx| {
            let desk = Desk::new("two-questions", cx);
            let (waiting, asked) = (desk.open(cx), desk.open(cx));
            desk.type_text(waiting, "saved", cx);
            desk.save(waiting, "saved", Some("a.ass"), cx);
            desk.type_text(waiting, "typed after that", cx);
            desk.type_text(asked, "other work", cx);
            for id in [waiting, asked] {
                crate::tab_menu::close_tabs(vec![TabId::Document(id)], Wording::Tab, cx);
            }
            desk.start.send(()).unwrap();
            drain(cx);
            answer_review(true, cx);
            (desk, waiting, asked)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            let open = desk.workspace.read(cx).open_documents().to_vec();
            assert_eq!(open, [waiting], "{asked:?} is the one that was answered");
            assert!(cx.has_global::<PendingStep>(), "now it is asked about");
            cancel_close(cx);
        });
    }

    #[gpui::test]
    fn a_close_cancelled_during_its_saves_closes_nothing(cx: &mut TestAppContext) {
        let (desk, id) = cx.update(|cx| {
            let desk = Desk::new("cancelled", cx);
            let id = desk.open(cx);
            let file = Some(desk.folder.join("a.ass"));
            desk.workspace
                .update(cx, |ws, cx| ws.set_destination(id, file, cx));
            desk.type_text(id, "saved", cx);
            let choice = Choice::save(describe(&[id], cx).remove(0));
            resolve(CloseKind::Tab(id), vec![choice], cx);
            cancel_close(cx);
            desk.start.send(()).unwrap();
            drain(cx);
            (desk, id)
        });
        cx.run_until_parked();
        assert!(desk.text("a.ass").contains("saved"));
        desk.workspace
            .read_with(cx, |ws, _| assert_eq!(ws.open_documents(), [id]));
    }
}
