//! The bar over a `.hss` that can't be edited as it is, and the way out of it.

use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, SharedString};
use hikari_document::{DocumentId, SaveTarget, atomic_write};
use hikari_hss::{HssDiagnostic, HssSeverity, ReadOnlyReason};
use hikari_hss_session::HssBinding;
use hikari_settings::WindowId;
use hikari_shell::{
    BarCommand, CommandAvailability, CommandRegistry, InlineBarAction, InlineBarSeverity,
    InlineBarSpec, LogNoticeRequest, LogSeverity, PushButtonKind, SaveAnswer, ToastHandle,
    ToastLevel, WorkspaceHandle, inline_bar_order, post_notice, register_inline_bar_source,
};
use serde_json::{Value, json};

use super::dialog_window::{tr, tr_args, tr_count};
use super::hss_lua_bar::lua_bar;
use super::hss_problem_text::diagnostic_text;
use super::message_box::{DefaultButton, Message, Severity, ask};
use super::saving::pick_save_path;
use crate::background_save::is_writing;
use crate::document_commands::{document_to_save, window_of};

const CHECK_FOR_UPDATES: &str = "GLOBAL_CHECK_FOR_UPDATES";
pub(crate) const SHOW_PROBLEMS: &str = "app.hss.show_problems";
const SAVE_COPY: &str = "app.hss.save_copy";
const LISTED_PROBLEMS: usize = 10;

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn binding(id: DocumentId, cx: &App) -> Option<&HssBinding> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    HssBinding::of(workspace.session(id, cx)?.document())
}

fn title_of(id: DocumentId, cx: &App) -> String {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    match workspace.destination(id) {
        Some(file) => name_of(file),
        None => super::saving::tab_title(id, cx),
    }
}

/// Whether `id` is a `.hss` that no save can write again.
pub(super) fn is_read_only_hss(id: DocumentId, cx: &App) -> bool {
    binding(id, cx).is_some_and(|hss| !hss.read_only().is_empty())
}

fn errors(hss: &HssBinding) -> Vec<&HssDiagnostic> {
    let all = hss.diagnostics().iter();
    all.filter(|it| it.severity == HssSeverity::Error).collect()
}

fn read_only_bar(id: DocumentId, cx: &App) -> Option<InlineBarSpec> {
    let hss = binding(id, cx)?;
    let reasons = hss.read_only();
    if reasons.is_empty() {
        return None;
    }
    let is_newer = |reason: &ReadOnlyReason| {
        matches!(
            reason,
            ReadOnlyReason::HigherVersion(_) | ReadOnlyReason::HigherEngine(_)
        )
    };
    let unknown = reasons.iter().find_map(|reason| match reason {
        ReadOnlyReason::UnknownRequiredFeature(name)
        | ReadOnlyReason::UnsupportedTextFormat(name) => Some(name.clone()),
        _ => None,
    });
    let file = ("file", title_of(id, cx));
    let (severity, text, label, command) = if reasons.iter().any(is_newer) {
        let text = tr_args(cx, "hss-bar-newer", &[file]);
        let label = "main-window-check-for-updates-7322f65c";
        (InlineBarSeverity::Warning, text, label, CHECK_FOR_UPDATES)
    } else if let Some(name) = unknown {
        let text = tr_args(cx, "hss-bar-feature", &[file, ("name", name)]);
        let label = "main-window-check-for-updates-7322f65c";
        (InlineBarSeverity::Warning, text, label, CHECK_FOR_UPDATES)
    } else {
        let count = i64::try_from(errors(hss).len().max(1)).unwrap_or(i64::MAX);
        let text = tr_count(cx, "hss-bar-errors", count, &[file]);
        let label = "hss-bar-show-problems";
        (InlineBarSeverity::Error, text, label, SHOW_PROBLEMS)
    };
    let can_run = |command| {
        let commands = cx.global::<CommandRegistry>();
        commands.availability(command, cx) == CommandAvailability::Enabled
    };
    let button = |label, command| InlineBarAction {
        icon_role: None,
        label: tr(cx, label).to_string(),
        kind: PushButtonKind::Normal,
        enabled: can_run(command),
        command: BarCommand::new(command),
    };
    Some(InlineBarSpec {
        key: "hss-file-bar".into(),
        severity,
        icon_role: None,
        text: text.to_string(),
        progress: None,
        actions: vec![
            button(label, command),
            button("hss-bar-save-copy", SAVE_COPY),
        ],
        close: None,
    })
}

fn bars(window: WindowId, cx: &App) -> Vec<InlineBarSpec> {
    let shown = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).active_in(window));
    shown
        .and_then(|id| read_only_bar(id, cx).or_else(|| lua_bar(id, cx)))
        .into_iter()
        .collect()
}

fn problem_rows(hss: &HssBinding, cx: &App) -> Vec<SharedString> {
    let errors = errors(hss);
    let mut rows: Vec<SharedString> = errors
        .iter()
        .take(LISTED_PROBLEMS)
        .map(|error| {
            let args = [
                ("row", error.pos.line.max(1).to_string()),
                ("column", error.pos.column.max(1).to_string()),
                ("text", diagnostic_text(&error.kind, cx).to_string()),
            ];
            tr_args(cx, "hss-problem-row", &args)
        })
        .collect();
    let more = errors.len().saturating_sub(LISTED_PROBLEMS);
    if more > 0 {
        let more = i64::try_from(more).unwrap_or(i64::MAX);
        rows.push(tr_count(cx, "hss-lost-more", more, &[]));
    }
    rows
}

fn show_problems(id: DocumentId, cx: &mut App) {
    let Some((bar, hss)) = read_only_bar(id, cx).zip(binding(id, cx)) else {
        return;
    };
    let message = Message {
        id: "hssProblems",
        severity: Severity::Error,
        title: title_of(id, cx).into(),
        text: bar.text.into(),
        detail: problem_rows(hss, cx),
        accept: tr(cx, "documents-ok"),
        reject: None,
        default: DefaultButton::Accept,
        destructive: false,
    };
    ask(message, Box::new(|_, _| {}), cx);
}

/// Writes the file as it was read to a place the user chooses. The tab stays as it is.
pub(super) fn save_copy(id: DocumentId, done: SaveAnswer, cx: &mut App) {
    let picked = move |copy: Option<PathBuf>, cx: &mut App| match copy {
        Some(copy) => write_copy(id, copy, done, cx),
        None => done(false, cx),
    };
    pick_save_path(id, Box::new(picked), cx);
}

fn write_copy(id: DocumentId, copy: PathBuf, done: SaveAnswer, cx: &mut App) {
    let Some(bytes) = binding(id, cx).map(|hss| hss.hss().source.clone()) else {
        done(false, cx);
        return;
    };
    let is_being_written = is_writing(&copy, cx);
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let open = workspace.open_documents().iter();
    let open: Vec<PathBuf> = open
        .filter_map(|id| workspace.destination(*id).map(Path::to_path_buf))
        .collect();
    let target = copy.clone();
    let written = cx.background_executor().spawn(async move {
        let place = SaveTarget::of(&target);
        if is_being_written || open.iter().any(|file| SaveTarget::of(file) == place) {
            return Err("hss-copy-over-open");
        }
        atomic_write(&target, &bytes, None)
            .map(|_| ())
            .map_err(|_| "hss-copy-not-written")
    });
    cx.spawn(async move |cx| {
        let written = written.await;
        cx.update(|cx| {
            match written {
                Ok(()) => tell_copied(id, &copy, cx),
                Err(why) => {
                    let text = tr(cx, why);
                    let mut notice =
                        LogNoticeRequest::new(LogSeverity::Error, name_of(&copy), text);
                    notice.window = window_of(id, cx);
                    post_notice(cx, notice);
                }
            }
            done(written.is_ok(), cx);
        });
    })
    .detach();
}

fn tell_copied(id: DocumentId, copy: &Path, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = tr_args(cx, "hss-copy-saved", &[("file", name_of(copy))]);
    let text = tr_args(cx, "hss-copy-stays-open", &[("file", title_of(id, cx))]);
    toasts.update(cx, |host, cx| {
        host.push_notice_with_actions(ToastLevel::Success, title, text, Vec::new(), cx);
    });
}

pub(super) fn register(cx: &mut App) {
    super::hss_lua_bar::register(cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(SHOW_PROBLEMS, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            show_problems(id, cx);
            Ok(Value::Null)
        });
        reg.register_handler(SAVE_COPY, |_, window, cx| {
            let id = document_to_save(window.as_deref(), cx)?;
            save_copy(id, Box::new(|_, _| {}), cx);
            Ok(json!({ "picker": true }))
        });
    });
    register_inline_bar_source(inline_bar_order::HSS_FILE, bars, cx);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::fs;

    use gpui::TestAppContext;
    use hikari_document::{Command, CommandRefusal, SubtitleDocument};

    use super::*;
    use crate::background_save::tests::Desk;

    const GOOD: &str =
        "HikariSub Source 1\n\n@aaaaaaaa 0:01.000 0:02.000\nstyle: Default\n> Mine\n";

    fn edit(id: DocumentId, desk: &Desk, cx: &mut App) -> Result<(), CommandRefusal> {
        let session = desk.workspace.read(cx).session_entity(id).unwrap();
        session.update(cx, |session, cx| {
            session.update_session(cx, |session| session.set_read_only(false));
            let revision = session.session().revision();
            let clear = |doc: &mut SubtitleDocument| {
                doc.remove_lines_if(|_| true);
                true
            };
            session.run(
                Command::new("Edit", revision, BTreeSet::new(), true, clear),
                cx,
            )
        })
    }

    fn shown(id: DocumentId, cx: &App) -> Option<(String, Vec<String>)> {
        let bar = read_only_bar(id, cx)?;
        let commands = bar.actions.into_iter().map(|action| action.command.id);
        Some((bar.text, commands.collect()))
    }

    #[gpui::test]
    fn a_hss_that_cannot_be_written_again_refuses_edits_until_it_is_mended(
        cx: &mut TestAppContext,
    ) {
        let conflict = GOOD.replace(
            "> Mine\n",
            "<<<<<<< ours\n> Mine\n=======\n> Theirs\n>>>>>>> theirs\n",
        );
        let (desk, id, other) = cx.update(|cx| {
            let desk = Desk::new("read-only-hss", cx);
            let open = |name: &str, text: &str, cx: &mut App| {
                let file = desk.folder.join(name);
                fs::write(&file, text).unwrap();
                let args = json!({ "file": file });
                CommandRegistry::dispatch_global("document.open_sync", &args, None, cx).unwrap();
                desk.workspace.read(cx).active_document().unwrap()
            };
            let newer = open("newer.hss", &GOOD.replace("Source 1", "Source 99"), cx);
            let (text, commands) = shown(newer, cx).unwrap();
            assert!(text.contains("newer HikariSub"), "{text}");
            assert_eq!(commands, [CHECK_FOR_UPDATES, SAVE_COPY]);

            let other = open("other.hss", GOOD, cx);
            assert_eq!(shown(other, cx), None);
            let id = open("ep04.hss", &conflict, cx);
            let (text, commands) = shown(id, cx).unwrap();
            assert!(text.contains("ep04.hss has"), "{text}");
            assert_eq!(commands, [SHOW_PROBLEMS, SAVE_COPY]);
            assert!(!problem_rows(binding(id, cx).unwrap(), cx).is_empty());
            assert_eq!(edit(id, &desk, cx), Err(CommandRefusal::ReadOnly));
            assert!(!desk.is_dirty(id, cx));

            for (name, saves) in [
                ("copy.hss", true),
                ("other.hss", false),
                ("ep04.hss", false),
            ] {
                let saved = move |saved, _: &mut App| assert_eq!(saved, saves, "{name}");
                write_copy(id, desk.folder.join(name), Box::new(saved), cx);
            }
            (desk, id, other)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(desk.text("copy.hss"), conflict);
            assert_eq!(desk.text("other.hss"), GOOD);
            assert_eq!(edit(other, &desk, cx), Ok(()));

            fs::write(desk.folder.join("ep04.hss"), GOOD).unwrap();
            CommandRegistry::dispatch_global("app.file_bars.reload", &Value::Null, None, cx)
                .unwrap();
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert_eq!(shown(id, cx), None);
            assert_eq!(edit(id, &desk, cx), Ok(()));
        });
    }
}
