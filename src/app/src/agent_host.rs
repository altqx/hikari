use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, AsyncApp, Entity, Global, Subscription};
use hikari_ai::AiApiHost;
use hikari_ai::agent_controller::{AgentController, AgentWorkspaceHost};
use hikari_ai::review_controller::ReviewController;
use hikari_automation_ui::{AutomationRuntimeConfig, AutomationRuntimeHandle, edit_script};
use hikari_shell::{
    ActiveDocumentChanged, I18nHandle, ProjectChanged, ProjectsHandle, WorkspaceChanged,
    WorkspaceEntity, WorkspaceHandle, active_project,
};
use serde_json::Value;

use crate::agent_scripts::{script_needs, scripts_folder};
use crate::automation_include_dir;
use crate::project_key_providers::folder_id;

#[derive(Default)]
struct WorkspaceSnapshot {
    editing_target: Option<u64>,
    tabs: Vec<(u64, String, Option<PathBuf>)>,
    project: Option<String>,
}

pub(crate) enum HostRequest {
    OpenUrl(String),
    EditScript(PathBuf),
    ForceStopScript,
}

pub(crate) struct AppAgentWorkspaceHost {
    snapshot: RwLock<WorkspaceSnapshot>,
    requests: UnboundedSender<HostRequest>,
    user_folder: Option<PathBuf>,
    api: Arc<dyn AiApiHost>,
    review: Arc<ReviewController>,
}

impl AppAgentWorkspaceHost {
    pub(crate) fn new(
        api: Arc<dyn AiApiHost>,
        review: Arc<ReviewController>,
        user_folder: Option<&Path>,
    ) -> (Arc<Self>, UnboundedReceiver<HostRequest>) {
        let (requests, rx) = unbounded();
        let host = Arc::new(Self {
            snapshot: RwLock::new(WorkspaceSnapshot::default()),
            requests,
            user_folder: user_folder.map(Path::to_path_buf),
            api,
            review,
        });
        (host, rx)
    }

    fn request(&self, request: HostRequest) -> bool {
        self.requests.unbounded_send(request).is_ok()
    }

    fn refresh(&self, workspace: &Entity<WorkspaceEntity>, controller: &AgentController, cx: &App) {
        let untitled = cx
            .try_global::<I18nHandle>()
            .map(|i18n| i18n.0.read(cx).get("documents-untitled").into_owned())
            .unwrap_or_else(|| "Untitled".to_owned());
        let ws = workspace.read(cx);
        let tabs = ws
            .open_documents()
            .iter()
            .map(|id| {
                let path = ws.destination(*id).map(PathBuf::from);
                let title = path
                    .as_deref()
                    .and_then(|p| p.file_name())
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| untitled.clone());
                (id.0, title, path)
            })
            .collect();
        let project = active_project(cx).map(|project| folder_id(&project.root.to_string_lossy()));
        let project_changed = self.project_folder() != project;
        if let Ok(mut snapshot) = self.snapshot.write() {
            *snapshot = WorkspaceSnapshot {
                editing_target: ws.active_document().map(|id| id.0),
                tabs,
                project,
            };
        }
        if project_changed {
            controller.project_changed();
        }
    }

    fn with_tab<R>(
        &self,
        doc_id: u64,
        f: impl FnOnce(&(u64, String, Option<PathBuf>)) -> R,
    ) -> Option<R> {
        let snapshot = self.snapshot.read().ok()?;
        snapshot.tabs.iter().find(|tab| tab.0 == doc_id).map(f)
    }
}

impl AgentWorkspaceHost for AppAgentWorkspaceHost {
    fn api(&self) -> Option<Arc<dyn AiApiHost>> {
        Some(Arc::clone(&self.api))
    }

    fn begin_turn(&self, caller: &str, label: &str, parent_turn: u64) -> u64 {
        self.review
            .with_review_mut(|review| review.begin_turn(caller, label, parent_turn))
    }

    fn editing_target(&self) -> Option<u64> {
        self.snapshot.read().ok()?.editing_target
    }

    fn all_tabs(&self) -> Vec<u64> {
        self.snapshot
            .read()
            .map(|s| s.tabs.iter().map(|tab| tab.0).collect())
            .unwrap_or_default()
    }

    fn document_title(&self, doc_id: u64) -> Option<String> {
        self.with_tab(doc_id, |tab| tab.1.clone())
    }

    fn document_path(&self, doc_id: u64) -> Option<PathBuf> {
        self.with_tab(doc_id, |tab| tab.2.clone()).flatten()
    }

    fn open_url(&self, url: &str) -> bool {
        let allowed = url.starts_with("https://") || url.starts_with("http://");
        allowed && self.request(HostRequest::OpenUrl(url.to_owned()))
    }

    fn edit_script(&self, path: &Path) -> bool {
        self.request(HostRequest::EditScript(path.to_path_buf()))
    }

    fn force_stop_script(&self) -> bool {
        self.request(HostRequest::ForceStopScript)
    }

    fn scripts_folder(&self) -> Option<PathBuf> {
        self.user_folder.as_deref().map(scripts_folder)
    }

    fn script_needs(&self, script: &str) -> Value {
        let Some(user_folder) = &self.user_folder else {
            return Value::Array(Vec::new());
        };
        let config = AutomationRuntimeConfig::from_include_dir(
            PathBuf::new(),
            &automation_include_dir(),
            Some(user_folder.clone()),
        );
        let includes: Vec<_> = config.include_dirs().lines().map(PathBuf::from).collect();
        script_needs(script, user_folder, &includes)
    }

    fn project_folder(&self) -> Option<String> {
        self.snapshot.read().ok()?.project.clone()
    }

    fn now_ms(&self) -> Option<i64> {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|d| i64::try_from(d.as_millis()).ok())
    }
}

fn force_stop_script(cx: &mut App) {
    let runtime = cx.try_global::<AutomationRuntimeHandle>();
    if let Some(runtime) = runtime.map(|runtime| runtime.0.clone()) {
        runtime.update(cx, |runtime, _| runtime.force_stop_run());
    }
}

struct AgentHostSync {
    _subs: Vec<Subscription>,
}

impl Global for AgentHostSync {}

pub(crate) fn bind_agent_host(
    host: Arc<AppAgentWorkspaceHost>,
    controller: AgentController,
    mut requests: UnboundedReceiver<HostRequest>,
    cx: &mut App,
) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) else {
        return;
    };
    let refresh = move |workspace: &Entity<WorkspaceEntity>, cx: &App| {
        host.refresh(workspace, &controller, cx);
    };
    refresh(&workspace, cx);
    let mut subs = vec![
        cx.subscribe(&workspace, {
            let refresh = refresh.clone();
            move |ws, _: &WorkspaceChanged, cx| refresh(&ws, cx)
        }),
        cx.subscribe(&workspace, {
            let refresh = refresh.clone();
            move |ws, _: &ActiveDocumentChanged, cx| refresh(&ws, cx)
        }),
    ];
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|p| p.0.clone()) {
        subs.push(cx.subscribe(&projects, move |_, _: &ProjectChanged, cx| {
            refresh(&workspace, cx);
        }));
    }
    cx.set_global(AgentHostSync { _subs: subs });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(request) = requests.next().await {
            cx.update(|cx| match request {
                HostRequest::OpenUrl(url) => cx.open_url(&url),
                HostRequest::EditScript(path) => edit_script(&path.to_string_lossy(), cx),
                HostRequest::ForceStopScript => force_stop_script(cx),
            });
        }
    })
    .detach();
}
