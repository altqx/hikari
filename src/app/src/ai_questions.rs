use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui::{App, Global, Task};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::features::AiFeatures;
use hikari_ai::providers::{AiError, ErrorKind, Role, StreamEvent, Usage, cost_of, price_of};
use hikari_api::{AI_EXCLUDE_DEFAULTS, Kept, KeptFiles, ProjectList};
use hikari_settings::ids;
use hikari_shell::{I18nHandle, SettingsHandle, active_settings_window, window_project};
use hikari_vcs_panel::source_control::{AiQuestion, KeptFromAi};
use serde_json::json;

use crate::api_host::project_list;

const LONGEST_ANSWER_TOKENS: u32 = 16_000;

/// Single questions to the user's chat model, outside the threads.
#[derive(Clone)]
struct AiQuestions {
    features: AiFeatures,
    agent: AgentController,
}

impl Global for AiQuestions {}

pub(crate) fn install(features: AiFeatures, agent: AgentController, cx: &mut App) {
    cx.set_global(AiQuestions { features, agent });
}

pub(crate) fn can_ask(cx: &App) -> bool {
    let Some(ai) = cx.try_global::<AiQuestions>().filter(|ai| ai.features.on()) else {
        return false;
    };
    ai.features.providers().is_some_and(|providers| {
        let providers = providers.lock().unwrap_or_else(|e| e.into_inner());
        providers.enabled() && providers.config().model_for(Role::Chat).is_some()
    })
}

pub(crate) fn kept_from_ai(repository: &Path, asking: Option<&Path>, cx: &App) -> KeptFromAi {
    let window = active_settings_window(cx);
    let mut everywhere: Vec<String> = AI_EXCLUDE_DEFAULTS
        .iter()
        .map(|glob| (*glob).to_owned())
        .collect();
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        everywhere.extend(settings.0.read(cx).list(ids::AI_EXCLUDE, window));
    }
    let project = window_project(window, cx).map(|project| project.root);
    let asking = asking.map(Path::to_path_buf);
    let projects = asking.into_iter().chain(project).collect();
    kept_by_lists_of_each_project(repository.to_path_buf(), projects, everywhere)
}

fn kept_by_lists_of_each_project(
    repository: PathBuf,
    projects: Vec<PathBuf>,
    mut everywhere: Vec<String>,
) -> KeptFromAi {
    for project in &projects {
        if let ProjectList::Globs(globs) = project_list(project) {
            everywhere.extend(globs);
        }
    }
    let mut folders = projects;
    folders.push(repository.clone());
    let kept = KeptFiles::new(everywhere, folders, project_list);
    KeptFromAi::new(
        move |path| match kept.look_at(&repository.join(path), path.ends_with('/')) {
            Kept::No => Ok(false),
            Kept::Listed => Ok(true),
            Kept::Unreadable(file) => Err(file),
        },
    )
}

/// Takes a question back when nobody waits for its answer any more.
struct Asked(Option<Box<dyn FnOnce()>>);

impl Drop for Asked {
    fn drop(&mut self) {
        if let Some(take_back) = self.0.take() {
            take_back();
        }
    }
}

pub(crate) fn ask(question: AiQuestion, cx: &mut App) -> Task<Result<String, String>> {
    let ai = cx.try_global::<AiQuestions>().cloned();
    let Some((ai, requests)) = ai.and_then(|ai| Some((ai.clone(), ai.features.requests()?))) else {
        return Task::ready(Err(reason(&AiError::new(ErrorKind::NoProvider), cx)));
    };
    let cap = ai.agent.daily_cap();
    if cap > 0.0 && ai.agent.spent_today() >= cap {
        return Task::ready(Err(text("inline-ai-today-s-cost-cap-is", cx)));
    }
    let request = json!({
        "system": question.rules,
        "messages": [{
            "author": "user",
            "parts": [{ "type": "text", "text": question.data }],
        }],
        "maxOutputTokens": LONGEST_ANSWER_TOKENS,
    });
    let project = window_project(active_settings_window(cx), cx)
        .map(|project| project.root.to_string_lossy().into_owned())
        .unwrap_or_default();
    let (answer, answered) = oneshot::channel();
    let answer = Mutex::new(Some(answer));
    let stream = requests.complete(
        Role::Chat,
        request,
        Arc::new(move |event| {
            let ended = match event {
                StreamEvent::Finished(finished) => Ok(finished),
                StreamEvent::Failed(error) => Err(error),
                _ => return,
            };
            let answer = answer.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(answer) = answer {
                let _ = answer.send(ended);
            }
        }),
        &project,
    );
    let asked = Asked(Some(Box::new(move || requests.cancel(stream))));
    cx.spawn(async move |cx| {
        let mut asked = asked;
        let ended = answered.await;
        let ended = ended.unwrap_or_else(|_| Err(AiError::new(ErrorKind::Cancelled)));
        asked.0 = None;
        cx.update(|cx| match ended {
            Ok(finished) => {
                ai.agent.spend(ai.price(&finished.usage));
                Ok(finished.text)
            }
            Err(error) => Err(reason(&error, cx)),
        })
    })
}

impl AiQuestions {
    fn price(&self, usage: &Usage) -> f64 {
        let Some(providers) = self.features.providers() else {
            return 0.0;
        };
        let providers = providers.lock().unwrap_or_else(|e| e.into_inner());
        let config = providers.config();
        config
            .model_for(Role::Chat)
            .and_then(|model| cost_of(usage, price_of(Some(config), model).as_ref()))
            .unwrap_or(0.0)
    }
}

fn reason(error: &AiError, cx: &App) -> String {
    match error.kind {
        ErrorKind::NoProvider | ErrorKind::NoModel => text("agent-choose-a-chat-model-in", cx),
        _ if error.detail.is_empty() => text("source-control-ai-no-answer", cx),
        _ => error.detail.clone(),
    }
}

fn text(id: &str, cx: &App) -> String {
    let i18n = cx.global::<I18nHandle>().0.read(cx);
    i18n.get(id).into_owned()
}

#[cfg(test)]
mod tests {
    use std::{env, fs, process};

    use hikari_vcs::{GitEngine, GitWork, TrustMode, WorkAround};
    use hikari_workspace::project_file::ProjectFile;

    use super::*;

    #[test]
    fn git_reads_leave_out_what_any_project_in_the_repository_keeps_from_ai() {
        let root = env::temp_dir().join(format!("hikari-kept-{}", process::id()));
        for folder in ["ep01/drafts", "ep02/.hikari", "ep02/drafts"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let list = "version = 1\n\n[ai]\nexclude = [\"drafts/\"]\n";
        fs::write(root.join("ep02/.hikari/project.toml"), list).unwrap();
        for file in ["ep01/drafts/a.txt", "ep02/drafts/b.txt", "ep02/c.txt"] {
            fs::write(root.join(file), "text").unwrap();
        }
        let mut git = GitEngine::new();
        git.set_home_override(Some(root.join("nobody")));
        git.set_trust(TrustMode::Trusted);
        git.init(&root, "main").unwrap();

        let look = |work: GitWork| {
            let kept =
                kept_by_lists_of_each_project(root.clone(), vec![root.join("ep01")], Vec::new());
            let around = WorkAround {
                line: None,
                is_kept_back: &|path| kept.keeps(path),
                trash: &|_| Ok(()),
            };
            (work.run(&git, &root, around).unwrap(), kept)
        };
        let (status, kept) = look(GitWork::Status {});
        let changes = status["changes"].as_array().unwrap().iter();
        let mut names: Vec<_> = changes.filter_map(|file| file["path"].as_str()).collect();
        names.sort_unstable();
        let told = [
            "ep01/drafts/a.txt",
            "ep02/.hikari/project.toml",
            "ep02/c.txt",
        ];
        assert_eq!((names, &status["leftOut"]), (told.to_vec(), &json!(1)));
        assert!(kept.keeps("ep02/drafts/") && !kept.keeps("ep01/drafts/"));

        let settings = root.join("ep02/.hikari/project.toml");
        let conflict = format!("<<<<<<< ours\n{list}=======\n>>>>>>> theirs\n");
        fs::write(&settings, conflict).unwrap();
        let diff = GitWork::read("vcs.diff", &json!({})).unwrap();
        let tells_nothing_of_ep02 = |settings: &Path| {
            let (told, kept) = look(diff.clone());
            let text = told["text"].as_str().unwrap();
            assert!(text.contains("ep01/drafts/a.txt") && !text.contains("ep02"));
            assert_eq!(told["leftOut"], 3);
            assert_eq!(kept.unreadable(), [settings]);
        };
        tells_nothing_of_ep02(&settings);
        ProjectFile::open(root.join("ep02"));
        tells_nothing_of_ep02(&settings);
        let set_aside = settings.with_extension("toml.broken");
        fs::rename(&settings, &set_aside).unwrap();
        tells_nothing_of_ep02(&set_aside);
        let _ = fs::remove_dir_all(&root);
    }
}
