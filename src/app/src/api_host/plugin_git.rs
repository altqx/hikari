use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use gpui::{App, AsyncApp, Global};
use hikari_ai::{SettledCall, StillWaiting};
use hikari_ai_ui::agent_panel::{about_name, git_question};
use hikari_api::registry::{fail, fail_with};
use hikari_api::{ApiResult, Caller, errors};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity, ask_until_withdrawn,
    withdraw_question,
};
use hikari_vcs::GitWork;
use serde_json::{Value, json};

use super::{call_api, settle, with_i18n};

const ALLOW: &str = "allow";
const DENY: &str = "deny";
const LINES_SHOWN: usize = 8;
const CHARACTERS_SHOWN: usize = 120;
const FIRST_PAUSE: Duration = Duration::from_secs(5);
const LONGEST_PAUSE: Duration = Duration::from_secs(300);
const WRITTEN_BY_OTHERS: [&str; 5] = ["message", "title", "text", "stash", "thread"];

struct Pause {
    length: Duration,
    until: Instant,
}

#[derive(Default)]
struct PluginQuestions {
    open: HashSet<String>,
    pauses: HashMap<String, Pause>,
}

impl Global for PluginQuestions {}

impl PluginQuestions {
    fn open(&mut self, plugin: &str, now: Instant) -> Result<(), &'static str> {
        if self.pauses.get(plugin).is_some_and(|it| now < it.until) {
            return Err("The user just said no to this plugin. Ask again later.");
        }
        if !self.open.insert(plugin.to_owned()) {
            return Err("The user has a question of this plugin open.");
        }
        Ok(())
    }

    fn close(&mut self, plugin: &str, users_answer: Option<bool>, now: Instant) {
        self.open.remove(plugin);
        let Some(is_allowed) = users_answer else {
            return;
        };
        let last = self.pauses.remove(plugin);
        if is_allowed {
            return;
        }
        let is_soon = |it: &Pause| now < it.until + it.length;
        let length = last
            .filter(is_soon)
            .map_or(FIRST_PAUSE, |it| LONGEST_PAUSE.min(it.length * 2));
        let until = now + length;
        self.pauses
            .insert(plugin.to_owned(), Pause { length, until });
    }
}

fn question_id(plugin: &str) -> String {
    format!("git:{plugin}")
}

pub(super) fn withdraw_plugin_question(plugin: &str, cx: &mut App) {
    withdraw_question(&question_id(plugin), cx);
}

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
    if waiting() && (work.sends_or_loses() || settled.must_ask) {
        ask_user(caller, operation, &settled, waiting, cx).await?;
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
    waiting: &StillWaiting,
    cx: &mut AsyncApp,
) -> ApiResult {
    let (answer, answered) = oneshot::channel();
    let opened = cx.update(|cx| {
        let questions = cx.default_global::<PluginQuestions>();
        questions.open(&caller.id, Instant::now())
    });
    if let Err(why) = opened {
        return fail(errors::BUSY, why);
    }
    let id = question_id(&caller.id);
    cx.update(|cx| {
        let spec = with_i18n(cx, |i18n| question(caller, operation, settled, i18n));
        cx.defer(move |cx: &mut App| {
            ask_until_withdrawn(id, spec, cx, move |outcome, _| {
                let _ = answer.send(outcome.choice_id == ALLOW);
            });
        });
    });
    let answer = answered.await.ok().filter(|_| waiting());
    cx.update(|cx| {
        let questions = cx.default_global::<PluginQuestions>();
        questions.close(&caller.id, answer, Instant::now());
    });
    if answer == Some(true) {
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
    let rows = |most: Most| -> Vec<(String, Vec<String>)> {
        let written = |it: &&(String, String)| WRITTEN_BY_OTHERS.contains(&it.0.as_str());
        let (written, settled): (Vec<_>, Vec<_>) = settled.about.iter().partition(written);
        let rows = settled
            .into_iter()
            .chain(written)
            .filter_map(|(what, text)| {
                let name = i18n.get(about_name(what)?);
                Some((name.into_owned(), plain_lines(text, most)))
            });
        rows.collect()
    };
    let (shown, all) = (rows(SHOWN), rows(ALL));
    let details = (all != shown).then(|| {
        let rows = all.iter().map(|(name, lines)| {
            let lines = lines.iter().map(|line| format!("\n    {line}"));
            format!("{name}{}", lines.collect::<String>())
        });
        rows.collect::<Vec<_>>().join("\n")
    });
    let shown = shown
        .into_iter()
        .map(|(name, lines)| (name, lines.join("\n")));
    let action = i18n
        .get(git_question(operation).unwrap_or("agent-allow-this-action"))
        .into_owned();
    MessageBoxSpec {
        title: action.clone(),
        text: action,
        detail: Some(i18n.format("plugins-git-question", &args)),
        details,
        rows: shown.collect(),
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

#[derive(Clone, Copy)]
struct Most {
    lines: usize,
    characters: usize,
}

const SHOWN: Most = Most {
    lines: LINES_SHOWN,
    characters: CHARACTERS_SHOWN,
};
const ALL: Most = Most {
    lines: usize::MAX,
    characters: usize::MAX,
};

fn plain_lines(text: &str, most: Most) -> Vec<String> {
    let shown = text.lines().take(most.lines).map(|line| {
        let line = line.replace(may_mislead, " ");
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        match line.char_indices().nth(most.characters) {
            Some((end, _)) => format!("{}…", &line[..end]),
            None => line,
        }
    });
    let mut lines: Vec<String> = shown.collect();
    if text.lines().nth(most.lines).is_some() {
        lines.push("…".to_owned());
    }
    lines
}

fn may_mislead(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        || matches!(
            c,
            '\u{115F}' | '\u{1160}' | '\u{2800}' | '\u{3164}' | '\u{FFA0}'
        )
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

    async fn open(session: &HeadlessSession, folder: PathBuf) -> PathBuf {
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
            let root = session.update(|cx| {
                let repo = source_control.read(cx).current(SHELL);
                let repo = repo.filter(|repo| repo.snapshot.is_some())?;
                Some(repo.root.clone())
            });
            if let Some(root) = root {
                return root;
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
            let root = open(&session, folder.clone()).await;
            let _host = session.update(|cx| install_api_host(None, cx));
            let call = |may_write: bool, operation: &'static str, params: Value| {
                let mut params = params;
                if operation != "vcs.clone" {
                    params["repository"] = json!(root);
                }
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
        let two_lines = Most { lines: 2, ..SHOWN };
        assert_eq!(plain_lines(message, two_lines), ["Fix signs", "To", "…"]);
        assert!(!plain_lines(message, ALL).concat().contains(may_mislead));
        let padded = format!("Fix signs{}To", " \u{2800}".repeat(400));
        assert_eq!(plain_lines(&padded, SHOWN), ["Fix signs To"]);

        let about = |what: &str, text: &str| (what.to_owned(), text.to_owned());
        let settled = SettledCall {
            params: json!({}),
            must_ask: false,
            about: vec![
                about("title", &"a".repeat(500)),
                about("to", "github.com/a/b"),
            ],
        };
        let spec = question(&Caller::default(), "vcs.push", &settled, &I18n::bundled());
        assert_eq!(spec.text, I18n::bundled().get("agent-git-push"));
        let texts: Vec<_> = spec.rows.iter().map(|(_, text)| text.as_str()).collect();
        assert_eq!(texts, ["github.com/a/b", &format!("{}…", "a".repeat(120))]);
        assert!(spec.details.unwrap().contains(&"a".repeat(500)));
    }

    #[test]
    fn a_plugin_cant_keep_a_question_open_after_a_no() {
        let mut questions = PluginQuestions::default();
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        questions.open("a", start).unwrap();
        assert!(questions.open("a", start).is_err());
        questions.close("a", Some(false), start);
        assert!(questions.open("a", after(4)).is_err());
        questions.open("b", after(4)).unwrap();
        questions.open("a", after(6)).unwrap();
        questions.close("a", Some(false), after(6));
        assert!(questions.open("a", after(15)).is_err());
        questions.open("a", after(17)).unwrap();
        questions.close("a", Some(true), after(17));
        questions.open("a", after(17)).unwrap();
    }
}
