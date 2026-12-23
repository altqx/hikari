mod plain;

use hikari_plugin_protocol::{
    PanelArea, PluginApiBridge, PluginRpcError, TrustTier, WebViewPanelSpec,
};
use hikari_webview_core::{
    DisplaySupport, LogicalRect, SessionEvent, ThemeTokens, WebViewBackend, WebViewCallbacks,
    WebViewPanelSession,
};
use hikari_webview_wry::WryWebViewBackend;
use raw_window_handle::RawWindowHandle;
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::net::{TcpListener, UdpSocket};
use std::path::PathBuf;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

struct LineCount;

impl PluginApiBridge for LineCount {
    fn dispatch_rpc(
        &self,
        _plugin_id: &str,
        method: &str,
        _params: Value,
    ) -> Result<Value, PluginRpcError> {
        match method {
            "lines.count" => Ok(json!({ "count": 2 })),
            other => Err(PluginRpcError::unknown_operation(other)),
        }
    }
}

/// Needs a display and the system's web view: set `HIKARI_TEST_REAL_WEBVIEW` to run it.
/// On Linux also set `NO_AT_BRIDGE=1`: ATK's bridge crashes where it can't reach the accessibility bus.
/// One test, because GTK and WebView2 stay on the thread that started them.
#[test]
fn a_real_web_view_opens_a_panel_only_with_its_limits() {
    if std::env::var_os("HIKARI_TEST_REAL_WEBVIEW").is_none() {
        return;
    }
    let parent = window::open();
    a_view_without_limits_is_found_out(parent);
    a_panel_page_opens_but_reaches_no_network_downloads_or_devices(parent);
}

struct Panel<'a> {
    parent: RawWindowHandle,
    backend: &'a dyn WebViewBackend,
    session: WebViewPanelSession,
    data_folder: PathBuf,
    sender: mpsc::Sender<String>,
    receiver: mpsc::Receiver<String>,
    keys: Vec<String>,
}

impl<'a> Panel<'a> {
    fn new(parent: RawWindowHandle, backend: &'a dyn WebViewBackend, root: PathBuf) -> Self {
        let (sender, receiver) = mpsc::channel();
        let theme = ThemeTokens::dark_default();
        let data_folder = root.with_extension("data");
        let session = WebViewPanelSession::new(spec(root), window::SUPPORT, None, theme, "en-US");
        Self {
            parent,
            backend,
            session,
            data_folder,
            sender,
            receiver,
            keys: Vec::new(),
        }
    }

    fn show(&mut self) {
        let mut start = self.backend.begin_start(&self.data_folder);
        let deadline = Instant::now() + Duration::from_secs(60);
        while let Some(false) = start.as_mut().map(|start| start.poll().unwrap()) {
            assert!(Instant::now() < deadline, "the engine never started");
            window::pump();
            std::thread::sleep(Duration::from_millis(1));
        }
        let bounds = LogicalRect::new(0.0, 0.0, 400.0, 300.0);
        let request = self
            .session
            .request_view(bounds, self.backend, &self.data_folder, &LineCount)
            .unwrap();
        let sender = self.sender.clone();
        let callbacks = WebViewCallbacks {
            on_ipc: Arc::new(move |raw| drop(sender.send(raw))),
            ..WebViewCallbacks::default()
        };
        let created = self
            .backend
            .create_child(self.parent, request.config.clone(), callbacks);
        self.session.take_view(request, created, &LineCount, None);
        assert_eq!(self.session.load_error(), None);
    }

    fn next_event(&mut self) -> SessionEvent {
        let started = Instant::now();
        let deadline = started + Duration::from_secs(60);
        loop {
            assert!(Instant::now() < deadline, "the page never answered");
            self.backend.pump_events();
            window::pump();
            let raw = self.receiver.recv_timeout(Duration::from_millis(10));
            let event = raw.ok().and_then(|raw| {
                eprintln!("after {:?}: {raw}", started.elapsed());
                self.session
                    .handle_ipc_raw(&raw, Instant::now(), &LineCount)
            });
            if let Some(SessionEvent::Shortcut(pressed)) = &event {
                self.keys.push(pressed.key.clone());
            }
            if let Some(event @ (SessionEvent::PanelMessage(_) | SessionEvent::LimitsChecked(_))) =
                event
            {
                return event;
            }
        }
    }
}

fn panel_folder(name: &str) -> PathBuf {
    let folder = format!("hikari-panel-{name}-{}", std::process::id());
    let root = std::env::temp_dir().join(folder);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("panel.html"),
        "<!doctype html><body><script src=\"page.js\"></script>",
    )
    .unwrap();
    root
}

fn a_view_without_limits_is_found_out(parent: RawWindowHandle) {
    let backend = plain::PlainBackend::default();
    let root = panel_folder("plain");
    let mut panel = Panel::new(parent, &backend, root.clone());
    panel.show();
    assert_eq!(panel.next_event(), SessionEvent::LimitsChecked(false));
    panel.session.close(&LineCount, None);
    let _ = std::fs::remove_dir_all(&root);
}

fn a_panel_page_opens_but_reaches_no_network_downloads_or_devices(parent: RawWindowHandle) {
    let tcp = ["hint", "request", "relay", "navigation"].map(|name| {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        (name, listener)
    });
    let udp = UdpSocket::bind("127.0.0.1:0").unwrap();
    udp.set_nonblocking(true).unwrap();
    let mut ports = json!({ "datagram": udp.local_addr().unwrap().port() });
    for (name, listener) in &tcp {
        ports[*name] = json!(listener.local_addr().unwrap().port());
    }

    let download = format!("hikari-panel-page-{}.txt", std::process::id());
    let root = panel_folder("page");
    let script = include_str!("page.js");
    std::fs::write(
        root.join("page.js"),
        format!("const PORTS = {ports};\nconst DOWNLOAD = '{download}';\n{script}"),
    )
    .unwrap();

    let mut panel = Panel::new(parent, &WryWebViewBackend, root.clone());
    let started = Instant::now();
    panel.show();
    assert_eq!(panel.next_event(), SessionEvent::LimitsChecked(true));
    eprintln!("the limits check took {:?}", started.elapsed());
    panel.session.open_checked_page(&LineCount, None);
    let SessionEvent::PanelMessage(report) = panel.next_event() else {
        panic!("the limits were checked twice");
    };
    #[cfg(target_os = "linux")]
    {
        panel.session.focus_webview().unwrap();
        assert_ne!(window::focused(), window::id_of(parent));
        panel.session.focus_parent().unwrap();
        assert_eq!(window::focused(), window::id_of(parent));

        let another = window::open();
        panel.session.focus_webview().unwrap();
        for next in [another, parent] {
            panel.backend.pump_events();
            window::focus(next);
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let others = [another, parent].map(window::id_of);
        while others.contains(&window::focused()) {
            assert!(
                Instant::now() < deadline,
                "the page never got the keyboard back"
            );
            panel.backend.pump_events();
        }
    }
    panel.session.close(&LineCount, None);
    let _ = std::fs::remove_dir_all(&root);
    let mut stored = std::fs::read_dir(&panel.data_folder).unwrap();
    assert!(
        stored.next().is_some(),
        "the engine stored its data elsewhere"
    );
    let _ = std::fs::remove_dir_all(&panel.data_folder);

    assert_eq!(panel.keys, ["Escape"], "the page used the first one itself");
    assert_eq!(
        report,
        json!({ "before": [1, "", ""], "microphone": "refused", "lines": 2 })
    );
    for (name, listener) in &tcp {
        let reached = listener.accept().map(|(_, from)| from);
        assert_eq!(
            reached.unwrap_err().kind(),
            ErrorKind::WouldBlock,
            "{name} was reached"
        );
    }
    assert_eq!(
        udp.recv(&mut [0; 1500]).unwrap_err().kind(),
        ErrorKind::WouldBlock
    );
    let home = std::env::home_dir().unwrap();
    assert!(!home.join("Downloads").join(download).exists());
}

fn spec(plugin_root: PathBuf) -> WebViewPanelSpec {
    WebViewPanelSpec {
        plugin_id: "com.example.board".into(),
        panel_id: "board".into(),
        dock_id: "plugin:com.example.board/board".into(),
        title: "Board".into(),
        icon: None,
        area: PanelArea::Right,
        minimum_size: (220, 100),
        entry: "panel.html".into(),
        plugin_root,
        version: "1.0.0".into(),
        trust: TrustTier::Unrestricted,
    }
}

#[cfg(target_os = "linux")]
mod window {
    use super::*;
    use raw_window_handle::XlibWindowHandle;
    use x11rb::connection::Connection as _;
    use x11rb::protocol::xproto::{
        ConnectionExt as _, CreateWindowAux, InputFocus, MapState, WindowClass,
    };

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
        let deadline = Instant::now() + Duration::from_secs(10);
        let state = || {
            let attributes = connection.get_window_attributes(id).unwrap();
            attributes.reply().unwrap().map_state
        };
        while state() != MapState::VIEWABLE {
            assert!(Instant::now() < deadline, "the window never showed");
        }
        std::mem::forget(connection);
        RawWindowHandle::Xlib(XlibWindowHandle::new(id.into()))
    }

    pub fn id_of(window: RawWindowHandle) -> u32 {
        match window {
            RawWindowHandle::Xlib(window) => window.window.try_into().unwrap(),
            other => panic!("not an X11 window: {other:?}"),
        }
    }

    pub fn focus(window: RawWindowHandle) {
        let (connection, _) = x11rb::connect(None).unwrap();
        connection
            .set_input_focus(InputFocus::PARENT, id_of(window), x11rb::CURRENT_TIME)
            .unwrap()
            .check()
            .unwrap();
    }

    pub fn focused() -> u32 {
        let (connection, _) = x11rb::connect(None).unwrap();
        let focus = connection.get_input_focus().unwrap();
        focus.reply().unwrap().focus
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
