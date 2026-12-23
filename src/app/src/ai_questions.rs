use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use futures::channel::oneshot;
use gpui::{App, Global, Task};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::features::AiFeatures;
use hikari_ai::providers::{AiError, ErrorKind, Role, StreamEvent, Usage, cost_of, price_of};
use hikari_api::{AI_EXCLUDE_DEFAULTS, excluded_path};
use hikari_settings::ids;
use hikari_shell::{I18nHandle, SettingsHandle, active_settings_window, window_project};
use hikari_vcs_panel::source_control::{AiQuestion, KeptFromAi};
use serde_json::json;

use crate::api_host::project_ai_exclude;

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

/// Goes by the defaults, the user's list and the lists of the repository, of `asking`, which is an
/// AI thread's project, and of the open project.
pub(crate) fn kept_from_ai(repository: &Path, asking: Option<&Path>, cx: &App) -> KeptFromAi {
    let window = active_settings_window(cx);
    let mut globs: Vec<String> = AI_EXCLUDE_DEFAULTS
        .iter()
        .map(|glob| (*glob).to_owned())
        .collect();
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        globs.extend(settings.0.read(cx).list(ids::AI_EXCLUDE, window));
    }
    let project = window_project(window, cx).map(|project| project.root);
    let mut folders = vec![repository.to_path_buf()];
    for folder in asking.map(Path::to_path_buf).into_iter().chain(project) {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    for folder in &folders {
        globs.extend(project_ai_exclude(folder));
    }
    let repository = repository.to_path_buf();
    Arc::new(move |path| {
        let file = repository.join(path);
        folders.iter().any(|folder| {
            file.strip_prefix(folder).is_ok_and(|inside| {
                let inside = inside.to_string_lossy().replace('\\', "/");
                excluded_path(&inside, false, &globs)
            })
        })
    })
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
