use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::unbounded;
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{Context, Focusable as _, Task, Window};
use hikari_ai::agent_controller::AgentController;

use super::AgentPanelView;

const DOWNLOAD_PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControllerEvent {
    StreamChunk,
    FollowChanged,
    SwarmChanged,
    ThreadsChanged,
    CurrentChanged,
    ModelsChanged,
    RunStateChanged,
    SettingsChanged,
    WorkflowsChanged,
    ComponentsChanged,
    Asked,
}

#[derive(Default)]
struct DirtyTopics {
    stream_chunk: bool,
    follow_changed: bool,
    swarm_changed: bool,
    threads_changed: bool,
    current_changed: bool,
    models_changed: bool,
    run_state_changed: bool,
    settings_changed: bool,
    workflows_changed: bool,
    components_changed: bool,
    asked: bool,
}

impl DirtyTopics {
    fn mark(&mut self, event: ControllerEvent) {
        match event {
            ControllerEvent::StreamChunk => self.stream_chunk = true,
            ControllerEvent::FollowChanged => self.follow_changed = true,
            ControllerEvent::SwarmChanged => self.swarm_changed = true,
            ControllerEvent::ThreadsChanged => self.threads_changed = true,
            ControllerEvent::CurrentChanged => self.current_changed = true,
            ControllerEvent::ModelsChanged => self.models_changed = true,
            ControllerEvent::RunStateChanged => self.run_state_changed = true,
            ControllerEvent::SettingsChanged => self.settings_changed = true,
            ControllerEvent::WorkflowsChanged => self.workflows_changed = true,
            ControllerEvent::ComponentsChanged => self.components_changed = true,
            ControllerEvent::Asked => self.asked = true,
        }
    }

    fn is_stream_chunk_only(&self) -> bool {
        self.stream_chunk
            && !self.follow_changed
            && !self.swarm_changed
            && !self.threads_changed
            && !self.current_changed
            && !self.models_changed
            && !self.run_state_changed
            && !self.settings_changed
            && !self.workflows_changed
            && !self.components_changed
            && !self.asked
    }

    fn is_follow_changed_only(&self) -> bool {
        self.follow_changed
            && !self.swarm_changed
            && !self.stream_chunk
            && !self.threads_changed
            && !self.current_changed
            && !self.models_changed
            && !self.run_state_changed
            && !self.settings_changed
            && !self.workflows_changed
            && !self.components_changed
            && !self.asked
    }

    fn is_swarm_changed_only(&self) -> bool {
        self.swarm_changed
            && !self.follow_changed
            && !self.stream_chunk
            && !self.threads_changed
            && !self.current_changed
            && !self.models_changed
            && !self.run_state_changed
            && !self.settings_changed
            && !self.workflows_changed
            && !self.components_changed
            && !self.asked
    }
}

type ControllerHook = fn(&AgentController, Arc<dyn Fn() + Send + Sync>);

/// Routes controller updates by topic so 16 ms streaming chunks invalidate only [`StreamingTailView`].
pub(super) fn follow(
    controller: &AgentController,
    window: &Window,
    cx: &mut Context<AgentPanelView>,
) -> Task<()> {
    let (events, mut received) = unbounded();
    let hooks: [(ControllerHook, ControllerEvent); 11] = [
        (
            AgentController::on_stream_chunk,
            ControllerEvent::StreamChunk,
        ),
        (
            AgentController::on_follow_changed,
            ControllerEvent::FollowChanged,
        ),
        (
            AgentController::on_swarm_changed,
            ControllerEvent::SwarmChanged,
        ),
        (
            AgentController::on_threads_changed,
            ControllerEvent::ThreadsChanged,
        ),
        (
            AgentController::on_current_changed,
            ControllerEvent::CurrentChanged,
        ),
        (
            AgentController::on_thread_changed,
            ControllerEvent::RunStateChanged,
        ),
        (
            AgentController::on_switched,
            ControllerEvent::RunStateChanged,
        ),
        (
            AgentController::on_models_changed,
            ControllerEvent::ModelsChanged,
        ),
        (
            AgentController::on_agent_models_changed,
            ControllerEvent::ModelsChanged,
        ),
        (
            AgentController::on_settings_changed,
            ControllerEvent::SettingsChanged,
        ),
        (
            AgentController::on_workflows_changed,
            ControllerEvent::WorkflowsChanged,
        ),
    ];
    for (connect, topic) in hooks {
        let events = events.clone();
        connect(
            controller,
            Arc::new(move || {
                let _ = events.unbounded_send(topic);
            }),
        );
    }
    let features = controller.features().clone();
    let components = events.clone();
    features.on_components_changed(Arc::new(move || {
        let _ = components.unbounded_send(ControllerEvent::ComponentsChanged);
    }));
    controller.on_asked(Arc::new(move |_: &str| {
        let _ = events.unbounded_send(ControllerEvent::Asked);
    }));
    cx.spawn_in(window, async move |panel, cx| {
        loop {
            let first = if features.installing() {
                let progress = pin!(cx.background_executor().timer(DOWNLOAD_PROGRESS_INTERVAL));
                match select(received.next(), progress).await {
                    Either::Left((event, _)) => event,
                    Either::Right(_) => Some(ControllerEvent::ComponentsChanged),
                }
            } else {
                received.next().await
            };
            let Some(first) = first else {
                return;
            };
            let mut dirty = DirtyTopics::default();
            dirty.mark(first);
            while let Some(Some(event)) = received.next().now_or_never() {
                dirty.mark(event);
            }
            let shown = panel.update_in(cx, |panel, window, cx| {
                panel.apply_dirty_topics(dirty, window, cx);
            });
            if shown.is_err() {
                return;
            }
        }
    })
}

impl AgentPanelView {
    fn apply_dirty_topics(
        &mut self,
        dirty: DirtyTopics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if dirty.is_stream_chunk_only() {
            let visibility_changed = self
                .streaming_tail
                .update(cx, |tail, cx| tail.sync(&self.controller, cx));
            let tail_index = self.streaming_tail.read(cx).item_index();
            self.timeline
                .update(cx, |tv, cx| tv.sync_tail_index(tail_index, false, cx));
            if visibility_changed {
                cx.notify();
            }
            return;
        }
        if dirty.is_swarm_changed_only() {
            self.sync_swarm_views(cx);
            return;
        }

        if dirty.is_follow_changed_only() {
            self.header.update(cx, |_, cx| cx.notify());
            return;
        }

        if dirty.components_changed {
            self.timeline.update(cx, |tv, _| tv.follow_download());
        }
        if dirty.asked {
            let wants = !self.composer_focused(window, cx)
                && self.focus_handle.contains_focused(window, cx);
            self.action_dock
                .update(cx, |dock, _| dock.mark_proposal_wants_focus(wants));
        }
        if dirty.models_changed {
            self.refresh_model_picker(cx);
        }
        if dirty.threads_changed || dirty.current_changed || dirty.asked || dirty.settings_changed {
            self.thread_rail
                .update(cx, |rail, cx| rail.sync_from_controller(cx));
        }
        if dirty.stream_chunk || dirty.run_state_changed || dirty.current_changed {
            self.streaming_tail
                .update(cx, |tail, cx| tail.sync(&self.controller, cx));
        }
        let tail_index = self.streaming_tail.read(cx).item_index();
        let timeline_dirty = dirty.run_state_changed
            || dirty.current_changed
            || dirty.models_changed
            || dirty.settings_changed
            || dirty.workflows_changed
            || dirty.components_changed
            || dirty.asked;
        self.timeline.update(cx, |tv, cx| {
            tv.sync_tail_index(tail_index, timeline_dirty, cx)
        });

        if dirty.follow_changed
            || dirty.run_state_changed
            || dirty.current_changed
            || dirty.threads_changed
            || dirty.models_changed
            || dirty.settings_changed
            || dirty.asked
        {
            self.header.update(cx, |_, cx| cx.notify());
        }
        if dirty.current_changed {
            self.rewind_bar = None;
            self.double_escape.reset();
            self.timeline
                .update(cx, |tv, cx| tv.clear_visual_cache(Some(window), cx));
            self.composer_view
                .update(cx, |composer, cx| composer.clear_draft_state(cx));
        }
        if dirty.run_state_changed
            || dirty.current_changed
            || dirty.models_changed
            || dirty.settings_changed
        {
            self.composer_view
                .update(cx, |composer, cx| composer.notify_changed(cx));
        }
        if dirty.run_state_changed
            || dirty.current_changed
            || dirty.threads_changed
            || dirty.models_changed
            || dirty.settings_changed
        {
            self.inspector.update(cx, |_, cx| cx.notify());
        }
        let dock_changed = if dirty.asked
            || dirty.run_state_changed
            || dirty.current_changed
            || dirty.settings_changed
        {
            self.action_dock
                .update(cx, |dock, cx| dock.sync_from_controller(cx))
        } else {
            false
        };
        if dirty.asked || dirty.run_state_changed {
            let composer_focused = self.composer_focused(window, cx);
            self.action_dock.update(cx, |dock, cx| {
                dock.focus_new_proposal(composer_focused, window, cx)
            });
        }
        if dirty.swarm_changed || dirty.current_changed || dirty.settings_changed {
            self.sync_swarm_views(cx);
            if dirty.current_changed {
                self.swarm_overview
                    .update(cx, |view, cx| view.refresh_project_bible(cx));
            }
        } else if dock_changed || dirty.asked {
            self.swarm_overview
                .update(cx, |view, cx| view.note_pending_approvals_changed(cx));
        }
        if timeline_dirty || dock_changed {
            cx.notify();
        }
    }

    pub(super) fn composer_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.composer.read(cx).focus_handle(cx).is_focused(window)
    }
}
