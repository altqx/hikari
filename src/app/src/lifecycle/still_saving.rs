use std::time::Duration;

use gpui::{App, Global};
use hikari_document::{DocumentId, SaveTicket};
use hikari_shell::{active_shell_window, show_status_message_in};

use super::dialog_window::{close, is_open, tr, tr_args};
use super::message_box::{DefaultButton, Message, Severity, ask};
use super::saving::tab_title;
use crate::background_save::{
    Awaited, after_saves, give_up, is_held_back, leave_running_save, saving,
};
use crate::document_commands::window_of;

const STILL_SAVING: &str = "stillSaving";
const SAVE_ELSEWHERE: &str = "saveElsewhere";
const PATIENCE: Duration = Duration::from_secs(10);
const STATUS_TIME: Duration = Duration::from_secs(5);

#[derive(Default)]
struct WaitedFor(Vec<Awaited>);

impl Global for WaitedFor {}

/// The documents the question about closing anyway names.
#[derive(Default)]
struct Offered(Vec<DocumentId>);

impl Global for Offered {}

/// Says that a close waits for saves, and after a while offers to close without them.
pub(super) fn offer_to_close_anyway(awaited: Awaited, cx: &mut App) {
    let text = tr(cx, "documents-closes-after-saving");
    let closing = match &awaited {
        Awaited::Of(documents) => documents.first().and_then(|&id| window_of(id, cx)),
        Awaited::All | Awaited::Files(_) => None,
    };
    let window = closing.unwrap_or_else(|| active_shell_window(cx));
    show_status_message_in(window, text, STATUS_TIME, cx);
    let waited_for = &mut cx.default_global::<WaitedFor>().0;
    let is_first = waited_for.is_empty();
    if !waited_for.contains(&awaited) {
        waited_for.push(awaited);
    }
    if is_first {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(PATIENCE).await;
            cx.update(offer);
        })
        .detach();
    }
}

fn still_offered(cx: &mut App) -> Vec<DocumentId> {
    let offered = cx.default_global::<Offered>().0.clone();
    saving(&Awaited::Of(offered), cx)
}

fn offer(cx: &mut App) {
    let waited_for = std::mem::take(&mut cx.default_global::<WaitedFor>().0);
    let waited_for = waited_for.iter().flat_map(|awaited| saving(awaited, cx));
    let mut documents: Vec<_> = waited_for.collect();
    let is_asking = is_open(STILL_SAVING, cx);
    if is_asking {
        documents.extend(still_offered(cx));
    }
    documents.sort_unstable();
    documents.dedup();
    if documents.is_empty() || (is_asking && documents == cx.default_global::<Offered>().0) {
        return;
    }
    cx.set_global(Offered(documents.clone()));
    after_saves(Awaited::Of(documents), close_when_saved, cx);
    if is_asking {
        close(STILL_SAVING, cx);
    }
    cx.defer(ask_to_close_anyway);
}

fn close_when_saved(cx: &mut App) {
    if still_offered(cx).is_empty() {
        close(STILL_SAVING, cx);
    }
}

fn ask_to_close_anyway(cx: &mut App) {
    let documents = still_offered(cx);
    if documents.is_empty() {
        return;
    }
    let names: Vec<String> = documents.iter().map(|&id| tab_title(id, cx)).collect();
    let files = [("files", names.join(", "))];
    let message = Message {
        id: STILL_SAVING,
        severity: Severity::Warning,
        title: tr(cx, "documents-save-b54d7141"),
        text: tr_args(cx, "documents-still-being-saved", &files),
        detail: vec![tr(cx, "documents-close-anyway-keeps-autosave")],
        accept: tr(cx, "documents-close-anyway"),
        reject: Some(tr(cx, "documents-keep-waiting")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    let answered = |close_anyway, cx: &mut App| {
        if close_anyway {
            give_up(&still_offered(cx), cx);
        }
    };
    ask(message, Box::new(answered), cx);
}

/// Offers to give up the save that keeps the Save as with `ticket` waiting, once it has waited for a while.
pub(crate) fn offer_to_save_elsewhere(document: DocumentId, ticket: SaveTicket, cx: &mut App) {
    cx.spawn(async move |cx| {
        loop {
            cx.background_executor().timer(PATIENCE).await;
            let must_wait = cx.update(|cx| {
                let asks_about_another = is_open(SAVE_ELSEWHERE, cx);
                if is_held_back(ticket, cx) && !asks_about_another {
                    ask_to_save_elsewhere(document, ticket, cx);
                }
                is_held_back(ticket, cx) && asks_about_another
            });
            if !must_wait {
                return;
            }
        }
    })
    .detach();
}

fn ask_to_save_elsewhere(document: DocumentId, ticket: SaveTicket, cx: &mut App) {
    let file = [("file", tab_title(document, cx))];
    let message = Message {
        id: SAVE_ELSEWHERE,
        severity: Severity::Warning,
        title: tr(cx, "documents-save-b54d7141"),
        text: tr_args(cx, "documents-save-as-waits", &file),
        detail: vec![tr(cx, "documents-save-as-without-the-last-save")],
        accept: tr(cx, "documents-save-now"),
        reject: Some(tr(cx, "documents-keep-waiting")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    let answered = move |save_now, cx: &mut App| {
        if save_now && is_held_back(ticket, cx) {
            leave_running_save(document, cx);
        }
    };
    ask(message, Box::new(answered), cx);
}
