use gpui::{App, AppContext as _, Context, Entity, Global};
use hikari_ai_ui::AiReviewHub;
use hikari_shell::{
    CommandRegistry, I18nHandle, MessageBoxSpec, MessageBoxView, MessageChoice, MessageChoiceRole,
    MessageHost, NoticeSeverity,
};
use serde_json::Value;

use super::dialog_window::{tr, tr_count};
use super::file_menu::cancel_close;

const FILES_LISTED: usize = 10;

struct AiFilesQuestion(Entity<MessageHost>);

impl Global for AiFilesQuestion {}

/// The message box a shell window draws for [`ask_about_ai_files`].
pub(crate) fn ai_files_question(cx: &App) -> Option<Entity<MessageBoxView>> {
    let question = cx.try_global::<AiFilesQuestion>()?;
    Some(question.0.read(cx).box_view().clone())
}

/// Qt's `askAboutAiFiles`: whether a question about the AI's waiting files now holds the quit.
pub(super) fn ask_about_ai_files(cx: &mut App) -> bool {
    let files = AiReviewHub::global(cx)
        .map(|review| review.read(cx).waiting_files())
        .unwrap_or_default();
    if files.is_empty() {
        return false;
    }
    let Some(messages) = message_host(cx) else {
        return false;
    };
    if messages.read(cx).box_view().read(cx).is_visible() {
        return true;
    }
    let spec = question(&files, cx);
    messages.update(cx, |messages, cx| {
        messages.ask(
            spec,
            Some(Box::new(|outcome, messages, cx| {
                answer(&outcome.choice_id, messages, cx);
            })),
            cx,
        );
    });
    true
}

fn message_host(cx: &mut App) -> Option<Entity<MessageHost>> {
    if let Some(question) = cx.try_global::<AiFilesQuestion>() {
        return Some(question.0.clone());
    }
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let messages = cx.new(|cx| MessageHost::new(i18n, cx));
    cx.set_global(AiFilesQuestion(messages.clone()));
    cx.refresh_windows();
    Some(messages)
}

fn question(files: &[String], cx: &App) -> MessageBoxSpec {
    let mut detail = files[..files.len().min(FILES_LISTED)].join("\n");
    if files.len() > FILES_LISTED {
        let more = (files.len() - FILES_LISTED) as i64;
        detail.push('\n');
        detail.push_str(&tr_count(cx, "review-and-more", more, &[]));
    }
    let choice = |id: &str, label: &str, role: MessageChoiceRole| {
        let default = role == MessageChoiceRole::Accept;
        MessageChoice::new(id, tr(cx, label), role, default)
    };
    MessageBoxSpec {
        title: tr(cx, "review-quit").into(),
        text: tr(cx, "review-keep-the-ai-s-file").into(),
        detail: Some(detail),
        severity: NoticeSeverity::Warning,
        choices: vec![
            choice("keep", "review-keep-all", MessageChoiceRole::Accept),
            choice(
                "discard",
                "review-discard-all",
                MessageChoiceRole::Destructive,
            ),
            choice("cancel", "review-cancel", MessageChoiceRole::Reject),
        ],
        ..MessageBoxSpec::default()
    }
}

fn answer(choice: &str, messages: &mut MessageHost, cx: &mut Context<MessageHost>) {
    let Some(review) = AiReviewHub::global(cx) else {
        return;
    };
    let settled = match choice {
        "keep" => review.update(cx, |review, cx| review.keep_all_files(cx)),
        "discard" => {
            review.update(cx, |review, cx| review.discard_all_files(cx));
            true
        }
        _ => {
            cancel_close(cx);
            return;
        }
    };
    if settled {
        cx.defer(|cx| {
            let _ = CommandRegistry::dispatch_global("GLOBAL_QUIT", &Value::Null, None, cx);
        });
        return;
    }
    cancel_close(cx);
    let problem = MessageBoxSpec {
        title: tr(cx, "review-quit").into(),
        text: tr(cx, "review-some-files-weren-t-kept").into(),
        detail: Some(tr(cx, "review-they-changed-on-disk-after").into()),
        severity: NoticeSeverity::Warning,
        ..MessageBoxSpec::default()
    };
    messages.ask(problem, None, cx);
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui::{BorrowAppContext as _, TestAppContext};
    use hikari_ai::features::{AiFeaturePorts, AiFeatures};
    use hikari_ai::review_controller::ReviewController;
    use hikari_ai_ui::new_ai_settings_store;
    use hikari_settings::{Defaults, ids as setting_ids};
    use hikari_shell::{I18nEntity, SettingsEntity, install_shell_globals};

    use super::*;

    fn choose(choice: &str, cx: &mut TestAppContext) {
        let shown = cx.read(ai_files_question).expect("the question");
        shown.update(cx, |shown, cx| shown.choose(choice, cx));
        cx.run_until_parked();
    }

    #[gpui::test]
    fn quitting_never_drops_waiting_ai_files_without_an_answer(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-ai-files-{}", std::process::id()));
        std::fs::create_dir_all(&folder).expect("create the folder");
        let kept = folder.join("kept.txt");
        let changed = folder.join("changed.txt");
        std::fs::write(&changed, "the user's").expect("write the file");

        let review = Arc::new(ReviewController::new());
        let quits = Arc::new(AtomicUsize::new(0));
        let stage = |path: &std::path::Path, before: Option<&str>| {
            let path = path.to_string_lossy().into_owned();
            review.with_review_mut(|r| {
                r.stage_file(
                    "ai:1",
                    "AI",
                    path.clone(),
                    path,
                    before.map(Into::into),
                    "the AI's",
                )
            });
        };
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let quits = Arc::clone(&quits);
            cx.update_global::<CommandRegistry, _>(|commands, _| {
                commands.register_handler("GLOBAL_QUIT", move |_, _, _| {
                    quits.fetch_add(1, Ordering::SeqCst);
                    Ok(Value::Null)
                });
            });
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let settings = new_ai_settings_store(settings.read(cx));
            let switched_on = settings
                .lock()
                .expect("settings")
                .set(setting_ids::AI_OFF, false);
            switched_on.expect("switch AI on");
            let features = AiFeatures::new(settings, AiFeaturePorts::default());
            AiReviewHub::install(Arc::clone(&review), features, cx);
        });
        assert!(!cx.update(ask_about_ai_files), "nothing waits");

        stage(&kept, None);
        assert!(cx.update(ask_about_ai_files));
        choose("cancel", cx);
        assert_eq!(quits.load(Ordering::SeqCst), 0);
        assert!(!kept.exists());

        stage(&changed, Some("before"));
        assert!(cx.update(ask_about_ai_files));
        choose("keep", cx);
        assert_eq!(quits.load(Ordering::SeqCst), 0, "one file wasn't kept");
        assert_eq!(std::fs::read(&kept).expect("the kept file"), b"the AI's");
        assert_eq!(std::fs::read(&changed).expect("the file"), b"the user's");
        choose("ok", cx);

        assert!(cx.update(ask_about_ai_files), "the other file still waits");
        choose("discard", cx);
        assert_eq!(quits.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(&changed).expect("the file"), b"the user's");
        assert!(!cx.update(ask_about_ai_files));
        let _ = std::fs::remove_dir_all(&folder);
    }
}
