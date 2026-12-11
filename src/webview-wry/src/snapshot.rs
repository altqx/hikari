use hikari_webview_core::{MAX_SNAPSHOT_DIM, SnapshotDone, WebViewSnapshot};

#[cfg(any(target_os = "windows", test))]
pub const MAX_SNAPSHOT_PNG_BYTES: usize = 16 * 1024 * 1024;

#[cfg(any(target_os = "linux", test))]
pub(crate) fn strip_cairo_stride_to_snapshot(
    width: u32,
    height: u32,
    stride: usize,
    raw: &[u8],
) -> Option<WebViewSnapshot> {
    if width == 0 || height == 0 || width > MAX_SNAPSHOT_DIM || height > MAX_SNAPSHOT_DIM {
        return None;
    }
    let row_bytes = (width as usize).checked_mul(4)?;
    if stride < row_bytes {
        return None;
    }
    let min_input = (height as usize)
        .checked_sub(1)?
        .checked_mul(stride)?
        .checked_add(row_bytes)?;
    if raw.len() < min_input {
        return None;
    }
    let total = row_bytes.checked_mul(height as usize)?;
    let mut bgra = Vec::with_capacity(total);
    for y in 0..height as usize {
        let start = y * stride;
        bgra.extend_from_slice(&raw[start..start + row_bytes]);
    }
    WebViewSnapshot::new(width, height, bgra)
}

#[cfg(any(target_os = "windows", test))]
pub(crate) fn decode_png_to_snapshot(bytes: &[u8]) -> Option<WebViewSnapshot> {
    if bytes.is_empty() || bytes.len() > MAX_SNAPSHOT_PNG_BYTES {
        return None;
    }
    let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .ok()?
        .to_rgba8();
    let (w, h) = decoded.dimensions();
    if w == 0 || h == 0 || w > MAX_SNAPSHOT_DIM || h > MAX_SNAPSHOT_DIM {
        return None;
    }
    let mut bgra = decoded.into_raw();
    for px in bgra.as_chunks_mut::<4>().0.iter_mut() {
        px.swap(0, 2);
    }
    WebViewSnapshot::new(w, h, bgra)
}

#[cfg(target_os = "linux")]
pub(crate) fn capture_webkitgtk_snapshot(
    webview: &wry::WebView,
    width: i32,
    height: i32,
    done: SnapshotDone,
) {
    use gtk::cairo;
    use std::cell::RefCell;
    use std::time::Instant;
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
    use wry::WebViewExtUnix;

    let started = Instant::now();
    let target_w = width.clamp(1, MAX_SNAPSHOT_DIM as i32);
    let target_h = height.clamp(1, MAX_SNAPSHOT_DIM as i32);
    let done = RefCell::new(Some(done));
    let wk = webview.webview();
    wk.snapshot(
        SnapshotRegion::Visible,
        SnapshotOptions::NONE,
        None::<&gtk::gio::Cancellable>,
        move |res| {
            let Some(cb) = done.borrow_mut().take() else {
                return;
            };
            let captured = res.ok().and_then(|surface| {
                let mut img =
                    cairo::ImageSurface::create(cairo::Format::ARgb32, target_w, target_h).ok()?;
                {
                    let ctx = cairo::Context::new(&img).ok()?;
                    ctx.set_source_surface(&surface, 0.0, 0.0).ok()?;
                    ctx.paint().ok()?;
                }
                let stride = img.stride() as usize;
                let w = img.width() as u32;
                let h = img.height() as u32;
                let raw = img.data().ok()?.to_vec();
                Some((w, h, stride, raw))
            });
            let Some((w, h, stride, raw)) = captured else {
                cb(None, started.elapsed().as_micros() as u64);
                return;
            };
            let _ = std::thread::Builder::new()
                .name("hk-wv-snap".into())
                .spawn(move || {
                    let snapshot = strip_cairo_stride_to_snapshot(w, h, stride, &raw);
                    cb(snapshot, started.elapsed().as_micros() as u64);
                });
        },
    );
}

#[cfg(target_os = "windows")]
pub(crate) fn capture_webview2_snapshot(webview: &wry::WebView, done: SnapshotDone) {
    use std::sync::{Arc, Mutex};
    use std::time::Instant;
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
    use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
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
    let done = Arc::new(Mutex::new(Some(done)));
    let stream_clone = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |hr| {
        let Some(cb) = done.lock().ok().and_then(|mut g| g.take()) else {
            return Ok(());
        };
        if hr.is_err() {
            cb(None, started.elapsed().as_micros() as u64);
            return Ok(());
        }
        // SAFETY: `stream_clone` is our owned COM memory stream from `SHCreateMemStream`.
        let png_bytes = unsafe {
            let mut new_pos = 0u64;
            if stream_clone
                .Seek(0, STREAM_SEEK_SET, Some(&mut new_pos as *mut u64))
                .is_err()
            {
                cb(None, started.elapsed().as_micros() as u64);
                return Ok(());
            }
            let mut out = Vec::new();
            let mut chunk = [0u8; 8192];
            loop {
                let mut read = 0u32;
                let hr_read = stream_clone.Read(
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    Some(&mut read as *mut u32),
                );
                if hr_read.is_err() || read == 0 {
                    break;
                }
                if out.len().saturating_add(read as usize) > MAX_SNAPSHOT_PNG_BYTES {
                    out.clear();
                    break;
                }
                out.extend_from_slice(&chunk[..read as usize]);
            }
            out
        };
        let _ = std::thread::Builder::new()
            .name("hk-wv-snap".into())
            .spawn(move || {
                let snapshot = decode_png_to_snapshot(&png_bytes);
                cb(snapshot, started.elapsed().as_micros() as u64);
            });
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

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageBuffer, Rgba};
    use std::io::Cursor;

    #[test]
    fn strips_padded_cairo_stride_and_rejects_invalid_inputs() {
        let raw = vec![
            10, 20, 30, 255, 40, 50, 60, 255, 0, 0, 0, 0, 70, 80, 90, 255, 11, 22, 33, 255, 0, 0,
            0, 0,
        ];
        let snap = strip_cairo_stride_to_snapshot(2, 2, 12, &raw).unwrap();
        assert_eq!(snap.width, 2);
        assert_eq!(snap.height, 2);
        assert_eq!(
            snap.bgra,
            vec![
                10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 11, 22, 33, 255
            ]
        );
        assert!(strip_cairo_stride_to_snapshot(0, 2, 8, &raw).is_none());
        assert!(strip_cairo_stride_to_snapshot(2, 2, 4, &raw).is_none());
    }

    #[test]
    fn decodes_png_to_bgra_and_rejects_oversized_or_corrupt_bytes() {
        let img = ImageBuffer::from_pixel(2, 2, Rgba([0x22u8, 0x44, 0x66, 0xff]));
        let mut png = Vec::new();
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let snap = decode_png_to_snapshot(&png).unwrap();
        assert_eq!(snap.width, 2);
        assert_eq!(snap.height, 2);
        assert_eq!(&snap.bgra[..4], &[0x66, 0x44, 0x22, 0xff]);

        assert!(decode_png_to_snapshot(b"").is_none());
        assert!(decode_png_to_snapshot(b"not-a-png").is_none());
    }
}
