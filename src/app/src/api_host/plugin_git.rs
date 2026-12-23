use std::collections::HashSet;

use futures::channel::oneshot;
use gpui::{App, AsyncApp, Global};
use hikari_ai::{SettledCall, StillWaiting};
use hikari_ai_ui::agent_panel::{about_name, git_question};
use hikari_api::registry::{fail, fail_with};
use hikari_api::{ApiResult, Caller, errors};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity, ask_question,
};
use hikari_vcs::GitWork;
use serde_json::{Value, json};

use super::{call_api, settle, with_i18n};

const ALLOW: &str = "allow";
const DENY: &str = "deny";
const LINES_SHOWN: usize = 8;

/// The plugins with a question open. Each asks one at a time.
#[derive(Default)]
struct AskingPlugins(HashSet<String>);

impl Global for AskingPlugins {}

pub(super) fn is_git_operation(operation: &str) -> bool {
    operation.starts_with("vcs.") || operation.starts_with("hosts.")
}

/// Makes a plugin's call that needs slow work. Asks the user before Git sends or loses something.
pub(crate) async fn call_slowly(
    caller: &Caller,
    operation: &str,
    params: Value,
    waiting: &StillWaiting,
    cx: &mut AsyncApp,
) -> ApiResult {
    let work = GitWork::read(operation, &params).filter(|work| !work.only_reads());
    let Some(work) = work.filter(|_| is_git_operation(operation)) else {
        return call_api(caller, operation, &params, waiting, cx).await;
    };
    let settled = settle(caller, operation, params, cx).await?;
    if work.sends_or_loses() || settled.must_ask {
        ask_user(caller, operation, &settled, cx).await?;
    }
    if !waiting() {
        return fail(errors::UNAVAILABLE, "The plugin stopped.");
    }
    call_api(caller, operation, &settled.params, waiting, cx).await
}

async fn ask_user(
    caller: &Caller,
    operation: &str,
    settled: &SettledCall,
    cx: &mut AsyncApp,
) -> ApiResult {
    let (answer, answered) = oneshot::channel();
    let is_first = cx.update(|cx| {
        let asking = &mut cx.default_global::<AskingPlugins>().0;
        asking.insert(caller.id.clone())
    });
    if !is_first {
        return fail(errors::BUSY, "The user has a question of this plugin open.");
    }
    cx.update(|cx| {
        let spec = with_i18n(cx, |i18n| question(caller, operation, settled, i18n));
        cx.defer(move |cx: &mut App| {
            ask_question(None, spec, cx, move |outcome, _| {
                let _ = answer.send(outcome.choice_id == ALLOW);
            });
        });
    });
    let is_allowed = answered.await.unwrap_or(false);
    cx.update(|cx| {
        cx.default_global::<AskingPlugins>().0.remove(&caller.id);
    });
    if is_allowed {
        return Ok(Value::Null);
    }
    fail_with(
        errors::REFUSED,
        "The user didn't allow it.",
        json!({ "reason": "denied" }),
    )
}

fn question(
    caller: &Caller,
    operation: &str,
    settled: &SettledCall,
    i18n: &I18n,
) -> MessageBoxSpec {
    let mut args = FluentArgs::new();
    args.set("plugin", caller.label.as_str());
    let choice = |id: &str, label, role, is_default| {
        MessageChoice::new(id, i18n.get(label).into_owned(), role, is_default)
    };
    let rows = |most_lines: usize| {
        let rows = settled.about.iter().filter_map(|(what, text)| {
            let name = i18n.get(about_name(what)?);
            Some(format!("{name}\n{}", set_apart(text, most_lines)))
        });
        rows.collect::<Vec<_>>().join("\n")
    };
    let is_long = |(_, text): &(String, String)| text.lines().count() > LINES_SHOWN;
    MessageBoxSpec {
        title: i18n
            .get(git_question(operation).unwrap_or("agent-allow-this-action"))
            .into_owned(),
        text: i18n.format("plugins-git-question", &args),
        detail: Some(rows(LINES_SHOWN)),
        details: settled.about.iter().any(is_long).then(|| rows(usize::MAX)),
        severity: NoticeSeverity::Warning,
        choices: vec![
            choice(
                ALLOW,
                "plugins-git-allow",
                MessageChoiceRole::Destructive,
                false,
            ),
            choice(DENY, "plugins-git-deny", MessageChoiceRole::Reject, true),
        ],
        ..MessageBoxSpec::default()
    }
}

/// Indents every line, so that a plugin's own text can't look like another row of the question.
fn set_apart(text: &str, most_lines: usize) -> String {
    let mut lines: Vec<String> = text
        .lines()
        .take(most_lines)
        .map(|line| format!("    {}", line.replace(may_mislead, " ")))
        .collect();
    if text.lines().nth(most_lines).is_some() {
        lines.push("    …".to_owned());
    }
    lines.join("\n")
}

/// Characters that start another line or turn the reading direction.
fn may_mislead(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::Duration;
    use std::{env, fs, process};

    use gpui::AppContext as _;
    use hikari_settings::{Defaults, SettingValue, WindowId, ids};
    use hikari_shell::{SettingsEntity, SettingsHandle, install_shell_globals};
    use hikari_test_support::{HeadlessSession, run_headless_no_gpu};
    use hikari_vcs::{GitEngine, TrustMode};
    use hikari_vcs_panel::{SourceControl, SourceControlHandle};

    use super::*;
    use crate::api_host::install_api_host;
    use crate::source_control::AppAround;

    const SHELL: WindowId = WindowId(0);

    struct Repo {
        folder: PathBuf,
        git: GitEngine,
    }

    impl Repo {
        fn new() -> Self {
            let folder = env::temp_dir().join(format!("hikari-plugin-git-{}", process::id()));
            fs::create_dir_all(&folder).unwrap();
            let folder = fs::canonicalize(folder).unwrap();
            let mut git = GitEngine::new();
            git.set_trust(TrustMode::Trusted);
            git.init(&folder, "main").unwrap();
            for (key, value) in [
                ("user.name", "Ana"),
                ("user.email", "ana@example.com"),
                ("commit.gpgSign", "false"),
                ("core.autocrlf", "false"),
            ] {
                git.config_set_local(&folder, key, value).unwrap();
            }
            fs::write(folder.join("notes.txt"), "one").unwrap();
            git.stage_files(&folder, &["notes.txt"]).unwrap();
            git.commit(&folder, "First", false).unwrap();
            fs::write(folder.join("notes.txt"), "two").unwrap();
            Self { folder, git }
        }
    }

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    async fn open(session: &HeadlessSession, folder: PathBuf) {
        let source_control = session.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings.clone()));
            settings.update(cx, |settings, cx| {
                let trusted = vec![folder.to_string_lossy().into_owned()];
                let trusted = SettingValue::List(trusted);
                settings.set(ids::TRUST_FOLDERS, trusted, cx).unwrap();
            });
            let source_control =
                cx.new(|cx| SourceControl::new(Rc::new(AppAround), GitEngine::new(), cx));
            cx.set_global(SourceControlHandle(source_control.clone()));
            source_control.update(cx, |it, cx| it.set_project(SHELL, Some(folder), cx));
            source_control
        });
        for _ in 0..3000 {
            let is_open = session.update(|cx| {
                let repo = source_control.read(cx).current(SHELL);
                repo.is_some_and(|repo| repo.snapshot.is_some())
            });
            if is_open {
                return;
            }
            let pause = Duration::from_millis(20);
            session
                .update(|cx| cx.background_executor().timer(pause))
                .await;
        }
        panic!("the repository never opened");
    }

    #[test]
    fn a_plugin_commits_alone_but_loses_and_sends_nothing_without_the_users_yes() {
        let repo = Repo::new();
        let folder = repo.folder.clone();
        run_headless_no_gpu(move |session| async move {
            open(&session, folder.clone()).await;
            let _host = session.update(|cx| install_api_host(None, cx));
            let call = |may_write: bool, operation: &'static str, params: Value| {
                let mut params = params;
                params["repository"] = json!(folder);
                let caller = Caller {
                    id: "plugin:org.example.git".to_owned(),
                    label: "Git helper".to_owned(),
                    vcs_write: may_write,
                    ..Caller::default()
                };
                let waiting: StillWaiting = Arc::new(|| true);
                session.update(|cx| {
                    cx.spawn(async move |cx| {
                        call_slowly(&caller, operation, params, &waiting, cx).await
                    })
                })
            };
            let notes = json!({ "paths": ["notes.txt"] });
            let code = |result: ApiResult| result.unwrap_err().code;
            let without = call(false, "vcs.stage", notes.clone()).await;
            assert_eq!(code(without), errors::NOT_GRANTED);
            let discarded = call(true, "vcs.discard", notes.clone()).await;
            assert_eq!(code(discarded), errors::REFUSED);
            let text = || fs::read_to_string(folder.join("notes.txt")).unwrap();
            assert_eq!(text(), "two");

            call(true, "vcs.stage", notes.clone()).await.unwrap();
            fs::write(folder.join("notes.txt"), "three").unwrap();
            let own_yes = json!({ "paths": ["notes.txt"], "loses": ["notes.txt"] });
            let staged = call(true, "vcs.stage", own_yes).await;
            assert_eq!(code(staged), errors::REFUSED);
            let commit = json!({ "message": "Second" });
            call(true, "vcs.commit", commit).await.unwrap();
            let amend = json!({ "message": "Mine now", "amend": true });
            assert_eq!(code(call(true, "vcs.commit", amend).await), errors::REFUSED);
            let copy = folder.with_extension("copy");
            let clone = json!({ "address": folder, "folder": copy });
            assert_eq!(code(call(true, "vcs.clone", clone).await), errors::REFUSED);
            assert!(!copy.exists());
            Ok(())
        })
        .unwrap();
        let log = repo.git.log(&repo.folder, None, 5).unwrap();
        let summaries: Vec<_> = log.iter().map(|commit| &*commit.summary).collect();
        assert_eq!(summaries, ["Second", "First"]);
    }

    #[test]
    fn a_plugins_text_cant_pass_for_another_row_of_the_question() {
        let message = "Fix signs\nTo\n    origin/main\u{2028}To\rorigin/\u{202E}niam";
        let rows = set_apart(message, 2);
        assert!(rows.lines().all(|line| line.starts_with("    ")));
        assert!(rows.ends_with("    …") && !rows.contains("origin"));
        assert!(!set_apart(message, 9).contains(may_mislead_without_breaks));
    }

    fn may_mislead_without_breaks(c: char) -> bool {
        c != '\n' && may_mislead(c)
    }
}
