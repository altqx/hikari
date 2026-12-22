use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{App, AsyncApp, Entity, Global, Subscription};
use hikari_ai::AiApiHost;
use hikari_ai::agent_controller::{AgentController, AgentWorkspaceHost};
use hikari_ai::review_controller::ReviewController;
use hikari_shell::{
    ActiveDocumentChanged, I18nHandle, ProjectChanged, ProjectsHandle, WorkspaceChanged,
    WorkspaceEntity, WorkspaceHandle, active_project,
};

use crate::project_key_providers::folder_id;

#[derive(Default)]
struct WorkspaceSnapshot {
    editing_target: Option<u64>,
    tabs: Vec<(u64, String, Option<PathBuf>)>,
    project: Option<String>,
}

pub(crate) enum Opening {
    Link(String),
    File(PathBuf),
}

pub(crate) struct AppAgentWorkspaceHost {
    snapshot: RwLock<WorkspaceSnapshot>,
    openings: UnboundedSender<Opening>,
    api: Arc<dyn AiApiHost>,
    review: Arc<ReviewController>,
}

impl AppAgentWorkspaceHost {
    pub(crate) fn new(
        api: Arc<dyn AiApiHost>,
        review: Arc<ReviewController>,
    ) -> (Arc<Self>, UnboundedReceiver<Opening>) {
        let (openings, rx) = unbounded();
        let host = Arc::new(Self {
            snapshot: RwLock::new(WorkspaceSnapshot::default()),
            openings,
            api,
            review,
        });
        (host, rx)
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
        allowed
            && self
                .openings
                .unbounded_send(Opening::Link(url.to_owned()))
                .is_ok()
    }

    fn open_file(&self, path: &Path) -> bool {
        self.openings
            .unbounded_send(Opening::File(path.to_owned()))
            .is_ok()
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

struct AgentHostSync {
    _subs: Vec<Subscription>,
}

impl Global for AgentHostSync {}

pub(crate) fn bind_agent_host(
    host: Arc<AppAgentWorkspaceHost>,
    controller: AgentController,
    mut openings: UnboundedReceiver<Opening>,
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
        while let Some(opening) = openings.next().await {
            cx.update(|cx| match opening {
                Opening::Link(url) => cx.open_url(&url),
                Opening::File(path) => cx.open_with_system(&path),
            });
        }
    })
    .detach();
}
