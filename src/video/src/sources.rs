use crate::frame::{
    ChromaLocation, ColorPrimaries, ColorRange, ColorSpace, ColorTransfer, CpuPlanes, FramePool,
    FrameStorage, PixelFormat, PlaneBuffer, VideoDecodeError, VideoDecoder, VideoFrame,
};
use hikari_document::SubtitleDocument;
use hikari_seams::{Timecodes, VideoMetadata};
use hikari_subtitle::{Record, SectionKind};
use std::cmp::Ordering;
use std::sync::Arc;

pub const VIDEO_EXTENSIONS: [&str; 18] = [
    "mkv", "mp4", "avi", "mov", "webm", "ts", "m2ts", "wmv", "y4m", "m4v", "flv", "ogm", "asf",
    "rmvb", "rm", "3gp", "mpg", "mpeg",
];

pub fn is_video_extension(ext: &str) -> bool {
    VIDEO_EXTENSIONS.contains(&ext)
}

pub fn is_next_file_video(path: &str) -> bool {
    let ext = match path.rfind('.') {
        Some(dot) => &path[dot + 1..],
        None => path,
    };
    is_video_extension(&ext.to_ascii_lowercase())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathFormat {
    Unix,
    Dos,
}

pub fn next_file_folder(path: &str, format: PathFormat) -> String {
    let dos = format == PathFormat::Dos;
    let is_sep = |c: u8| c == b'/' || (dos && c == b'\\');
    let sep = if dos { '\\' } else { '/' };
    let bytes = path.as_bytes();
    let volume: &str = if dos {
        if let Some(stripped) = path.strip_prefix(r"\\?\") {
            let end = stripped.find('\\').map_or(path.len(), |i| i + 4);
            &path[..end]
        } else if bytes.len() > 2 && is_sep(bytes[0]) && is_sep(bytes[1]) && !is_sep(bytes[2]) {
            let mut end = 3;
            while end < bytes.len() && !is_sep(bytes[end]) {
                end += 1;
            }
            &path[..end]
        } else if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            &path[..2]
        } else {
            ""
        }
    } else {
        ""
    };

    let rest = &path[volume.len()..];
    let rest_bytes = rest.as_bytes();
    let last = rest_bytes.iter().rposition(|&b| is_sep(b));
    let mut out = volume.to_owned();
    let Some(last) = last else {
        return out;
    };
    let folder = &rest[..=last];
    let folder_bytes = folder.as_bytes();
    if is_sep(folder_bytes[0]) {
        out.push(sep);
    }
    let mut first = true;
    let mut i = 0;
    while i < folder_bytes.len() {
        let mut end = i;
        while end < folder_bytes.len() && !is_sep(folder_bytes[end]) {
            end += 1;
        }
        if end > i {
            if !first {
                out.push(sep);
            }
            out.push_str(&folder[i..end]);
            first = false;
        }
        i = end + 1;
    }
    out
}

fn next_code_point(bytes: &[u8], i: &mut usize) -> u32 {
    let lead = bytes[*i];
    let len = if lead < 0x80 {
        1
    } else if (lead >> 5) == 0x6 {
        2
    } else if (lead >> 4) == 0xE {
        3
    } else if (lead >> 3) == 0x1E {
        4
    } else {
        0
    };
    if len > 1 && *i + len <= bytes.len() {
        let mut c = u32::from(lead & (0x7F >> len));
        let mut valid = true;
        for k in 1..len {
            let next = bytes[*i + k];
            valid &= (next & 0xC0) == 0x80;
            c = (c << 6) | u32::from(next & 0x3F);
        }
        if valid {
            *i += len;
            return c;
        }
    }
    *i += 1;
    u32::from(lead)
}

pub fn natural_name_compare(a: &str, b: &str) -> Ordering {
    natural_name_compare_with(a, b, |c| {
        if (b'A' as u32..=b'Z' as u32).contains(&c) {
            c + (b'a' as u32 - b'A' as u32)
        } else {
            c
        }
    })
}

pub fn natural_name_compare_with(a: &str, b: &str, mut lower: impl FnMut(u32) -> u32) -> Ordering {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    let (mut i, mut j) = (0usize, 0usize);
    while i < ab.len() && j < bb.len() {
        if ab[i].is_ascii_digit() && bb[j].is_ascii_digit() {
            let mut end_a = i;
            while end_a < ab.len() && ab[end_a].is_ascii_digit() {
                end_a += 1;
            }
            let mut end_b = j;
            while end_b < bb.len() && bb[end_b].is_ascii_digit() {
                end_b += 1;
            }
            while i < end_a && ab[i] == b'0' {
                i += 1;
            }
            while j < end_b && bb[j] == b'0' {
                j += 1;
            }
            let len_ord = (end_a - i).cmp(&(end_b - j));
            if len_ord != Ordering::Equal {
                return len_ord;
            }
            let dig_ord = ab[i..end_a].cmp(&bb[j..end_b]);
            if dig_ord != Ordering::Equal {
                return dig_ord;
            }
            i = end_a;
            j = end_b;
            continue;
        }
        let ca = lower(next_code_point(ab, &mut i));
        let cb = lower(next_code_point(bb, &mut j));
        if ca != cb {
            return ca.cmp(&cb);
        }
    }
    let left_a = i < ab.len();
    let left_b = j < bb.len();
    if left_a != left_b {
        return if left_a {
            Ordering::Greater
        } else {
            Ordering::Less
        };
    }
    ab.cmp(bb)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NextFileStep {
    Open(String),
    Restart,
}

#[derive(Default)]
pub struct NextFileWalker {
    files: Vec<String>,
    actual_file: usize,
}

impl NextFileWalker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn position(&self) -> usize {
        self.actual_file
    }

    pub fn step(
        &mut self,
        listing: Option<Vec<String>>,
        current: &str,
        next: bool,
    ) -> NextFileStep {
        if let Some(mut files) = listing {
            files.sort_by(|x, y| natural_name_compare(x, y));
            self.files = files;
        }
        let count = self.files.len();
        if count == 0 {
            self.actual_file = 0;
            return NextFileStep::Restart;
        }
        if let Some(pos) = self.files.iter().position(|f| f == current) {
            self.actual_file = pos;
        }
        if next && self.actual_file >= count - 1 {
            self.actual_file = count - 1;
            return NextFileStep::Restart;
        }
        if !next && self.actual_file == 0 {
            return NextFileStep::Restart;
        }
        if next {
            for k in (self.actual_file + 1)..count {
                if is_next_file_video(&self.files[k]) {
                    self.actual_file = k;
                    return NextFileStep::Open(self.files[k].clone());
                }
            }
        } else {
            for k in (0..self.actual_file).rev() {
                if is_next_file_video(&self.files[k]) {
                    self.actual_file = k;
                    return NextFileStep::Open(self.files[k].clone());
                }
            }
        }
        NextFileStep::Restart
    }
}

pub const DUMMY_VIDEO_PREFIX: &str = "?dummy";
pub const DUMMY_VIDEO_DRAWN_LIMIT: i32 = 8192;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DummyFrameRate {
    pub fps: f64,
    pub numerator: i64,
    pub denominator: i64,
}

impl DummyFrameRate {
    pub const fn exact(self) -> bool {
        self.denominator > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DummyVideo {
    pub rate: DummyFrameRate,
    pub frames: i32,
    pub width: i32,
    pub height: i32,
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub pattern: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DummyVideoError {
    InvalidFps,
}

pub fn is_dummy_video(path: &str) -> bool {
    path.starts_with('?')
}

pub fn parse_dummy_frame_rate(text: &str) -> Option<DummyFrameRate> {
    if text.is_empty() {
        return None;
    }
    if !text.contains('/')
        && let Ok(fps) = text.parse::<f64>()
        && fps.is_finite()
    {
        return Some(DummyFrameRate {
            fps,
            numerator: 0,
            denominator: 0,
        });
    }
    let (num_s, den_s) = text.split_once('/')?;
    let num = num_s.parse::<i32>().ok().filter(|&v| v > 0)?;
    let den = den_s.parse::<i32>().ok().filter(|&v| v > 0)?;
    Some(DummyFrameRate {
        fps: f64::from(num) / f64::from(den),
        numerator: i64::from(num),
        denominator: i64::from(den),
    })
}

pub fn dummy_video_frames(fps_text: &str, duration_ms: i32) -> Result<i32, DummyVideoError> {
    let rate = parse_dummy_frame_rate(fps_text).ok_or(DummyVideoError::InvalidFps)?;
    if !(15.0..=120.0).contains(&rate.fps) {
        return Err(DummyVideoError::InvalidFps);
    }
    if rate.exact() {
        Ok((i64::from(duration_ms) * rate.numerator / (1000 * rate.denominator)) as i32)
    } else {
        let frametime = (1000.0_f64 / rate.fps) as f32;
        Ok((duration_ms as f32 / frametime) as i32)
    }
}

#[allow(clippy::too_many_arguments)]
pub fn dummy_video_text(
    fps_text: &str,
    duration_ms: i32,
    width: i32,
    height: i32,
    red: u8,
    green: u8,
    blue: u8,
    pattern: bool,
) -> Result<String, DummyVideoError> {
    let frames = dummy_video_frames(fps_text, duration_ms)?;
    let rate = parse_dummy_frame_rate(fps_text).ok_or(DummyVideoError::InvalidFps)?;
    let fps_str = if rate.exact() {
        format!("{}/{}", rate.numerator, rate.denominator)
    } else {
        format!("{:.6}", f64::from(rate.fps as f32))
    };
    let pat = if pattern { "c" } else { "" };
    Ok(format!(
        "?dummy:{fps_str}:{frames}:{width}:{height}:{red}:{green}:{blue}:{pat}"
    ))
}

fn c_atoi(s: &str) -> i32 {
    let trimmed = s.trim_start();
    let (neg, rest) = if let Some(r) = trimmed.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = trimmed.strip_prefix('+') {
        (false, r)
    } else {
        (false, trimmed)
    };
    let mut acc: i64 = 0;
    for b in rest.bytes() {
        if !b.is_ascii_digit() {
            break;
        }
        acc = acc.saturating_mul(10).saturating_add(i64::from(b - b'0'));
    }
    if neg { (-acc) as i32 } else { acc as i32 }
}

pub fn parse_dummy_video(text: &str) -> Option<DummyVideo> {
    let tokens: Vec<&str> = text.split(':').collect();
    if tokens.len() < 9 {
        return None;
    }
    let rate = parse_dummy_frame_rate(tokens[1])?;
    let frames = c_atoi(tokens[2]);
    let width = c_atoi(tokens[3]);
    let height = c_atoi(tokens[4]);
    if frames < 1 || width <= 0 || height <= 0 {
        return None;
    }
    Some(DummyVideo {
        rate,
        frames,
        width,
        height,
        red: c_atoi(tokens[5]) as u8,
        green: c_atoi(tokens[6]) as u8,
        blue: c_atoi(tokens[7]) as u8,
        pattern: tokens[8] == "c",
    })
}

pub fn dummy_video_drawn_size(video: &DummyVideo) -> (i32, i32) {
    let max_dim = video.width.max(video.height);
    if max_dim <= DUMMY_VIDEO_DRAWN_LIMIT {
        return (video.width, video.height);
    }
    let scale = f64::from(DUMMY_VIDEO_DRAWN_LIMIT) / f64::from(max_dim);
    (
        ((f64::from(video.width) * scale).round() as i32).max(1),
        ((f64::from(video.height) * scale).round() as i32).max(1),
    )
}

fn clip_colour(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

fn rgb_to_hsl(r_in: i32, g_in: i32, b_in: i32) -> (u8, u8, u8) {
    let (r, g, b) = (
        r_in as f32 / 255.0,
        g_in as f32 / 255.0,
        b_in as f32 / 255.0,
    );
    let max_rgb = r.max(g).max(b);
    let min_rgb = r.min(g).min(b);
    let l = (min_rgb + max_rgb) / 2.0;
    let (mut h, s) = if (min_rgb - max_rgb).abs() == 0.0 {
        (0.0_f32, 0.0_f32)
    } else {
        let s = if l < 0.5 {
            (max_rgb - min_rgb) / (max_rgb + min_rgb)
        } else {
            (max_rgb - min_rgb) / (2.0 - max_rgb - min_rgb)
        };
        let h = if r == max_rgb {
            (g - b) / (max_rgb - min_rgb)
        } else if g == max_rgb {
            (b - r) / (max_rgb - min_rgb) + 2.0
        } else {
            (r - g) / (max_rgb - min_rgb) + 4.0
        };
        (h, s)
    };
    if h < 0.0 {
        h += 6.0;
    }
    if h >= 6.0 {
        h -= 6.0;
    }
    (
        clip_colour((h * 256.0 / 6.0) as i32),
        clip_colour((s * 255.0) as i32),
        clip_colour((l * 255.0) as i32),
    )
}

fn hsl_to_rgb(h_in: u8, s_in: u8, l_in: u8) -> (u8, u8, u8) {
    if s_in == 0 {
        return (l_in, l_in, l_in);
    }
    if l_in == 128 && s_in == 255 {
        match h_in {
            0 | 255 => return (255, 0, 0),
            43 => return (255, 255, 0),
            85 => return (0, 255, 0),
            128 => return (0, 255, 255),
            171 => return (0, 0, 255),
            213 => return (255, 0, 255),
            _ => {}
        }
    }
    let (h, s, l) = (
        f32::from(h_in) / 255.0,
        f32::from(s_in) / 255.0,
        f32::from(l_in) / 255.0,
    );
    let temp2 = if l < 0.5 {
        (f64::from(l) * (1.0 + f64::from(s))) as f32
    } else {
        l + s - l * s
    };
    let temp1 = 2.0 * l - temp2;
    let mut temp3 = [h + 1.0 / 3.0, h, h - 1.0 / 3.0];
    if temp3[0] > 1.0 {
        temp3[0] -= 1.0;
    }
    if temp3[2] < 0.0 {
        temp3[2] += 1.0;
    }
    let mut out = [0.0_f32; 3];
    for i in 0..3 {
        out[i] = if 6.0 * temp3[i] < 1.0 {
            temp1 + (temp2 - temp1) * 6.0 * temp3[i]
        } else if 2.0 * temp3[i] < 1.0 {
            temp2
        } else if 3.0 * temp3[i] < 2.0 {
            temp1 + (temp2 - temp1) * ((2.0 / 3.0) - temp3[i]) * 6.0
        } else {
            temp1
        };
    }
    (
        clip_colour((out[0] * 255.0) as i32),
        clip_colour((out[1] * 255.0) as i32),
        clip_colour((out[2] * 255.0) as i32),
    )
}

pub fn dummy_video_frame(video: &DummyVideo) -> Vec<u8> {
    if video.width <= 0 || video.height <= 0 {
        return Vec::new();
    }
    let (w, h) = dummy_video_drawn_size(video);
    let (r, g, b) = (video.red, video.green, video.blue);
    let mut buf = vec![0u8; (w as usize) * (h as usize) * 4];
    if video.pattern {
        let (hh, ss, mut ll) = rgb_to_hsl(i32::from(r), i32::from(b), i32::from(g));
        ll = ll.wrapping_add(24);
        if ll < 24 {
            ll = ll.wrapping_sub(48);
        }
        let (r1, b1, g1) = hsl_to_rgb(hh, ss, ll);
        let mut ch1 = false;
        for y in 0..h as usize {
            if y % 10 == 0 {
                ch1 = !ch1;
            }
            let mut ch = ch1;
            for x in 0..w as usize {
                if x % 10 == 0 && x > 0 {
                    ch = !ch;
                }
                let off = (y * (w as usize) + x) * 4;
                buf[off] = if ch { b } else { b1 };
                buf[off + 1] = if ch { g } else { g1 };
                buf[off + 2] = if ch { r } else { r1 };
                buf[off + 3] = 0xff;
            }
        }
    } else {
        for px in buf.as_chunks_mut::<4>().0 {
            px[0] = b;
            px[1] = g;
            px[2] = r;
            px[3] = 0xff;
        }
    }
    buf
}

fn saturate_i32(v: f64) -> i32 {
    if v >= f64::from(i32::MAX) {
        i32::MAX
    } else {
        v as i32
    }
}

pub fn dummy_video_frame_ms(video: &DummyVideo, frame: i32) -> i32 {
    if video.rate.exact() {
        let whole = 1000 * video.rate.denominator / video.rate.numerator;
        let part = 1000 * video.rate.denominator % video.rate.numerator;
        saturate_i32(
            f64::from(frame) * (whole as f64)
                + ((i64::from(frame) * part / video.rate.numerator) as f64),
        )
    } else {
        let fps = video.rate.fps as f32;
        let duration = if fps > 0.0 { 1000.0_f32 / fps } else { 0.0 };
        saturate_i32(f64::from(frame) * f64::from(duration))
    }
}

pub fn dummy_video_timecodes(video: &DummyVideo) -> Vec<i32> {
    let n = video.frames.max(0);
    (0..n).map(|f| dummy_video_frame_ms(video, f)).collect()
}

pub fn dummy_video_audio_frames(video: &DummyVideo, sample_rate: i32) -> i64 {
    let frames = f64::from(video.frames.max(0));
    if video.rate.exact() {
        (frames * (video.rate.denominator as f64) * f64::from(sample_rate)
            / (video.rate.numerator as f64))
            .round() as i64
    } else {
        let fps = video.rate.fps as f32;
        let duration = if fps > 0.0 {
            f64::from(1000.0_f32 / fps)
        } else {
            0.0
        };
        (frames * duration * f64::from(sample_rate) / 1000.0).round() as i64
    }
}

pub struct DummyVideoDecoder {
    video: DummyVideo,
    metadata: VideoMetadata,
    timecodes: Timecodes,
    drawn: (u32, u32),
    bgra: Arc<Vec<u8>>,
}

impl DummyVideoDecoder {
    pub fn from_spec(spec: &str) -> Result<Self, VideoDecodeError> {
        let video = parse_dummy_video(spec)
            .ok_or_else(|| VideoDecodeError::Backend("invalid dummy video spec".to_owned()))?;
        Ok(Self::new(video))
    }

    pub fn new(video: DummyVideo) -> Self {
        let (dw, dh) = dummy_video_drawn_size(&video);
        let pts_ms: Vec<i64> = dummy_video_timecodes(&video)
            .into_iter()
            .map(i64::from)
            .collect();
        let default_frame_ms = if video.rate.fps > 0.0 {
            1000.0 / video.rate.fps
        } else {
            1000.0 / 23.976
        };
        let duration_ms = pts_ms
            .last()
            .copied()
            .map_or(0, |last| last + default_frame_ms.round() as i64);
        let timecodes = Timecodes::vfr(pts_ms, default_frame_ms);
        let metadata = VideoMetadata {
            width: video.width,
            height: video.height,
            sar_num: 1,
            sar_den: 1,
            aspect_override: None,
            color_space: 0,
            color_range: 2,
            primaries: 1,
            transfer: 1,
            bit_depth: 8,
            frame_count: i64::from(video.frames),
            duration_ms,
        };
        let bgra = Arc::new(dummy_video_frame(&video));
        Self {
            video,
            metadata,
            timecodes,
            drawn: (dw as u32, dh as u32),
            bgra,
        }
    }
}

impl VideoDecoder for DummyVideoDecoder {
    fn metadata(&self) -> VideoMetadata {
        self.metadata
    }

    fn timecodes(&self) -> &Timecodes {
        &self.timecodes
    }

    fn keyframes(&self) -> &[i64] {
        &[]
    }

    fn decode_frame(
        &mut self,
        frame: i64,
        _pool: &mut FramePool,
    ) -> Result<VideoFrame, VideoDecodeError> {
        if frame < 0 || frame >= self.metadata.frame_count {
            return Err(VideoDecodeError::OutOfRange {
                frame,
                frame_count: self.metadata.frame_count,
            });
        }
        let (w, h) = self.drawn;
        Ok(VideoFrame {
            index: frame,
            pts_us: i64::from(dummy_video_frame_ms(&self.video, frame as i32)) * 1_000,
            width: w,
            height: h,
            sar_num: 1,
            sar_den: 1,
            format: PixelFormat::Bgra8,
            color_space: ColorSpace::Bt709,
            color_range: ColorRange::Full,
            chroma_location: ChromaLocation::Unspecified,
            color_primaries: ColorPrimaries::Bt709,
            color_transfer: ColorTransfer::Iec61966Srgb,
            bit_depth: 8,
            storage: FrameStorage::Cpu(CpuPlanes {
                planes: [
                    Some(PlaneBuffer {
                        bytes: Arc::clone(&self.bgra),
                        stride: (w as usize) * 4,
                        width: w,
                        height: h,
                    }),
                    None,
                    None,
                ],
            }),
        })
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
        out.clear();
        out.extend_from_slice(&self.bgra);
        Ok((self.drawn.0, self.drawn.1, (self.drawn.0 as usize) * 4))
    }
}

pub fn next_chapter(chapters: &[i32], vrtime: i32, prev_chap: &mut i32) -> Option<i32> {
    let size = chapters.len() as i32;
    if size < 1 {
        return None;
    }
    for j in 0..size {
        let ntime = if j >= size - 1 {
            i32::MAX
        } else {
            chapters[(j + 1) as usize]
        };
        if ntime > vrtime {
            let mut jj = if j >= size - 1 || (j == 0 && chapters[0] >= vrtime) {
                0
            } else {
                j + 1
            };
            if jj == *prev_chap {
                jj = if jj >= size - 1 { 0 } else { jj + 1 };
            }
            *prev_chap = jj;
            return Some(jj);
        }
    }
    None
}

pub fn previous_chapter(chapters: &[i32], vrtime: i32, prev_chap: &mut i32) -> Option<i32> {
    let size = chapters.len() as i32;
    if size < 1 {
        return None;
    }
    for j in 0..size {
        let ntime = if j >= size - 1 {
            i32::MAX
        } else {
            chapters[(j + 1) as usize]
        };
        if ntime > vrtime {
            let mut jj = j.max(0);
            if jj == *prev_chap {
                jj = if jj < 1 { size - 1 } else { jj - 1 };
            }
            *prev_chap = jj;
            return Some(jj);
        }
    }
    None
}

pub fn current_chapter(chapters: &[i32], now_ms: i32) -> i32 {
    let size = chapters.len() as i32;
    for j in 0..size {
        let ntime = if j >= size - 1 {
            i32::MAX
        } else {
            chapters[(j + 1) as usize]
        };
        if ntime > now_ms {
            return j;
        }
    }
    -1
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioStreamInfo {
    pub has_name: bool,
    pub name: String,
    pub has_language: bool,
    pub language: String,
    pub codec: String,
}

pub fn audio_stream_label(track: &AudioStreamInfo) -> String {
    let mut name = if track.has_name {
        track.name.clone()
    } else {
        String::new()
    };
    let mut language = if track.has_language {
        track.language.clone()
    } else {
        String::new()
    };
    if track.has_language
        && let (Some(start), Some(end)) = (language.rfind('['), language.rfind(']'))
        && end > start
    {
        if name.is_empty() && start > 1 {
            name = language[..start].to_owned();
        }
        language = language[start + 1..end].to_owned();
    }
    let mut desc = String::new();
    if track.has_name {
        desc.push_str(&name);
    }
    if track.has_language {
        if track.has_name {
            desc.push_str(" [");
        }
        desc.push_str(&language);
        if track.has_name {
            desc.push(']');
        }
    }
    if desc.is_empty() {
        desc.push_str("Untitled");
    }
    format!("A: {desc} ({})", track.codec)
}

pub fn keyframes_without_video(frames: &[i32]) -> Vec<i32> {
    let fps = 24_000.0_f32 / 1_001.0_f32;
    let mut ms: Vec<i32> = frames
        .iter()
        .map(|&f| {
            let v = (f64::from(f) * 1000.0 / f64::from(fps)).floor();
            v as i32
        })
        .collect();
    ms.sort_unstable();
    ms.dedup();
    ms
}

pub const fn keyframe_snap_without_video(key_ms: i32) -> i32 {
    ((key_ms - 21) / 10) * 10
}

pub const TIMECODES_FILE_KEY: &[u8] = b"Timecodes File";
pub const KEYFRAMES_FILE_KEY: &[u8] = b"Keyframes File";

pub fn project_value(document: &SubtitleDocument, key: &[u8]) -> Option<String> {
    if let Some(v) = document.project_garbage(key) {
        return Some(String::from_utf8_lossy(&v).into_owned());
    }
    for section in document.parts().sections.iter() {
        if section.kind != SectionKind::ScriptInfo {
            continue;
        }
        for rec in section.records.iter() {
            if let Record::Property(p) = rec
                && p.key == key
            {
                return Some(String::from_utf8_lossy(&p.value).into_owned());
            }
        }
    }
    None
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SavedView {
    pub active_line: Option<i32>,
    pub scroll: Option<i32>,
    pub video_frame: Option<i32>,
    pub aspect: Option<f64>,
}

pub fn saved_view(document: &SubtitleDocument) -> SavedView {
    let int_val = |k: &[u8]| project_value(document, k).map(|s| c_atoi(&s));
    let mut view = SavedView {
        active_line: int_val(b"Active Line"),
        scroll: int_val(b"Scroll Position"),
        video_frame: int_val(b"Video Position"),
        aspect: None,
    };
    match int_val(b"Video AR Mode").unwrap_or(0) {
        1 => view.aspect = Some(4.0 / 3.0),
        2 => view.aspect = Some(16.0 / 9.0),
        3 => view.aspect = Some(2.35),
        4 => {
            if let Some(v) = project_value(document, b"Video AR Value")
                && let Ok(parsed) = v.trim().parse::<f64>()
                && parsed > 0.0
            {
                view.aspect = Some(parsed);
            }
        }
        _ => {}
    }
    view
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaReference {
    pub authored: String,
    pub resolved: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaAssociations {
    pub video: Option<MediaReference>,
    pub audio: Option<MediaReference>,
    pub keyframes: Option<MediaReference>,
    pub timecodes: Option<MediaReference>,
}

impl MediaAssociations {
    pub fn offers_anything(&self) -> bool {
        [&self.video, &self.audio, &self.keyframes, &self.timecodes]
            .into_iter()
            .any(|entry| entry.as_ref().is_some_and(|r| r.resolved.is_some()))
    }
}

fn is_abs_path(path: &str, windows: bool) -> bool {
    if windows {
        path.as_bytes().get(1) == Some(&b':')
    } else {
        path.starts_with('/')
    }
}

fn dir_of(path: &str, windows: bool) -> &str {
    let at = if windows {
        path.rfind(['\\', '/'])
    } else {
        path.rfind('/')
    };
    at.map_or("", |i| &path[..=i])
}

pub fn resolve_media_associations(
    document: &SubtitleDocument,
    subtitle_path: &str,
    exists: impl Fn(&str) -> bool,
    windows: bool,
) -> MediaAssociations {
    let dir = dir_of(subtitle_path, windows);
    let resolve_one = |key: &[u8]| -> Option<MediaReference> {
        let authored = project_value(document, key)?;
        if authored.is_empty() {
            return None;
        }
        let mut resolved = None;
        if key == b"Video File" && authored.starts_with(DUMMY_VIDEO_PREFIX) {
            resolved = Some(authored.clone());
        } else if is_abs_path(&authored, windows) {
            if exists(&authored) {
                resolved = Some(authored.clone());
            }
        } else if !dir.is_empty() {
            let joined = format!("{dir}{authored}");
            if exists(&joined) {
                resolved = Some(joined);
            }
        }
        Some(MediaReference { authored, resolved })
    };

    MediaAssociations {
        video: resolve_one(b"Video File"),
        audio: resolve_one(b"Audio File"),
        keyframes: resolve_one(KEYFRAMES_FILE_KEY),
        timecodes: resolve_one(TIMECODES_FILE_KEY),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    pub num: i64,
    pub den: i64,
}

impl Default for Ratio {
    fn default() -> Self {
        Self { num: 0, den: 1 }
    }
}

impl Ratio {
    pub fn reduced(num: i64, den: i64) -> Self {
        if num <= 0 || den <= 0 {
            return Self::default();
        }
        let g = gcd(num, den);
        Self {
            num: num / g,
            den: den / g,
        }
    }
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a.abs().max(1)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PixelFormatDetails {
    pub name: String,
    pub rgb: bool,
    pub components: i32,
    pub chroma_shift_x: i32,
    pub chroma_shift_y: i32,
    pub bit_depth: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoDetails {
    pub path: String,
    pub width: i32,
    pub height: i32,
    pub aspect: Ratio,
    pub fps: Ratio,
    pub variable_rate: bool,
    pub frame_times_replaced: bool,
    pub frames: i32,
    pub last_frame_ms: i32,
    pub pixel_format: PixelFormatDetails,
    pub tagged: bool,
    pub matrix: String,
    pub script_matrix: String,
}

pub fn rate_decimal(fps: Ratio) -> String {
    if fps.num <= 0 || fps.den <= 0 {
        return String::new();
    }
    let mut s = format!("{:.3}", (fps.num as f64) / (fps.den as f64));
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

pub const fn rate_is_rounded(fps: Ratio) -> bool {
    fps.num > 0 && fps.den > 0 && (fps.num * 1000) % fps.den != 0
}

pub fn chroma_subsampling(format: &PixelFormatDetails) -> &'static str {
    if format.rgb || format.components < 3 {
        return "";
    }
    match format.chroma_shift_x * 10 + format.chroma_shift_y {
        0 => "4:4:4",
        1 => "4:4:0",
        10 => "4:2:2",
        11 => "4:2:0",
        20 => "4:1:1",
        22 => "4:1:0",
        _ => "",
    }
}

pub fn length_text(ms: i32) -> String {
    let ms = ms.max(0);
    format!(
        "{}:{:02}:{:02}.{:02}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1_000) % 60,
        (ms % 1_000) / 10
    )
}

/// One raw video chapter with its start time in milliseconds and display title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoChapter {
    pub start_ms: i32,
    pub end_ms: i32,
    pub title: String,
}

/// Menu row for a video chapter entry (`Chapters` submenu and context menu).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoChapterRow {
    pub label: String,
    pub time: String,
    pub start_ms: i32,
    pub checked: bool,
}

/// Menu row for a video audio stream entry (`Audio track` submenu and context menu).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoAudioStreamRow {
    pub track_index: i32,
    pub label: String,
    pub checked: bool,
}

/// Chapter and audio-stream menu state for an open video file.
#[derive(Clone, Debug, Default)]
pub struct VideoChaptersAndStreams {
    chapters: Vec<VideoChapter>,
    audio_streams: Vec<(i32, AudioStreamInfo)>,
    active_audio: usize,
    prev_chapter: i32,
}

impl VideoChaptersAndStreams {
    pub fn from_metadata(
        chapters: Vec<VideoChapter>,
        audio_streams: Vec<(i32, AudioStreamInfo)>,
        accepted_audio_language: &str,
    ) -> Self {
        let accepted = accepted_audio_language.trim();
        let active_audio = if accepted.is_empty() {
            0
        } else {
            audio_streams
                .iter()
                .position(|(_, info)| {
                    info.has_language && info.language.eq_ignore_ascii_case(accepted)
                })
                .unwrap_or(0)
        };
        Self {
            chapters,
            audio_streams,
            active_audio,
            prev_chapter: -1,
        }
    }

    pub fn chapter_count(&self) -> usize {
        self.chapters.len()
    }

    pub fn chapters_enabled(&self) -> bool {
        !self.chapters.is_empty()
    }

    pub fn chapter_starts_ms(&self) -> Vec<i32> {
        self.chapters.iter().map(|c| c.start_ms).collect()
    }

    pub fn chapters_at_ms(&self, now_ms: i32) -> Vec<VideoChapterRow> {
        let starts = self.chapter_starts_ms();
        let active = current_chapter(&starts, now_ms);
        self.chapters
            .iter()
            .enumerate()
            .map(|(i, c)| VideoChapterRow {
                label: c.title.clone(),
                time: length_text(c.start_ms),
                start_ms: c.start_ms,
                checked: i as i32 == active,
            })
            .collect()
    }

    pub fn select_chapter(&mut self, index: usize) -> Option<i32> {
        let ms = self.chapters.get(index)?.start_ms;
        self.prev_chapter = index as i32;
        Some(ms)
    }

    pub fn chapter_start_ms(&self, index: usize) -> Option<i32> {
        self.chapters.get(index).map(|c| c.start_ms)
    }

    pub fn step_chapter(&mut self, now_ms: i32, forward: bool) -> Option<i32> {
        let starts = self.chapter_starts_ms();
        let idx = if forward {
            next_chapter(&starts, now_ms, &mut self.prev_chapter)
        } else {
            previous_chapter(&starts, now_ms, &mut self.prev_chapter)
        }?;
        self.chapters
            .get(usize::try_from(idx).ok()?)
            .map(|c| c.start_ms)
    }

    pub fn stream_count(&self) -> usize {
        self.audio_streams.len()
    }

    pub fn streams_enabled(&self) -> bool {
        !self.audio_streams.is_empty()
    }

    pub fn active_audio(&self) -> usize {
        self.active_audio
    }

    pub fn active_audio_track_index(&self) -> Option<i32> {
        self.audio_streams
            .get(self.active_audio)
            .map(|(track, _)| *track)
    }

    pub fn select_stream(&mut self, index: usize) -> bool {
        if index >= self.audio_streams.len() {
            return false;
        }
        self.active_audio = index;
        true
    }

    pub fn streams(&self) -> Vec<VideoAudioStreamRow> {
        self.audio_streams
            .iter()
            .enumerate()
            .map(|(i, (track, info))| VideoAudioStreamRow {
                track_index: *track,
                label: audio_stream_label(info),
                checked: i == self.active_audio,
            })
            .collect()
    }
}
