use std::cell::{OnceCell, RefCell};

use gpui::App;
use hikari_api::{PanelHost, PanelState};
use hikari_shell::{
    PanelChanged, PanelEventsHandle, api_close_panel, api_focus_panel, api_open_panel,
    panel_statuses,
};

use super::ports::AppCell;
use super::{AfterCallQueue, AppApi, is_api_busy, with_api_host};

type PanelCall = fn(&str, &mut App) -> bool;

pub(super) struct PanelsPort<'a, 'b> {
    cx: AppCell<'a, 'b>,
    after: AfterCallQueue,
    panels: OnceCell<RefCell<Vec<PanelState>>>,
}

impl<'a, 'b> PanelsPort<'a, 'b> {
    pub(super) fn new(cx: AppCell<'a, 'b>, after: AfterCallQueue) -> Self {
        Self {
            cx,
            after,
            panels: OnceCell::new(),
        }
    }

    fn known(&self) -> &RefCell<Vec<PanelState>> {
        self.panels.get_or_init(|| {
            let statuses = self.cx.update(panel_statuses);
            RefCell::new(
                statuses
                    .into_iter()
                    .filter(|status| status.in_api)
                    .map(|status| PanelState {
                        id: status.panel,
                        title: status.title.to_string(),
                        open: status.open,
                        floating: status.floating,
                        focused: status.focused,
                    })
                    .collect(),
            )
        })
    }

    fn is_open(&self, panel: &str) -> Option<bool> {
        self.known()
            .borrow()
            .iter()
            .find(|state| state.id == panel)
            .map(|state| state.open)
    }

    fn show_as(&self, panel: &str, open: bool, call: PanelCall) {
        for state in self.known().borrow_mut().iter_mut() {
            if state.id == panel {
                state.floating = !open || (state.open && state.floating);
                state.open = open;
                state.focused = open;
            } else if open {
                state.focused = false;
            }
        }
        let panel = panel.to_owned();
        self.after.borrow_mut().push(Box::new(move |cx| {
            call(&panel, cx);
        }));
    }
}

impl PanelHost for PanelsPort<'_, '_> {
    fn panels(&self) -> Vec<PanelState> {
        self.known().borrow().clone()
    }

    fn set_open(&mut self, panel: &str, open: bool) -> bool {
        if self.is_open(panel).is_none() {
            return false;
        }
        let call: PanelCall = if open {
            api_open_panel
        } else {
            api_close_panel
        };
        self.show_as(panel, open, call);
        true
    }

    fn focus(&mut self, panel: &str) -> bool {
        if self.is_open(panel) != Some(true) {
            return false;
        }
        self.show_as(panel, true, api_focus_panel);
        true
    }
}

/// Follows the main window's panels, which are installed after the API.
pub(super) fn watch_panels(cx: &mut App) {
    follow_panels(cx);
    cx.observe_global::<PanelEventsHandle>(follow_panels)
        .detach();
}

fn follow_panels(cx: &mut App) {
    let Some(events) = cx
        .try_global::<PanelEventsHandle>()
        .map(|handle| handle.0.clone())
    else {
        return;
    };
    let sub = cx.subscribe(&events, |_, event: &PanelChanged, cx| {
        if !is_api_busy(cx) {
            with_api_host(cx, |api, host| api.panel_changed(host, &event.panel));
        }
    });
    cx.global_mut::<AppApi>().panels_sub = Some(sub);
}
