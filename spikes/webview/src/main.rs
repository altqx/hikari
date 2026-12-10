mod bridge;
mod fixtures;
mod platform;
mod protocol;
mod snapshot;
mod webview_host;

use bridge::{GrantSet, InitPayload, IpcEnvelope, ThemeTokens, handle_rpc, reply_script};
use fixtures::{FixtureDir, PLUGIN_ID};
use gpui::{
    App, AppContext, Bounds, Context, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, RenderImage, Styled, Window, WindowBounds, WindowOptions, canvas, div, img, px, rgb,
    size,
};
use platform::{DisplaySupport, current_os_release, detect_support, xwayland_relaunch_command};
use raw_window_handle::HasWindowHandle;
use snapshot::FlickerStats;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};
use webview_host::WebViewHost;

struct CliOptions {
    self_test: bool,
    naive_swap: bool,
    park_offscreen: bool,
    no_hide_menu: bool,
    simulate_wayland: bool,
    simulate_almalinux9: bool,
}

impl CliOptions {
    fn from_args() -> Self {
        let args: Vec<String> = std::env::args().collect();
        Self {
            self_test: args.iter().any(|a| a == "--self-test"),
            naive_swap: args.iter().any(|a| a == "--naive-swap"),
            park_offscreen: args.iter().any(|a| a == "--park-offscreen"),
            no_hide_menu: args.iter().any(|a| a == "--no-hide-menu"),
            simulate_wayland: args.iter().any(|a| a == "--simulate-wayland"),
            simulate_almalinux9: args.iter().any(|a| a == "--simulate-almalinux9"),
        }
    }
}

struct SnapshotUpdate {
    image: Option<Arc<RenderImage>>,
    capture_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SelfTestStage {
    Idle,
    WaitNormalPage,
    PushTheme,
    ResizeSweep(u32),
    OverlayCycles { remaining: u32, opening: bool },
    WaitHostilePage,
    Done,
}

struct SpikeApp {
    _fixtures: FixtureDir,
    support: DisplaySupport,
    host: Rc<RefCell<Option<WebViewHost>>>,
    last_panel_bounds: Rc<RefCell<Option<Bounds<Pixels>>>>,
    ipc_rx: Receiver<IpcEnvelope>,
    snap_tx: Sender<SnapshotUpdate>,
    snap_rx: Receiver<SnapshotUpdate>,
    grants: GrantSet,
    theme: ThemeTokens,
    dock_width: f32,
    menu_open: bool,
    naive_swap: bool,
    park_offscreen: bool,
    no_hide_menu: bool,
    zorder_logged: bool,
    open_probe_logged: bool,
    close_probe_logged: bool,
    focus_checked: bool,
    self_test_passed: bool,
    snapshot_pending: bool,
    hide_native_after_paint: bool,
    snapshot_painted_frames: u32,
    snapshot: Option<Arc<RenderImage>>,
    clear_snapshot_after_frames: u32,
    flicker: FlickerStats,
    resize_samples_us: Vec<u64>,
    shortcuts_received: Vec<String>,
    test_reports: BTreeMap<String, (bool, String)>,
    status_line: String,
    stage: SelfTestStage,
    stage_started: Instant,
    scale_factor: f32,
}

impl SpikeApp {
    fn new(opts: &CliOptions, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let fixtures = FixtureDir::create().expect("create fixture dir");
        if let Some(specs) = window.gpu_specs() {
            println!(
                "GPU_SPECS: device={} is_software={} driver={} info={}",
                specs.device_name, specs.is_software_emulated, specs.driver_name, specs.driver_info
            );
        } else {
            println!("GPU_SPECS: none");
        }

        let raw_handle = HasWindowHandle::window_handle(window)
            .ok()
            .map(|h| h.as_raw());
        let os_release = if opts.simulate_almalinux9 {
            Some("ID=\"almalinux\"\nVERSION_ID=\"9.5\"\n".to_string())
        } else {
            current_os_release()
        };
        let support = if opts.simulate_wayland {
            DisplaySupport::NeedsX11 {
                reason: "Simulated native Wayland session".to_string(),
            }
        } else {
            detect_support(
                os_release.as_deref(),
                raw_handle,
                std::env::var_os("WAYLAND_DISPLAY").is_some(),
            )
        };
        println!("DISPLAY_SUPPORT: {support:?}");

        let (ipc_tx, ipc_rx) = mpsc::channel();
        let (snap_tx, snap_rx) = mpsc::channel();
        let theme = ThemeTokens::dark_default();
        let grants = GrantSet::from_methods(["api.version", "document.line_count", "settings.get"]);

        let dock_width = 420.0;
        let initial_bounds = Bounds {
            origin: gpui::point(px(600.0), px(40.0)),
            size: size(px(dock_width), px(640.0)),
        };

        let host_cell: Rc<RefCell<Option<WebViewHost>>> = Rc::new(RefCell::new(None));
        let status_line = match &support {
            DisplaySupport::ReadyX11 | DisplaySupport::ReadyWindows => {
                let init_payload = InitPayload {
                    plugin_id: PLUGIN_ID.to_string(),
                    locale: "en-US".to_string(),
                    theme: theme.clone(),
                };
                match WebViewHost::create(
                    window,
                    PLUGIN_ID.to_string(),
                    fixtures.plugin_root().to_path_buf(),
                    "panel.html",
                    &init_payload,
                    ipc_tx,
                    initial_bounds,
                ) {
                    Ok(mut wv) => {
                        wv.set_park_offscreen(opts.park_offscreen);
                        *host_cell.borrow_mut() = Some(wv);
                        "Web view ready".to_string()
                    }
                    Err(err) => {
                        eprintln!("WEBVIEW_ERROR: {err}");
                        format!("Web view failed: {err}")
                    }
                }
            }
            DisplaySupport::NeedsX11 { .. } => "This panel needs X11".to_string(),
            DisplaySupport::DisabledAlmaLinux9 => {
                "Web view panels disabled on AlmaLinux 9".to_string()
            }
            DisplaySupport::Unsupported(msg) => msg.clone(),
        };

        let stage = if opts.self_test {
            SelfTestStage::WaitNormalPage
        } else {
            SelfTestStage::Idle
        };

        let scale_factor = window.scale_factor();

        let close_host = Rc::clone(&host_cell);
        window.on_window_should_close(cx, move |_window, _cx| {
            *close_host.borrow_mut() = None;
            true
        });

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                let keep_going = this.update(cx, |app, cx| {
                    app.tick(cx);
                    if app.stage == SelfTestStage::Done {
                        *app.host.borrow_mut() = None;
                        false
                    } else {
                        true
                    }
                });
                match keep_going {
                    Ok(true) => {}
                    Ok(false) => {
                        let passed = this
                            .read_with(cx, |app, _| app.self_test_passed)
                            .unwrap_or(false);
                        cx.update(|cx| cx.quit());
                        if !passed {
                            std::process::exit(1);
                        }
                        break;
                    }
                    Err(_) => break,
                }
            }
        })
        .detach();

        Self {
            _fixtures: fixtures,
            support,
            host: host_cell,
            last_panel_bounds: Rc::new(RefCell::new(None)),
            ipc_rx,
            snap_tx,
            snap_rx,
            grants,
            theme,
            dock_width,
            menu_open: false,
            naive_swap: opts.naive_swap,
            park_offscreen: opts.park_offscreen,
            no_hide_menu: opts.no_hide_menu,
            zorder_logged: false,
            open_probe_logged: false,
            close_probe_logged: false,
            focus_checked: false,
            self_test_passed: true,
            snapshot_pending: false,
            hide_native_after_paint: false,
            snapshot_painted_frames: 0,
            snapshot: None,
            clear_snapshot_after_frames: 0,
            flicker: FlickerStats::default(),
            resize_samples_us: Vec::new(),
            shortcuts_received: Vec::new(),
            test_reports: BTreeMap::new(),
            status_line,
            stage,
            stage_started: Instant::now(),
            scale_factor,
        }
    }

    fn pump_platform_events() {
        #[cfg(target_os = "linux")]
        {
            if gtk::is_initialized() {
                while gtk::events_pending() {
                    gtk::main_iteration_do(false);
                }
            }
        }
    }

    fn open_overlay_menu(&mut self, cx: &mut Context<Self>) {
        if self.menu_open || self.snapshot_pending {
            return;
        }
        if let Some(host) = self.host.borrow().as_ref() {
            self.snapshot_pending = true;
            let tx = self.snap_tx.clone();
            host.capture_snapshot(self.scale_factor, move |image, capture_us| {
                let _ = tx.send(SnapshotUpdate { image, capture_us });
            });
        } else {
            self.menu_open = true;
        }
        cx.notify();
    }

    fn close_overlay_menu(&mut self, cx: &mut Context<Self>) {
        if !self.menu_open && !self.snapshot_pending && !self.hide_native_after_paint {
            return;
        }
        self.menu_open = false;
        self.snapshot_pending = false;
        self.hide_native_after_paint = false;
        if let Some(host) = self.host.borrow_mut().as_mut() {
            host.set_visible(true);
        }
        self.clear_snapshot_after_frames = if self.naive_swap { 0 } else { 2 };
        if self.naive_swap {
            self.snapshot = None;
        }
        cx.notify();
    }

    fn probe_x11_flicker(&mut self, is_open: bool) {
        #[cfg(target_os = "linux")]
        {
            let bounds = *self.last_panel_bounds.borrow();
            let x_win = self.host.borrow().as_ref().map(|h| h.parent_x_window);
            if let (Some(b), Some(win)) = (bounds, x_win) {
                let s = self.scale_factor;
                let x = (f32::from(b.origin.x) * s).round() as i16;
                let y = (f32::from(b.origin.y) * s).round() as i16;
                let w = (f32::from(b.size.width) * s).round().max(1.0) as u16;
                let h = (f32::from(b.size.height) * s).round().max(1.0) as u16;
                if let Some((rgb, blank)) = snapshot::sample_x11_center_rgb(win, x, y, w, h) {
                    if is_open {
                        self.flicker.open_probed += 1;
                        if blank {
                            self.flicker.open_flicker_frames += 1;
                            if self.flicker.open_flicker_frames <= 3 {
                                println!("FLICKER_SAMPLE_OPEN: rgb={rgb:?}");
                            }
                        }
                    } else {
                        self.flicker.close_probed += 1;
                        if blank {
                            self.flicker.close_flicker_frames += 1;
                            if self.flicker.close_flicker_frames <= 3 {
                                println!("FLICKER_SAMPLE_CLOSE: rgb={rgb:?}");
                            }
                        }
                    }
                }
            }
        }
        #[cfg(target_os = "windows")]
        {
            let bounds = *self.last_panel_bounds.borrow();
            let hwnd = self.host.borrow().as_ref().map(|h| h.parent_hwnd);
            if let (Some(b), Some(hwnd)) = (bounds, hwnd) {
                let s = self.scale_factor;
                let x = (f32::from(b.origin.x) * s).round() as i32;
                let y = (f32::from(b.origin.y) * s).round() as i32;
                let w = (f32::from(b.size.width) * s).round().max(1.0) as i32;
                let h = (f32::from(b.size.height) * s).round().max(1.0) as i32;
                if let Some((rgb, blank)) = snapshot::sample_win32_center_rgb(hwnd, x, y, w, h) {
                    if is_open {
                        if !self.open_probe_logged {
                            self.open_probe_logged = true;
                            println!("FIRST_OPEN_PROBE_RGB: rgb={rgb:?} blank={blank}");
                        }
                        self.flicker.open_probed += 1;
                        if blank {
                            self.flicker.open_flicker_frames += 1;
                            if self.flicker.open_flicker_frames <= 3 {
                                println!("FLICKER_SAMPLE_OPEN: rgb={rgb:?}");
                            }
                        }
                    } else {
                        if !self.close_probe_logged {
                            self.close_probe_logged = true;
                            println!("FIRST_CLOSE_PROBE_RGB: rgb={rgb:?} blank={blank}");
                        }
                        self.flicker.close_probed += 1;
                        if blank {
                            self.flicker.close_flicker_frames += 1;
                            if self.flicker.close_flicker_frames <= 3 {
                                println!("FLICKER_SAMPLE_CLOSE: rgb={rgb:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        Self::pump_platform_events();

        if self.clear_snapshot_after_frames > 0 {
            self.clear_snapshot_after_frames -= 1;
            if self.clear_snapshot_after_frames == 0 && !self.menu_open {
                self.snapshot = None;
            }
            cx.notify();
        }

        if self.hide_native_after_paint {
            if self.snapshot_painted_frames >= 2 {
                self.hide_native_after_paint = false;
                self.menu_open = true;
                if !self.no_hide_menu {
                    if let Some(host) = self.host.borrow_mut().as_mut() {
                        let _ = host.focus_parent();
                        host.set_visible(false);
                    }
                }
                Self::pump_platform_events();
                self.probe_x11_flicker(true);
            }
            cx.notify();
        }

        if self.menu_open && !self.zorder_logged && self.snapshot_painted_frames >= 3 {
            self.zorder_logged = true;
            #[cfg(target_os = "windows")]
            {
                let bounds = *self.last_panel_bounds.borrow();
                let hwnd = self.host.borrow().as_ref().map(|h| h.parent_hwnd);
                if let (Some(b), Some(hwnd)) = (bounds, hwnd) {
                    let s = self.scale_factor;
                    let mx = ((f32::from(b.origin.x) + f32::from(b.size.width) - 160.0) * s).round()
                        as i32;
                    let my = ((f32::from(b.origin.y) + 45.0) * s).round() as i32;
                    if let Some((rgb, _)) = snapshot::sample_win32_patch_rgb(hwnd, mx, my) {
                        println!(
                            "ZORDER_MENU_RGB: rgb={rgb:?} hide_native={}",
                            !self.no_hide_menu
                        );
                    }
                }
            }
        }

        while let Ok(update) = self.snap_rx.try_recv() {
            let center_rgb = update.image.as_deref().and_then(snapshot::image_center_rgb);
            let non_blank = center_rgb.is_some_and(|(r, g, b)| !snapshot::is_blank_rgb(r, g, b));
            if self.flicker.capture_samples_us.is_empty() {
                println!("FIRST_SNAPSHOT_CENTER_RGB: {center_rgb:?} non_blank={non_blank}");
            }
            self.flicker.record_capture(update.capture_us, non_blank);
            self.snapshot_pending = false;
            self.snapshot = update.image;
            self.snapshot_painted_frames = 0;
            if self.naive_swap {
                self.menu_open = true;
                if !self.no_hide_menu {
                    if let Some(host) = self.host.borrow_mut().as_mut() {
                        let _ = host.focus_parent();
                        host.set_visible(false);
                    }
                }
                Self::pump_platform_events();
                self.probe_x11_flicker(true);
            } else {
                self.hide_native_after_paint = true;
            }
            cx.notify();
        }

        while let Ok(env) = self.ipc_rx.try_recv() {
            match env {
                IpcEnvelope::Rpc { id, method, params } => {
                    let reply = handle_rpc(&self.grants, id, &method, &params);
                    if let Some(host) = self.host.borrow().as_ref() {
                        host.evaluate_script(&reply_script(&reply));
                    }
                }
                IpcEnvelope::Shortcut {
                    key,
                    ctrl,
                    shift,
                    alt,
                } => {
                    let label = format!(
                        "{}{}{}{}",
                        if ctrl { "Ctrl+" } else { "" },
                        if shift { "Shift+" } else { "" },
                        if alt { "Alt+" } else { "" },
                        key
                    );
                    self.shortcuts_received.push(label.clone());
                    self.status_line = format!("Shortcut forwarded: {label}");
                    cx.notify();
                }
                IpcEnvelope::TestReport {
                    name,
                    passed,
                    detail,
                } => {
                    println!("TEST_REPORT: {name} passed={passed} detail={detail}");
                    self.test_reports.insert(name, (passed, detail));
                    cx.notify();
                }
            }
        }

        self.advance_self_test(cx);
    }

    fn advance_self_test(&mut self, cx: &mut Context<Self>) {
        match self.stage.clone() {
            SelfTestStage::Idle | SelfTestStage::Done => {}
            SelfTestStage::WaitNormalPage => {
                let ready = self.test_reports.contains_key("preload_theme_and_locale")
                    && self.test_reports.contains_key("rpc_granted")
                    && self.test_reports.contains_key("rpc_ungranted_denied");
                if ready || self.stage_started.elapsed() > Duration::from_secs(10) {
                    if !self.focus_checked {
                        self.focus_checked = true;
                        if let Some(host) = self.host.borrow().as_ref() {
                            let focus_wv = host.focus();
                            let focus_parent = host.focus_parent();
                            println!(
                                "FOCUS_ROUNDTRIP: webview_focus_ok={} parent_focus_ok={}",
                                focus_wv.is_ok(),
                                focus_parent.is_ok()
                            );
                        }
                    }
                    self.stage = SelfTestStage::PushTheme;
                    self.stage_started = Instant::now();
                    self.theme = ThemeTokens::light_default();
                    if let Some(host) = self.host.borrow().as_ref() {
                        host.push_theme(&self.theme);
                    }
                    cx.notify();
                }
            }
            SelfTestStage::PushTheme => {
                if self.test_reports.contains_key("live_theme_push")
                    || self.stage_started.elapsed() > Duration::from_secs(5)
                {
                    self.stage = SelfTestStage::ResizeSweep(0);
                    self.stage_started = Instant::now();
                }
            }
            SelfTestStage::ResizeSweep(step) => {
                if step < 20 {
                    let t0 = Instant::now();
                    self.dock_width = 320.0 + ((step % 10) as f32) * 18.0;
                    cx.notify();
                    self.resize_samples_us.push(t0.elapsed().as_micros() as u64);
                    self.stage = SelfTestStage::ResizeSweep(step + 1);
                } else {
                    self.dock_width = 420.0;
                    self.stage = SelfTestStage::OverlayCycles {
                        remaining: 20,
                        opening: true,
                    };
                    self.stage_started = Instant::now();
                    cx.notify();
                }
            }
            SelfTestStage::OverlayCycles { remaining, opening } => {
                if remaining == 0 {
                    if let Some(host) = self.host.borrow().as_ref() {
                        host.load_plugin_path(PLUGIN_ID, "hostile.html");
                    }
                    self.stage = SelfTestStage::WaitHostilePage;
                    self.stage_started = Instant::now();
                    cx.notify();
                    return;
                }
                if opening {
                    if !self.menu_open && !self.snapshot_pending && !self.hide_native_after_paint {
                        self.open_overlay_menu(cx);
                    } else if self.menu_open {
                        if !self.zorder_logged && self.snapshot_painted_frames < 4 {
                            cx.notify();
                        } else {
                            self.stage = SelfTestStage::OverlayCycles {
                                remaining,
                                opening: false,
                            };
                        }
                    } else if self.stage_started.elapsed() > Duration::from_secs(10) {
                        self.stage = SelfTestStage::OverlayCycles {
                            remaining: 0,
                            opening: false,
                        };
                    }
                } else {
                    self.close_overlay_menu(cx);
                    Self::pump_platform_events();
                    self.flicker.cycles += 1;
                    self.probe_x11_flicker(false);
                    self.stage = SelfTestStage::OverlayCycles {
                        remaining: remaining - 1,
                        opening: true,
                    };
                }
            }
            SelfTestStage::WaitHostilePage => {
                let hostile_keys = [
                    "hostile_inline_script_blocked",
                    "hostile_fetch_blocked",
                    "hostile_remote_img_blocked",
                    "hostile_window_open_blocked",
                    "hostile_traversal_blocked",
                    "hostile_ungranted_rpc_blocked",
                    "hostile_navigation_blocked",
                ];
                let all_done = hostile_keys
                    .iter()
                    .all(|k| self.test_reports.contains_key(*k));
                if all_done || self.stage_started.elapsed() > Duration::from_secs(10) {
                    self.self_test_passed = self.print_self_test_summary();
                    self.stage = SelfTestStage::Done;
                }
            }
        }
    }

    fn print_self_test_summary(&self) -> bool {
        let (nav_blocked, popups_blocked) = self
            .host
            .borrow()
            .as_ref()
            .map(|h| {
                (
                    h.blocked_navigations.load(Ordering::Relaxed),
                    h.blocked_popups.load(Ordering::Relaxed),
                )
            })
            .unwrap_or((0, 0));
        let ctrl_s = self
            .shortcuts_received
            .iter()
            .any(|s| s.eq_ignore_ascii_case("Ctrl+s"));
        let esc = self
            .shortcuts_received
            .iter()
            .any(|s| s.eq_ignore_ascii_case("Escape"));
        let ctrl_z_leaked = self
            .shortcuts_received
            .iter()
            .any(|s| s.eq_ignore_ascii_case("Ctrl+z"));
        let mut sorted_resize = self.resize_samples_us.clone();
        sorted_resize.sort_unstable();
        let median_resize_us = sorted_resize
            .get(sorted_resize.len() / 2)
            .copied()
            .unwrap_or(0);
        println!("=== SELF_TEST_SUMMARY ===");
        println!(
            "RESIZE_SWEEP: steps={} median_us={median_resize_us} max_us={}",
            self.resize_samples_us.len(),
            sorted_resize.last().copied().unwrap_or(0)
        );
        println!(
            "SHORTCUTS: received={:?} ctrl_s={ctrl_s} esc={esc} ctrl_z_in_input_blocked={}",
            self.shortcuts_received, !ctrl_z_leaked
        );
        println!(
            "SECURITY_COUNTERS: blocked_navigations={nav_blocked} blocked_popups={popups_blocked}"
        );
        println!(
            "OVERLAY_FLICKER: mode={} cycles={} non_blank_snapshots={}/{} median_capture_us={} max_capture_us={} gap_frames={} open_flicker={}/{} close_flicker={}/{}",
            if self.park_offscreen {
                "present-before-park"
            } else if self.naive_swap {
                "naive-unmap"
            } else {
                "present-before-unmap"
            },
            self.flicker.cycles,
            self.flicker.snapshot_non_blank,
            self.flicker.capture_samples_us.len(),
            self.flicker.median_capture_us(),
            self.flicker.max_capture_us(),
            self.flicker.gap_frames,
            self.flicker.open_flicker_frames,
            self.flicker.open_probed,
            self.flicker.close_flicker_frames,
            self.flicker.close_probed,
        );
        let mut all_ok = ctrl_s && esc && !ctrl_z_leaked && nav_blocked >= 1;
        for (name, (passed, detail)) in &self.test_reports {
            println!(
                "REPORT: {name}: {} ({detail})",
                if *passed { "PASS" } else { "FAIL" }
            );
            if !passed {
                all_ok = false;
            }
        }
        println!(
            "SELF_TEST_OVERALL: {}",
            if all_ok { "PASS" } else { "FAIL" }
        );
        all_ok
    }

    fn render_fallback(&self, cx: &mut Context<Self>) -> impl IntoElement {
        match &self.support {
            DisplaySupport::NeedsX11 { reason } => div()
                .size_full()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_3()
                .p_4()
                .bg(rgb(0x22242e))
                .text_color(rgb(0xeceff4))
                .child("This panel needs X11")
                .child(div().text_color(rgb(0x9aa3b2)).child(reason.clone()))
                .child(
                    div()
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .bg(rgb(0x2563eb))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .child("Restart on XWayland")
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|_this, _event, _window, cx| {
                                if let Ok(exe) = std::env::current_exe() {
                                    let args: Vec<_> = std::env::args_os().skip(1).collect();
                                    let _ = xwayland_relaunch_command(&exe, &args).spawn();
                                    cx.quit();
                                }
                            }),
                        ),
                ),
            DisplaySupport::DisabledAlmaLinux9 => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .bg(rgb(0x22242e))
                .text_color(rgb(0x9aa3b2))
                .child("Web view panels are disabled on AlmaLinux 9."),
            DisplaySupport::Unsupported(msg) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .p_4()
                .bg(rgb(0x22242e))
                .text_color(rgb(0x9aa3b2))
                .child(msg.clone()),
            _ => div().size_full(),
        }
    }
}

impl Render for SpikeApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.scale_factor = window.scale_factor();
        let host = Rc::clone(&self.host);
        let bounds_cell = Rc::clone(&self.last_panel_bounds);
        let is_ready = matches!(
            self.support,
            DisplaySupport::ReadyX11 | DisplaySupport::ReadyWindows
        );
        let native_hidden = self.host.borrow().as_ref().is_some_and(|h| !h.is_visible());
        if self.snapshot.is_some() {
            self.snapshot_painted_frames = self.snapshot_painted_frames.saturating_add(1);
        }
        if is_ready && native_hidden && self.snapshot.is_none() {
            self.flicker.gap_frames += 1;
        }

        let dock_panel = if is_ready {
            let snapshot_layer = self
                .snapshot
                .clone()
                .map(|image| img(image).size_full().absolute().top_0().left_0());
            div()
                .relative()
                .w(px(self.dock_width))
                .h_full()
                .border_l_1()
                .border_color(rgb(0x343846))
                .bg(rgb(0x181920))
                .children(snapshot_layer)
                .child(
                    canvas(
                        |_bounds, _window, _cx| (),
                        move |bounds, (), _window, _cx| {
                            *bounds_cell.borrow_mut() = Some(bounds);
                            if let Some(h) = host.borrow_mut().as_mut() {
                                h.sync_bounds(bounds);
                            }
                        },
                    )
                    .size_full(),
                )
        } else {
            div()
                .w(px(self.dock_width))
                .h_full()
                .border_l_1()
                .border_color(rgb(0x343846))
                .child(self.render_fallback(cx))
        };

        let menu_overlay = self.menu_open.then(|| {
            div()
                .absolute()
                .top(px(38.0))
                .right(px(40.0))
                .w(px(260.0))
                .p_3()
                .rounded_md()
                .bg(rgb(0x282b36))
                .border_1()
                .border_color(rgb(0x6aa6ff))
                .text_color(rgb(0xeceff4))
                .flex()
                .flex_col()
                .gap_2()
                .child("GPUI Menu Overlay (covering web view)")
                .child("Frozen snapshot stays underneath")
                .child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(rgb(0x3b4252))
                        .cursor_pointer()
                        .child("Close menu")
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _ev, _window, cx| this.close_overlay_menu(cx)),
                        ),
                )
        });

        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x181920))
            .text_color(rgb(0xeceff4))
            .child(
                div()
                    .h(px(40.0))
                    .w_full()
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .bg(rgb(0x22242e))
                    .border_b_1()
                    .border_color(rgb(0x343846))
                    .child(format!("HikariSub WebView Spike — {}", self.status_line))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0x343846))
                                    .cursor_pointer()
                                    .child(if self.menu_open {
                                        "Close Menu"
                                    } else {
                                        "Open Menu"
                                    })
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _ev, _window, cx| {
                                            if this.menu_open {
                                                this.close_overlay_menu(cx);
                                            } else {
                                                this.open_overlay_menu(cx);
                                            }
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0x343846))
                                    .cursor_pointer()
                                    .child("Toggle Theme")
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _ev, _window, cx| {
                                            this.theme = if this.theme.dark {
                                                ThemeTokens::light_default()
                                            } else {
                                                ThemeTokens::dark_default()
                                            };
                                            if let Some(h) = this.host.borrow().as_ref() {
                                                h.push_theme(&this.theme);
                                            }
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_1()
                                    .rounded_sm()
                                    .bg(rgb(0x5c2b29))
                                    .cursor_pointer()
                                    .child("Load Hostile Page")
                                    .on_mouse_down(
                                        gpui::MouseButton::Left,
                                        cx.listener(|this, _ev, _window, _cx| {
                                            if let Some(h) = this.host.borrow().as_ref() {
                                                h.load_plugin_path(PLUGIN_ID, "hostile.html");
                                            }
                                        }),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .w_full()
                    .flex()
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .p_4()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child("GPUI Main Workspace")
                            .child(format!("Dock width: {:.0}px", self.dock_width))
                            .child(format!("Shortcuts: {:?}", self.shortcuts_received))
                            .child(format!(
                                "Overlay swaps: {} (median {} us, gap {}, open flicker {}/{}, close flicker {}/{})",
                                self.flicker.cycles,
                                self.flicker.median_capture_us(),
                                self.flicker.gap_frames,
                                self.flicker.open_flicker_frames,
                                self.flicker.open_probed,
                                self.flicker.close_flicker_frames,
                                self.flicker.close_probed,
                            )),
                    )
                    .child(dock_panel),
            )
            .children(menu_overlay)
    }
}

fn main() {
    let opts = CliOptions::from_args();
    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(1040.0), px(700.0)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| SpikeApp::new(&opts, window, cx)),
        )
        .detach();
        cx.activate(true);
    });
}
