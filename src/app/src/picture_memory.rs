use std::any::Any;
use std::sync::{Arc, Mutex, MutexGuard};

use gpui::{VideoPixelFormat, VideoUpload, VideoUploads};
use hikari_video::frame::{LentMemory, Loan, PictureLender, PixelFormat};

/// Lends the window's upload buffers to the decoder.
#[derive(Default)]
pub struct WindowMemory(Mutex<Window>);

#[derive(Default)]
struct Window {
    uploads: Option<Arc<dyn VideoUploads>>,
    lent: Arc<()>,
}

impl WindowMemory {
    fn lock(&self) -> MutexGuard<'_, Window> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn use_window(&self, uploads: Option<Arc<dyn VideoUploads>>) {
        self.lock().uploads = uploads;
    }

    pub fn free(&self) {
        if let Some(uploads) = self.lock().uploads.take() {
            uploads.clear();
        }
    }
}

impl PictureLender for WindowMemory {
    fn lend(&self, format: PixelFormat, width: u32, height: u32) -> Loan {
        let Some(format) = same_layout(format) else {
            return Loan::None;
        };
        let window = self.lock();
        let Some(uploads) = &window.uploads else {
            return Loan::None;
        };
        if let Some(upload) = uploads.take(format, width, height) {
            return Loan::Memory(Box::new(WindowPicture {
                upload: Arc::from(upload),
                _lent: Arc::clone(&window.lent),
            }));
        }
        let shown_and_waiting = Arc::strong_count(&window.lent) - 1;
        if shown_and_waiting > 1 {
            Loan::Soon
        } else {
            Loan::None
        }
    }
}

/// Formats the window reads without the planes being moved or swapped first.
fn same_layout(format: PixelFormat) -> Option<VideoPixelFormat> {
    Some(match format {
        PixelFormat::Yuv420p8 => VideoPixelFormat::Yuv420p8,
        PixelFormat::Yuv422p8 => VideoPixelFormat::Yuv422p8,
        PixelFormat::Yuv444p8 => VideoPixelFormat::Yuv444p8,
        PixelFormat::Yuv420p10 => VideoPixelFormat::Yuv420p10Le,
        PixelFormat::Nv12 => VideoPixelFormat::Nv12,
        PixelFormat::P010 | PixelFormat::P016 => VideoPixelFormat::P010Le,
        PixelFormat::Yv12 | PixelFormat::Nv21 | PixelFormat::Bgra8 => return None,
    })
}

#[derive(Debug)]
struct WindowPicture {
    upload: Arc<dyn VideoUpload>,
    _lent: Arc<()>,
}

impl LentMemory for WindowPicture {
    fn planes_mut(&mut self) -> [Option<(&mut [u8], usize)>; 3] {
        let Some(upload) = Arc::get_mut(&mut self.upload) else {
            return [None, None, None];
        };
        upload
            .planes_mut()
            .map(|plane| plane.map(|(bytes, stride)| (bytes, stride as usize)))
    }

    fn as_any(&self) -> &(dyn Any + Send + Sync) {
        self
    }
}

/// The window's own view of a picture in its memory.
pub fn lent_upload(
    memory: &dyn LentMemory,
    format: PixelFormat,
) -> Option<(VideoPixelFormat, Arc<dyn VideoUpload>)> {
    let picture = memory.as_any().downcast_ref::<WindowPicture>()?;
    Some((same_layout(format)?, Arc::clone(&picture.upload)))
}
