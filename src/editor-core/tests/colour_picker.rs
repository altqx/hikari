use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_editor_core::{
    Channels, ColourPickerState, PointerButton, PointerButtons, PointerEventKind, PortalEvent,
    PortalFailure, REGRAB_MAX_TRIES, SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect,
    ScreenSamplerBackend, ScreenSamplerRoute, ScreenSamplerState, ScreenSamplerUnavailableReason,
    ScreenSize, TagColour, ass_colour_text, colour_to_html, hsl_to_hsv, hsl_to_rgb, hsv_to_hsl,
    hsv_to_rgb, html_to_colour, move_to_pointer_origin, rgb_to_hsl, rgb_to_hsv, route_for,
};
use hikari_settings::{FileStorage, MemoryStorage, Settings, ids};

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-editor-core-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct MockBackend {
    platform: String,
    wayland_session: bool,
    portal_available: bool,
    available_rect: ScreenRect,
    cursor: ScreenPoint,
    grab_granted: bool,
    grab_calls: Vec<bool>,
    portal_requests: usize,
    patch: Box<dyn Fn(ScreenPoint) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE]>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self {
            platform: "xcb".into(),
            wayland_session: false,
            portal_available: false,
            available_rect: ScreenRect::new(0, 0, 1280, 720),
            cursor: ScreenPoint::new(0, 0),
            grab_granted: true,
            grab_calls: Vec::new(),
            portal_requests: 0,
            patch: Box::new(|_| [[TagColour::default(); SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE]),
        }
    }
}

impl ScreenSamplerBackend for MockBackend {
    fn platform_name(&self) -> &str {
        &self.platform
    }

    fn is_wayland_session(&self) -> bool {
        self.wayland_session
    }

    fn portal_offers_pick_color(&self) -> bool {
        self.portal_available
    }

    fn sample_patch(
        &self,
        global: ScreenPoint,
    ) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
        (self.patch)(global)
    }

    fn available_geometry_at(&self, _global: ScreenPoint) -> ScreenRect {
        self.available_rect
    }

    fn cursor_position(&self) -> ScreenPoint {
        self.cursor
    }

    fn set_pointer_grab(&mut self, grab: bool) -> bool {
        self.grab_calls.push(grab);
        !grab || self.grab_granted
    }

    fn start_portal_pick(&mut self) -> Result<(), String> {
        self.portal_requests += 1;
        Ok(())
    }
}

// parity: LegacyColourSpace.Fixtures
#[test]
fn legacy_colour_space_fixtures() {
    assert_eq!(hsl_to_rgb(171, 255, 128), Channels::new(0, 0, 255));
    assert_eq!(hsl_to_rgb(10, 0, 77), Channels::new(77, 77, 77));
    assert_eq!(hsv_to_rgb(255, 255, 200), Channels::new(200, 0, 0));
    assert_eq!(hsv_to_rgb(43, 255, 255), Channels::new(255, 255, 0));
    assert_eq!(rgb_to_hsv(0, 0, 0), Channels::new(0, 255, 0));
    assert_eq!(rgb_to_hsl(0, 0, 255), Channels::new(170, 255, 127));
    assert_eq!(rgb_to_hsv(0, 0, 255), Channels::new(170, 255, 255));
    assert_eq!(rgb_to_hsv(255, 128, 0), Channels::new(21, 255, 255));
    assert_eq!(hsv_to_hsl(170, 255, 255), Channels::new(170, 255, 127));
    assert_eq!(hsl_to_hsv(170, 255, 127), Channels::new(170, 255, 254));
    assert_eq!(colour_to_html(255, 128, 0), "#FF8000");
    assert_eq!(html_to_colour(" #ff8000\t"), Channels::new(255, 128, 0));
    assert_eq!(html_to_colour("#f80"), Channels::new(255, 136, 0));
    assert_eq!(html_to_colour("#ff800"), Channels::default());
    assert_eq!(html_to_colour("#-1+f00"), Channels::new(255, 15, 0));
    assert_eq!(html_to_colour("0x0000"), Channels::default());
    assert_eq!(
        ass_colour_text(TagColour::rgba_ass(255, 128, 0, 0x80), false, false),
        "&H0080FF&"
    );
}

// parity: ColourPickerTest::switchClicksIsAPersistedOption
#[test]
fn switch_clicks_is_a_persisted_option() {
    let dir = TempDir::new("colour-switch-clicks");
    {
        let mut store = Settings::new(FileStorage::open(&dir.path));
        let mut picker = ColourPickerState::load_from(&store);
        assert!(!picker.switch_clicks(&store));
        let gen0 = picker.switch_clicks_generation();
        picker.set_switch_clicks(&mut store, true);
        assert_eq!(picker.switch_clicks_generation(), gen0 + 1);
        assert!(store.boolean(ids::COLOUR_PICKER_SWITCH_CLICKS));
        assert!(store.storage_mut().flush());
    }
    let mut again = Settings::new(FileStorage::open(&dir.path));
    let mut picker = ColourPickerState::load_from(&again);
    assert!(picker.switch_clicks(&again));
    let gen0 = picker.switch_clicks_generation();
    let changed = std::rc::Rc::new(std::cell::Cell::new(false));
    let flag = changed.clone();
    again.set_observer(move |def| {
        if def.id == ids::COLOUR_PICKER_SWITCH_CLICKS {
            flag.set(true);
        }
    });
    again.reset_all();
    if changed.get() {
        picker.on_setting_changed(ids::COLOUR_PICKER_SWITCH_CLICKS);
    }
    assert!(!picker.switch_clicks(&again));
    assert!(picker.switch_clicks_generation() > gen0);
}

// parity: ColourPickerTest::simplePickerRecentEditsTheOptionText
#[test]
fn simple_picker_recent_edits_the_option_text() {
    let mut store = Settings::new(MemoryStorage::default());
    store
        .set(
            ids::COLOUR_PICKER_RECENT_COLOURS,
            "&H000000FF& &H0000FF00& &H00FF0000&",
        )
        .unwrap();
    let mut picker = ColourPickerState::load_from(&store);
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 255, 0));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        "&H0000FF00& &H000000FF& &H00FF0000&"
    );
    assert_eq!(picker.recent()[0].g, 255);

    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 255));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        "&H00FF0000& &H0000FF00& &H000000FF&"
    );

    store.set(ids::COLOUR_PICKER_RECENT_COLOURS, "").unwrap();
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgba_ass(1, 2, 3, 4));
    assert_eq!(store.text(ids::COLOUR_PICKER_RECENT_COLOURS), "&H04030201&");

    store
        .set(
            ids::COLOUR_PICKER_RECENT_COLOURS,
            "  &H000000FF&   &H04030201&  ",
        )
        .unwrap();
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgba_ass(1, 2, 3, 4));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        "&H04030201& &H000000FF&"
    );

    let full: Vec<String> = (0u8..32).map(|i| format!("&H000000{i:02X}&")).collect();
    store
        .set(ids::COLOUR_PICKER_RECENT_COLOURS, full.join(" "))
        .unwrap();
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 0));
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        full.join(" ")
    );
    assert_eq!(picker.recent()[31].r, 0x1f);

    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0x10, 0, 0));
    let mut moved = full.clone();
    let item = moved.remove(16);
    moved.insert(0, item);
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        moved.join(" ")
    );

    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 0x7f));
    let text = store.text(ids::COLOUR_PICKER_RECENT_COLOURS);
    assert_eq!(text.matches(' ').count(), 31);
    assert!(text.starts_with("&H007F0000& &H00000010& &H00000000&"));
    assert!(!text.contains("&H0000001F&"));
    assert!(!text.contains("  "));

    picker.opened(&store, "1");
    picker.add_recent_from_simple_picker(&mut store, TagColour::rgb(0, 0, 0x1e));
    assert_eq!(picker.recent()[0].b, 0x1e);
    assert_eq!(
        store.text(ids::COLOUR_PICKER_RECENT_COLOURS),
        picker.store_to_string()
    );
}

// parity: ColourPickerTest::conversionsAreTheLegacyOnes
#[test]
fn conversions_are_the_legacy_ones() {
    assert_eq!(rgb_to_hsv(255, 128, 0), Channels::new(21, 255, 255));
    assert_eq!(rgb_to_hsl(255, 128, 0), Channels::new(21, 255, 127));
    assert_eq!(hsv_to_rgb(171, 255, 128), Channels::new(0, 0, 128));
    assert_eq!(hsv_to_hsl(170, 255, 255), Channels::new(170, 255, 127));
    assert_eq!(hsl_to_hsv(170, 255, 127), Channels::new(170, 255, 254));
    assert_eq!(html_to_colour(" #f80 "), Channels::new(255, 136, 0));
    assert_eq!(colour_to_html(255, 128, 0), "#FF8000");
    assert_eq!(
        ass_colour_text(TagColour::rgba_ass(255, 128, 0, 0x80), false, false),
        "&H0080FF&"
    );
}

// parity: ColourPickerTest::routesFollowThePlatform
#[test]
fn routes_follow_the_platform() {
    assert_eq!(route_for("xcb", false, false), ScreenSamplerRoute::Grab);
    assert_eq!(route_for("windows", false, false), ScreenSamplerRoute::Grab);
    assert_eq!(
        route_for("offscreen", true, false),
        ScreenSamplerRoute::Grab
    );
    assert_eq!(route_for("wayland", true, true), ScreenSamplerRoute::Portal);
    assert_eq!(route_for("xcb", true, true), ScreenSamplerRoute::Portal);
    assert_eq!(
        route_for("xcb", true, false),
        ScreenSamplerRoute::Unavailable(ScreenSamplerUnavailableReason::NoPortalInWaylandSession)
    );
    let none = route_for("wayland-egl", true, false);
    assert!(!none.is_available());
    assert_eq!(
        none.unavailable_reason(),
        Some(ScreenSamplerUnavailableReason::NoPortalInWaylandSession)
    );

    let mut backend = MockBackend {
        patch: Box::new(|_| [[TagColour::rgb(255, 0, 0); SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE]),
        ..MockBackend::default()
    };
    let mut sampler = ScreenSamplerState::new();
    sampler.set_route(ScreenSamplerRoute::Grab);
    assert_eq!(sampler.sample(&backend, ScreenPoint::new(0, 0)).len(), 49);

    let gen0 = sampler.route_generation();
    sampler.set_route(route_for("wayland", true, false));
    assert_eq!(sampler.route_generation(), gen0 + 1);
    assert!(!sampler.available(&backend));
    assert_eq!(
        sampler.unavailable_reason(&backend),
        Some(ScreenSamplerUnavailableReason::NoPortalInWaylandSession)
    );
    assert!(sampler.sample(&backend, ScreenPoint::new(0, 0)).is_empty());

    let mut failures = Vec::new();
    sampler.pick_from_portal(&mut backend, |e| {
        if let PortalEvent::Failed(f) = e {
            failures.push(f);
        }
    });
    assert_eq!(
        failures,
        vec![PortalFailure::Unavailable(
            ScreenSamplerUnavailableReason::NoPortalInWaylandSession
        )]
    );
    assert!(!sampler.portal_busy());

    sampler.set_route(ScreenSamplerRoute::Grab);
    sampler.pick_from_portal(&mut backend, |e| {
        if let PortalEvent::Failed(f) = e {
            failures.push(f);
        }
    });
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[1], PortalFailure::PortalNotInUse);
    assert!(!sampler.portal_busy());
}

// parity: ColourPickerTest::portalAnswersBeforeTheRequestIsOver
#[test]
fn portal_answers_before_the_request_is_over() {
    let mut backend = MockBackend {
        platform: "wayland".into(),
        wayland_session: true,
        portal_available: true,
        ..MockBackend::default()
    };
    let mut sampler = ScreenSamplerState::new();
    sampler.set_route(route_for("wayland", true, true));

    let mut events = Vec::new();
    sampler.pick_from_portal(&mut backend, |e| events.push(e));
    assert_eq!(backend.portal_requests, 1);
    assert!(sampler.portal_busy());
    sampler.pick_from_portal(&mut backend, |e| events.push(e));
    assert_eq!(backend.portal_requests, 1);

    let mut busy_during_picked = false;
    sampler.answer_portal(0, 1.0, 0.5, 0.0, |e| {
        if matches!(e, PortalEvent::Picked(_)) {
            busy_during_picked = true;
        }
        events.push(e);
    });
    assert!(busy_during_picked);
    assert_eq!(
        events,
        vec![
            PortalEvent::BusyChanged(true),
            PortalEvent::Picked(TagColour::rgba_ass(255, 128, 0, 0)),
            PortalEvent::BusyChanged(false),
        ]
    );
    assert!(!sampler.portal_busy());
    sampler.answer_portal(0, 0.0, 0.0, 0.0, |e| events.push(e));
    assert_eq!(events.len(), 3);

    events.clear();
    sampler.pick_from_portal(&mut backend, |e| events.push(e));
    sampler.answer_portal(1, 0.0, 0.0, 0.0, |e| events.push(e));
    assert_eq!(
        events,
        vec![
            PortalEvent::BusyChanged(true),
            PortalEvent::BusyChanged(false)
        ]
    );

    events.clear();
    sampler.pick_from_portal(&mut backend, |e| events.push(e));
    sampler.answer_portal(2, 0.0, 0.0, 0.0, |e| events.push(e));
    assert_eq!(
        events,
        vec![
            PortalEvent::BusyChanged(true),
            PortalEvent::Failed(PortalFailure::DesktopFailed),
            PortalEvent::BusyChanged(false),
        ]
    );

    events.clear();
    sampler.pick_from_portal(&mut backend, |e| events.push(e));
    sampler.fail_portal_call("No such interface", |e| events.push(e));
    assert_eq!(
        events,
        vec![
            PortalEvent::BusyChanged(true),
            PortalEvent::Failed(PortalFailure::Transport("No such interface".into())),
            PortalEvent::BusyChanged(false),
        ]
    );
    assert_eq!(backend.portal_requests, 4);
}

// parity: ColourPickerTest::theRouteOfThisSession
#[test]
fn the_route_of_this_session() {
    let wayland_env = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
        || std::env::var("XDG_SESSION_TYPE")
            .map(|v| v.eq_ignore_ascii_case("wayland"))
            .unwrap_or(false);
    let backend = MockBackend {
        platform: if wayland_env { "wayland" } else { "xcb" }.into(),
        wayland_session: wayland_env,
        portal_available: false,
        ..MockBackend::default()
    };
    let mut sampler = ScreenSamplerState::new();
    let route = sampler.route(&backend);
    if wayland_env {
        assert!(
            route == ScreenSamplerRoute::Portal
                || (!route.is_available() && route.unavailable_reason().is_some())
        );
    } else {
        assert_eq!(route, ScreenSamplerRoute::Grab);
    }
}

// parity: ColourPickerTest::theScreenRouteReadsThePixelsAroundThePoint
#[test]
fn the_screen_route_reads_the_pixels_around_the_point() {
    let window_origin = ScreenPoint::new(100, 100);
    let inside = ScreenPoint::new(40, 30);
    let global = ScreenPoint::new(window_origin.x + inside.x, window_origin.y + inside.y);

    let backend = MockBackend {
        patch: Box::new(move |pt| {
            let mut grid = [[TagColour::default(); SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE];
            for (row, line) in grid.iter_mut().enumerate() {
                for (col, cell) in line.iter_mut().enumerate() {
                    let gx = pt.x + col as i32 - 3 - window_origin.x;
                    let gy = pt.y + row as i32 - 3 - window_origin.y;
                    *cell = TagColour::rgb((gx % 256) as u8, (gy % 256) as u8, 77);
                }
            }
            grid
        }),
        ..MockBackend::default()
    };

    let mut sampler = ScreenSamplerState::new();
    let cells = sampler.sample(&backend, global);
    assert_eq!(cells.len(), 49);
    assert_eq!(cells[24].b, 77);
    for row in 0..7 {
        for col in 0..7 {
            let cell = cells[row * 7 + col];
            assert_eq!(cell.b, 77);
            assert_eq!(cell.r, (inside.x + col as i32 - 3) as u8);
            assert_eq!(cell.g, (inside.y + row as i32 - 3) as u8);
        }
    }
}

// parity: ColourPickerTest::moveToPointerFollowsLegacy
#[test]
fn move_to_pointer_follows_legacy() {
    let area = ScreenRect::new(10, 20, 1280, 720);
    let frame = ScreenSize::new(120, 90);

    assert_eq!(
        move_to_pointer_origin(area, frame, ScreenPoint::new(area.x + 200, area.y + 100)),
        ScreenPoint::new(area.x + 200 - frame.width / 2, area.y + 115)
    );
    assert_eq!(
        move_to_pointer_origin(area, frame, ScreenPoint::new(area.x + 3, area.y + 100)).x,
        area.x
    );
    assert_eq!(
        move_to_pointer_origin(
            area,
            frame,
            ScreenPoint::new(area.x + area.width - 2, area.y + 100)
        )
        .x,
        area.x + area.width - frame.width
    );
    let py = area.y + area.height - 20;
    assert_eq!(
        move_to_pointer_origin(area, frame, ScreenPoint::new(area.x + 200, py)).y,
        py + 15 - frame.height - 30
    );
    let tall = ScreenSize::new(120, area.height - 40);
    assert_eq!(
        move_to_pointer_origin(area, tall, ScreenPoint::new(area.x + 200, area.y + 30)).y,
        area.y + area.height - tall.height
    );
}

// parity: ColourPickerTest::trackingReportsThePointer
#[test]
fn tracking_reports_the_pointer() {
    let mut backend = MockBackend::default();
    let mut sampler = ScreenSamplerState::new();
    let window = ScreenRect::new(50, 60, 120, 90);

    assert!(sampler.start_tracking(&mut backend, window, true, false));
    assert!(sampler.tracking());

    let (ev0, consumed0) = sampler.on_pointer_event(
        PointerEventKind::Move,
        ScreenPoint::new(-20, 200),
        PointerButton::None,
        PointerButtons::NONE,
    );
    let ev0 = ev0.unwrap();
    assert!(consumed0);
    assert_eq!(ev0.kind, PointerEventKind::Move);
    assert_eq!(ev0.global, ScreenPoint::new(30, 260));
    assert!(!ev0.inside);

    let (ev1, consumed1) = sampler.on_pointer_event(
        PointerEventKind::Release,
        ScreenPoint::new(10, 10),
        PointerButton::Right,
        PointerButtons::NONE,
    );
    let ev1 = ev1.unwrap();
    assert!(consumed1);
    assert_eq!(ev1.kind, PointerEventKind::Release);
    assert_eq!(ev1.button, PointerButton::Right);
    assert!(ev1.inside);

    assert!(sampler.start_tracking(&mut backend, window, true, true));
    let (ev2, consumed2) = sampler.on_pointer_event(
        PointerEventKind::Press,
        ScreenPoint::new(10, 10),
        PointerButton::Left,
        PointerButtons::LEFT,
    );
    let ev2 = ev2.unwrap();
    assert!(!consumed2);
    assert_eq!(ev2.buttons, PointerButtons::LEFT);
    assert!(ev2.inside);

    let (ev3, consumed3) = sampler.on_pointer_event(
        PointerEventKind::Move,
        ScreenPoint::new(500, 10),
        PointerButton::None,
        PointerButtons::LEFT,
    );
    let ev3 = ev3.unwrap();
    assert!(consumed3);
    assert!(!ev3.inside);

    sampler.stop_tracking(&mut backend);
    assert!(!sampler.tracking());
    let (ev4, consumed4) = sampler.on_pointer_event(
        PointerEventKind::Move,
        ScreenPoint::new(-5, -5),
        PointerButton::None,
        PointerButtons::NONE,
    );
    assert!(ev4.is_none());
    assert!(!consumed4);
}

// parity: ColourPickerTest::theGrabWaitsForTheWindowToBeExposed
#[test]
fn the_grab_waits_for_the_window_to_be_exposed() {
    let mut backend = MockBackend::default();
    let mut sampler = ScreenSamplerState::new();
    let window = ScreenRect::new(50, 60, 120, 90);

    assert!(sampler.start_tracking(&mut backend, window, false, true));
    assert!(sampler.tracking());
    assert!(backend.grab_calls.is_empty());
    assert!(!sampler.holds_pointer());

    sampler.on_window_exposed(&mut backend, window);
    assert!(sampler.holds_pointer());
    assert_eq!(backend.grab_calls, vec![true]);
    assert!(!sampler.regrabbing());

    let mut count = backend.grab_calls.len();
    sampler.on_window_exposed(&mut backend, window);
    count += 1;
    assert_eq!(backend.grab_calls.len(), count);
    sampler.on_window_activated(&mut backend);
    count += 1;
    assert_eq!(backend.grab_calls.len(), count);

    backend.cursor = ScreenPoint::new(window.x + window.width / 2, window.y + window.height / 2);
    sampler.on_window_leave(&mut backend);
    assert_eq!(backend.grab_calls.len(), count);

    backend.cursor = ScreenPoint::new(window.x + window.width + 40, window.y + window.height + 40);
    sampler.on_window_leave(&mut backend);
    count += 1;
    assert_eq!(backend.grab_calls.len(), count);
    sampler.on_window_enter();
    assert_eq!(backend.grab_calls.len(), count);
    assert_eq!(backend.grab_calls.last(), Some(&true));

    sampler.stop_tracking(&mut backend);
    assert!(!sampler.holds_pointer());
    assert_eq!(backend.grab_calls.len(), count + 1);
    assert_eq!(backend.grab_calls.last(), Some(&false));

    backend.grab_calls.clear();
    backend.grab_granted = false;
    assert!(sampler.start_tracking(&mut backend, window, true, true));
    assert_eq!(backend.grab_calls, vec![true]);
    assert!(!sampler.holds_pointer());
    assert!(sampler.regrabbing());
    for _ in 0..3 {
        sampler.on_regrab_tick(&mut backend);
    }
    assert!(backend.grab_calls.len() > 1);
    assert!(sampler.regrabbing());

    backend.grab_granted = true;
    sampler.on_regrab_tick(&mut backend);
    assert!(sampler.holds_pointer());
    assert!(!sampler.regrabbing());
    sampler.stop_tracking(&mut backend);

    backend.grab_calls.clear();
    backend.grab_granted = false;
    assert!(sampler.start_tracking(&mut backend, window, true, false));
    assert!(sampler.regrabbing());
    while sampler.regrabbing() {
        sampler.on_regrab_tick(&mut backend);
    }
    let true_tries = backend.grab_calls.iter().filter(|&&g| g).count() as u32;
    assert!(true_tries > REGRAB_MAX_TRIES);
    let (ev, _) = sampler.on_pointer_event(
        PointerEventKind::Move,
        ScreenPoint::new(-20, 200),
        PointerButton::None,
        PointerButtons::NONE,
    );
    assert!(ev.is_some());
    assert!(sampler.tracking());
    assert!(!sampler.holds_pointer());
    sampler.stop_tracking(&mut backend);
}
