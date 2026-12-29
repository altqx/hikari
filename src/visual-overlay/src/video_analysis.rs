use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    App, AppContext as _, Context, Entity, EntityId, Global, RenderImage, Rgba, SharedString, Task,
};
use hikari_document::SubtitleDocument;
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
use hikari_video::frame::{VideoDecoder, VideoDecoderFactory};
use serde_json::json;

use crate::commands::shell_for;
use crate::host::{editable_session_entity, line_texts};
use crate::motion_window::{clipboard_text, tr, when_video_and_editing};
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

fn packed(bgra: Vec<u8>, width: u32, height: u32, stride: usize) -> Vec<u8> {
    let row = width as usize * 4;
    if stride == row {
        return bgra;
    }
    let mut out = Vec::with_capacity(row * height as usize);
    for y in 0..height as usize {
        if let Some(line) = bgra.get(y * stride..y * stride + row) {
            out.extend_from_slice(line);
        }
    }
    out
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

type SharedDecoder = Arc<Mutex<Box<dyn VideoDecoder>>>;

/// qt-final `VideoAnalysisController`: reads a picked point on every frame of the lines and turns
/// its colours into the lines' new texts.
struct VideoAnalysis {
    shell: WindowId,
    mode: Mode,
    session: EntityId,
    times: AegisubFrameTimes,
    current: i64,
    frame_size: (i32, i32),
    decoder: Option<SharedDecoder>,
    still: Option<Still>,
    point: FramePoint,
    point_from_clip: bool,
    line_number: usize,
    lines: Vec<AnalysedLine>,
    frames: Vec<i64>,
    colours: BTreeMap<i64, Option<KeyColour>>,
    track: Option<MotionTrack>,
    colour_options: ColourTrackOptions,
    fade_options: FadeOptions,
    fade: FadeTimes,
    reading: bool,
    frames_read: usize,
    generation: u64,
    problem: Option<Problem>,
    preview: Vec<(LineId, Vec<u8>)>,
    preview_shown: bool,
    result: String,
    _loader: Option<Task<()>>,
    _debounce: Option<Task<()>>,
    _reader: Option<Task<()>>,
}

impl VideoAnalysis {
    fn new(
        shell: WindowId,
        mode: Mode,
        session: EntityId,
        times: AegisubFrameTimes,
        lines: Vec<AnalysedLine>,
        frames: Vec<i64>,
    ) -> Self {
        Self {
            shell,
            mode,
            session,
            times,
            current: 0,
            frame_size: (0, 0),
            decoder: None,
            still: None,
            point: FramePoint::default(),
            point_from_clip: false,
            line_number: 0,
            lines,
            frames,
            colours: BTreeMap::new(),
            track: None,
            colour_options: ColourTrackOptions::default(),
            fade_options: FadeOptions::default(),
            fade: FadeTimes::default(),
            reading: false,
            frames_read: 0,
            generation: 0,
            problem: None,
            preview: Vec::new(),
            preview_shown: false,
            result: String::new(),
            _loader: None,
            _debounce: None,
            _reader: None,
        }
    }

    fn load_still(
        path: PathBuf,
        factory: Arc<dyn VideoDecoderFactory>,
        frame: i64,
        cx: &mut Context<Self>,
    ) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let exec = cx.background_executor().clone();
            let loaded = exec
                .spawn(async move {
                    let mut decoder = factory.open(&path).ok()?;
                    let mut buf = Vec::new();
                    let (w, h, stride) = decoder.decode_bgra(frame, &mut buf).ok()?;
                    Some((decoder, packed(buf, w, h, stride), w, h))
                })
                .await;
            let _ = this.update(cx, |w, cx| match loaded {
                Some((decoder, bgra, width, height)) => {
                    w.set_still(decoder, bgra, width, height, cx)
                }
                None => w.stop(Problem::DecodeFailed, cx),
            });
        })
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
        let point = self.point;
        self.pick(point.x, point.y, cx);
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
        match (&self.track, self.lines.first()) {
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
            && let Some(entity) = editable_session_entity(self.shell, cx)
        {
            let document = entity.read(cx).document();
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
        for l in self.lines.iter().filter(|l| l.frames.count > 0) {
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
            .lines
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
        usize::try_from(frame? - self.lines.first()?.frames.first).ok()
    }

    fn show_preview(&mut self, cx: &mut App) {
        if self.preview.is_empty() {
            if std::mem::take(&mut self.preview_shown) {
                hide_from_video(PreviewSource::VideoAnalysis(self.shell), cx);
            }
            return;
        }
        let Some(session) = editable_session_entity(self.shell, cx) else {
            return;
        };
        self.preview_shown = true;
        let change = line_texts(self.preview.clone());
        show_on_video(
            PreviewSource::VideoAnalysis(self.shell),
            &session,
            change,
            cx,
        );
    }

    fn stop(&mut self, problem: Problem, cx: &mut Context<Self>) {
        self.generation += 1;
        self.reading = false;
        self.problem = Some(problem);
        cx.notify();
    }

    fn set_follow(&mut self, on: bool, cx: &mut Context<Self>) {
        if on == self.track.is_some() || self.lines.is_empty() {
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
            if i64::from(track.frames()) != self.lines[0].frames.count {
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
        let Some(entity) =
            editable_session_entity(self.shell, cx).filter(|e| e.entity_id() == self.session)
        else {
            self.stop(Problem::ReadOnly, cx);
            return false;
        };
        entity.update(cx, |e, ecx| e.commit_draft(ecx));
        self.recompute(cx);
        let texts = self.preview.clone();
        if texts.is_empty() {
            return false;
        }
        let name = self.mode.undo_name();
        let done = entity.update(cx, |e, ecx| {
            e.update_session(ecx, |s| replace_texts(s, name, &texts).is_ok())
        });
        if !done {
            self.stop(Problem::ReadOnly, cx);
        }
        done
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.generation += 1;
        self.reading = false;
        self._loader = None;
        self._debounce = None;
        self._reader = None;
        self.preview.clear();
        self.show_preview(cx);
        cx.set_global(KeptChoices {
            point: self.point,
            colour_options: self.colour_options,
            fade_options: self.fade_options,
        });
    }
}

fn open(shell: WindowId, mode: Mode, cx: &mut App) -> Result<Entity<VideoAnalysis>, Problem> {
    let media = media_session_in(shell, cx).ok_or(Problem::NoVideo)?;
    let (path, frame_size, current, starts) = {
        let m = media.read(cx);
        let timeline = m.timeline();
        let (Some(video), Some(path)) = (timeline.video(), timeline.video_path()) else {
            return Err(Problem::NoVideo);
        };
        let timecodes = timeline.timecodes();
        let current = m
            .current_frame()
            .or_else(|| timecodes.frame_at_ms(m.position_ms(Instant::now())))
            .ok_or(Problem::NoVideo)?;
        let count = timecodes.frame_count().min(4_000_000);
        let starts: Option<Vec<i64>> = (0..count).map(|f| timecodes.ms_at_frame(f)).collect();
        let size = (video.width, video.height);
        (
            path.to_path_buf(),
            size,
            current,
            starts.unwrap_or_default(),
        )
    };
    let factory = cx
        .try_global::<AnalysisDecoders>()
        .map(|d| d.0.clone())
        .ok_or(Problem::NoVideo)?;
    let frame_count = starts.len() as i64;
    let times = AegisubFrameTimes::from_frame_starts(starts).ok_or(Problem::NoVideo)?;
    let entity = editable_session_entity(shell, cx).ok_or(Problem::NoLine)?;
    let session = entity.read(cx).session();
    let active = session.selection().active.ok_or(Problem::NoLine)?;
    let mut lines: Vec<AnalysedLine> = Vec::new();
    let mut line_number = 0;
    let mut clip = None;
    for (index, line) in session.document().lines().enumerate() {
        let is_active = line.id == active;
        let wanted = match mode {
            Mode::TrackColour => session.selection().selected.contains(&line.id),
            Mode::FindFade => is_active,
        };
        if !wanted {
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
        if is_active {
            line_number = index + 1;
            lines.insert(0, item);
        } else {
            lines.push(item);
        }
        if mode == Mode::FindFade {
            clip = point_clip(&String::from_utf8_lossy(&line.text));
        }
    }
    let first = lines.first().ok_or(Problem::NoLine)?.frames;
    let frames = match mode {
        Mode::TrackColour => frames_of(&lines, 0, frame_count),
        Mode::FindFade => {
            if !(first.first..=first.first + first.count).contains(&current) {
                return Err(Problem::OutsideLine);
            }
            frames_of(&lines, 1, frame_count)
        }
    };
    let session = entity.entity_id();
    let kept = cx.try_global::<KeptChoices>().copied().unwrap_or_default();
    media.update(cx, |m, mcx| {
        m.pause(Instant::now(), mcx);
    });
    Ok(cx.new(|cx| VideoAnalysis {
        current,
        frame_size,
        point: clip.unwrap_or(kept.point),
        point_from_clip: clip.is_some(),
        line_number,
        colour_options: kept.colour_options,
        fade_options: kept.fade_options,
        _loader: Some(VideoAnalysis::load_still(path, factory, current, cx)),
        ..VideoAnalysis::new(shell, mode, session, times, lines, frames)
    }))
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
    spec.modality = Modality::Window;
    spec.resizable = true;
    let closed = analysis.clone();
    let close: DialogAction = Rc::new(move |_, cx| closed.update(cx, VideoAnalysis::close));
    spec.on_accept = Some(close.clone());
    spec.on_reject = Some(close);
    spec
}

fn raise_open(mode: Mode, cx: &mut App) -> bool {
    let open = dialog_window_handle(mode.dialog_id(), cx);
    if let Some(open) = &open {
        open.raise(cx);
    }
    open.is_some()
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
    use hikari_ass::load_ass;
    use hikari_document::Selection;
    use hikari_shell::{WorkspaceEntity, WorkspaceHandle, install_shell_globals};

    use super::*;

    const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,old\n";

    #[test]
    fn applying_keeps_text_still_being_typed() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let red = KeyColour { r: 255, g: 0, b: 0 };
                for (mode, count, frames, written) in [
                    (Mode::TrackColour, 1, 0..=0, "{\\c&H0000FF&}typed"),
                    (Mode::FindFade, 10, 0..=10, "{\\fad(200,300)}typed"),
                ] {
                    let document = SubtitleDocument::new(load_ass(SCRIPT.as_bytes()).document);
                    let line = document.lines().next().expect("line").id;
                    let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                    let entity = workspace.read(cx).session_entity(id).expect("session");
                    entity.update(cx, |e, cx| {
                        e.set_selection(Selection::single(line), cx);
                        e.edit_draft_text(line, b"typed".to_vec(), cx);
                    });
                    let read = AnalysedLine {
                        id: line,
                        frames: LineFrames { first: 0, count },
                        start_ms: 0,
                        end_ms: 1000,
                    };
                    let shown = |frame: &i64| count == 1 || (2..8).contains(frame);
                    let colours = frames
                        .clone()
                        .map(|f| (f, Some(if shown(&f) { red } else { KeyColour::default() })));
                    let pixel = image::RgbaImage::new(1, 1);
                    let analysis = cx.new(|_| VideoAnalysis {
                        current: 5,
                        still: Some(Still {
                            image: Arc::new(RenderImage::new(vec![image::Frame::new(pixel)])),
                            bgra: vec![0, 0, 255, 255],
                            width: 1,
                            height: 1,
                        }),
                        colours: colours.collect(),
                        ..VideoAnalysis::new(
                            WindowId(0),
                            mode,
                            entity.entity_id(),
                            AegisubFrameTimes::from_frame_starts(
                                (0..11).map(|f| f * 100).collect(),
                            )
                            .expect("times"),
                            vec![read],
                            frames.collect(),
                        )
                    });
                    analysis.update(cx, |analysis, cx| {
                        let (unread, colour) = analysis.colours.pop_last().expect("colours");
                        analysis.recompute(cx);
                        assert!(!analysis.can_apply());
                        analysis.colours.insert(unread, colour);
                        analysis.recompute(cx);
                        assert!(analysis.result.ends_with("old"));
                        assert!(analysis.apply(cx));
                    });
                    let document = entity.read(cx).document();
                    let text = String::from_utf8_lossy(&document.line(line).expect("line").text);
                    assert_eq!(text, written);
                }
            });
            Ok(())
        })
        .expect("headless test");
    }
}
