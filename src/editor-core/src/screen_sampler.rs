use crate::colour::TagColour;

pub const SAMPLE_GRID_SIZE: usize = 7;
pub const REGRAB_MAX_TRIES: u32 = 40;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ScreenPoint {
    pub x: i32,
    pub y: i32,
}

impl ScreenPoint {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

/// Reason why screen colour sampling is unavailable in the current desktop session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenSamplerUnavailableReason {
    NoPortalInWaylandSession,
}

/// Active sampling mechanism chosen for the current windowing platform and session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ScreenSamplerRoute {
    Grab,
    Portal,
    Unavailable(ScreenSamplerUnavailableReason),
}

impl ScreenSamplerRoute {
    pub const fn is_available(self) -> bool {
        !matches!(self, Self::Unavailable(_))
    }

    pub const fn unavailable_reason(self) -> Option<ScreenSamplerUnavailableReason> {
        match self {
            Self::Unavailable(reason) => Some(reason),
            Self::Grab | Self::Portal => None,
        }
    }
}

/// Chooses the sampling route for `platform` (`"xcb"`, `"wayland"`, `"windows"`, etc.).
///
/// An X11 client inside a Wayland session runs on XWayland, whose screen grab reads black.
pub fn route_for(
    platform: &str,
    wayland_session: bool,
    portal_available: bool,
) -> ScreenSamplerRoute {
    let wayland = platform.starts_with("wayland");
    if !wayland && !(wayland_session && platform == "xcb") {
        return ScreenSamplerRoute::Grab;
    }
    if portal_available {
        return ScreenSamplerRoute::Portal;
    }
    ScreenSamplerRoute::Unavailable(ScreenSamplerUnavailableReason::NoPortalInWaylandSession)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PointerEventKind {
    Move,
    Press,
    Release,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum PointerButton {
    #[default]
    None,
    Left,
    Right,
    Middle,
    Other(u32),
}

/// The pointer as read from the system, for platforms where a grab reports no events.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PointerSample {
    pub position: ScreenPoint,
    pub left: bool,
    pub right: bool,
}

impl PointerSample {
    pub fn changes_since(self, before: Self) -> Vec<(PointerEventKind, PointerButton)> {
        let mut changes = Vec::new();
        if self.position != before.position {
            changes.push((PointerEventKind::Move, PointerButton::None));
        }
        for (now, then, button) in [
            (self.left, before.left, PointerButton::Left),
            (self.right, before.right, PointerButton::Right),
        ] {
            match (then, now) {
                (false, true) => changes.push((PointerEventKind::Press, button)),
                (true, false) => changes.push((PointerEventKind::Release, button)),
                _ => {}
            }
        }
        changes
    }
}

/// Failure reported by [`ScreenSamplerState::pick_from_portal`] or portal completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalFailure {
    Unavailable(ScreenSamplerUnavailableReason),
    PortalNotInUse,
    DesktopFailed,
    Transport(String),
}

/// Ordered event emitted during a desktop portal colour-pick request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PortalEvent {
    BusyChanged(bool),
    Picked(TagColour),
    Failed(PortalFailure),
}

/// Completed outcome returned by [`ScreenSamplerBackend::poll_portal_pick`].
#[derive(Debug, Clone, PartialEq)]
pub enum PortalPickResult {
    Response {
        code: u32,
        red: f64,
        green: f64,
        blue: f64,
    },
    TransportError(String),
}

/// L0 seam implemented by `hikari-os-hooks` (L1) and injected by `hikari-app` (L4).
pub trait ScreenSamplerBackend {
    fn platform_name(&self) -> &str;
    fn is_wayland_session(&self) -> bool;
    fn portal_offers_pick_color(&self) -> bool;
    fn sample_patch(
        &self,
        global: ScreenPoint,
    ) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE];
    fn set_pointer_grab(&mut self, grab: bool) -> bool;
    fn start_portal_pick(&mut self) -> Result<(), String>;
    fn poll_portal_pick(&mut self) -> Option<PortalPickResult> {
        None
    }
    /// The pointer since the last call, oldest first and ending with its state now, so a click
    /// between two calls is not lost. Empty when the platform cannot tell.
    fn poll_pointer(&mut self) -> Vec<PointerSample> {
        Vec::new()
    }
}

/// GPUI-free state machine for eyedropper route selection, portal picking, and pointer grabs.
#[derive(Debug, Clone, Default)]
pub struct ScreenSamplerState {
    route: Option<ScreenSamplerRoute>,
    tracking: bool,
    holds_pointer: bool,
    regrabbing: bool,
    regrab_tries: u32,
    portal_busy: bool,
}

impl ScreenSamplerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn route(&mut self, backend: &dyn ScreenSamplerBackend) -> ScreenSamplerRoute {
        if let Some(route) = self.route {
            return route;
        }
        let platform = backend.platform_name();
        let wayland_session = backend.is_wayland_session();
        let portal = if route_for(platform, wayland_session, true) == ScreenSamplerRoute::Portal {
            backend.portal_offers_pick_color()
        } else {
            false
        };
        let resolved = route_for(platform, wayland_session, portal);
        self.route = Some(resolved);
        resolved
    }

    pub fn set_route(&mut self, route: ScreenSamplerRoute) {
        self.route = Some(route);
    }

    pub fn available(&mut self, backend: &dyn ScreenSamplerBackend) -> bool {
        self.route(backend).is_available()
    }

    pub fn unavailable_reason(
        &mut self,
        backend: &dyn ScreenSamplerBackend,
    ) -> Option<ScreenSamplerUnavailableReason> {
        self.route(backend).unavailable_reason()
    }

    pub fn tracking(&self) -> bool {
        self.tracking
    }

    pub fn portal_busy(&self) -> bool {
        self.portal_busy
    }

    /// Samples a 7×7 row-major patch around `global`; returns empty unless the active route is `Grab`.
    pub fn sample(
        &mut self,
        backend: &dyn ScreenSamplerBackend,
        global: ScreenPoint,
    ) -> Vec<TagColour> {
        if self.route(backend) != ScreenSamplerRoute::Grab {
            return Vec::new();
        }
        let patch = backend.sample_patch(global);
        let mut cells = Vec::with_capacity(SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE);
        for row in &patch {
            for &colour in row {
                cells.push(TagColour::rgb(colour.r, colour.g, colour.b));
            }
        }
        cells
    }

    /// Starts an xdg-desktop-portal pick request; delivers ordered events via `on_event`.
    pub fn pick_from_portal(
        &mut self,
        backend: &mut dyn ScreenSamplerBackend,
        mut on_event: impl FnMut(PortalEvent),
    ) {
        if self.portal_busy {
            return;
        }
        match self.route(backend) {
            ScreenSamplerRoute::Portal => {}
            ScreenSamplerRoute::Grab => {
                on_event(PortalEvent::Failed(PortalFailure::PortalNotInUse));
                return;
            }
            ScreenSamplerRoute::Unavailable(reason) => {
                on_event(PortalEvent::Failed(PortalFailure::Unavailable(reason)));
                return;
            }
        }
        self.portal_busy = true;
        on_event(PortalEvent::BusyChanged(true));
        if let Err(message) = backend.start_portal_pick() {
            self.fail_portal_call(message, on_event);
        }
    }

    /// Handles the xdg-desktop-portal `Request::Response` signal (`0` picked, `1` cancelled, `2` failed).
    ///
    /// Emits `Picked`/`Failed` while `portal_busy()` is still `true`, then clears `portal_busy()`.
    pub fn answer_portal(
        &mut self,
        response: u32,
        red: f64,
        green: f64,
        blue: f64,
        mut on_event: impl FnMut(PortalEvent),
    ) {
        if !self.portal_busy {
            return;
        }
        if response == 0 {
            let channel = |v: f64| (v * 255.0).round().clamp(0.0, 255.0) as u8;
            let colour = TagColour::rgb(channel(red), channel(green), channel(blue));
            on_event(PortalEvent::Picked(colour));
        } else if response != 1 {
            on_event(PortalEvent::Failed(PortalFailure::DesktopFailed));
        }
        self.portal_busy = false;
        on_event(PortalEvent::BusyChanged(false));
    }

    /// Reports a portal D-Bus transport error while a request is in flight.
    pub fn fail_portal_call(
        &mut self,
        message: impl Into<String>,
        mut on_event: impl FnMut(PortalEvent),
    ) {
        if !self.portal_busy {
            return;
        }
        on_event(PortalEvent::Failed(PortalFailure::Transport(
            message.into(),
        )));
        self.portal_busy = false;
        on_event(PortalEvent::BusyChanged(false));
    }

    pub fn start_tracking(&mut self, backend: &mut dyn ScreenSamplerBackend) {
        self.stop_tracking(backend);
        self.tracking = true;
        self.holds_pointer = false;
        self.regrabbing = false;
        self.regrab_tries = 0;
        self.take_pointer(backend);
    }

    pub fn stop_tracking(&mut self, backend: &mut dyn ScreenSamplerBackend) {
        if !self.tracking {
            return;
        }
        self.regrabbing = false;
        backend.set_pointer_grab(false);
        self.holds_pointer = false;
        self.tracking = false;
    }

    /// Advances the pointer regrab retry loop; stops retrying after [`REGRAB_MAX_TRIES`].
    pub fn on_regrab_tick(&mut self, backend: &mut dyn ScreenSamplerBackend) {
        if !self.regrabbing {
            return;
        }
        self.regrab_tries += 1;
        self.take_pointer(backend);
        if self.regrab_tries >= REGRAB_MAX_TRIES {
            self.regrabbing = false;
        }
    }

    fn take_pointer(&mut self, backend: &mut dyn ScreenSamplerBackend) {
        if !self.tracking || self.holds_pointer {
            return;
        }
        self.holds_pointer = backend.set_pointer_grab(true);
        if self.holds_pointer {
            self.regrabbing = false;
        } else if !self.regrabbing && self.regrab_tries < REGRAB_MAX_TRIES {
            self.regrabbing = true;
        }
    }
}
