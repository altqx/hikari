use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, Global, RenderImage, Rgba, SharedString, Task,
    WeakEntity,
};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_motion_data::Track as MotionTrack;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandError, CommandRegistry, DialogAction, DialogWindowSpec, LogNoticeRequest, LogSeverity,
    Modality, PreviewSource, dialog_window_handle, hide_from_video, media_session_in,
    show_on_video,
};
use hikari_subtitle::LineId;
use hikari_tools::AegisubFrameTimes;
use hikari_video::analysis::{
    ColourTrackOptions, FadeOptions, FadeProblem, FadeTimes, FramePoint, KeyColour, LineFrames,
    PointPath, colour_distance, colour_track_tags, find_fade, line_frames, point_clip,
    replace_texts, with_colour_track, with_fade,
};
use hikari_video::frame::{VideoDecoder, VideoDecoderFactory, packed_bgra};
use serde_json::json;

use crate::commands::shell_for;
use crate::host::line_texts;
use crate::motion_window::{clipboard_text, tr, when_video_and_editing};
use crate::read_lines::{LineTool, ReadLines, Standing, Wanted, watch_lines};
use crate::views::translate;

mod fade_chart;
mod find_fade_view;
mod point_picker;
mod track_colour_view;

pub use find_fade_view::open_find_fade;
pub use track_colour_view::open_track_colour;

/// Opens video files for Track colour and Find fade, which read frames apart from the playing
/// decoder.
#[derive(Clone)]
pub struct AnalysisDecoders(pub Arc<dyn VideoDecoderFactory>);

impl Global for AnalysisDecoders {}

#[derive(Clone, Copy, Default)]
struct KeptChoices {
    point: FramePoint,
    colour_options: ColourTrackOptions,
    fade_options: FadeOptions,
}

impl Global for KeptChoices {}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    TrackColour,
    FindFade,
}

impl Mode {
    const fn dialog_id(self) -> &'static str {
        match self {
            Self::TrackColour => "trackColour",
            Self::FindFade => "findFade",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::TrackColour => "video-track-colour",
            Self::FindFade => "video-find-fade",
        }
    }

    const fn wanted(self) -> Wanted {
        match self {
            Self::TrackColour => Wanted::Selected,
            Self::FindFade => Wanted::Active,
        }
    }

    const fn preview_in(self, shell: WindowId) -> PreviewSource {
        match self {
            Self::TrackColour => PreviewSource::TrackColour(shell),
            Self::FindFade => PreviewSource::FindFade(shell),
        }
    }

    const fn undo_name(self) -> &'static str {
        match self {
            Self::TrackColour => "Track colour",
            Self::FindFade => "Find fade",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Problem {
    NoVideo,
    NoLine,
    OutsideLine,
    DecodeFailed,
    ReadOnly,
    NoTrack,
    TrackLength,
    Fade(FadeProblem),
}

impl Problem {
    const fn ftl(self, mode: Mode) -> &'static str {
        match (self, mode) {
            (Self::NoVideo, _) => "video-open-a-video-first",
            (Self::NoLine, Mode::TrackColour) => "video-select-the-lines-to-track",
            (Self::NoLine, Mode::FindFade) => "video-select-a-line-first",
            (Self::OutsideLine, _) => "video-move-the-video-to-a",
            (Self::DecodeFailed, _) => "video-a-frame-of-the-video",
            (Self::ReadOnly, _) => "video-the-subtitles-are-read-only",
            (Self::NoTrack, _) => "video-the-clipboard-holds-no-after",
            (Self::TrackLength, Mode::TrackColour) => "video-the-tracking-data-doesn-t-0a083b2b",
            (Self::TrackLength, Mode::FindFade) => "video-the-tracking-data-doesn-t-cb65e4d0",
            (Self::Fade(FadeProblem::InNotFound), _) => "video-no-frame-up-to-this",
            (Self::Fade(FadeProblem::OutNotFound), _) => "video-the-point-keeps-its-colour",
        }
    }
}

struct AnalysedLine {
    id: LineId,
    frames: LineFrames,
    start_ms: i64,
    end_ms: i64,
}

struct Still {
    image: Arc<RenderImage>,
    bgra: Vec<u8>,
    width: i32,
    height: i32,
}

impl Still {
    fn colour(&self, x: i32, y: i32) -> Option<KeyColour> {
        pixel(
            &self.bgra,
            self.width,
            self.height,
            (self.width * 4) as usize,
            x,
            y,
        )
    }
}

fn pixel(bgra: &[u8], width: i32, height: i32, stride: usize, x: i32, y: i32) -> Option<KeyColour> {
    if x < 0 || y < 0 || x >= width || y >= height {
        return None;
    }
    let at = y as usize * stride + x as usize * 4;
    let px = bgra.get(at..at + 3)?;
    Some(KeyColour {
        r: px[2],
        g: px[1],
        b: px[0],
    })
}

pub(crate) fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

pub(crate) fn colour_name(rgb: [u8; 3], cx: &App) -> String {
    tr(cx, "video-colour-9778b73e", None, &[("arg1", hex(rgb))])
}

fn key_rgba(c: KeyColour) -> Rgba {
    Rgba {
        r: f32::from(c.r) / 255.0,
        g: f32::from(c.g) / 255.0,
        b: f32::from(c.b) / 255.0,
        a: 1.0,
    }
}

pub(crate) type SharedDecoder = Arc<Mutex<Box<dyn VideoDecoder>>>;

#[derive(Clone, Copy, PartialEq)]
struct Choices {
    point: FramePoint,
    colour_options: ColourTrackOptions,
    fade_options: FadeOptions,
    follows_track: bool,
}

/// What the tool reads from the document and the video before it decodes a frame.
struct Reading {
    lines: ReadLines,
    path: PathBuf,
    factory: Arc<dyn VideoDecoderFactory>,
    times: AegisubFrameTimes,
    current: i64,
    frame_size: (i32, i32),
    line_number: usize,
    analysed: Vec<AnalysedLine>,
    frames: Vec<i64>,
    clip: Option<FramePoint>,
}

struct VideoAnalysis {
    mode: Mode,
    lines: ReadLines,
    path: PathBuf,
    factory: Arc<dyn VideoDecoderFactory>,
    times: AegisubFrameTimes,
    current: i64,
    frame_size: (i32, i32),
    decoder: Option<SharedDecoder>,
    still: Option<Still>,
    point: FramePoint,
    point_from_clip: bool,
    line_number: usize,
    analysed: Vec<AnalysedLine>,
    frames: Vec<i64>,
    colours: BTreeMap<i64, Option<KeyColour>>,
    track: Option<MotionTrack>,
    colour_options: ColourTrackOptions,
    fade_options: FadeOptions,
    opened_with: Option<Choices>,
    fade: FadeTimes,
    reading: bool,
    frames_read: usize,
    generation: u64,
    problem: Option<Problem>,
    preview: Vec<(LineId, Vec<u8>)>,
    shown_in: Option<WindowId>,
    result: String,
    _loader: Option<Task<()>>,
    _debounce: Option<Task<()>>,
    _reader: Option<Task<()>>,
}

impl LineTool for VideoAnalysis {
    fn lines(&mut self) -> &mut ReadLines {
        &mut self.lines
    }

    fn lines_moved(&mut self, cx: &mut Context<Self>) {
        let document = self.lines.snapshot().document();
        let row = self.analysed.first().and_then(|line| document.row(line.id));
        self.line_number = row.map_or(self.line_number, |row| row + 1);
        self.recompute(cx);
    }

    fn read_again(&mut self, cx: &mut Context<Self>) {
        let same_video = self.lines.standing(cx) != Standing::OtherVideo;
        let kept = self.current;
        let Some(lines) = self.lines.read_again(cx) else {
            return;
        };
        let read = read(self.mode, lines, same_video.then_some(kept), cx);
        self.take_or_tell(read, cx);
    }

    fn use_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(lines) = self.lines.read_selected(cx) {
            let read = read(self.mode, lines, None, cx);
            self.take_or_tell(read, cx);
        }
    }

    fn dismiss(&mut self, cx: &mut Context<Self>) {
        self.close(cx);
        if let Some(open) = dialog_window_handle(self.mode.dialog_id(), cx) {
            open.reject(cx);
        }
    }
}

impl VideoAnalysis {
    fn new(mode: Mode, reading: Reading) -> Self {
        Self {
            mode,
            lines: reading.lines,
            path: reading.path,
            factory: reading.factory,
            times: reading.times,
            current: reading.current,
            frame_size: reading.frame_size,
            decoder: None,
            still: None,
            point: FramePoint::default(),
            point_from_clip: false,
            line_number: reading.line_number,
            analysed: reading.analysed,
            frames: reading.frames,
            colours: BTreeMap::new(),
            track: None,
            colour_options: ColourTrackOptions::default(),
            fade_options: FadeOptions::default(),
            opened_with: None,
            fade: FadeTimes::default(),
            reading: false,
            frames_read: 0,
            generation: 0,
            problem: None,
            preview: Vec::new(),
            shown_in: None,
            result: String::new(),
            _loader: None,
            _debounce: None,
            _reader: None,
        }
    }

    fn choices(&self) -> Choices {
        Choices {
            point: self.point,
            colour_options: self.colour_options,
            fade_options: self.fade_options,
            follows_track: self.track.is_some(),
        }
    }

    fn set_point(&mut self, point: FramePoint) {
        let (width, height) = self.frame_size;
        self.point = FramePoint {
            x: point.x.clamp(0, (width - 1).max(0)),
            y: point.y.clamp(0, (height - 1).max(0)),
        };
    }

    fn take(&mut self, reading: Reading, cx: &mut Context<Self>) {
        self.stop_work();
        self.hide_preview(cx);
        let clip = reading.clip;
        *self = Self {
            point: self.point,
            track: self.track.take(),
            colour_options: self.colour_options,
            fade_options: self.fade_options,
            opened_with: self.opened_with,
            generation: self.generation,
            ..Self::new(self.mode, reading)
        };
        self.point_from_clip = clip.is_some();
        self.set_point(clip.unwrap_or(self.point));
        let first = self.analysed.first().map(|line| line.frames.count);
        let fits = |track: &MotionTrack| Some(i64::from(track.frames())) == first;
        if self.track.as_ref().is_some_and(|track| !fits(track)) {
            self.track = None;
            self.problem = Some(Problem::TrackLength);
        }
        watch_lines(self, cx);
        self.load_still(cx);
    }

    fn take_or_tell(&mut self, read: Result<Reading, Problem>, cx: &mut Context<Self>) {
        match read {
            Ok(reading) => self.take(reading, cx),
            Err(problem) => {
                self.problem = Some(problem);
                cx.notify();
            }
        }
    }

    /// Takes the selection when the user changed nothing here since the tool opened.
    fn opened_again(&mut self, cx: &mut Context<Self>) {
        if self.opened_with == Some(self.choices()) && self.lines.others_selected(cx) {
            self.use_selected(cx);
            self.opened_with = Some(self.choices());
        }
    }

    fn use_current_frame(&mut self, cx: &mut Context<Self>) {
        let Some(frame) = shown_frame(self.lines.shell(), cx)
            .filter(|_| self.lines.standing(cx) == Standing::AsRead)
        else {
            return;
        };
        if self.mode == Mode::FindFade && !is_in_line(frame, &self.analysed) {
            self.problem = Some(Problem::OutsideLine);
            cx.notify();
            return;
        }
        self.problem = None;
        self.current = frame;
        self.load_still(cx);
    }

    fn load_still(&mut self, cx: &mut Context<Self>) {
        self.still = None;
        let (path, factory, frame) = (self.path.clone(), self.factory.clone(), self.current);
        self._loader = Some(cx.spawn(async move |this, cx| {
            let exec = cx.background_executor().clone();
            let loaded = exec
                .spawn(async move {
                    let mut decoder = factory.open(&path).ok()?;
                    let mut buf = Vec::new();
                    let (w, h, stride) = decoder.decode_bgra(frame, &mut buf).ok()?;
                    Some((decoder, packed_bgra(buf, w, h, stride)?, w, h))
                })
                .await;
            let _ = this.update(cx, |w, cx| match loaded {
                Some((decoder, bgra, width, height)) => {
                    w.set_still(decoder, bgra, width, height, cx)
                }
                None => w.stop(Problem::DecodeFailed, cx),
            });
        }));
        self.recompute(cx);
    }

    fn set_still(
        &mut self,
        decoder: Box<dyn VideoDecoder>,
        bgra: Vec<u8>,
        width: u32,
        height: u32,
        cx: &mut Context<Self>,
    ) {
        let Some(buffer) = image::RgbaImage::from_raw(width, height, bgra.clone()) else {
            self.stop(Problem::DecodeFailed, cx);
            return;
        };
        self.decoder = Some(Arc::new(Mutex::new(decoder)));
        self.still = Some(Still {
            image: Arc::new(RenderImage::new(vec![image::Frame::new(buffer)])),
            bgra,
            width: width as i32,
            height: height as i32,
        });
        if self.colours.is_empty() && !self.reading {
            let point = self.point;
            self.pick(point.x, point.y, cx);
        } else if self.track.is_some() {
            self.read_frames(cx);
        } else {
            self.recompute(cx);
        }
    }

    fn ready(&self) -> bool {
        self.still.is_some()
    }

    fn can_apply(&self) -> bool {
        self.ready() && !self.reading && !self.result.is_empty()
    }

    fn colour(&self) -> Option<KeyColour> {
        self.still.as_ref()?.colour(self.point.x, self.point.y)
    }

    fn pick(&mut self, x: i32, y: i32, cx: &mut Context<Self>) {
        let Some(still) = self.still.as_ref() else {
            return;
        };
        let point = FramePoint {
            x: x.clamp(0, still.width - 1),
            y: y.clamp(0, still.height - 1),
        };
        if point == self.point && (self.reading || !self.colours.is_empty()) {
            return;
        }
        self.point = point;
        self.generation += 1;
        self.reading = !self.frames.is_empty();
        self.colours.clear();
        self.frames_read = 0;
        self.recompute(cx);
        let generation = self.generation;
        self._debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            let _ = this.update(cx, |w, cx| {
                if w.generation == generation {
                    w.read_frames(cx);
                }
            });
        }));
    }

    fn path(&self) -> PointPath {
        match (&self.track, self.analysed.first()) {
            (Some(track), Some(line)) => {
                PointPath::tracked(self.point, track.clone(), line.frames.first, self.current)
            }
            _ => PointPath::fixed(self.point),
        }
    }

    fn read_frames(&mut self, cx: &mut Context<Self>) {
        self._debounce = None;
        self.generation += 1;
        self.colours.clear();
        self.frames_read = 0;
        self.reading = !self.frames.is_empty();
        if !matches!(self.problem, Some(Problem::NoTrack | Problem::TrackLength)) {
            self.problem = None;
        }
        self.recompute(cx);
        let Some(decoder) = self.decoder.clone() else {
            return;
        };
        let generation = self.generation;
        let frames = self.frames.clone();
        let path = self.path();
        self._reader = Some(cx.spawn(async move |this, cx| {
            for frame in frames {
                let exec = cx.background_executor().clone();
                let decoder = decoder.clone();
                let at = path.at(frame);
                let decoded = exec
                    .spawn(async move {
                        let mut buf = Vec::new();
                        let mut decoder = decoder.lock().unwrap_or_else(|e| e.into_inner());
                        let (w, h, stride) = decoder.decode_bgra(frame, &mut buf).ok()?;
                        Some(at.and_then(|p| pixel(&buf, w as i32, h as i32, stride, p.x, p.y)))
                    })
                    .await;
                let go_on = this
                    .update(cx, |w, cx| {
                        if w.generation != generation {
                            return false;
                        }
                        let Some(colour) = decoded else {
                            w.stop(Problem::DecodeFailed, cx);
                            return false;
                        };
                        w.colours.insert(frame, colour);
                        w.frames_read += 1;
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !go_on {
                    return;
                }
            }
            let _ = this.update(cx, |w, cx| {
                if w.generation == generation {
                    w.reading = false;
                    w.recompute(cx);
                }
            });
        }));
    }

    fn recompute(&mut self, cx: &mut Context<Self>) {
        self.preview.clear();
        self.result.clear();
        self.fade = FadeTimes::default();
        if matches!(self.problem, Some(Problem::Fade(_))) {
            self.problem = None;
        }
        let has_every_colour = !self.frames.is_empty() && self.colours.len() == self.frames.len();
        if !self.reading
            && self.ready()
            && has_every_colour
            && self.lines.standing(cx) == Standing::AsRead
        {
            let document = self.lines.snapshot().document();
            match self.mode {
                Mode::TrackColour => self.preview = self.tracked_texts(document),
                Mode::FindFade => match self.faded_text(document) {
                    Ok(Some((fade, id, text))) => {
                        self.fade = fade;
                        self.preview.push((id, text));
                    }
                    Ok(None) => {}
                    Err(problem) => self.problem = Some(Problem::Fade(problem)),
                },
            }
            if let Some((_, text)) = self.preview.first() {
                self.result = String::from_utf8_lossy(text).into_owned();
            }
        }
        self.show_preview(cx);
        cx.notify();
    }

    fn tracked_texts(&self, document: &SubtitleDocument) -> Vec<(LineId, Vec<u8>)> {
        let options = &self.colour_options;
        let mut texts = Vec::new();
        for l in self.analysed.iter().filter(|l| l.frames.count > 0) {
            let Some(line) = document.line(l.id) else {
                continue;
            };
            let origin = self.times.ms_from_frame(l.frames.first);
            let (colours, offsets): (Vec<_>, Vec<_>) = (l.frames.first
                ..l.frames.first + l.frames.count)
                .map(|f| {
                    let colour = self.colours.get(&f).copied().flatten();
                    (colour, self.times.ms_from_frame(f) - origin)
                })
                .unzip();
            let tags = colour_track_tags(&colours, &offsets, options);
            let text = String::from_utf8_lossy(&line.text);
            texts.push((l.id, with_colour_track(&text, &tags, options).into_bytes()));
        }
        texts
    }

    fn faded_text(
        &self,
        document: &SubtitleDocument,
    ) -> Result<Option<(FadeTimes, LineId, Vec<u8>)>, FadeProblem> {
        let Some((l, line)) = self
            .analysed
            .first()
            .and_then(|l| Some((l, document.line(l.id)?)))
        else {
            return Ok(None);
        };
        let fade = find_fade(
            |frame| self.times.ms_from_frame(frame),
            &self.distances(),
            l.frames.first,
            self.current,
            l.start_ms,
            l.end_ms,
            self.fade_options,
        )?;
        if !self.fade_options.fade_in && !self.fade_options.fade_out {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&line.text);
        let text = with_fade(&text, fade.in_ms, fade.out_ms, self.point_from_clip);
        Ok(Some((fade, l.id, text.into_bytes())))
    }

    fn distances(&self) -> Vec<Option<f64>> {
        let shown = self.colour();
        self.frames
            .iter()
            .map(|f| {
                let read = self.colours.get(f).copied().flatten()?;
                Some(colour_distance(read, shown?))
            })
            .collect()
    }

    fn fade_index(&self, frame: Option<i64>) -> Option<usize> {
        usize::try_from(frame? - self.analysed.first()?.frames.first).ok()
    }

    fn show_preview(&mut self, cx: &mut App) {
        let Some(session) = self.lines.session().filter(|_| !self.preview.is_empty()) else {
            self.hide_preview(cx);
            return;
        };
        let shell = self.lines.shell();
        self.shown_in = Some(shell);
        let change = line_texts(self.preview.clone());
        show_on_video(self.mode.preview_in(shell), &session, change, cx);
    }

    fn hide_preview(&mut self, cx: &mut App) {
        if let Some(shell) = self.shown_in.take() {
            hide_from_video(self.mode.preview_in(shell), cx);
        }
    }

    fn stop_work(&mut self) {
        self.generation += 1;
        self.reading = false;
        self._loader = None;
        self._debounce = None;
        self._reader = None;
    }

    fn stop(&mut self, problem: Problem, cx: &mut Context<Self>) {
        self.generation += 1;
        self.reading = false;
        self.problem = Some(problem);
        cx.notify();
    }

    fn set_follow(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.track.is_some() || self.analysed.is_empty() {
            return;
        }
        self.track = None;
        self.problem = None;
        if on {
            let Some(track) = hikari_motion_data::parse(clipboard_text(cx).as_bytes()) else {
                self.problem = Some(Problem::NoTrack);
                cx.notify();
                return;
            };
            if i64::from(track.frames()) != self.analysed[0].frames.count {
                self.problem = Some(Problem::TrackLength);
                cx.notify();
                return;
            }
            self.track = Some(track);
        }
        self.read_frames(cx);
    }

    fn set_colour_options(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut ColourTrackOptions),
    ) {
        let before = self.colour_options;
        change(&mut self.colour_options);
        if self.colour_options != before {
            self.recompute(cx);
        }
    }

    fn set_fade_options(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut FadeOptions)) {
        let before = self.fade_options;
        change(&mut self.fade_options);
        if self.fade_options != before {
            self.recompute(cx);
        }
    }

    fn apply(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.can_apply() {
            return false;
        }
        let standing = self.lines.settle(cx);
        self.recompute(cx);
        if standing == Standing::ReadOnly {
            self.stop(Problem::ReadOnly, cx);
        }
        let texts = self.preview.clone();
        if texts.is_empty() {
            return false;
        }
        let (name, title) = (self.mode.undo_name(), translate(cx, self.mode.title()));
        let write = |session: &mut DocumentSession| replace_texts(session, name, &texts);
        let done = matches!(self.lines.write(title, cx, write), Some(Ok(())));
        if !done {
            self.stop(Problem::ReadOnly, cx);
        }
        done
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.lines.stop_watching();
        self.stop_work();
        self.preview.clear();
        self.hide_preview(cx);
        let mut kept = cx.try_global::<KeptChoices>().copied().unwrap_or_default();
        kept.point = self.point;
        match self.mode {
            Mode::TrackColour => kept.colour_options = self.colour_options,
            Mode::FindFade => kept.fade_options = self.fade_options,
        }
        cx.set_global(kept);
    }
}

pub(crate) fn shown_frame(shell: WindowId, cx: &App) -> Option<i64> {
    let media = media_session_in(shell, cx)?.read(cx);
    let timecodes = media.timeline().timecodes();
    media
        .current_frame()
        .or_else(|| timecodes.frame_at_ms(media.position_ms(Instant::now())))
}

fn is_in_line(frame: i64, analysed: &[AnalysedLine]) -> bool {
    analysed.first().is_some_and(|line| {
        (line.frames.first..=line.frames.first + line.frames.count).contains(&frame)
    })
}

fn open(shell: WindowId, mode: Mode, cx: &mut App) -> Result<Entity<VideoAnalysis>, Problem> {
    let media = media_session_in(shell, cx).ok_or(Problem::NoVideo)?;
    let lines = ReadLines::read(shell, mode.wanted(), cx).ok_or(Problem::NoLine)?;
    let lines = lines.on_video(cx).for_any_window();
    let reading = read(mode, lines, None, cx)?;
    let kept = cx.try_global::<KeptChoices>().copied().unwrap_or_default();
    media.update(cx, |m, mcx| {
        m.pause(Instant::now(), mcx);
    });
    Ok(cx.new(|cx| {
        cx.on_release(|this: &mut VideoAnalysis, cx| this.hide_preview(cx))
            .detach();
        let clip = reading.clip;
        let mut analysis = VideoAnalysis {
            point_from_clip: clip.is_some(),
            colour_options: kept.colour_options,
            fade_options: kept.fade_options,
            ..VideoAnalysis::new(mode, reading)
        };
        analysis.set_point(clip.unwrap_or(kept.point));
        analysis.opened_with = Some(analysis.choices());
        watch_lines(&mut analysis, cx);
        analysis.load_still(cx);
        analysis
    }))
}

/// Reads `lines` for an analysis at the frame `kept`, or at the one the video shows when there is
/// none or it isn't in the line.
fn read(mode: Mode, lines: ReadLines, kept: Option<i64>, cx: &App) -> Result<Reading, Problem> {
    let video = || {
        let media = media_session_in(lines.shell(), cx)?.read(cx);
        let timeline = media.timeline();
        let (video, path) = timeline.video().zip(timeline.video_path())?;
        let timecodes = timeline.timecodes();
        let count = timecodes.frame_count().min(4_000_000);
        let starts: Option<Vec<i64>> = (0..count).map(|f| timecodes.ms_at_frame(f)).collect();
        let times = AegisubFrameTimes::from_frame_starts(starts?)?;
        let factory = cx.try_global::<AnalysisDecoders>()?.0.clone();
        let size = (video.width, video.height);
        Some((path.to_path_buf(), factory, times, size, count))
    };
    let (path, factory, times, frame_size, frame_count) = video().ok_or(Problem::NoVideo)?;
    let session = lines.snapshot();
    let active = session.selection().active;
    let mut analysed: Vec<AnalysedLine> = Vec::new();
    let mut line_number = 0;
    let mut clip = None;
    for (index, line) in session.document().lines().enumerate() {
        if !session.selection().selected.contains(&line.id) {
            continue;
        }
        let start_ms = line.start.value.microseconds() / 1000;
        let end_ms = line.end.value.microseconds() / 1000;
        let item = AnalysedLine {
            id: line.id,
            frames: line_frames(|ms| times.frame_from_ms(ms), start_ms, end_ms),
            start_ms,
            end_ms,
        };
        if Some(line.id) == active {
            line_number = index + 1;
            analysed.insert(0, item);
        } else {
            analysed.push(item);
        }
        if mode == Mode::FindFade {
            clip = point_clip(&String::from_utf8_lossy(&line.text));
        }
    }
    if analysed.is_empty() {
        return Err(Problem::NoLine);
    }
    let fits = |frame: &i64| mode == Mode::TrackColour || is_in_line(*frame, &analysed);
    let current = kept.filter(fits).map_or_else(
        || {
            let shown = shown_frame(lines.shell(), cx).ok_or(Problem::NoVideo)?;
            Some(shown).filter(fits).ok_or(Problem::OutsideLine)
        },
        Ok,
    )?;
    let past_end = i64::from(mode == Mode::FindFade);
    Ok(Reading {
        frames: frames_of(&analysed, past_end, frame_count),
        lines,
        path,
        factory,
        times,
        current,
        frame_size,
        line_number,
        analysed,
        clip,
    })
}

fn frames_of(lines: &[AnalysedLine], past_end: i64, frame_count: i64) -> Vec<i64> {
    let mut frames: Vec<i64> = lines
        .iter()
        .flat_map(|l| l.frames.first..l.frames.first + l.frames.count + past_end)
        .filter(|f| (0..frame_count).contains(f))
        .collect();
    frames.sort_unstable();
    frames.dedup();
    frames
}

fn dialog_spec(analysis: &Entity<VideoAnalysis>, cx: &App) -> DialogWindowSpec {
    let mode = analysis.read(cx).mode;
    let mut spec = DialogWindowSpec::new(mode.dialog_id(), translate(cx, mode.title()));
    spec.modality = Modality::None;
    spec.resizable = true;
    let closed = analysis.clone();
    let close: DialogAction = Rc::new(move |_, cx| closed.update(cx, VideoAnalysis::close));
    spec.on_accept = Some(close.clone());
    spec.on_reject = Some(close);
    spec
}

#[derive(Default)]
struct OpenAnalyses(BTreeMap<&'static str, WeakEntity<VideoAnalysis>>);

impl Global for OpenAnalyses {}

fn raise_open(mode: Mode, cx: &mut App) -> bool {
    let Some(open) = dialog_window_handle(mode.dialog_id(), cx) else {
        return false;
    };
    let analyses = cx.try_global::<OpenAnalyses>();
    let analysis = analyses.and_then(|all| all.0.get(mode.dialog_id())?.upgrade());
    if let Some(analysis) = analysis {
        analysis.update(cx, VideoAnalysis::opened_again);
    }
    open.raise(cx);
    true
}

fn note_open(analysis: &Entity<VideoAnalysis>, cx: &mut App) {
    let id = analysis.read(cx).mode.dialog_id();
    cx.default_global::<OpenAnalyses>()
        .0
        .insert(id, analysis.downgrade());
}

fn problem_text(problem: Problem, mode: Mode, cx: &App) -> SharedString {
    translate(cx, problem.ftl(mode))
}

pub(crate) fn register(reg: &mut CommandRegistry) {
    type Open = fn(WindowId, &mut App) -> Result<(), SharedString>;
    let commands: [(&str, Mode, Open); 2] = [
        ("GLOBAL_TRACK_COLOUR", Mode::TrackColour, open_track_colour),
        ("GLOBAL_FIND_FADE", Mode::FindFade, open_find_fade),
    ];
    for (id, mode, open) in commands {
        reg.register_handler(id, move |_args, window, cx| {
            open(shell_for(id, window.as_deref(), cx)?, cx).map_err(|problem| {
                let title = translate(cx, mode.title());
                CommandError::Failed(LogNoticeRequest::new(LogSeverity::Error, title, problem))
            })?;
            Ok(json!({ "opened": true }))
        });
        reg.set_availability(id, when_video_and_editing);
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, Selection};
    use hikari_shell::{DocumentSessionEntity, document_on_video};
    use hikari_video::frame::VideoDecodeError;

    use super::*;

    const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,old\n\
        Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,next\n";

    const RED: KeyColour = KeyColour { r: 255, g: 0, b: 0 };

    struct NoDecoder;

    impl VideoDecoderFactory for NoDecoder {
        fn open(&self, _: &std::path::Path) -> Result<Box<dyn VideoDecoder>, VideoDecodeError> {
            unimplemented!("the test gives the colours")
        }
    }

    fn new_tab(
        workspace: &Entity<hikari_shell::WorkspaceEntity>,
        cx: &mut App,
    ) -> (DocumentId, Entity<DocumentSessionEntity>, [LineId; 2]) {
        let document = SubtitleDocument::new(load_ass(SCRIPT.as_bytes()).document);
        let mut ids = document.lines().map(|line| line.id);
        let lines = [ids.next().expect("line"), ids.next().expect("line")];
        drop(ids);
        let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
        let entity = workspace.read(cx).session_entity(id).expect("session");
        entity.update(cx, |e, cx| e.set_selection(Selection::single(lines[0]), cx));
        (id, entity, lines)
    }

    /// The tool on the active line, with every frame read.
    fn analysis(
        mode: Mode,
        count: i64,
        colour: impl Fn(i64) -> KeyColour,
        cx: &mut App,
    ) -> Entity<VideoAnalysis> {
        let lines = ReadLines::read(WindowId(0), mode.wanted(), cx).expect("lines");
        let id = lines.snapshot().selection().active.expect("line");
        let frames: Vec<i64> = (0..count + i64::from(mode == Mode::FindFade)).collect();
        let reading = Reading {
            lines,
            path: PathBuf::new(),
            factory: Arc::new(NoDecoder),
            times: AegisubFrameTimes::from_frame_starts((0..11).map(|f| f * 100).collect())
                .expect("times"),
            current: 5,
            frame_size: (1, 1),
            line_number: 1,
            analysed: vec![AnalysedLine {
                id,
                frames: LineFrames { first: 0, count },
                start_ms: 0,
                end_ms: 1000,
            }],
            frames: frames.clone(),
            clip: None,
        };
        let pixel = image::RgbaImage::new(1, 1);
        cx.new(|cx| {
            let mut analysis = VideoAnalysis {
                still: Some(Still {
                    image: Arc::new(RenderImage::new(vec![image::Frame::new(pixel)])),
                    bgra: vec![0, 0, 255, 255],
                    width: 1,
                    height: 1,
                }),
                colours: frames.into_iter().map(|f| (f, Some(colour(f)))).collect(),
                ..VideoAnalysis::new(mode, reading)
            };
            watch_lines(&mut analysis, cx);
            analysis.recompute(cx);
            analysis
        })
    }

    fn text(session: &Entity<DocumentSessionEntity>, line: LineId, cx: &App) -> String {
        let line = session.read(cx).document().line(line).expect("line");
        String::from_utf8_lossy(&line.text).into_owned()
    }

    #[gpui::test]
    fn applying_keeps_text_still_being_typed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let workspace = crate::open_test_shell(cx);
            for (mode, count, written) in [
                (Mode::TrackColour, 1, "{\\c&H0000FF&}typed"),
                (Mode::FindFade, 10, "{\\fad(200,300)}typed"),
            ] {
                let (_, session, [line, _]) = new_tab(&workspace, cx);
                let shown = |frame: i64| count == 1 || (2..8).contains(&frame);
                let colour = |f| if shown(f) { RED } else { KeyColour::default() };
                let analysis = analysis(mode, count, colour, cx);
                session.update(cx, |e, cx| e.edit_draft_text(line, b"typed".to_vec(), cx));
                analysis.update(cx, |analysis, cx| {
                    let (unread, colour) = analysis.colours.pop_last().expect("colours");
                    analysis.recompute(cx);
                    assert!(!analysis.can_apply());
                    analysis.colours.insert(unread, colour);
                    analysis.recompute(cx);
                    assert!(analysis.result.ends_with("old"));
                    assert!(analysis.apply(cx));
                });
                assert_eq!(text(&session, line, cx), written);
            }
        });
    }

    #[gpui::test]
    fn an_open_tool_writes_only_to_the_lines_it_read(cx: &mut TestAppContext) {
        let workspace = cx.update(crate::open_test_shell);
        let (first, session, [line, next]) = cx.update(|cx| new_tab(&workspace, cx));
        let tool = cx.update(|cx| analysis(Mode::TrackColour, 1, |_| RED, cx));
        let on_video = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let document = session.read(cx).document().clone();
                let shown = document_on_video(first, document, cx);
                String::from_utf8_lossy(&shown.line(line).expect("line").text).into_owned()
            })
        };
        let apply = |cx: &mut TestAppContext| tool.update(cx, VideoAnalysis::apply);
        assert_eq!(on_video(cx), "{\\c&H0000FF&}old");

        let (_, other, [same_id, _]) = cx.update(|cx| new_tab(&workspace, cx));
        cx.run_until_parked();
        assert_eq!(same_id, line);
        assert_eq!(on_video(cx), "old");
        assert!(!apply(cx));
        assert!(tool.read_with(cx, |tool, cx| tool.lines.can_finish(cx)));
        cx.read(|cx| assert_eq!(text(&other, line, cx), "old"));

        workspace.update(cx, |ws, cx| ws.set_active(first, cx));
        cx.run_until_parked();
        assert_eq!(on_video(cx), "{\\c&H0000FF&}old");

        session.update(cx, |session, cx| {
            session.edit_draft_text(line, b"edited".to_vec(), cx);
            session.set_selection(Selection::single(next), cx);
        });
        cx.run_until_parked();
        assert_eq!(on_video(cx), "{\\c&H0000FF&}edited");

        let retime = |ms: i64, cx: &mut TestAppContext| {
            session.update(cx, |session, cx| {
                let end = hikari_subtitle::DocumentTime::from_microseconds(ms * 1000);
                let change = hikari_document::DraftChange {
                    end: Some(end),
                    ..Default::default()
                };
                session.edit_draft(line, &change, cx);
                session.commit_draft(cx);
            });
            cx.run_until_parked();
        };
        retime(500, cx);
        assert!(!tool.read_with(cx, |tool, cx| tool.lines.can_finish(cx)));
        assert_eq!(on_video(cx), "edited");
        assert!(!apply(cx));
        retime(1000, cx);

        let (steps, selection) = session.read_with(cx, |session, _| {
            let session = session.session();
            (session.history_cursor(), session.selection().clone())
        });
        assert_eq!(selection.selected, Selection::single(next).selected);
        assert!(apply(cx));
        session.read_with(cx, |session, _| {
            assert_eq!(session.session().history_cursor(), steps + 1);
            assert_eq!(*session.selection(), selection);
            let line = session.document().line(line).expect("line");
            assert_eq!(line.text, b"{\\c&H0000FF&}edited");
        });

        tool.update(cx, |tool, _| tool.reading = true);
        workspace.update(cx, |ws, cx| ws.close(first, cx));
        cx.run_until_parked();
        assert!(!tool.read_with(cx, |tool, _| tool.reading || tool.shown_in.is_some()));
    }
}
