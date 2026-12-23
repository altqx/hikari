use std::path::Path;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    App, AppContext as _, BorrowAppContext as _, Context, Entity, IntoElement, Subscription, Window,
};
use hikari_dock::DockWorkspace;
use hikari_node_panel::{
    NodeEffects, NodeEffectsEvent, NodeGraphRegistration, NodeInspectorRegistration,
    NodeModeBarView, NodeSourcesRegistration, PANEL_NODE_GRAPH, PANEL_NODE_SOURCES,
    install_video_node_cover, open_library_dialog, text::tr_args,
};
use hikari_plugins_ui::PluginRuntimeGlobal;
use hikari_seams::{BlockedNodePlugin, NodePluginBlock};
use hikari_shell::{I18nHandle, LogSeverity, PanelRegistrationStore, log_notice};

/// Registers the Node effects panels and points the controller at the user's graph library.
pub(crate) fn install_node_effects(cx: &mut App, user_folder: Option<&Path>) {
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(NodeGraphRegistration);
        panels.register(NodeInspectorRegistration);
        panels.register(NodeSourcesRegistration);
    });
    let (send, mut urls) = mpsc::unbounded::<String>();
    cx.spawn(async move |cx| {
        while let Some(url) = urls.next().await {
            cx.update(|cx| cx.open_url(&url));
        }
    })
    .detach();
    install_video_node_cover(cx);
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
    follow_plugin_nodes(cx);
}

fn follow_plugin_nodes(cx: &mut App) {
    let mut seen = None;
    cx.observe_global::<PluginRuntimeGlobal>(move |cx| {
        let provider = cx.global::<PluginRuntimeGlobal>().node_plugin_provider();
        let generation = Some(provider.generation());
        if std::mem::replace(&mut seen, generation) == generation {
            return;
        }
        let blocked = NodeEffects::global(cx).update(cx, |effects, cx| {
            effects.plugin_nodes_changed(provider.as_ref(), cx)
        });
        for plugin in blocked {
            log_blocked_nodes(&plugin, cx);
        }
    })
    .detach();
}

fn log_blocked_nodes(plugin: &BlockedNodePlugin, cx: &mut App) {
    let (id, node, file) = match &plugin.block {
        NodePluginBlock::Off => return,
        NodePluginBlock::Unreadable { node, file } => ("plugins-node-code-unreadable", node, file),
        NodePluginBlock::TooLarge { node, file } => ("plugins-node-code-too-large", node, file),
    };
    let why = tr_args(cx, id, &[node, file]);
    let text = tr_args(cx, "plugins-its-nodes-can-t-run", &[&why]);
    log_notice(cx, LogSeverity::Error, plugin.plugin_name.clone(), text);
}

/// The window's side of Node effects mode: the mode bar and the panels it asks for.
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
                NodeEffectsEvent::ModeChanged(_) => cx.notify(),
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
