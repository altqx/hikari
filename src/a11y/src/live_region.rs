use gpui::{
    App, Bounds, Context, Element, ElementId, Entity, Global, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Position, SharedString, Style, Styled, Window,
    accesskit, div, px,
};
use hikari_a11y_core::{LivePoliteness, PendingAnnouncement};

/// Invisible element that exposes a screen-reader live region with a stable [`ElementId`].
///
/// Writes `message` to both `label` (AT-SPI and UIA) and `value` (macOS) so assistive
/// technology announces only when the message changes.
pub struct LiveRegion {
    id: ElementId,
    politeness: LivePoliteness,
    message: SharedString,
}

impl LiveRegion {
    pub fn polite(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            politeness: LivePoliteness::Polite,
            message: message.into(),
        }
    }

    pub fn assertive(id: impl Into<ElementId>, message: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            politeness: LivePoliteness::Assertive,
            message: message.into(),
        }
    }
}

impl Element for LiveRegion {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style {
            position: Position::Absolute,
            ..Default::default()
        };
        style.size.width = px(0.0).into();
        style.size.height = px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Window,
        _: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn a11y_role(&self) -> Option<accesskit::Role> {
        Some(match self.politeness {
            LivePoliteness::Polite => accesskit::Role::Status,
            LivePoliteness::Assertive => accesskit::Role::Alert,
        })
    }

    fn write_a11y_info(&self, node: &mut accesskit::Node) {
        node.set_live(match self.politeness {
            LivePoliteness::Polite => accesskit::Live::Polite,
            LivePoliteness::Assertive => accesskit::Live::Assertive,
        });
        // AT-SPI and UIA read `label`; macOS VoiceOver reads `value`.
        node.set_label(self.message.as_ref());
        node.set_value(self.message.as_ref());
    }
}

/// Window-scoped live-region host mounted in the shell root so panels share one polite
/// and one assertive announcement channel.
#[derive(Default)]
pub struct AnnouncementHost {
    polite: Option<SharedString>,
    assertive: Option<SharedString>,
    polite_gen: u64,
    assertive_gen: u64,
}

impl AnnouncementHost {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn announce_polite(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let message = message.into();
        if message.is_empty() {
            return;
        }
        self.polite = Some(message);
        self.polite_gen += 1;
        cx.notify();
    }

    pub fn announce_assertive(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let message = message.into();
        if message.is_empty() {
            return;
        }
        self.assertive = Some(message);
        self.assertive_gen += 1;
        cx.notify();
    }

    /// Zero-allocation no-op when `!window.is_a11y_active()`.
    #[inline]
    pub fn announce_if_active(
        &mut self,
        window: &Window,
        build: impl FnOnce() -> Option<PendingAnnouncement>,
        cx: &mut Context<Self>,
    ) {
        if !window.is_a11y_active() {
            return;
        }
        if let Some(announcement) = build() {
            match announcement.politeness {
                LivePoliteness::Polite => self.announce_polite(announcement.text, cx),
                LivePoliteness::Assertive => self.announce_assertive(announcement.text, cx),
            }
        }
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.polite.is_some() || self.assertive.is_some() {
            self.polite = None;
            self.assertive = None;
            cx.notify();
        }
    }

    pub fn last_polite(&self) -> Option<&SharedString> {
        self.polite.as_ref()
    }

    pub fn last_assertive(&self) -> Option<&SharedString> {
        self.assertive.as_ref()
    }

    pub fn polite_generation(&self) -> u64 {
        self.polite_gen
    }

    pub fn assertive_generation(&self) -> u64 {
        self.assertive_gen
    }

    /// Renders the pair of invisible live-region elements for this window.
    pub fn render_regions(&self) -> impl IntoElement {
        div()
            .absolute()
            .size_0()
            .child(LiveRegion::polite(
                "hikari-a11y-live-polite",
                self.polite.clone().unwrap_or_default(),
            ))
            .child(LiveRegion::assertive(
                "hikari-a11y-live-assertive",
                self.assertive.clone().unwrap_or_default(),
            ))
    }
}

/// Global handle allowing panels to emit announcements into the window's [`AnnouncementHost`].
#[derive(Clone)]
pub struct AnnouncementHostHandle(pub Entity<AnnouncementHost>);

impl Global for AnnouncementHostHandle {}
