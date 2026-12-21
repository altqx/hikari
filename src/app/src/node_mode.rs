use std::path::Path;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, IntoElement, Subscription, Window,
};
use hikari_dock::DockWorkspace;
use hikari_node_panel::{
    NodeEffects, NodeEffectsEvent, NodeGraphRegistration, NodeInspectorRegistration,
    NodeModeBarView, NodeSourcesRegistration, PANEL_NODE_GRAPH, PANEL_NODE_INSPECTOR,
    PANEL_NODE_SOURCES, open_library_dialog, register_node_effects_command,
};
use hikari_shell::{CommandRegistry, I18nHandle, PanelRegistrationStore};

/// Registers the Node effects panels and the `GLOBAL_NODE_EFFECTS` command, and points the
/// controller at the user's graph library.
pub(crate) fn install_node_effects(cx: &mut App, user_folder: Option<&Path>) {
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(NodeGraphRegistration);
        panels.register(NodeInspectorRegistration);
        panels.register(NodeSourcesRegistration);
    });
    if cx.has_global::<CommandRegistry>() {
        register_node_effects_command(cx);
    }
    let (send, mut urls) = mpsc::unbounded::<String>();
    cx.spawn(async move |cx| {
        while let Some(url) = urls.next().await {
            let _ = cx.update(|cx| cx.open_url(&url));
        }
    })
    .detach();
    let library = user_folder.map(|f| f.join("node-effects"));
    let effects = NodeEffects::global(cx);
    effects.update(cx, |e, cx| {
        let c = e.controller_mut(cx);
        if let Some(folder) = library {
            c.set_library_folder(folder);
        }
        c.set_url_opener(Box::new(move |url| {
            send.unbounded_send(url.to_owned()).is_ok()
        }));
    });
}

/// The window's side of Node effects mode: the mode bar and the panels that come and go with it.
pub(crate) struct NodeModeHost {
    bar: Entity<NodeModeBarView>,
    _subscription: Subscription,
}

impl NodeModeHost {
    pub(crate) fn new<V: 'static>(
        dock: Entity<DockWorkspace>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let bar = cx.new(|cx| NodeModeBarView::new(window, cx));
        let effects = NodeEffects::global(cx);
        let subscription = cx.subscribe_in(
            &effects,
            window,
            move |_, _, event: &NodeEffectsEvent, window, cx| match event {
                NodeEffectsEvent::ModeChanged(on) => {
                    if *on {
                        for name in [PANEL_NODE_INSPECTOR, PANEL_NODE_SOURCES, PANEL_NODE_GRAPH] {
                            ensure_entry(&dock, name, window, cx);
                        }
                    }
                    dock.update(cx, |ws, cx| {
                        for name in [PANEL_NODE_INSPECTOR, PANEL_NODE_SOURCES, PANEL_NODE_GRAPH] {
                            let _ = if *on {
                                ws.show_panel(name, window, cx).map(|()| true)
                            } else {
                                ws.hide_panel(name, window, cx)
                            };
                        }
                    });
                    cx.notify();
                }
                NodeEffectsEvent::SourcesRequested => {
                    ensure_entry(&dock, PANEL_NODE_SOURCES, window, cx);
                    dock.update(cx, |ws, cx| {
                        let _ = ws.show_panel(PANEL_NODE_SOURCES, window, cx);
                    });
                }
                NodeEffectsEvent::FocusGraph => {
                    ensure_entry(&dock, PANEL_NODE_GRAPH, window, cx);
                    dock.update(cx, |ws, cx| {
                        let _ = ws.show_panel(PANEL_NODE_GRAPH, window, cx);
                    });
                }
                NodeEffectsEvent::ManageLibrary => {
                    open_library_dialog(window, cx);
                }
                _ => {}
            },
        );
        Self {
            bar,
            _subscription: subscription,
        }
    }

    /// The mode bar while Node effects mode is on, for the window to put above the docks.
    pub(crate) fn mode_bar(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        NodeEffects::try_global(cx)
            .is_some_and(|e| e.read(cx).mode_on())
            .then(|| self.bar.clone())
    }
}

fn ensure_entry(dock: &Entity<DockWorkspace>, name: &str, window: &mut Window, cx: &mut App) {
    if dock.read(cx).catalog().get(name).is_some() {
        return;
    }
    let (Some(factory), Some(i18n)) = (
        cx.try_global::<PanelRegistrationStore>()
            .and_then(|store| store.get(name).cloned()),
        cx.try_global::<I18nHandle>().map(|h| h.0.clone()),
    ) else {
        return;
    };
    let entry = factory.build_entry(&i18n, window, cx);
    dock.read(cx).catalog().insert(entry);
}
