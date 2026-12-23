use std::pin::pin;
use std::sync::Arc;
use std::time::Duration;

use futures::channel::mpsc::unbounded;
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{Context, Focusable as _, Task, Window};
use hikari_ai::agent_controller::AgentController;

use super::AgentPanelView;
use super::timeline::str_of;

const DOWNLOAD_PROGRESS_INTERVAL: Duration = Duration::from_millis(250);

enum ControllerEvent {
    Changed,
    Asked,
}

/// Redraws the panel for changes the controller reports from any thread.
pub(super) fn follow(
    controller: &AgentController,
    window: &Window,
    cx: &mut Context<AgentPanelView>,
) -> Task<()> {
    let (events, mut received) = unbounded();
    for connect in [
        AgentController::on_switched,
        AgentController::on_threads_changed,
        AgentController::on_current_changed,
        AgentController::on_thread_changed,
        AgentController::on_models_changed,
        AgentController::on_agent_models_changed,
        AgentController::on_settings_changed,
    ] {
        let events = events.clone();
        connect(
            controller,
            Arc::new(move || {
                let _ = events.unbounded_send(ControllerEvent::Changed);
            }),
        );
    }
    let features = controller.features().clone();
    let components = events.clone();
    features.on_components_changed(Arc::new(move || {
        let _ = components.unbounded_send(ControllerEvent::Changed);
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
                    Either::Right(_) => Some(ControllerEvent::Changed),
                }
            } else {
                received.next().await
            };
            let Some(first) = first else {
                return;
            };
            let mut asked = matches!(first, ControllerEvent::Asked);
            while let Some(Some(event)) = received.next().now_or_never() {
                asked |= matches!(event, ControllerEvent::Asked);
            }
            let shown = panel.update_in(cx, |panel, window, cx| {
                panel.download.follow(panel.controller.features());
                if asked {
                    panel.proposal_wants_focus = !panel.composer_focused(window, cx)
                        && panel.focus_handle.contains_focused(window, cx);
                }
                panel.refresh_model_picker(cx);
                panel.focus_new_proposal(window, cx);
                cx.notify();
            });
            if shown.is_err() {
                return;
            }
        }
    })
}

impl AgentPanelView {
    pub(super) fn composer_focused(&self, window: &Window, cx: &gpui::App) -> bool {
        self.composer.read(cx).focus_handle(cx).is_focused(window)
    }

    pub(super) fn newest_open_proposal(&self) -> Option<usize> {
        self.items().iter().rposition(|item| {
            str_of(item, "kind") == "proposal" && str_of(item, "status") == "open"
        })
    }

    fn focus_new_proposal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.proposal_wants_focus
            && !self.composer_focused(window, cx)
            && self.newest_open_proposal().is_some()
        {
            self.proposal_wants_focus = false;
            window.focus(&self.proposal_focus, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::agent_controller::AgentWorkspaceHost;
    use hikari_ai::features::{AiFeaturePorts, AiFeatures};
    use hikari_settings::Defaults;
    use hikari_shell::{SettingsEntity, ensure_theme_initialized};

    use super::*;
    use crate::new_ai_settings_store;

    struct NoTabs;
    impl AgentWorkspaceHost for NoTabs {}

    #[gpui::test]
    fn changes_the_controller_reports_redraw_the_panel(cx: &mut TestAppContext) {
        cx.update(|cx| {
            hikari_dock::init(cx);
            ensure_theme_initialized(cx);
        });
        let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
        let store = cx.read(|cx| new_ai_settings_store(settings.read(cx)));
        let features = AiFeatures::new(Arc::clone(&store), AiFeaturePorts::default());
        let controller = AgentController::new(features, store, Arc::new(NoTabs), None);
        let shown = controller.clone();
        let (panel, cx) =
            cx.add_window_view(move |window, cx| AgentPanelView::new(shown, window, cx));
        cx.run_until_parked();

        let redraws = Rc::new(Cell::new(0));
        let counted = Rc::clone(&redraws);
        let _counting =
            cx.update(|_, cx| cx.observe(&panel, move |_, _| counted.set(counted.get() + 1)));
        controller.notify_providers_changed();
        cx.run_until_parked();
        assert!(redraws.get() > 0);
    }
}
