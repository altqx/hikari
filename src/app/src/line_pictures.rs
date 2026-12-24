use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, AppContext as _, Context, Entity, Priority, RenderImage};
use hikari_hss::GeneratorFailure;
use hikari_hss_generate::Stop;
use hikari_panel_video::{SnapshotPicture, SnapshotPixels, VideoSnapshot};
use hikari_seams::{
    SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus, SubtitleRenderer,
    SubtitleRendererFactory, SubtitleSurface,
};
use hikari_settings::WindowId;
use hikari_shell::window_value;
use hikari_video::overlay::FontLease;
use image::{Delay, DynamicImage, Frame, RgbImage, RgbaImage, imageops};
use smallvec::{SmallVec, smallvec};

use crate::sample_frame::sky_bgra;
use crate::video_wiring::LiveVideoHandle;

const FASTEST_STEP_MS: i64 = 66;
const MOST_FRAMES: i64 = 60;
const PROBE_WIDTH: u32 = 320;
const PROBES: i64 = 6;
const NARROWEST_VIEW: f64 = 0.35;
const VIEW_MARGIN: f64 = 0.12;
const NOT_DRAWN: GeneratorFailure = GeneratorFailure::Tool("hss-picture-not-drawn");

/// A whole script and the time its picture plays.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Scene {
    pub(crate) script: Vec<u8>,
    pub(crate) start_ms: i64,
    pub(crate) end_ms: i64,
}

pub(crate) type MakeScene = Box<dyn FnOnce(&Stop) -> Result<Scene, GeneratorFailure> + Send>;

/// What pictures are drawn on, and with which renderer and fonts.
pub(crate) struct Stage {
    renderers: Arc<dyn SubtitleRendererFactory>,
    fonts: Vec<FontLease>,
    video: Option<VideoSnapshot>,
    canvas: (u32, u32),
}

impl Stage {
    /// The frame `window`'s video shows, without subtitles, else a sky as large as the script.
    pub(crate) fn of_window(window: WindowId, script_size: (u32, u32), cx: &App) -> Self {
        let live = window_value::<LiveVideoHandle>(window, cx).map(|live| &live.0);
        let video = live.and_then(|live| live.shown_picture());
        let canvas = video.as_ref().map(|video| (video.width, video.height));
        let canvas = canvas.unwrap_or(script_size);
        let renderers: Arc<dyn SubtitleRendererFactory> = match live {
            Some(live) => live.active_subtitle_factory(),
            None => Arc::new(hikari_libass::LibassRendererFactory),
        };
        Self {
            renderers,
            fonts: live.map_or_else(Vec::new, |live| live.subtitle_fonts()),
            video,
            canvas: (canvas.0.max(1), canvas.1.max(1)),
        }
    }

    /// The height of a picture `width` wide.
    pub(crate) fn height_for(&self, width: u32) -> u32 {
        scaled(self.canvas, width).1
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) enum LinePicture {
    #[default]
    Waiting,
    /// One frame, until the moving picture is there.
    Still(Arc<RenderImage>),
    Moving(Arc<RenderImage>),
    Failed(GeneratorFailure),
}

impl LinePicture {
    pub(crate) fn image(&self) -> Option<&Arc<RenderImage>> {
        match self {
            Self::Still(image) | Self::Moving(image) => Some(image),
            Self::Waiting | Self::Failed(_) => None,
        }
    }
}

struct Ordered {
    stop: Stop,
    picture: LinePicture,
    /// Kept beside a moving picture that goes back to it.
    still: Option<Arc<RenderImage>>,
    scene: Option<Arc<Scene>>,
}

/// Which pictures move. Every moving one takes about 10 MB.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Moves {
    All,
    Only(Option<usize>),
}

impl Moves {
    fn takes(self, key: usize) -> bool {
        match self {
            Self::All => true,
            Self::Only(moving) => moving == Some(key),
        }
    }
}

enum Job {
    Still(MakeScene),
    Moving(Arc<Scene>),
}

/// Small moving pictures of Lines on the video, made one at a time in the background: first a still of
/// each, then they move. All of them show the same part of the frame. Dropping it stops the work.
pub(crate) struct LinePictures {
    desk: Option<Desk>,
    ordered: BTreeMap<usize, Ordered>,
    waiting: VecDeque<(usize, Stop, Job)>,
    moves: Moves,
}

impl LinePictures {
    /// `width` is in device pixels.
    pub(crate) fn new(stage: Stage, width: u32, cx: &mut App) -> Entity<Self> {
        Self::with(stage, width, Moves::All, cx)
    }

    /// As [`Self::new`], for many pictures: only the one that [`Self::move_only`] names moves.
    pub(crate) fn stills(stage: Stage, width: u32, cx: &mut App) -> Entity<Self> {
        Self::with(stage, width, Moves::Only(None), cx)
    }

    fn with(stage: Stage, width: u32, moves: Moves, cx: &mut App) -> Entity<Self> {
        cx.new(|cx| {
            cx.on_release(|this: &mut Self, cx| this.stop_all(cx))
                .detach();
            Self {
                desk: Some(Desk::new(stage, width.max(1))),
                ordered: BTreeMap::new(),
                waiting: VecDeque::new(),
                moves,
            }
        })
    }

    pub(crate) fn picture(&self, key: usize) -> LinePicture {
        let ordered = self.ordered.get(&key);
        ordered.map_or_else(LinePicture::default, |ordered| ordered.picture.clone())
    }

    /// Whether every picture ordered is drawn, more than one, and each from the same script.
    pub(crate) fn all_alike(&self) -> bool {
        let mut scenes = self.ordered.values().map(|ordered| &ordered.scene);
        let Some(Some(first)) = scenes.next() else {
            return false;
        };
        self.ordered.len() > 1 && scenes.all(|scene| scene.as_ref() == Some(first))
    }

    /// Orders the picture `key`, in place of an earlier one with this key.
    pub(crate) fn order(&mut self, key: usize, make: MakeScene, cx: &mut Context<Self>) {
        self.forget(key, cx);
        let stop = Stop::default();
        self.ordered.insert(
            key,
            Ordered {
                stop: stop.clone(),
                picture: LinePicture::Waiting,
                still: None,
                scene: None,
            },
        );
        let stills = self.waiting.iter();
        let at = stills
            .take_while(|(_, _, job)| matches!(job, Job::Still(_)))
            .count();
        self.waiting.insert(at, (key, stop, Job::Still(make)));
        self.work(cx);
    }

    /// Lets the picture `key` move and no other, and makes it before those that wait.
    pub(crate) fn move_only(&mut self, key: usize, cx: &mut Context<Self>) {
        if self.moves.takes(key) {
            return;
        }
        if let Moves::Only(Some(before)) = self.moves
            && let Some(ordered) = self.ordered.get_mut(&before)
            && let Some(still) = &ordered.still
        {
            ordered.stop.stop();
            ordered.stop = Stop::default();
            let still = LinePicture::Still(Arc::clone(still));
            let moving = std::mem::replace(&mut ordered.picture, still);
            if matches!(moving, LinePicture::Moving(_)) {
                drop_picture(&moving, cx);
            }
            self.waiting.retain(|(waiting, _, _)| *waiting != before);
        }
        self.moves = Moves::Only(Some(key));
        if let Some(ordered) = self.ordered.get(&key)
            && let Some(scene) = &ordered.scene
        {
            let job = Job::Moving(Arc::clone(scene));
            self.waiting.push_front((key, ordered.stop.clone(), job));
        } else if let Some(at) = self.waiting.iter().position(|(of, _, _)| *of == key)
            && let Some(still) = self.waiting.remove(at)
        {
            self.waiting.push_front(still);
        }
        cx.notify();
        self.work(cx);
    }

    /// Stops the work on `key` and lets its picture go.
    pub(crate) fn forget(&mut self, key: usize, cx: &mut Context<Self>) {
        if let Some(ordered) = self.ordered.remove(&key) {
            ordered.stop.stop();
            drop_ordered(&ordered, cx);
            cx.notify();
        }
        self.waiting.retain(|(waiting, _, _)| *waiting != key);
    }

    fn stop_all(&mut self, cx: &mut App) {
        self.waiting.clear();
        for ordered in std::mem::take(&mut self.ordered).into_values() {
            ordered.stop.stop();
            drop_ordered(&ordered, cx);
        }
    }

    fn work(&mut self, cx: &mut Context<Self>) {
        let Some((key, stop, job)) = self.waiting.pop_front() else {
            return;
        };
        let Some(mut desk) = self.desk.take() else {
            self.waiting.push_front((key, stop, job));
            return;
        };
        let stopped = stop.clone();
        let drawn = cx
            .background_executor()
            .spawn_with_priority(Priority::Low, async move {
                let done = desk.run(job, &stop);
                (desk, done)
            });
        cx.spawn(async move |this, cx| {
            let (desk, done) = drawn.await;
            let _ = this.update(cx, |this, cx| {
                this.desk = Some(desk);
                if !stopped.is_stopped() {
                    this.take(key, stopped, done, cx);
                }
                this.work(cx);
            });
        })
        .detach();
    }

    fn take(&mut self, key: usize, stop: Stop, done: Done, cx: &mut Context<Self>) {
        let Some(ordered) = self.ordered.get_mut(&key) else {
            return;
        };
        let picture = match done {
            Done::Still(scene, image) => {
                ordered.scene = Some(Arc::clone(&scene));
                let moving = (key, stop, Job::Moving(scene));
                match self.moves {
                    Moves::All => self.waiting.push_back(moving),
                    Moves::Only(_) => {
                        ordered.still = Some(Arc::clone(&image));
                        if self.moves.takes(key) {
                            self.waiting.push_front(moving);
                        }
                    }
                }
                LinePicture::Still(image)
            }
            Done::Moving(image) => LinePicture::Moving(image),
            Done::Failed(failure) => LinePicture::Failed(failure),
        };
        let before = std::mem::replace(&mut ordered.picture, picture);
        if ordered.still.is_none() {
            drop_picture(&before, cx);
        }
        cx.notify();
    }
}

fn drop_ordered(ordered: &Ordered, cx: &mut App) {
    drop_picture(&ordered.picture, cx);
    if let Some(still) = &ordered.still
        && matches!(ordered.picture, LinePicture::Moving(_))
    {
        cx.drop_image(Arc::clone(still), None);
    }
}

fn drop_picture(picture: &LinePicture, cx: &mut App) {
    if let Some(image) = picture.image() {
        cx.drop_image(Arc::clone(image), None);
    }
}

enum Done {
    Still(Arc<Scene>, Arc<RenderImage>),
    Moving(Arc<RenderImage>),
    Failed(GeneratorFailure),
}

/// The part of the frame every picture shows, and the video under it.
struct View {
    frame: (u32, u32),
    window: SubtitleDirtyRect,
    backdrop: Vec<u8>,
}

struct Desk {
    stage: Stage,
    size: (u32, u32),
    renderer: Option<Box<dyn SubtitleRenderer>>,
    view: Option<View>,
    drawn: Option<Vec<u8>>,
}

impl Desk {
    fn new(stage: Stage, width: u32) -> Self {
        Self {
            size: (width, stage.height_for(width)),
            stage,
            renderer: None,
            view: None,
            drawn: None,
        }
    }

    fn run(&mut self, job: Job, stop: &Stop) -> Done {
        if stop.is_stopped() {
            return Done::Failed(GeneratorFailure::Stopped);
        }
        let done = match job {
            Job::Still(make) => make(stop).and_then(|scene| {
                let image = self.still(&scene)?;
                Ok(Done::Still(Arc::new(scene), image))
            }),
            Job::Moving(scene) => self.moving(&scene, stop).map(Done::Moving),
        };
        done.unwrap_or_else(Done::Failed)
    }

    fn still(&mut self, scene: &Scene) -> Result<Arc<RenderImage>, GeneratorFailure> {
        let middle = scene.start_ms.midpoint(scene.end_ms);
        self.load(scene)?;
        self.find_view(scene);
        let pixels = self.draw(middle).ok_or(NOT_DRAWN)?;
        let frame = Frame::new(self.image(pixels));
        Ok(Arc::new(RenderImage::new(smallvec![frame])))
    }

    fn moving(&mut self, scene: &Scene, stop: &Stop) -> Result<Arc<RenderImage>, GeneratorFailure> {
        self.load(scene)?;
        let step = step_ms(scene);
        let mut shown: Vec<(Vec<u8>, i64)> = Vec::new();
        for time in (scene.start_ms..scene.end_ms.max(scene.start_ms + 1)).step_by(step as usize) {
            if stop.is_stopped() {
                return Err(GeneratorFailure::Stopped);
            }
            let pixels = self.draw(time).ok_or(NOT_DRAWN)?;
            match shown.last_mut() {
                Some((last, lasts)) if pixels == *last => *lasts += step,
                _ => shown.push((pixels, step)),
            }
        }
        let frames = shown.into_iter().map(|(pixels, lasts)| {
            let delay = Delay::from_saturating_duration(Duration::from_millis(lasts as u64));
            Frame::from_parts(self.image(pixels), 0, 0, delay)
        });
        Ok(Arc::new(RenderImage::new(
            frames.collect::<SmallVec<[Frame; 1]>>(),
        )))
    }

    fn image(&self, bgra: Vec<u8>) -> RgbaImage {
        let (width, height) = self.size;
        RgbaImage::from_raw(width, height, bgra).unwrap_or_else(|| RgbaImage::new(width, height))
    }

    fn backdrop(&self) -> Vec<u8> {
        let view = self.view.as_ref();
        view.map_or_else(Vec::new, |view| view.backdrop.clone())
    }

    fn load(&mut self, scene: &Scene) -> Result<(), GeneratorFailure> {
        self.drawn = None;
        if self.renderer.is_none() {
            let mut renderer = self.stage.renderers.create().map_err(|_| NOT_DRAWN)?;
            for font in &self.stage.fonts {
                renderer.add_memory_font(&font.family, &font.bytes);
            }
            self.renderer = Some(renderer);
        }
        let renderer = self.renderer.as_mut().ok_or(NOT_DRAWN)?;
        renderer.set_script(&scene.script).map_err(|_| NOT_DRAWN)
    }

    /// The first scene decides which part of the frame is worth showing.
    fn find_view(&mut self, scene: &Scene) {
        if self.view.is_some() {
            return;
        }
        let probe = scaled(self.stage.canvas, PROBE_WIDTH);
        let whole = SubtitleDirtyRect {
            x: 0,
            y: 0,
            width: probe.0,
            height: probe.1,
        };
        let span = scene.end_ms - scene.start_ms;
        let ink = (0..PROBES)
            .filter_map(|n| {
                let time = scene.start_ms + span * (2 * n + 1) / (2 * PROBES);
                self.ink(time, probe, whole)
            })
            .reduce(union);
        let part = view_around(ink, probe);
        let width = (f64::from(self.size.0) / part.scale).round() as u32;
        let frame = scaled(self.stage.canvas, width.max(self.size.0));
        let at = |from: f64, frame: u32, size: u32| {
            ((from * f64::from(frame)).round() as u32).min(frame.saturating_sub(size))
        };
        let window = SubtitleDirtyRect {
            x: at(part.left, frame.0, self.size.0),
            y: at(part.top, frame.1, self.size.1),
            width: self.size.0,
            height: self.size.1,
        };
        self.view = Some(View {
            backdrop: self.video_part(frame, window),
            frame,
            window,
        });
    }

    fn video_part(&mut self, frame: (u32, u32), window: SubtitleDirtyRect) -> Vec<u8> {
        let (width, height) = self.size;
        let picture = self.stage.video.take().and_then(|video| video.draw().ok());
        let Some(picture) = picture.and_then(bgra_image) else {
            return sky_bgra(width, height);
        };
        let across = f64::from(picture.width()) / f64::from(frame.0);
        let down = f64::from(picture.height()) / f64::from(frame.1);
        let part = imageops::crop_imm(
            &picture,
            (f64::from(window.x) * across) as u32,
            (f64::from(window.y) * down) as u32,
            ((f64::from(width) * across).round() as u32).max(1),
            ((f64::from(height) * down).round() as u32).max(1),
        );
        let filter = imageops::FilterType::Triangle;
        imageops::resize(&part.to_image(), width, height, filter).into_raw()
    }

    fn ink(
        &mut self,
        time_ms: i64,
        frame: (u32, u32),
        window: SubtitleDirtyRect,
    ) -> Option<SubtitleDirtyRect> {
        let mut pixels = vec![0; window.width as usize * window.height as usize * 4];
        match self.render(time_ms, frame, window, &mut pixels)? {
            SubtitleRenderStatus::Rendered { drawn_bounds, .. } => Some(drawn_bounds),
            SubtitleRenderStatus::Unchanged | SubtitleRenderStatus::Empty { .. } => None,
        }
    }

    /// `None` when the renderer can't draw it.
    fn draw(&mut self, time_ms: i64) -> Option<Vec<u8>> {
        let view = self.view.as_ref()?;
        let (frame, window) = (view.frame, view.window);
        let mut drawn = vec![0; window.width as usize * window.height as usize * 4];
        let pixels = match self.render(time_ms, frame, window, &mut drawn)? {
            SubtitleRenderStatus::Unchanged => self.drawn.take()?,
            SubtitleRenderStatus::Empty { .. } => self.backdrop(),
            SubtitleRenderStatus::Rendered { .. } => self.over_backdrop(&drawn),
        };
        self.drawn = Some(pixels.clone());
        Some(pixels)
    }

    fn over_backdrop(&self, drawn: &[u8]) -> Vec<u8> {
        let mut picture = self.backdrop();
        for (under, over) in picture
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(drawn.as_chunks::<4>().0)
        {
            let keep = 255 - u32::from(over[3]);
            for (to, from) in [(0, 2), (1, 1), (2, 0)] {
                let mixed = u32::from(over[from]) + (u32::from(under[to]) * keep + 127) / 255;
                under[to] = mixed.min(255) as u8;
            }
        }
        picture
    }

    fn render(
        &mut self,
        time_ms: i64,
        frame: (u32, u32),
        window: SubtitleDirtyRect,
        pixels: &mut [u8],
    ) -> Option<SubtitleRenderStatus> {
        let renderer = self.renderer.as_mut()?;
        let config = SubtitleRenderConfig {
            frame_width: frame.0,
            frame_height: frame.1,
            storage_width: self.stage.canvas.0,
            storage_height: self.stage.canvas.1,
            window: Some(window),
            system_fonts: true,
            ..SubtitleRenderConfig::default()
        };
        renderer.configure(&config).ok()?;
        let surface = &mut SubtitleSurface {
            width: window.width,
            height: window.height,
            stride_bytes: window.width as usize * 4,
            rgba8_premul: pixels,
        };
        renderer.render_into(time_ms, None, surface).ok()
    }
}

fn step_ms(scene: &Scene) -> i64 {
    let span = scene.end_ms - scene.start_ms;
    FASTEST_STEP_MS.max((span + MOST_FRAMES - 1) / MOST_FRAMES)
}

fn scaled(canvas: (u32, u32), width: u32) -> (u32, u32) {
    let height = f64::from(width) * f64::from(canvas.1) / f64::from(canvas.0);
    (width, (height.round() as u32).max(1))
}

fn union(a: SubtitleDirtyRect, b: SubtitleDirtyRect) -> SubtitleDirtyRect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    SubtitleDirtyRect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}

/// A part of the frame in the frame's own shape, all from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Part {
    left: f64,
    top: f64,
    scale: f64,
}

fn view_around(ink: Option<SubtitleDirtyRect>, frame: (u32, u32)) -> Part {
    let Some(ink) = ink else {
        return Part {
            left: 0.0,
            top: 0.0,
            scale: 1.0,
        };
    };
    let along = |from: u32, size: u32, frame: u32| {
        let (from, size) = (f64::from(from), f64::from(size));
        let frame = f64::from(frame);
        ((from + size / 2.0) / frame, size / frame)
    };
    let (middle_x, wide) = along(ink.x, ink.width, frame.0);
    let (middle_y, high) = along(ink.y, ink.height, frame.1);
    let scale = (wide.max(high) + 2.0 * VIEW_MARGIN).clamp(NARROWEST_VIEW, 1.0);
    Part {
        left: (middle_x - scale / 2.0).clamp(0.0, 1.0 - scale),
        top: (middle_y - scale / 2.0).clamp(0.0, 1.0 - scale),
        scale,
    }
}

fn bgra_image(picture: SnapshotPicture) -> Option<RgbaImage> {
    let (width, height) = (picture.width, picture.height);
    let mut image = match picture.pixels {
        SnapshotPixels::Rgb(rgb) => {
            DynamicImage::from(RgbImage::from_raw(width, height, rgb)?).into_rgba8()
        }
        SnapshotPixels::Rgba(rgba) => RgbaImage::from_raw(width, height, rgba)?,
    };
    for pixel in image.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(image)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_view_keeps_the_ink_inside_and_the_frame_s_shape() {
        let ink = |x, y, width, height| SubtitleDirtyRect {
            x,
            y,
            width,
            height,
        };
        let frame = (320, 180);
        for ink in [
            ink(100, 150, 120, 24),
            ink(0, 0, 20, 10),
            ink(300, 170, 20, 10),
            ink(0, 80, 320, 20),
        ] {
            let part = view_around(Some(ink), frame);
            let right = part.left + part.scale;
            let bottom = part.top + part.scale;
            assert!(part.left >= 0.0 && part.top >= 0.0 && right <= 1.0 && bottom <= 1.0);
            assert!(part.left * 320.0 <= f64::from(ink.x) + 1e-9);
            assert!(right * 320.0 + 1e-9 >= f64::from(ink.x + ink.width));
            assert!(part.top * 180.0 <= f64::from(ink.y) + 1e-9);
            assert!(bottom * 180.0 + 1e-9 >= f64::from(ink.y + ink.height));
        }
    }

    #[test]
    fn a_moving_line_gets_frames_and_a_still_one_a_single_frame() {
        if hikari_libass::try_new_renderer().is_none() {
            return;
        }
        let picture_of = |text: &str| {
            let script = format!(
                "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n[Events]\nFormat: Layer, Start, End, \
                 Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                 Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
            );
            let scene = Scene {
                script: script.into_bytes(),
                start_ms: 1000,
                end_ms: 2000,
            };
            let stage = Stage {
                renderers: Arc::new(hikari_libass::LibassRendererFactory),
                fonts: Vec::new(),
                video: None,
                canvas: (640, 360),
            };
            let mut desk = Desk::new(stage, 160);
            let still = desk.still(&scene).unwrap();
            let blank = sky_bgra(160, 90);
            assert_ne!(still.as_bytes(0), Some(blank.as_slice()));
            let unreadable = Scene {
                script: b"[Script Info]\n".to_vec(),
                ..scene.clone()
            };
            assert_eq!(desk.still(&unreadable).err(), Some(NOT_DRAWN));
            desk.moving(&scene, &Stop::default()).unwrap()
        };
        let square = "{\\p1}m 0 0 l 60 0 60 60 0 60";
        let still = picture_of(&format!("{{\\an7\\pos(100,100)}}{square}"));
        assert_eq!(still.frame_count(), 1);
        let moving = picture_of(&format!("{{\\an7\\move(100,100,400,100)}}{square}"));
        assert!(moving.frame_count() > 10);
    }
}
