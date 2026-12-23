use std::time::Duration;

use gpui::{App, Global};
use hikari_shell::show_status_message;

use super::dialog_window::{close, tr, tr_args};
use super::message_box::{DefaultButton, Message, Severity, ask};
use super::saving::tab_title;
use crate::background_save::{Awaited, after_saves, give_up, saving};

const STILL_SAVING: &str = "stillSaving";
const PATIENCE: Duration = Duration::from_secs(10);
const STATUS_TIME: Duration = Duration::from_secs(5);

#[derive(Default)]
struct WaitedFor(Vec<Awaited>);

impl Global for WaitedFor {}

/// Says that a close waits for saves, and after a while offers to close without them.
pub(super) fn offer_to_close_anyway(awaited: Awaited, cx: &mut App) {
    let text = tr(cx, "documents-closes-after-saving");
    show_status_message(text, STATUS_TIME, cx);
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

fn offer(cx: &mut App) {
    let waited_for = std::mem::take(&mut cx.default_global::<WaitedFor>().0);
    let mut documents: Vec<_> = waited_for
        .iter()
        .flat_map(|awaited| saving(awaited, cx))
        .collect();
    documents.sort_unstable();
    documents.dedup();
    if documents.is_empty() {
        return;
    }
    let names: Vec<String> = documents.iter().map(|&id| tab_title(id, cx)).collect();
    let message = Message {
        id: STILL_SAVING,
        severity: Severity::Warning,
        title: tr(cx, "documents-save-b54d7141"),
        text: tr_args(
            cx,
            "documents-still-being-saved",
            &[("files", names.join(", "))],
        ),
        detail: vec![tr(cx, "documents-close-anyway-keeps-autosave")],
        accept: tr(cx, "documents-close-anyway"),
        reject: Some(tr(cx, "documents-keep-waiting")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    let saved = Awaited::Of(documents.clone());
    let answered = move |close_anyway, cx: &mut App| {
        if close_anyway {
            give_up(&documents, cx);
        }
    };
    ask(message, Box::new(answered), cx);
    after_saves(saved, |cx| close(STILL_SAVING, cx), cx);
}
