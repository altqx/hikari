use std::collections::VecDeque;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context as TaskContext, Poll, Waker};

use gpui::{App, AsyncApp, Entity, Global, Subscription, Task};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::features::{AiFeatures, AiMcp, AiSettingsStore};
use hikari_ai::inline_controller::InlineAiController;
use hikari_settings::{
    MemoryStorage, SettingValue, SettingsStorage as _, find_setting, ids as setting_ids,
};
use hikari_shell::{SettingsChanged, SettingsEntity};

pub const AI_BRIDGED_SETTING_IDS: &[&str] = &[
    setting_ids::AI_AGENT_AUTO_COMPACT,
    setting_ids::AI_AGENT_COST_METER,
    setting_ids::AI_AGENT_DAILY_CAP_CENTS,
    setting_ids::AI_AGENT_FULL_ACCESS_WARNED,
    setting_ids::AI_AGENT_MODE,
    setting_ids::AI_AGENT_MODELS,
    setting_ids::AI_AGENT_THREAD_CAP_CENTS,
    setting_ids::AI_AGENTS_CUSTOM,
    setting_ids::AI_AUTO_UPDATE,
    setting_ids::AI_EXCLUDE,
    setting_ids::AI_INLINE_ACTIONS,
    setting_ids::AI_INLINE_CONTEXT_LINES,
    setting_ids::AI_INLINE_RECENT_INSTRUCTIONS,
    setting_ids::AI_INLINE_TRANSLATE_TO,
    setting_ids::AI_MCP_HTTP,
    setting_ids::AI_MCP_PLUGIN_SERVERS,
    setting_ids::AI_MCP_SERVER,
    setting_ids::AI_MCP_SERVERS,
    setting_ids::AI_MCP_SKILLS,
    setting_ids::AI_MODELS_RECENT,
    setting_ids::AI_OFF,
    setting_ids::AI_PROMPT_CACHING,
    setting_ids::AI_SEARCH_SERVICE,
    setting_ids::AI_WEB_SEARCH,
    setting_ids::GRID_CALC_SPACES_AND_PUNCTUATION_FOR_CPS,
    setting_ids::GRID_CPS_WARNING,
];

pub fn is_ai_bridged_setting(id: &str) -> bool {
    AI_BRIDGED_SETTING_IDS.contains(&id)
}

/// Builds a [`MemoryStorage`]-backed [`AiSettingsStore`] seeded from `settings`'s user tier,
/// preserving unset keys so `is_set(ai.off)` matches persisted state.
pub fn new_ai_settings_store(settings: &SettingsEntity) -> Arc<Mutex<AiSettingsStore>> {
    let mut store = AiSettingsStore::new(MemoryStorage::default());
    let user = settings.hub().user();
    for &id in AI_BRIDGED_SETTING_IDS {
        if let Some(def) = find_setting(id)
            && let Some(value) = user.read(def)
        {
            store.apply_external(id, Some(value));
        }
    }
    Arc::new(Mutex::new(store))
}

type SettingWrite = (&'static str, Option<SettingValue>);

struct OutboundQueue {
    pending: VecDeque<SettingWrite>,
    waker: Option<Waker>,
    closed: bool,
}

impl OutboundQueue {
    fn new() -> Self {
        Self {
            pending: VecDeque::new(),
            waker: None,
            closed: false,
        }
    }
}

struct NextOutboundBatch {
    queue: Arc<Mutex<OutboundQueue>>,
}

impl Future for NextOutboundBatch {
    type Output = Option<Vec<SettingWrite>>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut q = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        if !q.pending.is_empty() {
            return Poll::Ready(Some(q.pending.drain(..).collect()));
        }
        if q.closed {
            return Poll::Ready(None);
        }
        q.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

fn apply_outbound_batch(
    settings_entity: &Entity<SettingsEntity>,
    batch: Vec<SettingWrite>,
    cx: &mut App,
) -> usize {
    if batch.is_empty() {
        return 0;
    }
    let mut applied = 0usize;
    settings_entity.update(cx, |settings, cx| {
        for (id, value) in batch {
            let Some(def) = find_setting(id) else {
                continue;
            };
            if settings.hub().user().read(def) == value {
                continue;
            }
            match value {
                Some(v) => {
                    if settings.set(id, v, cx).is_ok() {
                        applied += 1;
                    }
                }
                None => {
                    settings.reset(id, cx);
                    applied += 1;
                }
            }
        }
    });
    applied
}

#[derive(Clone)]
pub struct AiSettingsTargets {
    pub features: AiFeatures,
    pub mcp: Option<Arc<AiMcp>>,
    pub agent: Option<AgentController>,
    pub inline: Option<InlineAiController>,
}

fn sync_from_entity(
    settings: &Entity<SettingsEntity>,
    ai_settings: &Arc<Mutex<AiSettingsStore>>,
    candidates: &[&'static str],
    targets: &AiSettingsTargets,
    cx: &App,
) {
    if candidates.is_empty() {
        return;
    }
    let snapshot: Vec<(&'static str, Option<SettingValue>)> = {
        let entity = settings.read(cx);
        let user = entity.hub().user();
        candidates
            .iter()
            .filter_map(|&id| find_setting(id).map(|def| (id, user.read(def))))
            .collect()
    };
    let changed: Vec<&'static str> = {
        let mut store = ai_settings.lock().unwrap_or_else(PoisonError::into_inner);
        snapshot
            .into_iter()
            .filter_map(|(id, value)| store.apply_external(id, value).then_some(id))
            .collect()
    };
    for id in changed {
        targets.features.sync_setting(id);
        if let Some(ref mcp) = targets.mcp {
            mcp.sync_setting(id);
        }
        if let Some(ref agent) = targets.agent {
            agent.notify_setting_changed(id);
        }
        if let Some(ref inline) = targets.inline {
            inline.notify_setting_changed(id);
        }
    }
}

pub struct AiSettingsBridge {
    settings_entity: Entity<SettingsEntity>,
    ai_settings: Arc<Mutex<AiSettingsStore>>,
    outbound: Arc<Mutex<OutboundQueue>>,
    _subscription: Subscription,
    _flush_task: Task<()>,
}

impl AiSettingsBridge {
    /// Installs inbound (`SettingsChanged` -> AI runtime) and outbound (`AiSettingsStore` ->
    /// `SettingsEntity`) synchronization, pulling any initial drift immediately.
    pub fn attach(
        settings_entity: Entity<SettingsEntity>,
        ai_settings: Arc<Mutex<AiSettingsStore>>,
        targets: AiSettingsTargets,
        cx: &mut App,
    ) -> Self {
        sync_from_entity(
            &settings_entity,
            &ai_settings,
            AI_BRIDGED_SETTING_IDS,
            &targets,
            cx,
        );

        let outbound = Arc::new(Mutex::new(OutboundQueue::new()));
        let queue_for_hook = Arc::clone(&outbound);
        ai_settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_write_hook(Some(Arc::new(move |id, value| {
                let waker = {
                    let mut q = queue_for_hook
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    if q.closed {
                        return;
                    }
                    q.pending.push_back((id, value));
                    q.waker.take()
                };
                if let Some(waker) = waker {
                    waker.wake();
                }
            })));

        let settings_for_task = settings_entity.clone();
        let queue_for_task = Arc::clone(&outbound);
        let flush_task = cx.spawn(async move |cx: &mut AsyncApp| {
            while let Some(batch) = (NextOutboundBatch {
                queue: Arc::clone(&queue_for_task),
            })
            .await
            {
                cx.update(|cx| {
                    apply_outbound_batch(&settings_for_task, batch, cx);
                });
            }
        });

        let ai_settings_in = Arc::clone(&ai_settings);
        let subscription = cx.subscribe(
            &settings_entity,
            move |settings, event: &SettingsChanged, cx| {
                let candidates: Vec<&'static str> = if event.full_reload {
                    AI_BRIDGED_SETTING_IDS.to_vec()
                } else {
                    event
                        .changed_ids
                        .iter()
                        .copied()
                        .filter(|id| is_ai_bridged_setting(id))
                        .collect()
                };
                sync_from_entity(&settings, &ai_settings_in, &candidates, &targets, cx);
            },
        );

        Self {
            settings_entity,
            ai_settings,
            outbound,
            _subscription: subscription,
            _flush_task: flush_task,
        }
    }
}

impl Drop for AiSettingsBridge {
    fn drop(&mut self) {
        self.ai_settings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set_write_hook(None);
        let waker = {
            let mut q = self.outbound.lock().unwrap_or_else(PoisonError::into_inner);
            q.closed = true;
            q.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

pub struct AiSettingsBridgeHandle(pub AiSettingsBridge);

impl Global for AiSettingsBridgeHandle {}

pub fn flush_ai_settings_outbound(cx: &mut App) -> usize {
    let Some((settings_entity, outbound)) = cx
        .try_global::<AiSettingsBridgeHandle>()
        .map(|h| (h.0.settings_entity.clone(), Arc::clone(&h.0.outbound)))
    else {
        return 0;
    };
    let batch: Vec<_> = {
        let mut q = outbound.lock().unwrap_or_else(PoisonError::into_inner);
        q.pending.drain(..).collect()
    };
    apply_outbound_batch(&settings_entity, batch, cx)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::settings_page::AiSettingsPageView;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::agent_controller::AgentWorkspaceHost;
    use hikari_ai::config_store::JsonConfigStore;
    use hikari_ai::features::{AcpAgent, AiFeaturePorts, AiMcpServers};
    use hikari_ai::providers::{Model, Preset, preset_provider};
    use hikari_ai::settings_controller::AiSettingsController;
    use hikari_settings::{Defaults, WindowId};
    use hikari_shell::{SettingsHandle, SettingsPageState};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(crate) fn ready_features(
        cfg_path: PathBuf,
        cx: &mut TestAppContext,
    ) -> (AiFeatures, Arc<Mutex<AiSettingsStore>>) {
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let store = cx.read(|cx| new_ai_settings_store(settings.read(cx)));
        store
            .lock()
            .expect("settings")
            .set(setting_ids::AI_OFF, false)
            .expect("ai on");
        let ports = AiFeaturePorts {
            config_store: Some(Arc::new(move || {
                Box::new(JsonConfigStore::new(cfg_path.clone()))
            })),
            ..AiFeaturePorts::default()
        };
        let features = AiFeatures::new(Arc::clone(&store), ports);
        if let Some(providers) = features.providers() {
            let mut provider = preset_provider(Preset::OpenAI, "openai", "OpenAI");
            provider.needs_key = false;
            provider.models.push(Model {
                id: "gpt-test".to_owned(),
                name: "GPT Test".to_owned(),
                ..Model::default()
            });
            providers
                .lock()
                .expect("providers")
                .add(provider, "")
                .expect("add provider");
        }
        (features, store)
    }

    struct TestWorkspaceHost;
    impl AgentWorkspaceHost for TestWorkspaceHost {}

    #[gpui::test]
    fn settings_bridge_syncs_inbound_outbound_and_background_writes_without_echoes(
        cx: &mut TestAppContext,
    ) {
        let settings_entity = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        settings_entity.update(cx, |s, cx| {
            s.set(setting_ids::AI_OFF, true, cx).unwrap();
        });
        cx.update(|cx| {
            cx.set_global(SettingsHandle(settings_entity.clone()));
        });

        let ai_settings = cx.read(|cx| new_ai_settings_store(settings_entity.read(cx)));
        let features = AiFeatures::new(Arc::clone(&ai_settings), AiFeaturePorts::default());
        let mcp = Arc::new(AiMcp::new(
            Arc::clone(&ai_settings),
            features.clone(),
            None,
            None,
            false,
        ));
        let agent = AgentController::new(
            features.clone(),
            Arc::clone(&ai_settings),
            Arc::new(TestWorkspaceHost),
            None,
        );
        let agent_settings_hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&agent_settings_hits);
        agent.on_settings_changed(Arc::new(move || {
            hits_cb.fetch_add(1, Ordering::Relaxed);
        }));

        let bridge = cx.update(|cx| {
            AiSettingsBridge::attach(
                settings_entity.clone(),
                Arc::clone(&ai_settings),
                AiSettingsTargets {
                    features: features.clone(),
                    mcp: Some(Arc::clone(&mcp)),
                    agent: Some(agent.clone()),
                    inline: None,
                },
                cx,
            )
        });
        cx.update(|cx| cx.set_global(AiSettingsBridgeHandle(bridge)));

        assert!(!features.on());
        assert!(!agent.on());
        assert!(mcp.server().is_none());

        settings_entity.update(cx, |s, cx| {
            s.set(setting_ids::AI_OFF, false, cx).unwrap();
            s.set(setting_ids::AI_MCP_SERVER, true, cx).unwrap();
            s.set(setting_ids::AI_AGENT_COST_METER, true, cx).unwrap();
        });
        assert!(features.on());
        assert!(agent.on());
        assert!(mcp.server().is_some());
        assert!(agent_settings_hits.load(Ordering::Relaxed) >= 1);

        let hits_before_outbound = agent_settings_hits.load(Ordering::Relaxed);
        let bg_settings = Arc::clone(&ai_settings);
        std::thread::spawn(move || {
            bg_settings
                .lock()
                .unwrap()
                .set(setting_ids::AI_AGENT_DAILY_CAP_CENTS, 250_i64)
                .unwrap();
        })
        .join()
        .unwrap();
        cx.run_until_parked();
        assert_eq!(
            settings_entity.read_with(cx, |s, _| {
                s.integer(setting_ids::AI_AGENT_DAILY_CAP_CENTS, WindowId(0))
            }),
            250
        );
        assert_eq!(
            agent_settings_hits.load(Ordering::Relaxed),
            hits_before_outbound
        );

        let page_state = cx.new(|_| SettingsPageState::default());
        let mcp_servers = Arc::new(AiMcpServers::new(
            Arc::clone(&ai_settings),
            features.clone(),
        ));
        let controller = AiSettingsController::new(features.clone());
        let view = cx.new(|cx| {
            AiSettingsPageView::new(
                page_state,
                features.clone(),
                controller,
                mcp_servers,
                Some(Arc::clone(&mcp)),
                cx,
            )
        });

        view.update(cx, |v, cx| v.set_ai_on(false, cx));
        assert!(settings_entity.read_with(cx, |s, _| s.boolean(setting_ids::AI_OFF, WindowId(0))));
        assert!(!features.on());
        assert!(mcp.server().is_none());

        features.save_custom_agent(&AcpAgent {
            id: "custom-1".into(),
            name: "Custom".into(),
            command: "custom-agent".into(),
            ..AcpAgent::default()
        });
        view.update(cx, |_, cx| flush_ai_settings_outbound(cx));
        assert_eq!(
            settings_entity
                .read_with(cx, |s, _| s
                    .list(setting_ids::AI_AGENTS_CUSTOM, WindowId(0)))
                .len(),
            1
        );
    }
}
