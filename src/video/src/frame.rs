use hikari_media_protocol::probe::MediaProbe;
use hikari_seams::{MediaIndex, Timecodes, VideoMetadata};
use std::any::Any;
use std::collections::VecDeque;
use std::fmt;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum YuvSpace {
    Bt601,
    #[default]
    Bt709,
    Bt2020,
    Fcc,
    Smpte240m,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct YuvMatrix {
    pub cy: i32,
    pub rv: i32,
    pub gu: i32,
    pub gv: i32,
    pub bu: i32,
    pub y_offset: i32,
    pub shift: u32,
}

impl YuvMatrix {
    pub fn for_space(space: YuvSpace, full_range: bool) -> Self {
        let (kr, kb) = match space {
            YuvSpace::Bt601 => (0.299, 0.114),
            YuvSpace::Bt709 => (0.2126, 0.0722),
            YuvSpace::Bt2020 => (0.2627, 0.0593),
            YuvSpace::Fcc => (0.30, 0.11),
            YuvSpace::Smpte240m => (0.212, 0.087),
        };
        let kg = 1.0 - kr - kb;
        let luma = if full_range { 1.0 } else { 255.0 / 219.0 };
        let chroma = if full_range { 1.0 } else { 255.0 / 224.0 };
        let one = f64::from(1i32 << 13);
        let fixed = |v: f64| (v * one).round() as i32;
        Self {
            cy: fixed(luma),
            rv: fixed(2.0 * (1.0 - kr) * chroma),
            gu: fixed(-2.0 * kb * (1.0 - kb) / kg * chroma),
            gv: fixed(-2.0 * kr * (1.0 - kr) / kg * chroma),
            bu: fixed(2.0 * (1.0 - kb) * chroma),
            y_offset: if full_range { 0 } else { 16 },
            shift: 13,
        }
    }

    pub fn from_ffms(color_space: i32, color_range: i32, width: i32, height: i32) -> Self {
        let space = match color_space {
            1 => YuvSpace::Bt709,
            5 | 6 => YuvSpace::Bt601,
            4 => YuvSpace::Fcc,
            7 => YuvSpace::Smpte240m,
            9 | 10 => YuvSpace::Bt2020,
            _ => {
                if width > 1024 || height >= 600 {
                    YuvSpace::Bt709
                } else {
                    YuvSpace::Bt601
                }
            }
        };
        let full = color_range == 2;
        Self::for_space(space, full)
    }
}

#[inline]
fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

/// Converts a single 4:2:0/4:2:2 YUV row into packed BGRA8 pixels using `m`'s fixed-point matrix.
pub fn yuv_row(m: YuvMatrix, y: &[u8], u: &[u8], v: &[u8], width: usize, out_bgra: &mut [u8]) {
    let n = width.min(y.len()).min(out_bgra.len() / 4);
    let round = 1i32 << (m.shift.saturating_sub(1));
    for (x, &luma) in y.iter().enumerate().take(n) {
        let c = m.cy * (i32::from(luma) - m.y_offset);
        let cx = x / 2;
        let d = i32::from(u[cx]) - 128;
        let e = i32::from(v[cx]) - 128;
        let dst = x * 4;
        out_bgra[dst] = clamp_u8((c + m.bu * d + round) >> m.shift);
        out_bgra[dst + 1] = clamp_u8((c + m.gu * d + m.gv * e + round) >> m.shift);
        out_bgra[dst + 2] = clamp_u8((c + m.rv * e + round) >> m.shift);
        out_bgra[dst + 3] = 255;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra8,
    Yuv420p8,
    Yv12,
    Nv12,
    Nv21,
    P010,
    P016,
    Yuv420p10,
    Yuv422p8,
    Yuv444p8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorSpace {
    #[default]
    Unspecified,
    Bt601,
    Bt709,
    Bt2020,
    Fcc,
    Smpte240m,
}

impl ColorSpace {
    pub const fn from_ffms(cs: i32) -> Self {
        match cs {
            1 => Self::Bt709,
            4 => Self::Fcc,
            5 | 6 => Self::Bt601,
            7 => Self::Smpte240m,
            9 | 10 => Self::Bt2020,
            _ => Self::Unspecified,
        }
    }

    pub const fn to_ffms(self) -> i32 {
        match self {
            Self::Unspecified => 2,
            Self::Bt709 => 1,
            Self::Fcc => 4,
            Self::Bt601 => 5,
            Self::Smpte240m => 7,
            Self::Bt2020 => 9,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorRange {
    #[default]
    Unspecified,
    Limited,
    Full,
}

impl ColorRange {
    pub const fn from_ffms(range: i32) -> Self {
        match range {
            1 => Self::Limited,
            2 => Self::Full,
            _ => Self::Unspecified,
        }
    }

    pub const fn to_ffms(self) -> i32 {
        match self {
            Self::Unspecified => 0,
            Self::Limited => 1,
            Self::Full => 2,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct YcbcrPlanes {
    pub width: u32,
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub y_stride: usize,
    pub u_stride: usize,
    pub v_stride: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub color_space: ColorSpace,
    pub color_range: ColorRange,
}

impl YcbcrPlanes {
    pub fn ensure_layout(
        &mut self,
        width: u32,
        height: u32,
        chroma_width: u32,
        chroma_height: u32,
    ) {
        self.width = width;
        self.height = height;
        self.chroma_width = chroma_width;
        self.chroma_height = chroma_height;
        self.y_stride = width as usize;
        self.u_stride = chroma_width as usize;
        self.v_stride = chroma_width as usize;
        self.y.resize(self.y_stride * height as usize, 0);
        self.u.resize(self.u_stride * chroma_height as usize, 0);
        self.v.resize(self.v_stride * chroma_height as usize, 0);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaneBuffer {
    pub bytes: Arc<Vec<u8>>,
    pub stride: usize,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChromaLocation {
    #[default]
    Unspecified,
    Left,
    Center,
    TopLeft,
    Top,
    BottomLeft,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorPrimaries {
    #[default]
    Unspecified,
    Bt709,
    Bt470M,
    Bt470Bg,
    Smpte170M,
    Smpte240M,
    Film,
    Bt2020,
}

impl ColorPrimaries {
    pub const fn from_ffms(primaries: i32) -> Self {
        match primaries {
            1 => Self::Bt709,
            4 => Self::Bt470M,
            5 => Self::Bt470Bg,
            6 => Self::Smpte170M,
            7 => Self::Smpte240M,
            8 => Self::Film,
            9 => Self::Bt2020,
            _ => Self::Unspecified,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorTransfer {
    #[default]
    Unspecified,
    Bt709,
    Smpte170M,
    Linear,
    Iec61966Srgb,
    Bt2020_10,
    Bt2020_12,
    Smpte2084Pq,
    AribStdB67Hlg,
}

impl ColorTransfer {
    pub const fn from_ffms(transfer: i32) -> Self {
        match transfer {
            1 => Self::Bt709,
            6 => Self::Smpte170M,
            8 => Self::Linear,
            13 => Self::Iec61966Srgb,
            14 => Self::Bt2020_10,
            15 => Self::Bt2020_12,
            16 => Self::Smpte2084Pq,
            18 => Self::AribStdB67Hlg,
            _ => Self::Unspecified,
        }
    }
}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuTextureKind {
    DmaBuf,
    D3d11Texture2D,
    DxgiSharedHandle,
    IoSurface,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GpuSurfaceInfo {
    pub kind: GpuTextureKind,
    pub coded_width: u32,
    pub coded_height: u32,
    pub crop_origin: (u32, u32),
    pub plane_count: u8,
    pub adapter_id: Option<u64>,
    pub byte_estimate: usize,
}

/// Thread-safe RAII lease keeping a hardware-decoded GPU frame surface alive until
/// all pipeline and GPU scene references drop.
///
/// # Contracts
/// - **GPU in-flight lifetime:** Presenters must retain an `Arc<dyn GpuFrameLease>`
///   clone until GPU command-buffer completion (not just until paint returns), or
///   hardware decoder pools may overwrite in-flight surfaces.
/// - **Blocking readback:** `download_cpu_planes` performs GPU-to-CPU readback and
///   may block on GPU synchronisation; call it off the UI thread.
pub trait GpuFrameLease: Send + Sync + fmt::Debug + 'static {
    fn info(&self) -> GpuSurfaceInfo;

    fn as_any(&self) -> &(dyn Any + Send + Sync);

    fn download_cpu_planes(&self, pool: &mut FramePool) -> Result<CpuPlanes, VideoDecodeError>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CpuPlanes {
    pub planes: [Option<PlaneBuffer>; 3],
}

impl CpuPlanes {
    pub fn pixel_bytes(&self) -> usize {
        self.planes.iter().flatten().map(|p| p.bytes.len()).sum()
    }
}

/// Memory the window draws from without the picture being copied once more.
pub trait LentMemory: Send + Sync + fmt::Debug + 'static {
    /// Each plane's bytes and stride, in the order of the picture's format. The last row may end after its pixels.
    fn planes_mut(&mut self) -> [Option<(&mut [u8], usize)>; 3];

    fn as_any(&self) -> &(dyn Any + Send + Sync);
}

#[derive(Debug)]
pub enum Loan {
    Memory(Box<dyn LentMemory>),
    /// Everything is lent, enough of it for pictures still waiting to be shown.
    Soon,
    None,
}

/// Lends [`LentMemory`] for pictures shown while playing.
pub trait PictureLender: Send + Sync + 'static {
    fn lend(&self, format: PixelFormat, width: u32, height: u32) -> Loan;
}

/// How long decoding ahead waits for lent memory before it uses its own.
pub const LOAN_PATIENCE: Duration = Duration::from_millis(12);
pub const LOAN_RETRY: Duration = Duration::from_millis(1);

/// Asks `lender` until it lends or `wait` has nothing left to wait for.
pub fn borrow_memory(
    lender: Option<&Arc<dyn PictureLender>>,
    format: PixelFormat,
    (width, height): (u32, u32),
    mut wait: impl FnMut(Duration) -> bool,
) -> Option<Box<dyn LentMemory>> {
    let lender = lender?;
    let asked = Instant::now();
    loop {
        match lender.lend(format, width, height) {
            Loan::Memory(memory) => return Some(memory),
            Loan::Soon if asked.elapsed() < LOAN_PATIENCE && wait(LOAN_RETRY) => {}
            Loan::Soon | Loan::None => return None,
        }
    }
}

#[derive(Clone, Debug)]
pub enum FrameStorage {
    Cpu(CpuPlanes),
    Gpu(Arc<dyn GpuFrameLease>),
    Lent(Arc<dyn LentMemory>),
}

impl FrameStorage {
    pub fn is_gpu(&self) -> bool {
        matches!(self, Self::Gpu(_))
    }

    pub fn as_cpu(&self) -> Option<&CpuPlanes> {
        match self {
            Self::Cpu(cpu) => Some(cpu),
            Self::Gpu(_) | Self::Lent(_) => None,
        }
    }

    pub fn as_gpu(&self) -> Option<&Arc<dyn GpuFrameLease>> {
        match self {
            Self::Cpu(_) | Self::Lent(_) => None,
            Self::Gpu(lease) => Some(lease),
        }
    }

    pub fn estimated_bytes(&self) -> usize {
        match self {
            Self::Cpu(cpu) => cpu.pixel_bytes(),
            Self::Gpu(lease) => lease.info().byte_estimate,
            Self::Lent(_) => 0,
        }
    }
}

/// Decoded video frame carrying backend-neutral colour metadata and either pooled
/// CPU plane buffers or an RAII GPU surface lease (#1763).
#[derive(Clone, Debug)]
pub struct VideoFrame {
    pub index: i64,
    pub pts_us: i64,
    pub width: u32,
    pub height: u32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub format: PixelFormat,
    pub color_space: ColorSpace,
    pub color_range: ColorRange,
    pub chroma_location: ChromaLocation,
    pub color_primaries: ColorPrimaries,
    pub color_transfer: ColorTransfer,
    pub bit_depth: u8,
    pub storage: FrameStorage,
}

impl VideoFrame {
    pub fn is_gpu(&self) -> bool {
        self.storage.is_gpu()
    }

    pub fn as_cpu_planes(&self) -> Option<&CpuPlanes> {
        self.storage.as_cpu()
    }

    pub fn as_gpu_lease(&self) -> Option<&Arc<dyn GpuFrameLease>> {
        self.storage.as_gpu()
    }

    pub fn to_cpu_planes(&self, pool: &mut FramePool) -> Result<CpuPlanes, VideoDecodeError> {
        match &self.storage {
            FrameStorage::Cpu(cpu) => Ok(cpu.clone()),
            FrameStorage::Gpu(lease) => lease.download_cpu_planes(pool),
            FrameStorage::Lent(_) => Err(VideoDecodeError::UnsupportedFormat(
                "lent memory can't be read".to_owned(),
            )),
        }
    }

    pub fn pixel_bytes(&self) -> usize {
        self.storage.estimated_bytes()
    }

    pub fn with_color_override(&self, color_space: ColorSpace, color_range: ColorRange) -> Self {
        let mut copy = self.clone();
        copy.color_space = color_space;
        copy.color_range = color_range;
        copy
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IndexedFrame {
    pub index: i64,
    pub pts_us: i64,
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bgra: Arc<Vec<u8>>,
    pub ycbcr: Option<Arc<YcbcrPlanes>>,
}

/// Bounded pool that recycles `Arc<Vec<u8>>` frame buffers when no external holder remains.
#[derive(Debug)]
pub struct FramePool {
    max_entries: usize,
    free: VecDeque<Vec<u8>>,
}

impl FramePool {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            free: VecDeque::with_capacity(max_entries.max(1)),
        }
    }

    pub fn take(&mut self, bytes: usize) -> Vec<u8> {
        if let Some(pos) = self.free.iter().position(|b| {
            b.capacity() >= bytes && b.capacity() <= bytes.saturating_mul(2).max(4096)
        }) {
            let mut buf = self.free.remove(pos).expect("valid index");
            buf.resize(bytes, 0);
            return buf;
        }
        vec![0u8; bytes]
    }

    pub fn take_uninit_zeroed(&mut self, bytes: usize) -> Vec<u8> {
        let mut buf = self.take(bytes);
        buf.fill(0);
        buf
    }

    /// Reclaims `buf` into the pool if this is the sole `Arc` reference.
    pub fn recycle_arc(&mut self, buf: Arc<Vec<u8>>) -> bool {
        let Ok(raw) = Arc::try_unwrap(buf) else {
            return false;
        };
        self.recycle_vec(raw);
        true
    }

    pub fn recycle_vec(&mut self, buf: Vec<u8>) {
        if buf.capacity() == 0 {
            return;
        }
        if self.free.len() >= self.max_entries {
            self.free.pop_front();
        }
        self.free.push_back(buf);
    }

    pub fn recycle_frame(&mut self, frame: VideoFrame) -> usize {
        match frame.storage {
            FrameStorage::Cpu(cpu) => {
                let mut reclaimed = 0;
                for plane in cpu.planes.into_iter().flatten() {
                    if self.recycle_arc(plane.bytes) {
                        reclaimed += 1;
                    }
                }
                reclaimed
            }
            FrameStorage::Gpu(_) | FrameStorage::Lent(_) => 0,
        }
    }

    pub(crate) fn take_all(&mut self) -> VecDeque<Vec<u8>> {
        std::mem::take(&mut self.free)
    }

    pub fn clear(&mut self) {
        self.free.clear();
    }

    pub fn len(&self) -> usize {
        self.free.len()
    }

    pub fn is_empty(&self) -> bool {
        self.free.is_empty()
    }
}

impl Default for FramePool {
    fn default() -> Self {
        Self::new(16)
    }
}

/// The step at which opening a video failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoOpenStage {
    Read,
    Indexing,
    NoVideoTrack,
    Source,
    Convert,
    HelperMissing,
    HelperEnded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VideoDecodeError {
    NotOpen,
    Open(VideoOpenStage, String),
    OutOfRange { frame: i64, frame_count: i64 },
    UnsupportedFormat(String),
    Backend(String),
}

impl fmt::Display for VideoDecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotOpen => f.write_str("video source is not open"),
            Self::OutOfRange { frame, frame_count } => {
                write!(f, "frame {frame} is out of range (0..{frame_count})")
            }
            Self::Open(_, msg) | Self::UnsupportedFormat(msg) | Self::Backend(msg) => {
                f.write_str(msg)
            }
        }
    }
}

impl std::error::Error for VideoDecodeError {}

/// L0 video decoder contract implemented by L1 `hikari-ffms2`, `DummyVideoDecoder`, and test fakes.
pub trait VideoDecoder: Send {
    fn metadata(&self) -> VideoMetadata;

    fn timecodes(&self) -> &Timecodes;

    /// Exact per-frame presentation timestamps in microseconds when available.
    fn frame_pts_us(&self) -> &[i64] {
        &[]
    }

    fn keyframes(&self) -> &[i64];

    /// The index the video was opened with. A decoder that wraps another passes it on.
    fn index(&self) -> Option<&MediaIndex> {
        None
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError>;

    /// [`Self::decode_frame`] for frames shown while playing, possibly from a faster decoder with the same pictures
    /// and into lent memory. `wait` sleeps and says whether the frame is still wanted.
    fn decode_playing_frame(
        &mut self,
        frame: i64,
        pool: &mut FramePool,
        wait: &mut dyn FnMut(Duration) -> bool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        let _ = wait;
        self.decode_frame(frame, pool)
    }

    /// Where [`Self::decode_playing_frame`] may borrow memory from now on.
    fn borrow_from(&mut self, lender: Arc<dyn PictureLender>) {
        let _ = lender;
    }

    fn playback_paused(&mut self) {}

    /// Playback has been over for a while: frees everything only playing needs.
    fn rest(&mut self) {}

    /// Why playing went back to the slower decoder, told once.
    fn take_fallback_reason(&mut self) -> Option<String> {
        None
    }

    fn decode_bgra(
        &mut self,
        frame: i64,
        out: &mut Vec<u8>,
    ) -> Result<(u32, u32, usize), VideoDecodeError>;

    fn set_input_matrix(
        &mut self,
        _color_space: i32,
        _color_range: i32,
    ) -> Result<(), VideoDecodeError> {
        Ok(())
    }
}

/// Reads the tracks of a video before it is opened, so that the user can choose one.
pub trait VideoProber: Send + Sync + 'static {
    /// `go_on` returns false to cancel.
    fn probe(
        &self,
        path: &Path,
        go_on: &mut dyn FnMut() -> bool,
    ) -> Result<Box<dyn ProbedVideo>, VideoDecodeError>;
}

/// A video whose tracks are known and which isn't open yet.
pub trait ProbedVideo: Send {
    fn tracks(&self) -> &MediaProbe;

    /// As [`VideoDecoderFactory::open_with_progress`], indexing `audio_track` for its sound.
    fn open(
        self: Box<Self>,
        audio_track: Option<i32>,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError>;
}

/// Factory injected by L4 `hikari-app` to open concrete L1 video decoders without coupling L3 to L1.
pub trait VideoDecoderFactory: Send + Sync + 'static {
    fn open(&self, path: &Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError>;

    /// Opens `path`, calling `progress` with the bytes done and in total while it indexes;
    /// returning false from it cancels the open.
    fn open_with_progress(
        &self,
        path: &Path,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
        let _ = progress;
        self.open(path)
    }

    /// `None` if this opens videos without telling their tracks first.
    fn prober(&self) -> Option<Arc<dyn VideoProber>> {
        None
    }
}
