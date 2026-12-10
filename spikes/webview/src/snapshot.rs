use gpui::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;
use std::sync::Arc;

#[derive(Debug, Default, Clone)]
pub struct FlickerStats {
    pub cycles: u32,
    pub capture_samples_us: Vec<u64>,
    pub snapshot_non_blank: u32,
    pub gap_frames: u32,
    pub open_flicker_frames: u32,
    pub close_flicker_frames: u32,
    pub open_probed: u32,
    pub close_probed: u32,
}

impl FlickerStats {
    pub fn record_capture(&mut self, us: u64, non_blank: bool) {
        self.capture_samples_us.push(us);
        if non_blank {
            self.snapshot_non_blank += 1;
        }
    }

    pub fn median_capture_us(&self) -> u64 {
        if self.capture_samples_us.is_empty() {
            return 0;
        }
        let mut sorted = self.capture_samples_us.clone();
        sorted.sort_unstable();
        sorted[sorted.len() / 2]
    }

    pub fn max_capture_us(&self) -> u64 {
        self.capture_samples_us.iter().copied().max().unwrap_or(0)
    }
}

pub fn image_center_rgb(image: &RenderImage) -> Option<(u8, u8, u8)> {
    let bytes = image.as_bytes(0)?;
    let size = image.size(0);
    let w = size.width.0 as usize;
    let h = size.height.0 as usize;
    if w == 0 || h == 0 {
        return None;
    }
    let idx = ((h / 2) * w + (w / 2)) * 4;
    if idx + 3 >= bytes.len() {
        return None;
    }
    Some((bytes[idx + 2], bytes[idx + 1], bytes[idx]))
}

pub fn is_blank_rgb(r: u8, g: u8, b: u8) -> bool {
    let is_bg = (r as i16 - 0x18).abs() <= 4
        && (g as i16 - 0x19).abs() <= 4
        && (b as i16 - 0x20).abs() <= 4;
    let is_black = r < 4 && g < 4 && b < 4;
    let is_white = r > 251 && g > 251 && b > 251;
    is_bg || is_black || is_white
}

pub fn render_image_from_bgra(width: u32, height: u32, bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    let buffer = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])))
}

#[cfg(target_os = "linux")]
pub fn capture_webkitgtk_snapshot(
    webview: &wry::WebView,
    width: i32,
    height: i32,
    done: impl FnOnce(Option<Arc<RenderImage>>, u64) + 'static,
) {
    use gtk::cairo;
    use std::time::Instant;
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
    use wry::WebViewExtUnix;

    let started = Instant::now();
    let wk = webview.webview();
    wk.snapshot(
        SnapshotRegion::Visible,
        SnapshotOptions::NONE,
        None::<&gtk::gio::Cancellable>,
        move |res| {
            let elapsed_us = started.elapsed().as_micros() as u64;
            let image = res.ok().and_then(|surface| {
                let target_w = width.max(1);
                let target_h = height.max(1);
                let mut img =
                    cairo::ImageSurface::create(cairo::Format::ARgb32, target_w, target_h).ok()?;
                {
                    let ctx = cairo::Context::new(&img).ok()?;
                    ctx.set_source_surface(&surface, 0.0, 0.0).ok()?;
                    ctx.paint().ok()?;
                }
                let stride = img.stride() as usize;
                let w = img.width() as usize;
                let h = img.height() as usize;
                let data = img.data().ok()?;
                let mut bgra = Vec::with_capacity(w * h * 4);
                for y in 0..h {
                    let row = &data[y * stride..y * stride + w * 4];
                    bgra.extend_from_slice(row);
                }
                render_image_from_bgra(w as u32, h as u32, bgra)
            });
            done(image, elapsed_us);
        },
    );
}

#[cfg(target_os = "windows")]
pub fn capture_webview2_snapshot(
    webview: &wry::WebView,
    done: impl FnOnce(Option<Arc<RenderImage>>, u64) + 'static,
) {
    use std::sync::{Arc as StdArc, Mutex};
    use std::time::Instant;
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
    use windows::Win32::System::Com::IStream;
    use windows::Win32::UI::Shell::SHCreateMemStream;
    use wry::WebViewExtWindows;

    let started = Instant::now();
    let core = webview.webview();
    // SAFETY: `SHCreateMemStream` returns an owned COM `IStream` with null initial buffer.
    let stream: Option<IStream> = unsafe { SHCreateMemStream(None) };
    let Some(stream) = stream else {
        done(None, started.elapsed().as_micros() as u64);
        return;
    };
    let done = StdArc::new(Mutex::new(Some(done)));
    let stream_clone = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
        let elapsed_us = started.elapsed().as_micros() as u64;
        let image = if hr.is_ok() {
            read_png_stream_to_bgra(&stream_clone)
        } else {
            None
        };
        if let Some(cb) = done.lock().ok().and_then(|mut g| g.take()) {
            cb(image, elapsed_us);
        }
        Ok(())
    }));
    // SAFETY: `CapturePreview` takes a valid `IStream` and COM completion handler.
    let _ = unsafe {
        core.CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    };
}

#[cfg(target_os = "windows")]
fn read_png_stream_to_bgra(
    stream: &windows::Win32::System::Com::IStream,
) -> Option<Arc<RenderImage>> {
    use windows::Win32::System::Com::STREAM_SEEK_SET;

    // SAFETY: standard COM `IStream::Seek` / `Read` on our memory stream.
    let bytes = unsafe {
        let mut new_pos = 0u64;
        stream
            .Seek(0, STREAM_SEEK_SET, Some(&mut new_pos as *mut u64))
            .ok()?;
        let mut out = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let mut read = 0u32;
            let hr = stream.Read(
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                Some(&mut read as *mut u32),
            );
            if hr.is_err() || read == 0 {
                break;
            }
            out.extend_from_slice(&chunk[..read as usize]);
        }
        out
    };
    let decoded = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (w, h) = decoded.dimensions();
    let mut bgra = decoded.into_raw();
    for px in bgra.as_chunks_mut::<4>().0.iter_mut() {
        px.swap(0, 2);
    }
    render_image_from_bgra(w, h, bgra)
}

#[cfg(target_os = "windows")]
pub fn sample_win32_center_rgb(
    hwnd_raw: isize,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> Option<((u8, u8, u8), bool)> {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};

    if w < 16 || h < 16 {
        return None;
    }
    let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
    // SAFETY: `hwnd` is the live GPUI Win32 window; `GetDC` is paired with `ReleaseDC`.
    let colorref = unsafe {
        let hdc = GetDC(Some(hwnd));
        if hdc.is_invalid() {
            return None;
        }
        let c = GetPixel(hdc, x + w / 2, y + h / 2);
        ReleaseDC(Some(hwnd), hdc);
        c
    };
    let raw = colorref.0;
    if raw == 0xFFFF_FFFF {
        return None;
    }
    let r = (raw & 0xFF) as u8;
    let g = ((raw >> 8) & 0xFF) as u8;
    let b = ((raw >> 16) & 0xFF) as u8;
    Some(((r, g, b), is_blank_rgb(r, g, b)))
}

#[cfg(target_os = "linux")]
pub fn sample_x11_center_rgb(
    x_window: u32,
    x: i16,
    y: i16,
    w: u16,
    h: u16,
) -> Option<((u8, u8, u8), bool)> {
    use x11rb::protocol::xproto::{ConnectionExt, ImageFormat};

    if w < 16 || h < 16 {
        return None;
    }
    let (conn, _screen) = x11rb::connect(None).ok()?;
    let cx = x + (w / 2) as i16 - 4;
    let cy = y + (h / 2) as i16 - 4;
    let reply = conn
        .get_image(ImageFormat::Z_PIXMAP, x_window, cx, cy, 8, 8, !0)
        .ok()?
        .reply()
        .ok()?;
    if reply.data.len() < 4 {
        return None;
    }
    let sample = (reply.data[2], reply.data[1], reply.data[0]);
    let all_blank = reply
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .all(|bgra| is_blank_rgb(bgra[2], bgra[1], bgra[0]));
    Some((sample, all_blank))
}
