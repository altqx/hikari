use crate::IndexFileOf;
use crate::ahead::Limits;
use crate::index_file::{first_audio_track, read_current, read_or_index};
use crate::media::{Index, Indexer, MediaError, VideoSource, init, pixel_format};
use crate::playing::{PlayingDecoder, hardware_devices};
use crate::sys;
use crate::yuv_simd::{RawVideoFrame, video_frame_to_bgra};
use hikari_media_protocol::probe::MediaProbe;
use hikari_seams::{MediaIndex, Timecodes, VideoMetadata};
use hikari_video::frame::{
    ChromaLocation, ColorPrimaries, ColorRange, ColorSpace, ColorTransfer, CpuPlanes, FramePool,
    FrameStorage, IndexedFrame, PictureLender, PixelFormat, PlaneBuffer, ProbedVideo,
    VideoDecodeError, VideoDecoder, VideoDecoderFactory, VideoFrame, VideoOpenStage, VideoProber,
    YuvMatrix, borrow_memory,
};
use hikari_video::index_helper::{IndexHelper, ProbedFile};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, Debug)]
enum OutputMode {
    NativePlanar,
    Bgra(i32, i32),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShrunkFrame {
    pub index: i64,
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

pub struct Ffms2VideoDecoder {
    video: VideoSource,
    metadata: VideoMetadata,
    timecodes: Timecodes,
    pts_us: Vec<i64>,
    keyframes: Vec<i64>,
    mode: OutputMode,
    index: Option<MediaIndex>,
    track: i32,
    raw_pts: Vec<i64>,
    lender: Option<Arc<dyn PictureLender>>,
    input_matrix: Option<YuvMatrix>,
}

pub(crate) fn kind_to_pixel_format(kind: i32) -> Option<PixelFormat> {
    match kind {
        sys::PIX_BGRA8 => Some(PixelFormat::Bgra8),
        sys::PIX_YUV420P8 => Some(PixelFormat::Yuv420p8),
        sys::PIX_NV12 => Some(PixelFormat::Nv12),
        sys::PIX_NV21 => Some(PixelFormat::Nv21),
        sys::PIX_P010 => Some(PixelFormat::P010),
        sys::PIX_P016 => Some(PixelFormat::P016),
        sys::PIX_YUV420P10 => Some(PixelFormat::Yuv420p10),
        sys::PIX_YUV422P8 => Some(PixelFormat::Yuv422p8),
        sys::PIX_YUV444P8 => Some(PixelFormat::Yuv444p8),
        _ => None,
    }
}

fn pts_to_us(pts: i64, num: i64, den: i64) -> i64 {
    if den <= 0 || num <= 0 {
        return 0;
    }
    let scaled = i128::from(pts) * i128::from(num) * 1_000;
    let rounded = (scaled + i128::from(den) / 2) / i128::from(den);
    rounded.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
}

fn auto_decode_threads() -> i32 {
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    (cores / 2).clamp(1, 2) as i32
}

fn open_err(stage: VideoOpenStage) -> impl Fn(MediaError) -> VideoDecodeError {
    move |err| VideoDecodeError::Open(stage, String::from_utf8_lossy(&err.0).into_owned())
}

fn media_err(err: MediaError) -> VideoDecodeError {
    VideoDecodeError::Backend(String::from_utf8_lossy(&err.0).into_owned())
}

impl Ffms2VideoDecoder {
    /// Opens `path` using FFMS2 with `threads` decoder threads (0 = half the cores, 1 to 2, as qt-final),
    /// preferring zero-swscale planar frames.
    pub fn open(path: &Path, threads: i32) -> Result<Self, VideoDecodeError> {
        Self::open_indexed(path, threads, None, &mut |_, _| true)
    }

    /// As [`Self::open`], reusing the file `index_file` names when it still fits the video. The
    /// index holds the first audio track too, so opening the video's audio reads it back.
    pub fn open_indexed(
        path: &Path,
        threads: i32,
        index_file: Option<&IndexFileOf>,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Self, VideoDecodeError> {
        init();
        let path_bytes = path.as_os_str().as_encoded_bytes();
        let indexer = Indexer::open(path_bytes).map_err(open_err(VideoOpenStage::Read))?;
        let audio = index_file.and_then(|_| first_audio_track(&indexer));
        let file = index_file.map(|name| name(path, audio.unwrap_or(-1)));
        let index = read_or_index(path, indexer, audio, file.as_deref(), false, progress)
            .map_err(open_err(VideoOpenStage::Indexing))?;
        Self::open_with_index(path_bytes, &index, threads)
    }

    /// Opens `path` using a pre-built or cached FFMS2 `Index`.
    pub fn open_with_index(
        path_bytes: &[u8],
        index: &Index,
        threads: i32,
    ) -> Result<Self, VideoDecodeError> {
        let track = index.first_track(sys::TRACK_VIDEO).ok_or_else(|| {
            VideoDecodeError::Open(
                VideoOpenStage::NoVideoTrack,
                "no video track found".to_owned(),
            )
        })?;
        let threads = if threads > 0 {
            threads
        } else {
            auto_decode_threads()
        };
        let source_err = open_err(VideoOpenStage::Source);
        let convert_err = open_err(VideoOpenStage::Convert);
        let mut video =
            VideoSource::open(path_bytes, track, index, threads).map_err(&source_err)?;
        let props = video.properties();
        let frame_count = props.frames.max(0);
        let mut pts_us = Vec::with_capacity(frame_count as usize);
        let mut pts_ms = Vec::with_capacity(frame_count as usize);
        let mut raw_pts = Vec::with_capacity(frame_count as usize);
        let mut keyframes = Vec::new();
        for f in 0..frame_count {
            if let Some((pts, keyframe)) = video.frame_info(f) {
                let us = pts_to_us(pts, props.time_base_num, props.time_base_den);
                pts_us.push(us);
                raw_pts.push(pts);
                pts_ms.push(us / 1_000);
                if keyframe {
                    keyframes.push(i64::from(f));
                }
            }
        }

        let default_frame_ms = if props.fps_num > 0 && props.fps_den > 0 {
            1_000.0 * (props.fps_den as f64) / (props.fps_num as f64)
        } else {
            1_000.0 / 23.976
        };
        let duration_ms = pts_ms
            .last()
            .copied()
            .map_or(0, |last| last + default_frame_ms.round() as i64);
        let timecodes = if pts_ms.is_empty() {
            Timecodes::cfr(props.fps_num, props.fps_den, i64::from(frame_count))
        } else {
            Timecodes::vfr(pts_ms, default_frame_ms)
        };

        let mut first = video.planar_frame(0).map_err(&source_err)?;
        let (width, height) = (first.width, first.height);
        if kind_to_pixel_format(first.format_kind).is_none() {
            video.output_planar(width, height).map_err(&convert_err)?;
            first = video.planar_frame(0).map_err(&convert_err)?;
        }
        let bit_depth = if first.bit_depth > 0 {
            first.bit_depth
        } else {
            pixel_format(first.encoded_pixel_format).map_or(8, |p| p.bit_depth)
        };
        let metadata = VideoMetadata {
            width: first.width,
            height: first.height,
            sar_num: if props.sar_num > 0 { props.sar_num } else { 1 },
            sar_den: if props.sar_den > 0 { props.sar_den } else { 1 },
            aspect_override: None,
            color_space: first.color_space,
            color_range: first.color_range,
            primaries: first.primaries,
            transfer: first.transfer,
            bit_depth,
            frame_count: i64::from(frame_count),
            duration_ms,
        };
        Ok(Self {
            video,
            metadata,
            timecodes,
            pts_us,
            keyframes,
            mode: OutputMode::NativePlanar,
            index: None,
            track,
            raw_pts,
            lender: None,
            input_matrix: None,
        })
    }

    pub fn track(&self) -> i32 {
        self.track
    }

    /// Every frame's timestamp in the track's own time base.
    pub fn raw_pts(&self) -> &[i64] {
        &self.raw_pts
    }

    pub fn pts_us(&self, frame: i64) -> Option<i64> {
        usize::try_from(frame)
            .ok()
            .and_then(|i| self.pts_us.get(i).copied())
    }

    /// Decodes a range of frames shrunk to `max_edge` in BGRA for analysis/thumbnails.
    pub fn shrunk_frames(
        &mut self,
        first_frame: i64,
        last_frame: i64,
        step: i64,
        max_edge: i32,
    ) -> Result<Vec<ShrunkFrame>, VideoDecodeError> {
        let count = self.metadata.frame_count;
        if count <= 0 || max_edge <= 0 {
            return Ok(Vec::new());
        }
        let start = first_frame.clamp(0, count - 1);
        let end = last_frame.clamp(start, count - 1);
        let stride_step = step.max(1);

        let src_w = self.metadata.width.max(1);
        let src_h = self.metadata.height.max(1);
        let long_edge = src_w.max(src_h);
        let (out_w, out_h) = if long_edge <= max_edge {
            (src_w, src_h)
        } else {
            let scale = f64::from(max_edge) / f64::from(long_edge);
            (
                ((f64::from(src_w) * scale).round() as i32).max(1),
                ((f64::from(src_h) * scale).round() as i32).max(1),
            )
        };

        self.ensure_bgra_mode(out_w, out_h)?;
        let mut results = Vec::new();
        let mut f = start;
        while f <= end {
            let view = self.video.frame(f as i32).map_err(media_err)?;
            let row_bytes = (view.width.max(0) as usize) * 4;
            let h = view.height.max(0) as usize;
            let mut packed = vec![0u8; row_bytes * h];
            for y in 0..h {
                packed[y * row_bytes..(y + 1) * row_bytes]
                    .copy_from_slice(&view.pixels[y * view.stride..y * view.stride + row_bytes]);
            }
            results.push(ShrunkFrame {
                index: f,
                width: view.width as u32,
                height: view.height as u32,
                bgra: packed,
            });
            f += stride_step;
        }
        Ok(results)
    }

    fn ensure_planar_mode(&mut self) -> Result<(), VideoDecodeError> {
        if !matches!(self.mode, OutputMode::NativePlanar) {
            self.video.reset_output_format();
            let probe = self.video.planar_frame(0).map_err(media_err)?;
            if kind_to_pixel_format(probe.format_kind).is_none() {
                self.video
                    .output_planar(self.metadata.width, self.metadata.height)
                    .map_err(media_err)?;
            }
            self.mode = OutputMode::NativePlanar;
        }
        Ok(())
    }

    fn ensure_bgra_mode(&mut self, width: i32, height: i32) -> Result<(), VideoDecodeError> {
        if !matches!(self.mode, OutputMode::Bgra(w, h) if w == width && h == height) {
            self.video.output_bgra(width, height).map_err(media_err)?;
            self.mode = OutputMode::Bgra(width, height);
        }
        Ok(())
    }

    fn decode_into(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
        lender: Option<&Arc<dyn PictureLender>>,
        wait: &mut dyn FnMut(Duration) -> bool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        if frame < 0 || frame >= self.metadata.frame_count {
            return Err(VideoDecodeError::OutOfRange {
                frame,
                frame_count: self.metadata.frame_count,
            });
        }
        self.ensure_planar_mode()?;
        let view = self.video.planar_frame(frame as i32).map_err(media_err)?;
        let format = kind_to_pixel_format(view.format_kind).ok_or_else(|| {
            VideoDecodeError::UnsupportedFormat(format!(
                "unsupported FFMS2 pixel format {}",
                view.pixel_format
            ))
        })?;
        let size = (view.width.max(0) as u32, view.height.max(0) as u32);
        let storage = match borrow_memory(lender, format, size, wait) {
            Some(mut memory) => {
                for (from, to) in view.planes.iter().zip(memory.planes_mut()) {
                    if let (Some(from), Some((bytes, stride))) = (from, to) {
                        copy_rows(from.bytes, from.stride, bytes, stride);
                    }
                }
                FrameStorage::Lent(Arc::from(memory))
            }
            None => {
                let mut planes: [Option<PlaneBuffer>; 3] = [None, None, None];
                for (idx, plane_opt) in view.planes.iter().enumerate() {
                    if let Some(plane) = *plane_opt {
                        let mut buf = pool.take(plane.bytes.len());
                        buf.copy_from_slice(plane.bytes);
                        planes[idx] = Some(PlaneBuffer {
                            bytes: Arc::new(buf),
                            stride: plane.stride,
                            width: plane.width,
                            height: plane.height,
                        });
                    }
                }
                FrameStorage::Cpu(CpuPlanes { planes })
            }
        };
        Ok(VideoFrame {
            index: frame,
            pts_us: self.pts_us.get(frame as usize).copied().unwrap_or(0),
            width: size.0,
            height: size.1,
            sar_num: self.metadata.sar_num,
            sar_den: self.metadata.sar_den,
            format,
            color_space: ColorSpace::from_ffms(view.color_space),
            color_range: ColorRange::from_ffms(view.color_range),
            chroma_location: ChromaLocation::Unspecified,
            color_primaries: ColorPrimaries::from_ffms(view.primaries),
            color_transfer: ColorTransfer::from_ffms(view.transfer),
            bit_depth: u8::try_from(view.bit_depth.clamp(8, 16)).unwrap_or(8),
            storage,
        })
    }
}

fn copy_rows(from: &[u8], from_stride: usize, to: &mut [u8], to_stride: usize) {
    if from_stride == to_stride {
        let bytes = from.len().min(to.len());
        to[..bytes].copy_from_slice(&from[..bytes]);
        return;
    }
    for (from, to) in from.chunks(from_stride).zip(to.chunks_mut(to_stride)) {
        let bytes = from.len().min(to.len());
        to[..bytes].copy_from_slice(&from[..bytes]);
    }
}

impl VideoDecoder for Ffms2VideoDecoder {
    fn metadata(&self) -> VideoMetadata {
        self.metadata
    }

    fn timecodes(&self) -> &Timecodes {
        &self.timecodes
    }

    fn frame_pts_us(&self) -> &[i64] {
        &self.pts_us
    }

    fn index(&self) -> Option<&MediaIndex> {
        self.index.as_ref()
    }

    fn keyframes(&self) -> &[i64] {
        &self.keyframes
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        self.decode_into(frame, pool, None, &mut |_| false)
    }

    fn decode_playing_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
        wait: &mut dyn FnMut(Duration) -> bool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        let lender = self.lender.clone();
        self.decode_into(frame, pool, lender.as_ref(), wait)
    }

    fn borrow_from(&mut self, lender: Arc<dyn PictureLender>) {
        self.lender = Some(lender);
    }

    fn decode_bgra(
        &mut self,
        frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError> {
        if frame < 0 || frame >= self.metadata.frame_count {
            return Err(VideoDecodeError::OutOfRange {
                frame,
                frame_count: self.metadata.frame_count,
            });
        }
        if matches!(self.mode, OutputMode::NativePlanar) {
            let view = self.video.planar_frame(frame as i32).map_err(media_err)?;
            if let Some(format) = kind_to_pixel_format(view.format_kind)
                && !matches!(format, PixelFormat::Yuv444p8)
            {
                let converted_by_ffms2 = view.pixel_format != view.encoded_pixel_format;
                let matrix = self.input_matrix.filter(|_| !converted_by_ffms2);
                let raw = RawVideoFrame {
                    format,
                    width: view.width.max(0) as u32,
                    height: view.height.max(0) as u32,
                    color_space: ColorSpace::from_ffms(view.color_space),
                    color_range: ColorRange::from_ffms(view.color_range),
                    planes: [
                        view.planes[0].map_or(&[], |p| p.bytes),
                        view.planes[1].map_or(&[], |p| p.bytes),
                        view.planes[2].map_or(&[], |p| p.bytes),
                    ],
                    strides: [
                        view.planes[0].map_or(0, |p| p.stride),
                        view.planes[1].map_or(0, |p| p.stride),
                        view.planes[2].map_or(0, |p| p.stride),
                    ],
                };
                let mut indexed = IndexedFrame {
                    bgra: Arc::new(std::mem::take(out)),
                    ..IndexedFrame::default()
                };
                if video_frame_to_bgra(&raw, matrix, &mut indexed) {
                    *out = Arc::try_unwrap(indexed.bgra).unwrap_or_default();
                    return Ok((indexed.width, indexed.height, indexed.stride));
                }
                *out = Arc::try_unwrap(indexed.bgra).unwrap_or_default();
            }
        }
        self.ensure_bgra_mode(self.metadata.width, self.metadata.height)?;
        let view = self.video.frame(frame as i32).map_err(media_err)?;
        let w = view.width.max(0) as u32;
        let h = view.height.max(0) as u32;
        let row_bytes = (w as usize) * 4;
        out.resize(row_bytes * (h as usize), 0);
        for y in 0..h as usize {
            out[y * row_bytes..(y + 1) * row_bytes]
                .copy_from_slice(&view.pixels[y * view.stride..y * view.stride + row_bytes]);
        }
        Ok((w, h, row_bytes))
    }

    fn set_input_matrix(
        &mut self,
        color_space: i32,
        color_range: i32,
    ) -> Result<(), VideoDecodeError> {
        self.video
            .input_matrix(color_space, color_range)
            .map_err(media_err)?;
        let VideoMetadata { width, height, .. } = self.metadata;
        self.input_matrix = Some(YuvMatrix::from_ffms(
            color_space,
            color_range,
            width,
            height,
        ));
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Ffms2DecoderFactory {
    threads: i32,
    media_helper: Option<PathBuf>,
    index_file: Option<IndexFileOf>,
    hardware: Arc<AtomicBool>,
}

impl Ffms2DecoderFactory {
    /// Without `media_helper`, videos are indexed in this process.
    pub fn new(
        threads: i32,
        media_helper: Option<PathBuf>,
        index_file: Option<IndexFileOf>,
    ) -> Self {
        Self {
            threads,
            media_helper,
            index_file,
            hardware: Arc::default(),
        }
    }

    fn open_probed(
        &self,
        file: ProbedFile,
        path: &Path,
        audio_track: Option<i32>,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        init();
        let mut current = None;
        let index = file.index(
            audio_track,
            &|track| self.index_file.as_ref().map(|name| name(path, track)),
            &mut |file| {
                current = read_current(path, file);
                current.is_some()
            },
            progress,
        )?;
        let path_bytes = path.as_os_str().as_encoded_bytes();
        let read = match current {
            Some(read) => read,
            None => Index::read(index.file().as_os_str().as_encoded_bytes())
                .and_then(|read| read.belongs_to(path_bytes).map(|()| read))
                .map_err(open_err(VideoOpenStage::Indexing))?,
        };
        let mut decoder = Ffms2VideoDecoder::open_with_index(path_bytes, &read, self.threads)?;
        decoder.index = Some(index);
        Ok(self.with_hardware(decoder, path))
    }

    fn with_hardware(&self, exact: Ffms2VideoDecoder, path: &Path) -> Box<dyn VideoDecoder> {
        if !self.hardware.load(Ordering::Relaxed) {
            return Box::new(exact);
        }
        let (devices, limits) = (hardware_devices(), Limits::default());
        Box::new(PlayingDecoder::new(exact, path, devices, limits))
    }

    /// Whether videos opened from now on play through the graphics card's decoder.
    pub fn hardware_switch(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.hardware)
    }
}

impl VideoDecoderFactory for Ffms2DecoderFactory {
    fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        self.open_with_progress(path, &mut |_, _| true)
    }

    fn open_with_progress(
        &self,
        path: &Path,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        if let Some(helper) = &self.media_helper {
            let file = IndexHelper::new(helper).probe(path, &mut || progress(0, 0))?;
            let track = file.first_audio_track();
            return self.open_probed(file, path, track, progress);
        }
        let index_file = self.index_file.as_ref();
        let exact = Ffms2VideoDecoder::open_indexed(path, self.threads, index_file, progress)?;
        Ok(self.with_hardware(exact, path))
    }

    fn prober(&self) -> Option<Arc<dyn VideoProber>> {
        let helper = self.media_helper.clone()?;
        Some(Arc::new(Ffms2Prober {
            helper,
            decoders: self.clone(),
        }))
    }
}

struct Ffms2Prober {
    helper: PathBuf,
    decoders: Ffms2DecoderFactory,
}

impl VideoProber for Ffms2Prober {
    fn probe(
        &self,
        path: &Path,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<Box<dyn ProbedVideo>, VideoDecodeError> {
        Ok(Box::new(ProbedFfms2Video {
            file: IndexHelper::new(&self.helper).probe(path, go_on)?,
            path: path.to_path_buf(),
            decoders: self.decoders.clone(),
        }))
    }
}

struct ProbedFfms2Video {
    file: ProbedFile,
    path: PathBuf,
    decoders: Ffms2DecoderFactory,
}

impl ProbedVideo for ProbedFfms2Video {
    fn tracks(&self) -> &MediaProbe {
        self.file.tracks()
    }

    fn open(
        self: Box<Self>,
        audio_track: Option<i32>,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        let Self {
            file,
            path,
            decoders,
        } = *self;
        decoders.open_probed(file, &path, audio_track, progress)
    }
}
