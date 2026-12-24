use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Axis, Div, Entity, Hsla, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Pixels, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, canvas, div, point,
    prelude::FluentBuilder as _, px,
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
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        self.inner.render_active_panel(panel, group, window, cx)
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
