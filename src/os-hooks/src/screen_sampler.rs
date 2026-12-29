use std::sync::mpsc::{self, Receiver, TryRecvError};

use hikari_editor_core::{
    PointerSample, PortalPickResult, SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect,
    ScreenSamplerBackend, TagColour,
};

/// Result delivered asynchronously by a user-initiated xdg-desktop-portal `PickColor` call.
#[derive(Debug, Clone, PartialEq)]
pub enum PortalPickOutcome {
    Response {
        code: u32,
        red: f64,
        green: f64,
        blue: f64,
    },
    TransportError(String),
}

/// Native L1 implementation of [`ScreenSamplerBackend`] for X11 (`x11rb`), Wayland (`ashpd` portal), and Windows (GDI).
pub struct NativeScreenSampler {
    platform: String,
    wayland_session: bool,
    portal_rx: Option<Receiver<PortalPickOutcome>>,
    #[cfg(target_os = "linux")]
    x11: Option<linux::X11Connection>,
}

impl NativeScreenSampler {
    /// Creates a sampler using explicit platform and session markers.
    pub fn new(platform: impl Into<String>, wayland_session: bool) -> Self {
        Self {
            platform: platform.into(),
            wayland_session,
            portal_rx: None,
            #[cfg(target_os = "linux")]
            x11: None,
        }
    }

    /// Detects the active windowing platform and Wayland session from the runtime environment.
    pub fn from_env() -> Self {
        let (platform, wayland_session) = detect_platform_from_env();
        Self::new(platform, wayland_session)
    }

    /// Polls for a completed user-initiated portal colour pick without blocking.
    pub fn try_take_portal_outcome(&mut self) -> Option<PortalPickOutcome> {
        let rx = self.portal_rx.as_ref()?;
        match rx.try_recv() {
            Ok(outcome) => {
                self.portal_rx = None;
                Some(outcome)
            }
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.portal_rx = None;
                Some(PortalPickOutcome::TransportError(
                    "portal pick worker exited without a response".to_owned(),
                ))
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn x11_connection(&self) -> Option<linux::X11Connection> {
        if let Some(conn) = &self.x11 {
            return Some(conn.clone());
        }
        linux::X11Connection::connect().ok()
    }

    #[cfg(target_os = "linux")]
    fn ensure_x11(&mut self) -> Option<linux::X11Connection> {
        if self.x11.is_none() {
            self.x11 = linux::X11Connection::connect().ok();
        }
        self.x11.clone()
    }
}

impl ScreenSamplerBackend for NativeScreenSampler {
    fn platform_name(&self) -> &str {
        &self.platform
    }

    fn is_wayland_session(&self) -> bool {
        self.wayland_session
    }

    fn portal_offers_pick_color(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            linux::portal_offers_pick_color()
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }

    fn sample_patch(
        &self,
        global: ScreenPoint,
    ) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
        #[cfg(target_os = "linux")]
        {
            if let Some(conn) = self.x11_connection() {
                return conn.sample_patch(global);
            }
            empty_patch()
        }
        #[cfg(windows)]
        {
            win32::sample_patch(global)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = global;
            empty_patch()
        }
    }

    fn available_geometry_at(&self, global: ScreenPoint) -> ScreenRect {
        #[cfg(target_os = "linux")]
        {
            let _ = global;
            if let Some(conn) = self.x11_connection() {
                return conn.root_geometry();
            }
            ScreenRect::default()
        }
        #[cfg(windows)]
        {
            win32::available_geometry_at(global)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = global;
            ScreenRect::default()
        }
    }

    fn cursor_position(&self) -> ScreenPoint {
        #[cfg(target_os = "linux")]
        {
            if let Some(conn) = self.x11_connection() {
                return conn.cursor_position();
            }
            ScreenPoint::default()
        }
        #[cfg(windows)]
        {
            win32::cursor_position()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            ScreenPoint::default()
        }
    }

    fn set_pointer_grab(&mut self, grab: bool) -> bool {
        #[cfg(target_os = "linux")]
        {
            if let Some(conn) = self.ensure_x11() {
                return conn.set_pointer_grab(grab);
            }
            !grab
        }
        #[cfg(windows)]
        {
            let _ = grab;
            true
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            !grab
        }
    }

    fn start_portal_pick(&mut self) -> Result<(), String> {
        #[cfg(target_os = "linux")]
        {
            if self.portal_rx.is_some() {
                return Err("portal colour pick already in progress".to_owned());
            }
            let (tx, rx) = mpsc::channel();
            std::thread::Builder::new()
                .name("hikari-portal-pick-color".to_owned())
                .spawn(move || {
                    let outcome = linux::run_user_initiated_portal_pick();
                    let _ = tx.send(outcome);
                })
                .map_err(|err| err.to_string())?;
            self.portal_rx = Some(rx);
            Ok(())
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = &mut self.portal_rx;
            let _ = mpsc::channel::<PortalPickOutcome>;
            Err("xdg-desktop-portal PickColor is Linux-only".to_owned())
        }
    }

    fn poll_portal_pick(&mut self) -> Option<PortalPickResult> {
        self.try_take_portal_outcome().map(|outcome| match outcome {
            PortalPickOutcome::Response {
                code,
                red,
                green,
                blue,
            } => PortalPickResult::Response {
                code,
                red,
                green,
                blue,
            },
            PortalPickOutcome::TransportError(msg) => PortalPickResult::TransportError(msg),
        })
    }

    fn poll_pointer(&mut self) -> Vec<PointerSample> {
        #[cfg(target_os = "linux")]
        {
            self.ensure_x11()
                .map(|x11| x11.poll_pointer())
                .unwrap_or_default()
        }
        #[cfg(windows)]
        {
            win32::poll_pointer()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            Vec::new()
        }
    }
}

fn empty_patch() -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
    [[TagColour::rgb(0, 0, 0); SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE]
}

fn detect_platform_from_env() -> (String, bool) {
    let wayland_display = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
    let session_type = std::env::var("XDG_SESSION_TYPE").unwrap_or_default();
    let display = std::env::var_os("DISPLAY").is_some_and(|v| !v.is_empty());
    detect_platform(
        cfg!(windows),
        cfg!(target_os = "macos"),
        wayland_display,
        &session_type,
        display,
    )
}

fn detect_platform(
    is_windows: bool,
    is_macos: bool,
    wayland_display: bool,
    xdg_session_type: &str,
    has_x11_display: bool,
) -> (String, bool) {
    if is_windows {
        return ("windows".to_owned(), false);
    }
    if is_macos {
        return ("cocoa".to_owned(), false);
    }
    let wayland_session = wayland_display || xdg_session_type.eq_ignore_ascii_case("wayland");
    let platform = if wayland_display {
        "wayland"
    } else if has_x11_display {
        "xcb"
    } else if wayland_session {
        "wayland"
    } else {
        "xcb"
    };
    (platform.to_owned(), wayland_session)
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ClampedPatch {
    src_x: i32,
    src_y: i32,
    width: usize,
    height: usize,
    dst_x: usize,
    dst_y: usize,
}

#[cfg(any(target_os = "linux", test))]
fn clamp_patch_rect(global: ScreenPoint, screen_w: i32, screen_h: i32) -> Option<ClampedPatch> {
    if screen_w <= 0 || screen_h <= 0 {
        return None;
    }
    let half = (SAMPLE_GRID_SIZE / 2) as i32;
    let want_x0 = global.x.saturating_sub(half);
    let want_y0 = global.y.saturating_sub(half);
    let want_x1 = want_x0.saturating_add(SAMPLE_GRID_SIZE as i32);
    let want_y1 = want_y0.saturating_add(SAMPLE_GRID_SIZE as i32);

    let x0 = want_x0.max(0);
    let y0 = want_y0.max(0);
    let x1 = want_x1.min(screen_w);
    let y1 = want_y1.min(screen_h);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }

    Some(ClampedPatch {
        src_x: x0,
        src_y: y0,
        width: (x1 - x0) as usize,
        height: (y1 - y0) as usize,
        dst_x: (x0 - want_x0) as usize,
        dst_y: (y0 - want_y0) as usize,
    })
}

#[cfg(any(target_os = "linux", test))]
fn extract_channel(pixel: u32, mask: u32) -> u8 {
    if mask == 0 {
        return 0;
    }
    let shift = mask.trailing_zeros();
    let max = mask >> shift;
    let value = (pixel & mask) >> shift;
    if max == 255 {
        value as u8
    } else if max == 0 {
        0
    } else {
        ((u64::from(value) * 255 + u64::from(max) / 2) / u64::from(max)) as u8
    }
}

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Clone, Copy)]
struct PixelLayout {
    bytes_per_pixel: usize,
    row_alignment: usize,
    big_endian: bool,
}

#[cfg(any(target_os = "linux", test))]
fn decode_masked_patch(
    bytes: &[u8],
    layout: PixelLayout,
    clamped: ClampedPatch,
    red_mask: u32,
    green_mask: u32,
    blue_mask: u32,
) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
    let PixelLayout {
        bytes_per_pixel,
        row_alignment,
        big_endian,
    } = layout;
    let mut patch = empty_patch();
    if bytes_per_pixel == 0 || bytes_per_pixel > 4 {
        return patch;
    }
    let stride = (clamped.width * bytes_per_pixel).next_multiple_of(row_alignment.max(1));
    for row in 0..clamped.height {
        for col in 0..clamped.width {
            let offset = row * stride + col * bytes_per_pixel;
            let Some(slice) = bytes.get(offset..offset + bytes_per_pixel) else {
                continue;
            };
            let pixel = if big_endian {
                slice.iter().fold(0u32, |acc, &b| (acc << 8) | u32::from(b))
            } else {
                slice
                    .iter()
                    .enumerate()
                    .fold(0u32, |acc, (i, &b)| acc | (u32::from(b) << (i * 8)))
            };
            patch[clamped.dst_y + row][clamped.dst_x + col] = TagColour::rgb(
                extract_channel(pixel, red_mask),
                extract_channel(pixel, green_mask),
                extract_channel(pixel, blue_mask),
            );
        }
    }
    patch
}

#[cfg(any(windows, test))]
fn decode_bgra_patch(bytes: &[u8]) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
    let mut patch = empty_patch();
    for (row, patch_row) in patch.iter_mut().enumerate() {
        for (col, cell) in patch_row.iter_mut().enumerate() {
            let offset = (row * SAMPLE_GRID_SIZE + col) * 4;
            if let Some(px) = bytes.get(offset..offset + 4) {
                *cell = TagColour::rgb(px[2], px[1], px[0]);
            }
        }
    }
    patch
}

#[cfg(target_os = "linux")]
mod linux {
    use std::sync::Arc;

    use ashpd::desktop::screenshot::ScreenshotProxy;
    use ashpd::desktop::{Color, ResponseError};
    use hikari_editor_core::{PointerSample, SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect, TagColour};
    use x11rb::connection::Connection as _;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        ConnectionExt as _, EventMask, GrabMode, GrabStatus, ImageFormat, ImageOrder, KeyButMask,
        Visualid,
    };
    use x11rb::rust_connection::RustConnection;

    use super::{
        PixelLayout, PortalPickOutcome, clamp_patch_rect, decode_masked_patch, empty_patch,
    };

    #[derive(Clone)]
    pub struct X11Connection {
        conn: Arc<RustConnection>,
        screen_num: usize,
    }

    fn pointer_sample(x: i16, y: i16, held: KeyButMask) -> PointerSample {
        PointerSample {
            position: ScreenPoint::new(i32::from(x), i32::from(y)),
            left: held.contains(KeyButMask::BUTTON1),
            right: held.contains(KeyButMask::BUTTON3),
        }
    }

    impl X11Connection {
        pub fn connect() -> Result<Self, String> {
            let (conn, screen_num) = x11rb::connect(None).map_err(|err| err.to_string())?;
            Ok(Self {
                conn: Arc::new(conn),
                screen_num,
            })
        }

        fn root(&self) -> Option<(u32, u16, u16, Visualid)> {
            let screen = self.conn.setup().roots.get(self.screen_num)?;
            Some((
                screen.root,
                screen.width_in_pixels,
                screen.height_in_pixels,
                screen.root_visual,
            ))
        }

        fn visual_masks(&self, visual_id: Visualid) -> (u32, u32, u32) {
            if let Some(screen) = self.conn.setup().roots.get(self.screen_num) {
                for depth in &screen.allowed_depths {
                    for visual in &depth.visuals {
                        if visual.visual_id == visual_id {
                            return (visual.red_mask, visual.green_mask, visual.blue_mask);
                        }
                    }
                }
            }
            (0x00FF_0000, 0x0000_FF00, 0x0000_00FF)
        }

        fn pixel_layout(&self, depth: u8) -> PixelLayout {
            let setup = self.conn.setup();
            let format = setup.pixmap_formats.iter().find(|fmt| fmt.depth == depth);
            let (bits_per_pixel, scanline_pad) =
                format.map_or((32, 32), |fmt| (fmt.bits_per_pixel, fmt.scanline_pad));
            PixelLayout {
                bytes_per_pixel: usize::from(bits_per_pixel) / 8,
                row_alignment: usize::from(scanline_pad) / 8,
                big_endian: setup.image_byte_order == ImageOrder::MSB_FIRST,
            }
        }

        pub fn root_geometry(&self) -> ScreenRect {
            let Some((_, w, h, _)) = self.root() else {
                return ScreenRect::default();
            };
            ScreenRect::new(0, 0, i32::from(w), i32::from(h))
        }

        pub fn cursor_position(&self) -> ScreenPoint {
            let Some((root, _, _, _)) = self.root() else {
                return ScreenPoint::default();
            };
            let Ok(cookie) = self.conn.query_pointer(root) else {
                return ScreenPoint::default();
            };
            let Ok(reply) = cookie.reply() else {
                return ScreenPoint::default();
            };
            ScreenPoint::new(i32::from(reply.root_x), i32::from(reply.root_y))
        }

        pub fn poll_pointer(&self) -> Vec<PointerSample> {
            let mut samples = Vec::new();
            while let Ok(Some(event)) = self.conn.poll_for_event() {
                let (button, pressed) = match event {
                    Event::ButtonPress(button) => (button, true),
                    Event::ButtonRelease(button) => (button, false),
                    _ => continue,
                };
                let mut sample = pointer_sample(button.root_x, button.root_y, button.state);
                match button.detail {
                    1 => sample.left = pressed,
                    3 => sample.right = pressed,
                    _ => continue,
                }
                samples.push(sample);
            }
            let now = self
                .root()
                .and_then(|(root, ..)| self.conn.query_pointer(root).ok()?.reply().ok());
            samples.extend(now.map(|now| pointer_sample(now.root_x, now.root_y, now.mask)));
            samples
        }

        pub fn set_pointer_grab(&self, grab: bool) -> bool {
            let Some((root, _, _, _)) = self.root() else {
                return !grab;
            };
            if grab {
                let mask =
                    EventMask::POINTER_MOTION | EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE;
                let Ok(cookie) = self.conn.grab_pointer(
                    false,
                    root,
                    mask,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    x11rb::NONE,
                    x11rb::NONE,
                    x11rb::CURRENT_TIME,
                ) else {
                    return false;
                };
                matches!(
                    cookie.reply().map(|reply| reply.status),
                    Ok(GrabStatus::SUCCESS)
                )
            } else {
                let _ = self.conn.ungrab_pointer(x11rb::CURRENT_TIME);
                let _ = self.conn.flush();
                true
            }
        }

        pub fn sample_patch(
            &self,
            global: ScreenPoint,
        ) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
            let Some((root, root_w, root_h, root_visual)) = self.root() else {
                return empty_patch();
            };
            let Some(clamped) = clamp_patch_rect(global, i32::from(root_w), i32::from(root_h))
            else {
                return empty_patch();
            };
            let Ok(src_x) = i16::try_from(clamped.src_x) else {
                return empty_patch();
            };
            let Ok(src_y) = i16::try_from(clamped.src_y) else {
                return empty_patch();
            };
            let Ok(cookie) = self.conn.get_image(
                ImageFormat::Z_PIXMAP,
                root,
                src_x,
                src_y,
                clamped.width as u16,
                clamped.height as u16,
                !0,
            ) else {
                return empty_patch();
            };
            let Ok(reply) = cookie.reply() else {
                return empty_patch();
            };
            let visual_id = if reply.visual != 0 {
                reply.visual
            } else {
                root_visual
            };
            let (r_mask, g_mask, b_mask) = self.visual_masks(visual_id);
            let layout = self.pixel_layout(reply.depth);
            decode_masked_patch(&reply.data, layout, clamped, r_mask, g_mask, b_mask)
        }
    }

    pub fn portal_offers_pick_color() -> bool {
        futures_lite::future::block_on(async {
            match ScreenshotProxy::new().await {
                Ok(proxy) => proxy.version() >= 2,
                Err(_) => false,
            }
        })
    }

    pub fn run_user_initiated_portal_pick() -> PortalPickOutcome {
        futures_lite::future::block_on(async {
            let request = match Color::pick().send().await {
                Ok(request) => request,
                Err(err) => return PortalPickOutcome::TransportError(err.to_string()),
            };
            match request.response() {
                Ok(color) => PortalPickOutcome::Response {
                    code: 0,
                    red: color.red(),
                    green: color.green(),
                    blue: color.blue(),
                },
                Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
                    PortalPickOutcome::Response {
                        code: 1,
                        red: 0.0,
                        green: 0.0,
                        blue: 0.0,
                    }
                }
                Err(ashpd::Error::Response(ResponseError::Other)) => PortalPickOutcome::Response {
                    code: 2,
                    red: 0.0,
                    green: 0.0,
                    blue: 0.0,
                },
                Err(err) => PortalPickOutcome::TransportError(err.to_string()),
            }
        })
    }
}

#[cfg(windows)]
mod win32 {
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;

    use hikari_editor_core::{PointerSample, SAMPLE_GRID_SIZE, ScreenPoint, ScreenRect, TagColour};
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits,
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, ReleaseDC,
        SRCCOPY, SelectObject,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VIRTUAL_KEY, VK_LBUTTON, VK_RBUTTON,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetCursorPos, GetSystemMetrics, SM_SWAPBUTTON,
    };

    use super::{decode_bgra_patch, empty_patch};

    pub fn cursor_position() -> ScreenPoint {
        let mut pt = POINT { x: 0, y: 0 };
        // SAFETY: `pt` is a valid writable `POINT` on the stack.
        let ok = unsafe { GetCursorPos(&mut pt) };
        if ok != 0 {
            ScreenPoint::new(pt.x, pt.y)
        } else {
            ScreenPoint::default()
        }
    }

    /// Whether `button` is down now, and whether it went down since the last call.
    fn button_state(button: VIRTUAL_KEY) -> (bool, bool) {
        // SAFETY: `GetAsyncKeyState` takes a key code by value and only reads input state.
        let state = unsafe { GetAsyncKeyState(i32::from(button)) };
        (state < 0, state & 1 != 0)
    }

    pub fn poll_pointer() -> Vec<PointerSample> {
        // SAFETY: `GetSystemMetrics` takes an index by value and only reads a system setting.
        let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
        let (left, right) = if swapped {
            (VK_RBUTTON, VK_LBUTTON)
        } else {
            (VK_LBUTTON, VK_RBUTTON)
        };
        let position = cursor_position();
        let (left, left_pressed) = button_state(left);
        let (right, right_pressed) = button_state(right);
        let now = PointerSample {
            position,
            left,
            right,
        };
        let clicked = PointerSample {
            position,
            left: left || left_pressed,
            right: right || right_pressed,
        };
        vec![clicked, now]
    }

    pub fn available_geometry_at(global: ScreenPoint) -> ScreenRect {
        let pt = POINT {
            x: global.x,
            y: global.y,
        };
        // SAFETY: `MonitorFromPoint` takes a value `POINT` and returns a monitor handle or null.
        let monitor = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) };
        if monitor.is_null() {
            return ScreenRect::default();
        }
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info.cbSize` is initialized and `info` is valid writable memory.
        let ok = unsafe { GetMonitorInfoW(monitor, &mut info) };
        if ok == 0 {
            return ScreenRect::default();
        }
        let r = info.rcWork;
        ScreenRect::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
    }

    pub fn sample_patch(global: ScreenPoint) -> [[TagColour; SAMPLE_GRID_SIZE]; SAMPLE_GRID_SIZE] {
        let size = SAMPLE_GRID_SIZE as i32;
        let half = size / 2;
        // SAFETY: `GetDC(null)` acquires the virtual desktop device context; released before returning.
        let screen_dc = unsafe { GetDC(ptr::null_mut()) };
        if screen_dc.is_null() {
            return empty_patch();
        }
        // SAFETY: `screen_dc` is a valid non-null HDC; `mem_dc` is deleted before returning.
        let mem_dc = unsafe { CreateCompatibleDC(screen_dc) };
        if mem_dc.is_null() {
            // SAFETY: balances `GetDC(null)` on early return.
            unsafe {
                ReleaseDC(ptr::null_mut(), screen_dc);
            }
            return empty_patch();
        }
        // SAFETY: `screen_dc` is valid; `bitmap` is deleted before returning.
        let bitmap = unsafe { CreateCompatibleBitmap(screen_dc, size, size) };
        if bitmap.is_null() {
            // SAFETY: balances `CreateCompatibleDC` and `GetDC(null)` on early return.
            unsafe {
                DeleteDC(mem_dc);
                ReleaseDC(ptr::null_mut(), screen_dc);
            }
            return empty_patch();
        }
        // SAFETY: `mem_dc` and `bitmap` are valid GDI objects; previous object is restored below.
        let prev = unsafe { SelectObject(mem_dc, bitmap) };
        let mut bytes = [0u8; SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE * 4];
        let mut read_ok = false;
        if !prev.is_null() {
            // SAFETY: copies a 7x7 region from the desktop DC into our 7x7 memory bitmap.
            let blt_ok = unsafe {
                BitBlt(
                    mem_dc,
                    0,
                    0,
                    size,
                    size,
                    screen_dc,
                    global.x.saturating_sub(half),
                    global.y.saturating_sub(half),
                    SRCCOPY | CAPTUREBLT,
                )
            };
            // SAFETY: restores the original bitmap so `bitmap` is unselected before `GetDIBits`.
            unsafe {
                SelectObject(mem_dc, prev);
            }
            if blt_ok != 0 {
                let mut bmi = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: size,
                        biHeight: -size,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                // SAFETY: `bitmap` is unselected and `bytes` fits a 7x7 top-down 32-bit BGRA bitmap.
                let lines = unsafe {
                    GetDIBits(
                        mem_dc,
                        bitmap,
                        0,
                        SAMPLE_GRID_SIZE as u32,
                        bytes.as_mut_ptr().cast::<c_void>(),
                        &mut bmi,
                        DIB_RGB_COLORS,
                    )
                };
                read_ok = lines == size;
            }
        }
        // SAFETY: releases all acquired GDI handles once (`bitmap` is no longer selected in `mem_dc`).
        unsafe {
            DeleteObject(bitmap);
            DeleteDC(mem_dc);
            ReleaseDC(ptr::null_mut(), screen_dc);
        }
        if read_ok {
            decode_bgra_patch(&bytes)
        } else {
            empty_patch()
        }
    }
}

#[cfg(test)]
mod tests {
    use hikari_editor_core::{SAMPLE_GRID_SIZE, ScreenPoint, TagColour};

    use super::{
        ClampedPatch, PixelLayout, clamp_patch_rect, decode_bgra_patch, decode_masked_patch,
        detect_platform,
    };

    #[test]
    fn clamp_patch_rect_clips_near_screen_edges() {
        assert_eq!(
            clamp_patch_rect(ScreenPoint::new(10, 10), 100, 100),
            Some(ClampedPatch {
                src_x: 7,
                src_y: 7,
                width: 7,
                height: 7,
                dst_x: 0,
                dst_y: 0,
            })
        );
        assert_eq!(
            clamp_patch_rect(ScreenPoint::new(0, 0), 100, 100),
            Some(ClampedPatch {
                src_x: 0,
                src_y: 0,
                width: 4,
                height: 4,
                dst_x: 3,
                dst_y: 3,
            })
        );
        assert_eq!(clamp_patch_rect(ScreenPoint::new(500, 500), 100, 100), None);
    }

    #[test]
    fn decode_masked_patch_places_clipped_pixels_at_offset() {
        let clamped = ClampedPatch {
            src_x: 0,
            src_y: 0,
            width: 2,
            height: 2,
            dst_x: 3,
            dst_y: 3,
        };
        let bytes = [
            0x30, 0x20, 0x10, 0x00, 0x60, 0x50, 0x40, 0x00, 0x90, 0x80, 0x70, 0x00, 0xC0, 0xB0,
            0xA0, 0x00,
        ];
        let patch = decode_masked_patch(
            &bytes,
            PixelLayout {
                bytes_per_pixel: 4,
                row_alignment: 4,
                big_endian: false,
            },
            clamped,
            0x00FF_0000,
            0x0000_FF00,
            0x0000_00FF,
        );
        assert_eq!(patch[0][0], TagColour::rgb(0, 0, 0));
        assert_eq!(patch[3][3], TagColour::rgb(0x10, 0x20, 0x30));
        assert_eq!(patch[3][4], TagColour::rgb(0x40, 0x50, 0x60));
        assert_eq!(patch[4][3], TagColour::rgb(0x70, 0x80, 0x90));
        assert_eq!(patch[4][4], TagColour::rgb(0xA0, 0xB0, 0xC0));
    }

    #[test]
    fn rows_of_16_bit_pixels_are_padded_to_the_servers_unit() {
        let clamped = clamp_patch_rect(ScreenPoint::new(10, 10), 100, 100).unwrap();
        let mut bytes = [0u8; 16 * SAMPLE_GRID_SIZE];
        bytes[3 * 16 + 3 * 2..][..2].copy_from_slice(&0xF800_u16.to_le_bytes());
        let layout = PixelLayout {
            bytes_per_pixel: 2,
            row_alignment: 4,
            big_endian: false,
        };
        let patch = decode_masked_patch(&bytes, layout, clamped, 0xF800, 0x07E0, 0x001F);
        for (at, colour) in patch.into_iter().flatten().enumerate() {
            let is_centre = at == 3 * SAMPLE_GRID_SIZE + 3;
            let red = if is_centre { 255 } else { 0 };
            assert_eq!(colour, TagColour::rgb(red, 0, 0), "{at}");
        }
    }

    #[test]
    fn decode_bgra_patch_converts_bgrx_bytes_to_rgb() {
        let mut bytes = [0u8; SAMPLE_GRID_SIZE * SAMPLE_GRID_SIZE * 4];
        let center = (3 * SAMPLE_GRID_SIZE + 3) * 4;
        bytes[center] = 0x11;
        bytes[center + 1] = 0x22;
        bytes[center + 2] = 0x33;
        bytes[center + 3] = 0xFF;
        let patch = decode_bgra_patch(&bytes);
        assert_eq!(patch[3][3], TagColour::rgb(0x33, 0x22, 0x11));
        assert_eq!(patch[0][0], TagColour::rgb(0, 0, 0));
    }

    #[test]
    fn detect_platform_handles_wayland_xwayland_x11_and_windows() {
        assert_eq!(
            detect_platform(true, false, false, "", false),
            ("windows".to_owned(), false)
        );
        assert_eq!(
            detect_platform(false, false, true, "wayland", true),
            ("wayland".to_owned(), true)
        );
        assert_eq!(
            detect_platform(false, false, false, "wayland", true),
            ("xcb".to_owned(), true)
        );
        assert_eq!(
            detect_platform(false, false, false, "x11", true),
            ("xcb".to_owned(), false)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn start_portal_pick_rejects_overlapping_pick() {
        use std::sync::mpsc;

        use hikari_editor_core::ScreenSamplerBackend;

        use super::NativeScreenSampler;

        let mut sampler = NativeScreenSampler::new("wayland", true);
        let (_tx, rx) = mpsc::channel();
        sampler.portal_rx = Some(rx);
        assert!(sampler.start_portal_pick().is_err());
    }
}
