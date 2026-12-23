use gpui::{App, AppContext as _, Entity, Window};
use hikari_dock::{DockPanelEntry, DockPlacement};
use hikari_shell::{
    I18nEntity, MenuItem, PanelDescriptor, PanelRegistration, register_panel_menu,
    register_panel_menu_handler,
};

use crate::graph_view::{NodeGraphView, PANEL_NODE_GRAPH};
use crate::inspector_view::{NodeInspectorView, PANEL_NODE_INSPECTOR};
use crate::sources_view::{NodeSourcesView, PANEL_NODE_SOURCES};
use crate::state::NodeEffects;
use crate::text::tr;

const MINIMAP_ROW: &str = "nodeGraphMinimap";

/// Puts the Minimap row at the top of the Graph panel's ⋯ menu.
pub(crate) fn register_graph_menu(cx: &mut App) {
    register_panel_menu(cx, PANEL_NODE_GRAPH, |cx| {
        let (has_graph, shown) = NodeEffects::active(cx).map_or((false, false), |effects| {
            let effects = effects.read(cx);
            (effects.controller().has_graph(), effects.minimap_shown())
        });
        vec![
            MenuItem::literal(MINIMAP_ROW, tr(cx, "node-effects-minimap"))
                .enabled(has_graph)
                .checked(shown)
                .into(),
        ]
    });
    register_panel_menu_handler(cx, PANEL_NODE_GRAPH, |row, _, window, cx| {
        let effects = (row == MINIMAP_ROW).then(|| NodeEffects::try_of(window, cx));
        let Some(effects) = effects.flatten() else {
            return false;
        };
        effects.update(cx, NodeEffects::toggle_minimap);
        true
    });
}

fn descriptor(
    name: &'static str,
    title: &'static str,
    placement: DockPlacement,
) -> PanelDescriptor {
    let mut d = PanelDescriptor::new(name, title);
    d.preferred_placement = placement;
    d.icon = Some("node-editor".into());
    d
}

/// The Graph panel of Node effects mode.
pub struct NodeGraphRegistration;

impl PanelRegistration for NodeGraphRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        descriptor(
            PANEL_NODE_GRAPH,
            "node-effects-graph-8163805a",
            DockPlacement::Center,
        )
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let view = cx.new(|cx| NodeGraphView::new(window, cx));
        DockPanelEntry::new(meta, view)
    }
}

/// The Node panel (inspector) of Node effects mode.
pub struct NodeInspectorRegistration;

impl PanelRegistration for NodeInspectorRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        descriptor(
            PANEL_NODE_INSPECTOR,
            "node-effects-node",
            DockPlacement::Right,
        )
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let view = cx.new(|cx| NodeInspectorView::new(window, cx));
        DockPanelEntry::new(meta, view)
    }
}

/// The Source lines panel of Node effects mode.
pub struct NodeSourcesRegistration;

impl PanelRegistration for NodeSourcesRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        descriptor(
            PANEL_NODE_SOURCES,
            "node-effects-source-lines",
            DockPlacement::Bottom,
        )
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let view = cx.new(|cx| NodeSourcesView::new(window, cx));
        DockPanelEntry::new(meta, view)
    }
}
