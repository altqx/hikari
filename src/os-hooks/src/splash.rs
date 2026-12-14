/// Colours of the start-up splash, each `0xRRGGBB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplashColours {
    pub background: u32,
    pub text: u32,
    pub muted: u32,
}

/// What the native start-up splash shows while the main window loads.
#[derive(Debug, Clone)]
pub struct SplashScreen {
    pub colours: SplashColours,
    /// PNG artwork at 100, 150, 200 and 300 % scale; without it the splash draws the icon and name.
    pub art: Option<[&'static [u8]; 4]>,
    pub icon_resource: u16,
    pub version: String,
}

/// Shows the splash on its own thread and waits (at most two seconds) until it has painted once.
pub fn show_splash(splash: SplashScreen) {
    platform::show(splash);
}

/// Closes the splash if it is still open.
pub fn dismiss_splash() {
    platform::dismiss();
}

/// The `AppsUseLightTheme` personalisation choice; `false` when unset or off Windows.
pub fn apps_use_light_theme() -> bool {
    platform::apps_use_light_theme()
}

#[cfg(windows)]
mod platform {
    use std::cell::RefCell;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::thread;
    use std::time::Duration;

    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGR, IWICImagingFactory, IWICPalette,
        WICBitmapDitherTypeNone, WICBitmapInterpolationModeHighQualityCubic,
        WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoUninitialize,
    };
    use windows_sys::Win32::Foundation::{
        COLORREF, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
    };
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, BitBlt, CLEARTYPE_QUALITY,
        CLIP_DEFAULT_PRECIS, CreateCompatibleBitmap, CreateCompatibleDC, CreateFontW,
        CreateSolidBrush, DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_BOTTOM, DT_CENTER,
        DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_TOP, DeleteDC, DeleteObject,
        DrawTextW, EndPaint, FW_NORMAL, FW_SEMIBOLD, FillRect, FrameRect, GetMonitorInfoW,
        GetTextMetricsW, HDC, HFONT, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
        OUT_DEFAULT_PRECIS, PAINTSTRUCT, SRCCOPY, SelectObject, SetBkMode, SetDIBitsToDevice,
        SetTextColor, TEXTMETRICW, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    use windows_sys::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DI_NORMAL, DefWindowProcW, DestroyIcon, DestroyWindow, DispatchMessageW,
        DrawIconEx, GetClientRect, GetCursorPos, GetMessageW, HICON, HWND_TOP, IDC_APPSTARTING,
        IMAGE_ICON, LR_DEFAULTCOLOR, LoadCursorW, LoadImageW, MSG, PostMessageW, PostQuitMessage,
        RegisterClassExW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos, TranslateMessage, WM_APP,
        WM_DESTROY, WM_ERASEBKGND, WM_PAINT, WNDCLASSEXW, WS_EX_TOOLWINDOW, WS_POPUP,
    };

    use super::SplashScreen;

    const DISMISS: u32 = WM_APP + 1;
    const WIDTH: i32 = 480;
    const HEIGHT: i32 = 270;
    const ICON: i32 = 96;

    fn scaled(logical: i32, dpi: u32) -> i32 {
        (i64::from(logical) * i64::from(dpi) / 96) as i32
    }

    fn art_index(dpi: u32) -> usize {
        let wanted = scaled(100, dpi);
        [100, 150, 200].iter().take_while(|&&s| s < wanted).count()
    }

    fn mix(a: u32, b: u32, b_percent: u32) -> u32 {
        (0..3).fold(0, |out, i| {
            let shift = i * 8;
            let ca = (a >> shift) & 0xFF;
            let cb = (b >> shift) & 0xFF;
            out | (((ca * (100 - b_percent) + cb * b_percent) / 100) << shift)
        })
    }

    static SPLASH_WINDOW: AtomicUsize = AtomicUsize::new(0);

    struct Art {
        width: i32,
        height: i32,
        pixels: Vec<u8>,
    }

    struct Painter {
        splash: SplashScreen,
        dpi: u32,
        art: Option<Art>,
        icon: HICON,
        title_font: HFONT,
        version_font: HFONT,
        painted: Option<Sender<()>>,
    }

    thread_local! {
        static PAINTER: RefCell<Option<Painter>> = const { RefCell::new(None) };
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn colour(rgb: u32) -> COLORREF {
        ((rgb >> 16) & 0xFF) | (rgb & 0xFF00) | ((rgb & 0xFF) << 16)
    }

    pub fn show(splash: SplashScreen) {
        let (painted, first_paint) = mpsc::channel();
        if thread::Builder::new()
            .name("splash".into())
            .spawn(move || run(splash, painted))
            .is_ok()
        {
            let _ = first_paint.recv_timeout(Duration::from_secs(2));
        }
    }

    pub fn dismiss() {
        let window = SPLASH_WINDOW.load(Ordering::Acquire);
        if window != 0 {
            // SAFETY: Posting to a window handle owned by the splash thread; a stale handle only fails.
            unsafe { PostMessageW(window as HWND, DISMISS, 0, 0) };
        }
    }

    pub fn apps_use_light_theme() -> bool {
        let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let value = wide("AppsUseLightTheme");
        let mut light = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        // SAFETY: `light` and `size` are valid writable DWORD buffers for a REG_DWORD read.
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_DWORD,
                ptr::null_mut(),
                (&raw mut light).cast(),
                &mut size,
            )
        };
        status == ERROR_SUCCESS && light != 0
    }

    fn run(splash: SplashScreen, painted: Sender<()>) {
        // SAFETY: Changes only this thread's DPI awareness, before it creates any window.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        // SAFETY: Initialises COM for this thread; balanced by CoUninitialize below.
        let com =
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }
                .is_ok();
        let class_name = wide("HikariSubSplash");
        let title = wide("HikariSub");
        // SAFETY: A null module name returns this executable's handle.
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            // SAFETY: Loads a stock system cursor.
            hCursor: unsafe { LoadCursorW(ptr::null_mut(), IDC_APPSTARTING) },
            lpszClassName: class_name.as_ptr(),
            ..Default::default()
        };
        // SAFETY: `class` points at a live class name for the duration of the call.
        unsafe { RegisterClassExW(&class) };
        let mut cursor = POINT::default();
        let mut monitor = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: Both out-parameters are valid and MONITORINFO.cbSize is set.
        unsafe {
            GetCursorPos(&mut cursor);
            GetMonitorInfoW(
                MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY),
                &mut monitor,
            );
        }
        let area = monitor.rcWork;
        // SAFETY: Creates a popup of the class registered above on this thread.
        let window = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                area.left,
                area.top,
                1,
                1,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if window.is_null() {
            let _ = painted.send(());
        } else {
            open(window, area, splash, painted);
        }
        if com {
            // SAFETY: Balances the successful CoInitializeEx above.
            unsafe { CoUninitialize() };
        }
    }

    fn open(window: HWND, area: RECT, splash: SplashScreen, painted: Sender<()>) {
        // SAFETY: `window` is a live window created on this thread.
        let dpi = unsafe { GetDpiForWindow(window) }.max(96);
        let art = splash.art.and_then(|art| {
            decode_png(art[art_index(dpi)], scaled(WIDTH, dpi), scaled(HEIGHT, dpi))
        });
        let icon_size = scaled(ICON, dpi);
        let icon = if art.is_some() {
            ptr::null_mut()
        } else {
            // SAFETY: Loads an icon resource of this executable by integer id.
            unsafe {
                LoadImageW(
                    GetModuleHandleW(ptr::null()),
                    splash.icon_resource as usize as *const u16,
                    IMAGE_ICON,
                    icon_size,
                    icon_size,
                    LR_DEFAULTCOLOR,
                )
            }
        };
        let painter = Painter {
            title_font: font(26, FW_SEMIBOLD as i32, dpi),
            version_font: font(12, FW_NORMAL as i32, dpi),
            splash,
            dpi,
            art,
            icon,
            painted: Some(painted),
        };
        PAINTER.with_borrow_mut(|slot| *slot = Some(painter));
        let round = DWMWCP_ROUND;
        let width = scaled(WIDTH, dpi);
        let height = scaled(HEIGHT, dpi);
        SPLASH_WINDOW.store(window as usize, Ordering::Release);
        // SAFETY: `window` is live; `round` outlives the call.
        unsafe {
            DwmSetWindowAttribute(
                window,
                DWMWA_WINDOW_CORNER_PREFERENCE as u32,
                (&raw const round).cast(),
                std::mem::size_of_val(&round) as u32,
            );
            SetWindowPos(
                window,
                HWND_TOP,
                (area.left + area.right - width) / 2,
                (area.top + area.bottom - height) / 2,
                width,
                height,
                SWP_SHOWWINDOW | SWP_NOACTIVATE,
            );
        }
        let mut message = MSG::default();
        // SAFETY: Standard message loop for windows owned by this thread.
        while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
            // SAFETY: `message` was filled by GetMessageW.
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        if let Some(painter) = PAINTER.with_borrow_mut(Option::take) {
            // SAFETY: These GDI objects were created above and are no longer selected anywhere.
            unsafe {
                if !painter.icon.is_null() {
                    DestroyIcon(painter.icon);
                }
                DeleteObject(painter.title_font);
                DeleteObject(painter.version_font);
            }
        }
    }

    fn font(pixels: i32, weight: i32, dpi: u32) -> HFONT {
        let face = wide("Segoe UI");
        // SAFETY: `face` is a NUL-terminated face name alive for the call.
        unsafe {
            CreateFontW(
                -scaled(pixels, dpi),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                OUT_DEFAULT_PRECIS as u32,
                CLIP_DEFAULT_PRECIS as u32,
                CLEARTYPE_QUALITY as u32,
                DEFAULT_PITCH as u32,
                face.as_ptr(),
            )
        }
    }

    fn decode_png(png: &[u8], width: i32, height: i32) -> Option<Art> {
        let (w, h) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        // SAFETY: WIC calls on interfaces this function owns; `png` and `pixels` outlive them.
        unsafe {
            let factory: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let stream = factory.CreateStream().ok()?;
            stream.InitializeFromMemory(png).ok()?;
            let decoder = factory
                .CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnDemand)
                .ok()?;
            let frame = decoder.GetFrame(0).ok()?;
            let scaler = factory.CreateBitmapScaler().ok()?;
            scaler
                .Initialize(&frame, w, h, WICBitmapInterpolationModeHighQualityCubic)
                .ok()?;
            let converter = factory.CreateFormatConverter().ok()?;
            converter
                .Initialize(
                    &scaler,
                    &GUID_WICPixelFormat32bppBGR,
                    WICBitmapDitherTypeNone,
                    None::<&IWICPalette>,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )
                .ok()?;
            converter.CopyPixels(ptr::null(), w * 4, &mut pixels).ok()?;
        }
        Some(Art {
            width,
            height,
            pixels,
        })
    }

    extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match message {
            WM_PAINT => {
                let painted = PAINTER.with_borrow_mut(|slot| {
                    slot.as_mut().map(|painter| {
                        paint(window, painter);
                        painter.painted.take()
                    })
                });
                if let Some(painted) = painted {
                    if let Some(painted) = painted {
                        let _ = painted.send(());
                    }
                    return 0;
                }
            }
            WM_ERASEBKGND => return 1,
            DISMISS => {
                // SAFETY: Destroys a window owned by this thread.
                unsafe { DestroyWindow(window) };
                return 0;
            }
            WM_DESTROY => {
                SPLASH_WINDOW.store(0, Ordering::Release);
                // SAFETY: Ends this thread's message loop.
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
        // SAFETY: Default handling for every other message.
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    fn fill(dc: HDC, rect: &RECT, rgb: u32) {
        // SAFETY: Paints into a live memory DC with a brush deleted right after use.
        unsafe {
            let brush = CreateSolidBrush(colour(rgb));
            FillRect(dc, rect, brush);
            DeleteObject(brush);
        }
    }

    fn paint(window: HWND, painter: &Painter) {
        let colours = painter.splash.colours;
        let dpi = painter.dpi;
        let mut ps = PAINTSTRUCT::default();
        let mut client = RECT::default();
        // SAFETY: Double-buffered GDI painting inside WM_PAINT; every object created here is
        // deselected and deleted before EndPaint.
        unsafe {
            let target = BeginPaint(window, &mut ps);
            GetClientRect(window, &mut client);
            let (width, height) = (client.right, client.bottom);
            let dc = CreateCompatibleDC(target);
            let bitmap = CreateCompatibleBitmap(target, width, height);
            let old_bitmap = SelectObject(dc, bitmap);
            let old_font = SelectObject(dc, painter.title_font);
            SetBkMode(dc, TRANSPARENT as i32);
            if let Some(art) = &painter.art {
                let info = BITMAPINFO {
                    bmiHeader: BITMAPINFOHEADER {
                        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                        biWidth: art.width,
                        biHeight: -art.height,
                        biPlanes: 1,
                        biBitCount: 32,
                        biCompression: BI_RGB,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                SetDIBitsToDevice(
                    dc,
                    0,
                    0,
                    art.width as u32,
                    art.height as u32,
                    0,
                    0,
                    0,
                    art.height as u32,
                    art.pixels.as_ptr().cast(),
                    &info,
                    DIB_RGB_COLORS,
                );
            } else {
                fill(dc, &client, colours.background);
                let icon = scaled(ICON, dpi);
                let icon_top = scaled(56, dpi);
                if !painter.icon.is_null() {
                    DrawIconEx(
                        dc,
                        (width - icon) / 2,
                        icon_top,
                        painter.icon,
                        icon,
                        icon,
                        0,
                        ptr::null_mut(),
                        DI_NORMAL,
                    );
                }
                SetTextColor(dc, colour(colours.text));
                let mut title = RECT {
                    left: 0,
                    top: icon_top + icon + scaled(14, dpi),
                    right: width,
                    bottom: height,
                };
                let name = wide("HikariSub");
                DrawTextW(
                    dc,
                    name.as_ptr(),
                    -1,
                    &mut title,
                    DT_CENTER | DT_TOP | DT_SINGLELINE | DT_NOPREFIX,
                );
            }
            SelectObject(dc, painter.version_font);
            SetTextColor(dc, colour(colours.muted));
            let mut metrics = TEXTMETRICW::default();
            GetTextMetricsW(dc, &mut metrics);
            let mut version = RECT {
                left: scaled(32, dpi),
                top: 0,
                right: scaled(240, dpi),
                bottom: scaled(238, dpi) + metrics.tmDescent,
            };
            let text = wide(&painter.splash.version);
            DrawTextW(
                dc,
                text.as_ptr(),
                -1,
                &mut version,
                DT_LEFT | DT_BOTTOM | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
            );
            SelectObject(dc, old_font);
            let border = CreateSolidBrush(colour(mix(colours.background, colours.muted, 35)));
            FrameRect(dc, &client, border);
            DeleteObject(border);
            BitBlt(target, 0, 0, width, height, dc, 0, 0, SRCCOPY);
            SelectObject(dc, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(dc);
            EndPaint(window, &ps);
        }
    }
}

#[cfg(not(windows))]
mod platform {
    use super::SplashScreen;

    pub fn show(_splash: SplashScreen) {}

    pub fn dismiss() {}

    pub fn apps_use_light_theme() -> bool {
        false
    }
}
