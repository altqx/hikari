use hikari_plugin_protocol::{
    PanelArea, PluginApiBridge, PluginRpcError, TrustTier, WebViewPanelSpec,
};
use hikari_webview_core::{
    DisplaySupport, LimitsProof, LogicalRect, SessionEvent, ThemeTokens, WebViewBackend,
    WebViewCallbacks, WebViewCreateConfig, WebViewHandle, WebViewPanelSession,
};
use hikari_webview_wry::WryWebViewBackend;
use raw_window_handle::RawWindowHandle;
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

struct NoApi;
impl PluginApiBridge for NoApi {
    fn dispatch_rpc(&self, _: &str, method: &str, _: Value) -> Result<Value, PluginRpcError> {
        Err(PluginRpcError::unknown_operation(method))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    New,
    Old,
}

/// Waits for the engine inside `create_child`, like #2484.
struct WithoutBackgroundStart;

impl WebViewBackend for WithoutBackgroundStart {
    fn name(&self) -> &'static str {
        WryWebViewBackend.name()
    }
    fn uses_https_scheme(&self) -> bool {
        WryWebViewBackend.uses_https_scheme()
    }
    fn create_child(
        &self,
        parent: RawWindowHandle,
        config: WebViewCreateConfig,
        callbacks: WebViewCallbacks,
    ) -> Result<Box<dyn WebViewHandle>, String> {
        WryWebViewBackend.create_child(parent, config, callbacks)
    }
    fn limits_proof(&self) -> &LimitsProof {
        WryWebViewBackend.limits_proof()
    }
}

#[derive(Debug, Default)]
struct Opened {
    engine: Duration,
    blocked: Duration,
    checked: Option<Duration>,
    painted: Duration,
}

fn open(parent: RawWindowHandle, root: &Path, way: Way) -> (WebViewPanelSession, Opened) {
    let backend: &dyn WebViewBackend = match way {
        Way::New => &WryWebViewBackend,
        Way::Old => &WithoutBackgroundStart,
    };
    let (tx, rx) = mpsc::channel::<String>();
    let spec = WebViewPanelSpec {
        plugin_id: "com.example.board".into(),
        panel_id: "board".into(),
        dock_id: "plugin:com.example.board/board".into(),
        title: "Board".into(),
        icon: None,
        area: PanelArea::Right,
        minimum_size: (220, 100),
        entry: "panel.html".into(),
        plugin_root: root.to_path_buf(),
        version: "1.0.0".into(),
        trust: TrustTier::Unrestricted,
    };
    let mut session = WebViewPanelSession::new(
        spec,
        window::SUPPORT,
        None,
        ThemeTokens::dark_default(),
        "en-US",
    );
    let show = |session: &mut WebViewPanelSession| {
        let tx = tx.clone();
        let callbacks = WebViewCallbacks {
            on_ipc: Arc::new(move |raw| drop(tx.send(raw))),
            ..WebViewCallbacks::default()
        };
        let bounds = LogicalRect::new(0.0, 0.0, 400.0, 300.0);
        let request = session.request_view(bounds, backend, &NoApi).unwrap();
        let created = backend.create_child(parent, request.config.clone(), callbacks);
        session.take_view(request, created, &NoApi, None);
        assert_eq!(session.load_error(), None);
    };
    let started = Instant::now();
    let mut opened = Opened::default();
    let blocking = |opened: &mut Opened, work: &mut dyn FnMut()| {
        let before = Instant::now();
        work();
        opened.blocked = opened.blocked.max(before.elapsed());
    };
    let mut start = None;
    blocking(&mut opened, &mut || start = backend.begin_start());
    while let Some(false) = start.as_mut().map(|start| start.poll().unwrap()) {
        blocking(&mut opened, &mut window::pump);
        std::thread::sleep(Duration::from_millis(1));
    }
    opened.engine = started.elapsed();
    blocking(&mut opened, &mut || show(&mut session));
    loop {
        assert!(started.elapsed() < Duration::from_secs(60));
        blocking(&mut opened, &mut || {
            WryWebViewBackend.pump_events();
            window::pump();
        });
        std::thread::sleep(Duration::from_millis(1));
        while let Ok(raw) = rx.try_recv() {
            match session.handle_ipc_raw(&raw, Instant::now(), &NoApi) {
                Some(SessionEvent::LimitsChecked(ok)) => {
                    assert!(ok);
                    opened.checked = Some(started.elapsed());
                    if way == Way::New {
                        session.open_checked_page(&NoApi, None);
                    } else {
                        blocking(&mut opened, &mut || show(&mut session));
                    }
                }
                Some(SessionEvent::PageOpened) => session.reveal(false).unwrap(),
                Some(SessionEvent::PanelMessage(_)) => {
                    opened.painted = started.elapsed();
                    return (session, opened);
                }
                Some(SessionEvent::LimitsCheckStarted) => {}
                other => eprintln!("{other:?}"),
            }
        }
    }
}

fn time_two_panels(parent: RawWindowHandle, root: &Path, way: Way, run: &str) {
    let ms = |time: Duration| time.as_millis();
    let (mut first, checked) = open(parent, root, way);
    let (mut second, direct) = open(parent, root, way);
    println!(
        "{run} {way:?}: engine {}, check done {}, painted {}, longest block {}; second panel painted {}, longest block {} ms",
        ms(checked.engine),
        ms(checked.checked.unwrap_or_default()),
        ms(checked.painted),
        ms(checked.blocked),
        ms(direct.painted),
        ms(direct.blocked),
    );
    second.close(&NoApi, None);
    first.close(&NoApi, None);
    let closed = Instant::now();
    while closed.elapsed() < Duration::from_millis(1500) {
        WryWebViewBackend.pump_events();
        window::pump();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hikari-open-time-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("panel.html"),
        "<!doctype html><body><h1>Board</h1><script src=\"page.js\"></script>",
    )
    .unwrap();
    std::fs::write(
        root.join("page.js"),
        "requestAnimationFrame(() => requestAnimationFrame(() => hikari.postMessage('painted')));",
    )
    .unwrap();
    let parent = window::open();
    match std::env::args().nth(1).as_deref() {
        None => {
            for run in 1..=5 {
                time_two_panels(parent, &root, Way::New, &format!("warm {run}"));
                time_two_panels(parent, &root, Way::Old, &format!("warm {run}"));
            }
        }
        Some("cold-new") => time_two_panels(parent, &root, Way::New, "cold"),
        Some("cold-old") => time_two_panels(parent, &root, Way::Old, "cold"),
        Some(other) => panic!("unknown argument {other}"),
    }
    let _ = std::fs::remove_dir_all(&root);
}

#[cfg(target_os = "linux")]
mod window {
    use super::*;
    use raw_window_handle::XlibWindowHandle;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{ConnectionExt as _, CreateWindowAux, WindowClass};

    pub const SUPPORT: DisplaySupport = DisplaySupport::ReadyX11;

    pub fn open() -> RawWindowHandle {
        let (connection, screen) = x11rb::connect(None).unwrap();
        let root = connection.setup().roots[screen].root;
        let id = connection.generate_id().unwrap();
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                id,
                root,
                0,
                0,
                400,
                300,
                0,
                WindowClass::INPUT_OUTPUT,
                x11rb::COPY_FROM_PARENT,
                &CreateWindowAux::new(),
            )
            .unwrap();
        connection.map_window(id).unwrap().check().unwrap();
        std::mem::forget(connection);
        RawWindowHandle::Xlib(XlibWindowHandle::new(id.into()))
    }

    pub fn pump() {}
}

#[cfg(target_os = "windows")]
mod window {
    use super::*;
    use raw_window_handle::Win32WindowHandle;
    use std::num::NonZeroIsize;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
        WINDOW_EX_STYLE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows::core::w;

    pub const SUPPORT: DisplaySupport = DisplaySupport::ReadyWindows;

    pub fn open() -> RawWindowHandle {
        // SAFETY: "STATIC" is a system window class, and no pointer outlives the call.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("HikariSub panel test"),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                0,
                0,
                400,
                300,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let id = NonZeroIsize::new(window.0 as isize).unwrap();
        RawWindowHandle::Win32(Win32WindowHandle::new(id))
    }

    pub fn pump() {
        let mut message = MSG::default();
        // SAFETY: `message` is a valid MSG for the whole loop, on the thread that owns the window.
        unsafe {
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}
