use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Axis, Div, Empty, Entity, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Pixels, SharedString,
    Stateful, StatefulInteractiveElement as _, StyleRefinement, Styled as _, Window, accesskit,
    canvas, div, point, prelude::FluentBuilder as _, px,
};
use gpui_component::{
    ActiveTheme as _,
    dock::{
        BasePanelView, DockArea, DockAreaRenderer, DockContext, DockPlacement, DockSkin,
        DropIndicator, NodeId, PanelState, TabGroupContext, TabGroupRenderer,
    },
};
use hikari_i18n::{FluentArgs, I18n};
use hikari_theme::{Colour, HikariTheme, ThemeMetrics};

use crate::group_header::{HeaderState, header_tabs, render_group_header};
use crate::header::DOCK_HEADER_HEIGHT;
use crate::panel::{PANEL_BODY_MARGIN, PanelCatalog};
use crate::pointer::pointer_tracker;
use crate::sidebars::SIDEBAR_STRIP_HEIGHT;

/// Resolved Quiet visual tokens used by HikariSub's docking chrome, floating headers, and side bars.
#[derive(Clone, Copy, Debug)]
pub struct DockPalette {
    pub background: Hsla,
    pub panel: Hsla,
    pub field: Hsla,
    pub raised: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub accent: Hsla,
    pub accent_text: Hsla,
    pub select: Hsla,
    pub hover: Hsla,
    pub focus: Hsla,
    pub drop_fill: Hsla,
    pub separator_thickness: Pixels,
    pub header_height: Pixels,
    pub sidebar_strip_height: Pixels,
    pub radius: Pixels,
}

impl DockPalette {
    /// Reads the active [`HikariTheme`] roles, falling back to `gpui-component`'s theme when absent.
    pub fn from_app(cx: &App) -> Self {
        if let Some(hikari) = HikariTheme::try_global(cx) {
            let roles = &hikari.resolved.roles;
            let accent = roles.accent();
            return Self {
                background: roles.background().to_hsla(),
                panel: roles.panel().to_hsla(),
                field: roles.field().to_hsla(),
                raised: roles.raised().to_hsla(),
                text: roles.text().to_hsla(),
                muted: roles.muted().to_hsla(),
                line: roles.line().to_hsla(),
                accent: accent.to_hsla(),
                accent_text: roles.on_accent().to_hsla(),
                select: roles.select().to_hsla(),
                hover: roles.hover().composite(roles.panel()).to_hsla(),
                focus: roles.focus().to_hsla(),
                drop_fill: accent.with_alpha(0x4D).to_hsla(),
                separator_thickness: px(1.0),
                header_height: px(DOCK_HEADER_HEIGHT),
                sidebar_strip_height: px(SIDEBAR_STRIP_HEIGHT),
                radius: px(ThemeMetrics::RADIUS),
            };
        }

        let theme = cx.theme();
        let accent_colour = Colour::from_rgb(0x4C, 0x8B, 0xF5);
        Self {
            background: theme.background,
            panel: theme.background,
            field: theme.background,
            raised: theme.secondary,
            text: theme.foreground,
            muted: theme.muted_foreground,
            line: theme.border,
            accent: theme.primary,
            accent_text: theme.primary_foreground,
            select: theme.selection,
            hover: theme.accent,
            focus: theme.ring,
            drop_fill: accent_colour.with_alpha(0x4D).to_hsla(),
            separator_thickness: px(1.0),
            header_height: px(DOCK_HEADER_HEIGHT),
            sidebar_strip_height: px(SIDEBAR_STRIP_HEIGHT),
            radius: px(ThemeMetrics::RADIUS),
        }
    }
}

pub fn is_plugin_panel(name: &str) -> bool {
    name.starts_with("plugin:")
}

const TITLE_PLACE: &str = "{title}";

/// Caller-supplied localized labels for chrome rendered by `hikari-dock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockLabels {
    pub dock_back: SharedString,
    pub float_panel: SharedString,
    pub empty_sidebar: SharedString,
    pub floating_window_prefix: SharedString,
    pub more_options: SharedString,
    pub left_sidebar: SharedString,
    pub right_sidebar: SharedString,
    pub panels: SharedString,
    plugin_panel: SharedString,
}

impl DockLabels {
    /// Resolves docking chrome labels from the active [`I18n`] catalog.
    pub fn from_i18n(i18n: &I18n) -> Self {
        let mut title = FluentArgs::new();
        title.set("arg1", TITLE_PLACE);
        Self {
            dock_back: SharedString::from(i18n.get("workspace-dock").into_owned()),
            float_panel: SharedString::from(i18n.get("workspace-float").into_owned()),
            empty_sidebar: SharedString::from(i18n.get("workspace-drag-a-panel-here").into_owned()),
            floating_window_prefix: "HikariSub".into(),
            more_options: SharedString::from(i18n.get("workspace-more-options").into_owned()),
            left_sidebar: SharedString::from(i18n.get("workspace-left-side-bar").into_owned()),
            right_sidebar: SharedString::from(i18n.get("workspace-right-side-bar").into_owned()),
            panels: SharedString::from(i18n.get("workspace-panels").into_owned()),
            plugin_panel: SharedString::from(i18n.format("workspace-plugin", &title)),
        }
    }

    pub(crate) fn side_bar_title(&self, panel: &str, title: &SharedString) -> SharedString {
        if is_plugin_panel(panel) {
            self.plugin_panel.replace(TITLE_PLACE, title).into()
        } else {
            title.clone()
        }
    }
}

impl Default for DockLabels {
    fn default() -> Self {
        Self::from_i18n(&I18n::bundled())
    }
}

pub(crate) struct DockA11yShared {
    pub(crate) catalog: PanelCatalog,
    pub(crate) labels: RefCell<DockLabels>,
    pub(crate) open_menu_panel: RefCell<Option<String>>,
    pub(crate) pane_names: RefCell<HashMap<String, SharedString>>,
    pub(crate) panel_descriptions: RefCell<HashMap<String, SharedString>>,
    pub(crate) header: Rc<HeaderState>,
}

impl DockA11yShared {
    pub(crate) fn new(catalog: PanelCatalog, labels: DockLabels) -> Self {
        Self {
            catalog,
            labels: RefCell::new(labels),
            open_menu_panel: RefCell::new(None),
            pane_names: RefCell::new(HashMap::new()),
            panel_descriptions: RefCell::new(HashMap::new()),
            header: Rc::new(HeaderState::default()),
        }
    }

    fn panel_title(&self, panel: &Arc<dyn BasePanelView>, cx: &App) -> SharedString {
        let name = panel.panel_name(cx);
        self.catalog
            .get(name)
            .map(|entry| entry.title())
            .unwrap_or_else(|| name.into())
    }

    fn pane_name(&self, panel: &Arc<dyn BasePanelView>, cx: &App) -> SharedString {
        self.pane_names
            .borrow()
            .get(panel.panel_name(cx))
            .cloned()
            .unwrap_or_else(|| self.panel_title(panel, cx))
    }

    fn panel_description(&self, panel_name: &str) -> Option<SharedString> {
        self.panel_descriptions.borrow().get(panel_name).cloned()
    }
}

struct AccessibleDockRenderer {
    skin: Rc<DockSkin>,
    a11y: Rc<DockA11yShared>,
}

impl DockAreaRenderer for AccessibleDockRenderer {
    fn frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.skin.frame(window, cx)
    }

    fn split_frame(
        &self,
        node: NodeId,
        axis: Axis,
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        self.skin.split_frame(node, axis, window, cx)
    }

    fn center_frame(&self, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        self.skin.center_frame(window, cx)
    }

    fn closed_dock_extent(&self, placement: DockPlacement) -> Pixels {
        self.skin.closed_dock_extent(placement)
    }

    fn render_dock(
        &self,
        dock: &DockContext,
        content: AnyElement,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.skin.render_dock(dock, content, window, cx)
    }

    fn build_placeholder(
        &self,
        state: &PanelState,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<dyn BasePanelView>> {
        self.skin.build_placeholder(state, window, cx)
    }

    fn tab_group_renderer(&self) -> Rc<dyn TabGroupRenderer> {
        Rc::new(AccessibleTabGroupRenderer {
            inner: self.skin.tab_group_renderer(),
            a11y: self.a11y.clone(),
        })
    }
}

struct AccessibleTabGroupRenderer {
    inner: Rc<dyn TabGroupRenderer>,
    a11y: Rc<DockA11yShared>,
}

impl TabGroupRenderer for AccessibleTabGroupRenderer {
    fn frame(&self, group: &TabGroupContext, window: &mut Window, cx: &mut App) -> Stateful<Div> {
        let frame = self.inner.frame(group, window, cx);
        if !window.is_a11y_active() {
            return frame;
        }
        let Some(panel) = group.active_panel() else {
            return frame;
        };
        let name = panel.panel_name(cx);
        let mut frame = frame
            .role(accesskit::Role::Pane)
            .aria_label(self.a11y.pane_name(panel, cx));
        if let Some(desc) = self.a11y.panel_description(name) {
            frame = frame.aria_description(desc);
        }
        frame
    }

    fn content_frame(
        &self,
        group: &TabGroupContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let panel = group
            .active_panel()
            .map(|panel| (panel.focus_handle(cx), panel.panel_name(cx).to_owned()));
        div()
            .id("tab-group-content")
            .when_some(panel, |body, (focus, name)| {
                body.track_focus(&focus.tab_stop(false))
                    .child(pointer_tracker(name))
            })
            .p(px(PANEL_BODY_MARGIN))
            .bg(DockPalette::from_app(cx).field)
    }

    fn render_tab_bar(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        let tabs = header_tabs(
            group.panels(),
            |panel, cx| self.a11y.panel_title(panel, cx),
            |panel, cx| {
                let entry = self.a11y.catalog.get(panel.panel_name(cx))?;
                entry.meta().tip.clone()
            },
            cx,
        );
        let labels = self.a11y.labels.borrow().clone();
        let bar = render_group_header(
            group,
            tabs,
            &self.a11y.header,
            &labels,
            self.a11y.open_menu_panel.borrow().clone(),
            window,
            cx,
        );
        let focused = group.active_panel().is_some_and(|panel| {
            self.a11y
                .catalog
                .get(panel.panel_name(cx))
                .is_some_and(|entry| entry.focus_handle(cx).contains_focused(window, cx))
        });
        if !focused {
            return bar;
        }
        div()
            .relative()
            .w_full()
            .child(bar)
            .child(panel_focus_mark(
                DockPalette::from_app(cx).accent,
                self.a11y.header.rtl.get(),
                window,
            ))
            .into_any_element()
    }

    fn render_active_panel(
        &self,
        panel: AnyView,
        group: &TabGroupContext,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if group.is_collapsed() {
            return Empty.into_any_element();
        }
        let self_cached = group
            .active_panel()
            .and_then(|active| self.a11y.catalog.get(active.panel_name(cx)))
            .is_some_and(|entry| entry.self_cached());
        if self_cached {
            div()
                .size_full()
                .flex_1()
                .min_h_0()
                .min_w_0()
                .child(panel)
                .into_any_element()
        } else {
            cached_panel_view(panel)
        }
    }

    fn render_drop_indicator(
        &self,
        indicator: DropIndicator,
        _: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let place = indicator.to();
        let highlight = drop_highlight(&DockPalette::from_app(cx))
            .left(place.origin().x)
            .top(place.origin().y)
            .w(place.size().width)
            .h(place.size().height);
        Some(highlight.into_any_element())
    }

    fn render_empty(
        &self,
        group: &TabGroupContext,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        self.inner.render_empty(group, window, cx)
    }
}

pub(crate) fn cached_panel_view(panel: AnyView) -> AnyElement {
    panel
        .cached(
            StyleRefinement::default()
                .size_full()
                .flex_1()
                .min_h_0()
                .min_w_0(),
        )
        .into_any_element()
}

/// qt-final's `FocusFrame`: a 1 px ring just outside a control with rounded corners.
pub(crate) fn focus_frame(palette: &DockPalette) -> Div {
    div()
        .absolute()
        .top(px(-1.0))
        .right(px(-1.0))
        .bottom(px(-1.0))
        .left(px(-1.0))
        .rounded(palette.radius + px(1.0))
        .border_1()
        .border_color(palette.focus)
}

pub(crate) fn drop_highlight(palette: &DockPalette) -> Div {
    div()
        .absolute()
        .bg(palette.drop_fill)
        .border_1()
        .border_color(palette.accent)
}

/// qt-final's `PanelFocusMark`: an accent triangle in the header's trailing top corner.
pub(crate) fn panel_focus_mark(accent: Hsla, rtl: bool, window: &Window) -> impl IntoElement {
    let scale = window.scale_factor().max(1.0);
    let leg = px((8.0 * scale).round().max(1.0) / scale);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (corner, inward) = if rtl {
                (bounds.origin, leg)
            } else {
                (bounds.top_right(), -leg)
            };
            let mut path = PathBuilder::fill();
            path.move_to(corner);
            path.line_to(point(corner.x + inward, corner.y));
            path.line_to(point(corner.x, corner.y + leg));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, accent);
            }
        },
    )
    .absolute()
    .top_0()
    .when(rtl, |mark| mark.left_0())
    .when(!rtl, |mark| mark.right_0())
    .size(leg)
}

/// Builds a [`DockArea`] with `gpui-component`'s [`DockSkin`] wrapped in HikariSub's
/// accessible header renderer.
pub fn create_dock_area(
    id: impl Into<SharedString>,
    version: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<DockArea>, Rc<DockSkin>) {
    let (area, skin, _) = create_dock_area_accessible(
        id,
        version,
        PanelCatalog::new(),
        DockLabels::default(),
        window,
        cx,
    );
    (area, skin)
}

pub(crate) fn create_dock_area_accessible(
    id: impl Into<SharedString>,
    version: Option<usize>,
    catalog: PanelCatalog,
    labels: DockLabels,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<DockArea>, Rc<DockSkin>, Rc<DockA11yShared>) {
    let a11y = Rc::new(DockA11yShared::new(catalog, labels));
    let mut skin_slot = None;
    let a11y_for_renderer = a11y.clone();
    let area = cx.new(|cx| {
        let skin = DockSkin::new(cx);
        skin_slot = Some(skin.clone());
        let renderer = Rc::new(AccessibleDockRenderer {
            skin,
            a11y: a11y_for_renderer,
        });
        DockArea::new(id, version, window, cx).with_renderer(renderer)
    });
    let skin = skin_slot.expect("DockSkin::new ran inside constructor");
    skin.set_toggle_button_visible(true, cx);
    skin.set_split_divider_line_visible(true, cx);
    (area, skin, a11y)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui::{
        Bounds, Context, EventEmitter, FocusHandle, Focusable, Render, TestAppContext,
        VisualTestContext, size,
    };
    use gpui_component::dock::{BasePanel, DockLayout, Panel, PanelEvent};
    use hikari_theme::{BuiltinTheme, ThemePicks, apply_to_gpui, builtin_resolved};

    use super::*;
    use crate::panel::{DockPanelEntry, DockPanelMeta};

    struct SharedCounter {
        value: usize,
    }

    struct CountingPanel {
        name: &'static str,
        focus: FocusHandle,
        renders: Rc<Cell<usize>>,
        bounds: Rc<Cell<Bounds<Pixels>>>,
        observed_value: Rc<Cell<usize>>,
        model: Entity<SharedCounter>,
    }

    impl EventEmitter<PanelEvent> for CountingPanel {}

    impl Focusable for CountingPanel {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for CountingPanel {
        fn panel_name(&self) -> &'static str {
            self.name
        }
    }

    impl Panel for CountingPanel {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.name
        }
    }

    impl Render for CountingPanel {
        fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.renders.set(self.renders.get() + 1);
            self.observed_value.set(self.model.read(cx).value);
            let bounds_slot = Rc::clone(&self.bounds);
            div().size_full().track_focus(&self.focus).child(
                canvas(move |bounds, _, _| bounds_slot.set(bounds), |_, _, _, _| {}).size_full(),
            )
        }
    }

    struct DockHost {
        area: Entity<DockArea>,
    }

    impl Render for DockHost {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.area.clone())
        }
    }

    #[gpui::test]
    fn cached_dock_panels_isolate_sibling_redraws_and_invalidate_on_state_changes(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let left_renders = Rc::new(Cell::new(0usize));
        let right_renders = Rc::new(Cell::new(0usize));
        let collapsed_renders = Rc::new(Cell::new(0usize));
        let left_bounds = Rc::new(Cell::new(Bounds::default()));
        let right_bounds = Rc::new(Cell::new(Bounds::default()));
        let right_observed = Rc::new(Cell::new(0usize));

        let model_left = cx.new(|_| SharedCounter { value: 1 });
        let model_right = cx.new(|_| SharedCounter { value: 10 });
        let model_collapsed = cx.new(|_| SharedCounter { value: 0 });

        let mut left_slot = None;
        let mut right_slot = None;
        let mut area_slot = None;

        let window = cx.add_window(|window, cx| {
            let left = cx.new(|cx| CountingPanel {
                name: "Left",
                focus: cx.focus_handle(),
                renders: Rc::clone(&left_renders),
                bounds: Rc::clone(&left_bounds),
                observed_value: Rc::new(Cell::new(0)),
                model: model_left.clone(),
            });
            let right = cx.new(|cx| CountingPanel {
                name: "Right",
                focus: cx.focus_handle(),
                renders: Rc::clone(&right_renders),
                bounds: Rc::clone(&right_bounds),
                observed_value: Rc::clone(&right_observed),
                model: model_right.clone(),
            });
            let collapsed = cx.new(|cx| CountingPanel {
                name: "BottomCollapsed",
                focus: cx.focus_handle(),
                renders: Rc::clone(&collapsed_renders),
                bounds: Rc::new(Cell::new(Bounds::default())),
                observed_value: Rc::new(Cell::new(0)),
                model: model_collapsed.clone(),
            });

            let left_entry = DockPanelEntry::new(DockPanelMeta::new("Left", "Left"), left.clone());
            let right_entry =
                DockPanelEntry::new(DockPanelMeta::new("Right", "Right"), right.clone());
            let collapsed_entry = DockPanelEntry::new(
                DockPanelMeta::new("BottomCollapsed", "BottomCollapsed"),
                collapsed,
            );

            let catalog = PanelCatalog::new();
            catalog.insert(left_entry.clone());
            catalog.insert(right_entry.clone());
            catalog.insert(collapsed_entry.clone());

            let (area, _, _) = create_dock_area_accessible(
                "dock-cache-test",
                None,
                catalog,
                DockLabels::default(),
                window,
                cx,
            );
            area.update(cx, |area, cx| {
                let layout = DockLayout::h_split()
                    .child(
                        DockLayout::tabs().panel_view(left_entry.panel_view(), cx),
                        None,
                    )
                    .child(
                        DockLayout::tabs().panel_view(right_entry.panel_view(), cx),
                        None,
                    );
                area.set_center(layout, window, cx);
                area.set_dock(
                    DockPlacement::Bottom,
                    DockLayout::tabs().panel_view(collapsed_entry.panel_view(), cx),
                    window,
                    cx,
                );
                if area.is_dock_open(DockPlacement::Bottom) {
                    area.toggle_dock(DockPlacement::Bottom, window, cx);
                }
            });

            left_slot = Some(left);
            right_slot = Some(right);
            area_slot = Some(area.clone());
            DockHost { area }
        });

        let left = left_slot.expect("left panel");
        let right = right_slot.expect("right panel");
        let _area = area_slot.expect("dock area");

        let mut vcx = VisualTestContext::from_window(window.into(), cx);
        vcx.simulate_resize(size(px(800.0), px(500.0)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let initial_left_renders = left_renders.get();
        let initial_right_renders = right_renders.get();
        assert!(initial_left_renders >= 1);
        assert!(initial_right_renders >= 1);
        assert_eq!(
            collapsed_renders.get(),
            0,
            "collapsed dock panel must not render"
        );
        let b_left = left_bounds.get();
        let b_right = right_bounds.get();
        assert!(
            b_left.size.width > px(350.0) && b_left.size.height > px(400.0),
            "left panel fills its split pane: {b_left:?}"
        );
        assert!(
            b_right.size.width > px(350.0) && b_right.size.height > px(400.0),
            "right panel fills its split pane: {b_right:?}"
        );

        vcx.update(|_, cx| {
            left.update(cx, |_, cx| cx.notify());
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(left_renders.get(), initial_left_renders + 1);
        assert_eq!(
            right_renders.get(),
            initial_right_renders,
            "notifying left panel must not re-render cached right panel"
        );

        vcx.update(|_, cx| {
            model_right.update(cx, |model, cx| {
                model.value = 42;
                cx.notify();
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            left_renders.get(),
            initial_left_renders + 1,
            "unrelated model entity notification must keep left cached"
        );
        assert_eq!(
            right_renders.get(),
            initial_right_renders + 1,
            "read non-view entity notification must invalidate right panel"
        );
        assert_eq!(right_observed.get(), 42);

        let before_focus_right = right_renders.get();
        vcx.update(|window, cx| {
            let handle = right.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            right_renders.get() > before_focus_right,
            "focus change must invalidate cached panel"
        );

        let before_resize_left = left_renders.get();
        let before_resize_right = right_renders.get();
        vcx.simulate_resize(size(px(1100.0), px(700.0)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(left_renders.get() > before_resize_left);
        assert!(right_renders.get() > before_resize_right);
        assert!(left_bounds.get().size.width > b_left.size.width + px(100.0));
        assert!(right_bounds.get().size.height > b_right.size.height + px(150.0));

        let before_theme_left = left_renders.get();
        let before_theme_right = right_renders.get();
        vcx.update(|_, cx| {
            apply_to_gpui(
                "light",
                builtin_resolved(BuiltinTheme::Light, &ThemePicks::default()),
                cx,
            );
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            left_renders.get() > before_theme_left && right_renders.get() > before_theme_right,
            "theme change must invalidate all cached dock panels"
        );
    }
}
