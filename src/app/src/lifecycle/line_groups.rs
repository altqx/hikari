use std::sync::Arc;

use gpui::{App, Global, Subscription};
use hikari_document::{DocumentId, SessionEvent};
use hikari_grid_core::{fold_conversion, remove_group};
use hikari_shell::{
    ActiveDocumentChanged, CommandRegistry, DocumentSessionChanged, LogSeverity, ToastButton,
    ToastHandle, ToastLevel, WorkspaceChanged, WorkspaceHandle, log_line, log_notice,
};
use hikari_subtitle::LineId;
use serde_json::Value;

use super::dialog_window::{close, is_open, tr, tr_args, tr_count};
use super::message_box::{DefaultButton, Message, Severity, ask};

const QUESTION: &str = "groupBreakQuestion";
const CONVERT_FOLDS: &str = "GLOBAL_CONVERT_FOLDS_TO_GROUPS";

#[derive(Default)]
struct LineGroups {
    active_session: Option<Subscription>,
    asked_for: Option<DocumentId>,
}

impl Global for LineGroups {}

pub(super) fn install(cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.set_global(LineGroups::default());
    follow_active_session(cx);
    cx.subscribe(&ws, |_, _: &ActiveDocumentChanged, cx| {
        follow_active_session(cx);
        if is_open(QUESTION, cx) && cx.global::<LineGroups>().asked_for != active_document(cx) {
            close(QUESTION, cx);
        }
    })
    .detach();
    cx.subscribe(&ws, |_, event: &WorkspaceChanged, cx| {
        if let WorkspaceChanged::Opened(id) = *event {
            offer_fold_conversion(id, cx);
        }
    })
    .detach();
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_document())
}

fn follow_active_session(cx: &mut App) {
    let session = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_session_entity());
    let followed = session.map(|session| {
        cx.subscribe(&session, |_, event: &DocumentSessionChanged, cx| {
            for event in &event.events {
                if let SessionEvent::GroupBreakRefused { description } = *event {
                    tell_group_break_refused(description, cx);
                }
            }
        })
    });
    cx.global_mut::<LineGroups>().active_session = followed;
}

fn tell_group_break_refused(description: Option<LineId>, cx: &mut App) {
    let Some(description) = description else {
        let title = tr(cx, "grid-this-would-leave-lines-outside").to_string();
        let text = tr(cx, "grid-nothing-was-changed").to_string();
        log_notice(cx, LogSeverity::Warning, title, text);
        return;
    };
    let Some(document) = active_document(cx) else {
        return;
    };
    let name = cx
        .global::<WorkspaceHandle>()
        .0
        .read(cx)
        .session(document, cx)
        .and_then(|session| session.document().line(description))
        .map(|line| String::from_utf8_lossy(&line.text).into_owned())
        .unwrap_or_default();
    cx.global_mut::<LineGroups>().asked_for = Some(document);
    let question = Message {
        id: QUESTION,
        severity: Severity::Warning,
        title: tr(cx, "grid-line-group"),
        text: tr_args(cx, "grid-this-would-break-the-line", &[("arg1", name)]),
        detail: vec![tr(cx, "grid-nothing-was-changed-remove-the")],
        accept: tr(cx, "grid-remove-group"),
        reject: Some(tr(cx, "grid-cancel")),
        default: DefaultButton::Reject,
        destructive: true,
    };
    let answered = move |remove: bool, cx: &mut App| {
        if remove {
            remove_asked_group(document, description, cx);
        }
    };
    ask(question, Box::new(answered), cx);
}

fn remove_asked_group(document: DocumentId, description: LineId, cx: &mut App) {
    if active_document(cx) != Some(document) {
        return;
    }
    let ws = cx.global::<WorkspaceHandle>().0.clone();
    if let Some(session) = ws.read(cx).session_entity(document) {
        session.update(cx, |session, cx| {
            let _ = session.update_session(cx, |session| remove_group(session, description));
        });
    }
}

fn offer_fold_conversion(id: DocumentId, cx: &mut App) {
    let ws = cx.global::<WorkspaceHandle>().0.clone();
    let folds = {
        let ws = ws.read(cx);
        if ws.destination(id).is_none() || ws.reference() == Some(id) {
            return;
        }
        ws.session(id, cx)
            .map_or(0, |session| fold_conversion(session.document()).converted)
    };
    if folds == 0 {
        return;
    }
    let title = tr(cx, "grid-aegisub-folds");
    let count = i64::try_from(folds).unwrap_or(i64::MAX);
    let text = tr_count(cx, "grid-this-file-has-aegisub-folds", count, &[]);
    log_line(cx, LogSeverity::Info, title.to_string(), text.to_string());
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let convert = ToastButton::new(
        "grid-convert-to-line-groups",
        Some(Arc::new(move |cx: &mut App| {
            let ws = cx.global::<WorkspaceHandle>().0.clone();
            ws.update(cx, |ws, cx| ws.set_active(id, cx));
            if active_document(cx) == Some(id) {
                let _ = CommandRegistry::dispatch_global(CONVERT_FOLDS, &Value::Null, None, cx);
            }
        })),
    );
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Info, title, text, vec![convert], cx);
    });
}
