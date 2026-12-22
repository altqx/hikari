use std::borrow::Cow;
use std::sync::Arc;

use gpui::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, ParentElement as _, Pixels, Render, SharedString, Size, Styled as _, Window, div,
    px, size,
};
use hikari_dock::{BasePanel, DockPlacement, Panel, PanelEvent};
use hikari_shell::{DockPanelEntry, I18nEntity, PanelDescriptor, PanelRegistration};

type BuildView =
    dyn Fn(&Entity<I18nEntity>, &mut Window, &mut App) -> (AnyView, FocusHandle) + Send + Sync;

pub(crate) struct HostedPanel {
    name: &'static str,
    title_ftl: &'static str,
    i18n: Entity<I18nEntity>,
    view: AnyView,
    focus: FocusHandle,
}

impl EventEmitter<PanelEvent> for HostedPanel {}

impl Focusable for HostedPanel {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for HostedPanel {
    fn panel_name(&self) -> &'static str {
        self.name
    }
}

impl Panel for HostedPanel {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        SharedString::from(self.i18n.read(cx).get(self.title_ftl).into_owned())
    }
}

impl Render for HostedPanel {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(self.view.clone())
    }
}

pub(crate) struct HostedRegistration {
    name: &'static str,
    title_ftl: &'static str,
    icon: Option<&'static str>,
    placement: DockPlacement,
    allowed_in_sidebar: bool,
    minimum: Option<Size<Pixels>>,
    build: Arc<BuildView>,
}

impl HostedRegistration {
    pub(crate) fn new(
        name: &'static str,
        title_ftl: &'static str,
        icon: Option<&'static str>,
        build: impl Fn(&Entity<I18nEntity>, &mut Window, &mut App) -> (AnyView, FocusHandle)
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self {
            name,
            title_ftl,
            icon,
            placement: DockPlacement::Right,
            allowed_in_sidebar: true,
            minimum: None,
            build: Arc::new(build),
        }
    }

    pub(crate) fn minimum(mut self, width: f32, height: f32) -> Self {
        self.minimum = Some(size(px(width), px(height)));
        self
    }

    pub(crate) fn middle_only(mut self, placement: DockPlacement) -> Self {
        self.placement = placement;
        self.allowed_in_sidebar = false;
        self
    }
}

impl PanelRegistration for HostedRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(self.name, self.title_ftl);
        desc.icon = self.icon.map(Cow::Borrowed);
        desc.preferred_placement = self.placement;
        desc.allowed_in_sidebar = self.allowed_in_sidebar;
        if let Some(minimum) = self.minimum {
            desc.minimum_body_hint = minimum;
        }
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let (view, focus) = (self.build)(i18n, window, cx);
        let hosted = cx.new(|_| HostedPanel {
            name: self.name,
            title_ftl: self.title_ftl,
            i18n: i18n.clone(),
            view,
            focus,
        });
        DockPanelEntry::new(meta, hosted)
    }
}
