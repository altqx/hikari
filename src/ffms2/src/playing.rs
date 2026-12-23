use crate::ahead::{Answer, DecodeAhead, Decoded, FrameStamps, Limits, PictureMemory, Stop};
use crate::decoder::{Ffms2VideoDecoder, kind_to_pixel_format};
use crate::media::MediaError;
use crate::playback::{Device, Stream};
use hikari_seams::{MediaIndex, Timecodes, VideoMetadata};
use hikari_video::frame::{
    ChromaLocation, ColorPrimaries, ColorRange, ColorSpace, ColorTransfer, CpuPlanes, FramePool,
    FrameStorage, PictureLender, PixelFormat, PlaneBuffer, VideoDecodeError, VideoDecoder,
    VideoFrame,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// The graphics cards' decoders to try, in order.
pub fn hardware_devices() -> Vec<Device> {
    if cfg!(windows) {
        return vec![Device::D3d11va];
    }
    let mut devices = vec![Device::Nvdec];
    devices.extend(vaapi_nodes().into_iter().map(Device::Vaapi));
    devices
}

/// NVIDIA's VA-API bridge can hang without an answer, so its cards only go through NVDEC.
fn vaapi_nodes() -> Vec<PathBuf> {
    const NVIDIA: &str = "0x10de";
    if std::env::var_os("LIBVA_DRIVER_NAME").is_some_and(|name| name == "nvidia") {
        return Vec::new();
    }
    let Ok(entries) = std::fs::read_dir("/dev/dri") else {
        return Vec::new();
    };
    let mut nodes: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| {
            let name = entry.file_name();
            let vendor = Path::new("/sys/class/drm")
                .join(&name)
                .join("device/vendor");
            name.as_encoded_bytes().starts_with(b"renderD")
                && std::fs::read_to_string(vendor).is_ok_and(|v| v.trim() != NVIDIA)
        })
        .map(|entry| entry.path())
        .collect();
    nodes.sort();
    nodes
}

/// The first device that decodes the file's first picture.
fn open_first(path: &[u8], track: i32, devices: &[Device]) -> Result<Stream, MediaError> {
    let mut reason = MediaError(b"there is no graphics card to decode with".to_vec());
    for device in devices {
        let opened = Stream::open(path, track, device).and_then(|mut stream| {
            stream.next_picture()?;
            Ok(stream)
        });
        match opened {
            Ok(stream) => return Ok(stream),
            Err(error) => reason = error,
        }
    }
    Err(reason)
}

enum Ahead {
    Unused,
    Running(DecodeAhead),
    Stopped(Stop),
}

/// FFMS2 for every single frame, and a decoder on the graphics card for playback when it can be trusted.
pub struct PlayingDecoder {
    exact: Ffms2VideoDecoder,
    path: Vec<u8>,
    devices: Vec<Device>,
    limits: Limits,
    ahead: Ahead,
    untold: Option<String>,
    lender: Option<Arc<dyn PictureLender>>,
}

impl PlayingDecoder {
    pub fn new(
        exact: Ffms2VideoDecoder,
        path: &Path,
        devices: Vec<Device>,
        limits: Limits,
    ) -> Self {
        Self {
            exact,
            path: path.as_os_str().as_encoded_bytes().to_vec(),
            devices,
            limits,
            ahead: Ahead::Unused,
            untold: None,
            lender: None,
        }
    }

    /// Why this file plays through FFMS2 after a faster decoder was tried.
    pub fn stopped(&self) -> Option<&Stop> {
        match &self.ahead {
            Ahead::Stopped(stop) => Some(stop),
            _ => None,
        }
    }

    fn stop(&mut self, stop: Stop) {
        self.untold = Some(stop.to_string());
        self.ahead = Ahead::Stopped(stop);
    }

    fn start(&self) -> Result<DecodeAhead, Stop> {
        let stamps = FrameStamps::new(
            self.exact.raw_pts().to_vec(),
            self.exact.keyframes().to_vec(),
        );
        let Some(stamps) = stamps else {
            return Err(Stop::UnknownTimestamp);
        };
        let metadata = self.exact.metadata();
        let (path, track, devices) = (self.path.clone(), self.exact.track(), self.devices.clone());
        Ok(DecodeAhead::start(
            Arc::new(stamps),
            (metadata.width, metadata.height),
            self.limits,
            self.lender.clone(),
            move || open_first(&path, track, &devices),
        ))
    }

    pub fn video_frame(&self, frame: i64, decoded: Decoded) -> Option<VideoFrame> {
        let metadata = self.exact.metadata();
        let format = kind_to_pixel_format(decoded.picture.format_kind)?;
        let (width, height) = (metadata.width as u32, metadata.height as u32);
        let storage = match decoded.memory {
            PictureMemory::Lent(memory) => FrameStorage::Lent(Arc::from(memory)),
            PictureMemory::Own(own) => {
                let interleaved = matches!(format, PixelFormat::Nv12 | PixelFormat::P010);
                let mut planes = [None, None, None];
                for (index, (bytes, stride)) in own.into_iter().enumerate() {
                    let (width, height) = match (index, interleaved) {
                        (0, _) => (width, height),
                        (_, true) => (width.div_ceil(2) * 2, height.div_ceil(2)),
                        (_, false) => (width.div_ceil(2), height.div_ceil(2)),
                    };
                    planes[index] = Some(PlaneBuffer {
                        bytes: Arc::new(bytes),
                        stride,
                        width,
                        height,
                    });
                }
                FrameStorage::Cpu(CpuPlanes { planes })
            }
        };
        Some(VideoFrame {
            index: frame,
            pts_us: self.exact.pts_us(frame).unwrap_or(0),
            width,
            height,
            sar_num: metadata.sar_num,
            sar_den: metadata.sar_den,
            format,
            color_space: ColorSpace::from_ffms(metadata.color_space),
            color_range: ColorRange::from_ffms(metadata.color_range),
            chroma_location: ChromaLocation::Unspecified,
            color_primaries: ColorPrimaries::from_ffms(metadata.primaries),
            color_transfer: ColorTransfer::from_ffms(metadata.transfer),
            bit_depth: u8::try_from(metadata.bit_depth.clamp(8, 16)).unwrap_or(8),
            storage,
        })
    }
}

impl VideoDecoder for PlayingDecoder {
    fn metadata(&self) -> VideoMetadata {
        self.exact.metadata()
    }

    fn timecodes(&self) -> &Timecodes {
        self.exact.timecodes()
    }

    fn keyframes(&self) -> &[i64] {
        self.exact.keyframes()
    }

    fn index(&self) -> Option<&MediaIndex> {
        self.exact.index()
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        self.exact.decode_frame(frame, pool)
    }

    fn decode_playing_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
        wait: &mut dyn FnMut(Duration) -> bool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        if matches!(self.ahead, Ahead::Unused) && !self.devices.is_empty() {
            match self.start() {
                Ok(ahead) => self.ahead = Ahead::Running(ahead),
                Err(stop) => self.stop(stop),
            }
        }
        if let Ahead::Running(ahead) = &mut self.ahead {
            match ahead.take(frame, |bytes| pool.take(bytes)) {
                Answer::Picture(decoded) => {
                    if let Some(picture) = self.video_frame(frame, decoded) {
                        return Ok(picture);
                    }
                }
                Answer::NotYet => {}
                Answer::Stopped(stop) => self.stop(stop),
            }
        }
        self.exact.decode_playing_frame(frame, pool, wait)
    }

    fn borrow_from(&mut self, lender: Arc<dyn PictureLender>) {
        self.exact.borrow_from(Arc::clone(&lender));
        self.lender = Some(lender);
    }

    fn playback_paused(&mut self) {
        if let Ahead::Running(ahead) = &mut self.ahead {
            ahead.pause();
        }
    }

    fn rest(&mut self) {
        if matches!(self.ahead, Ahead::Running(_)) {
            self.ahead = Ahead::Unused;
        }
    }

    fn take_fallback_reason(&mut self) -> Option<String> {
        self.untold.take()
    }

    fn decode_bgra(
        &mut self,
        frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError> {
        self.exact.decode_bgra(frame, out)
    }

    fn set_input_matrix(
        &mut self,
        color_space: i32,
        color_range: i32,
    ) -> Result<(), VideoDecodeError> {
        self.exact.set_input_matrix(color_space, color_range)
    }
}
