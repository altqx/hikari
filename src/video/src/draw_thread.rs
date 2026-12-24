use crate::excerpt;
use crate::overlay::{OverlayFrame, OverlaySize, RenderSnapshot};
use crate::subtitle_render::{SubtitleRendererPort, render_overlay};
use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Drawing {
    pub time_us: i64,
    pub size: OverlaySize,
}

/// The video frame that subtitles are drawn for, by what the frame waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Of {
    Sought(i64),
    Shown(i64),
    Ahead(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Order {
    pub of: Of,
    pub drawing: Drawing,
    pub script: u64,
}

pub(crate) struct Drawn {
    /// With the script it was drawn from, which can be newer than the one it was ordered with.
    pub order: Order,
    pub overlay: Option<OverlayFrame>,
    pub took: Duration,
    pub read_script_first: bool,
}

#[derive(Default)]
pub(crate) struct Finished {
    pub drawn: VecDeque<Drawn>,
    pub refused_script: Option<(u64, String)>,
}

struct Picture {
    drawing: Drawing,
    answer: Sender<Option<OverlayFrame>>,
}

enum Job {
    Script(u64, RenderSnapshot),
    Draw(Order),
    Picture(Picture),
    ReadAhead,
}

#[derive(Default)]
struct Desk {
    renderer: Option<Box<dyn SubtitleRendererPort>>,
    script: Option<(u64, RenderSnapshot)>,
    orders: Vec<Order>,
    current: Option<Order>,
    pictures: VecDeque<Picture>,
    finished: Finished,
    is_playing: bool,
    closing: bool,
}

impl Desk {
    fn next_job(&mut self, script: &Script, is_quiet: bool) -> Option<Job> {
        if let Some((serial, script)) = self.script.take() {
            return Some(Job::Script(serial, script));
        }
        let urgency = |order: &Order| match order.of {
            Of::Sought(_) => 0,
            Of::Shown(_) => 1,
            Of::Ahead(_) => 2,
        };
        let next = (0..self.orders.len()).min_by_key(|&at| urgency(&self.orders[at]));
        let is_urgent = next.is_some_and(|at| urgency(&self.orders[at]) < 2);
        if !is_urgent && let Some(picture) = self.pictures.pop_front() {
            return Some(Job::Picture(picture));
        }
        let Some(next) = next else {
            let is_wanted = script.has_more() && (self.is_playing || is_quiet);
            return is_wanted.then_some(Job::ReadAhead);
        };
        let order = self.orders.remove(next);
        self.current = Some(order);
        Some(Job::Draw(order))
    }

    fn has(&self, order: &Order) -> bool {
        let drawn = self.finished.drawn.iter().map(|drawn| &drawn.order);
        let orders = self.orders.iter().chain(&self.current).chain(drawn);
        orders.into_iter().any(|known| known == order)
    }
}

type Shared = (Mutex<Desk>, Condvar);

fn lock(shared: &Shared) -> MutexGuard<'_, Desk> {
    shared.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// A subtitle renderer on its own thread. Nothing here waits for a picture that is being drawn,
/// except [`Self::collect`] for as long as its caller allows.
pub(crate) struct DrawThread(Arc<Shared>);

impl DrawThread {
    /// Gives the renderer back when there can be no thread.
    fn start(
        renderer: Box<dyn SubtitleRendererPort>,
        quiet: Duration,
    ) -> Result<Self, Option<Box<dyn SubtitleRendererPort>>> {
        let shared = Arc::new(Shared::default());
        lock(&shared).renderer = Some(renderer);
        let own = Arc::clone(&shared);
        let started = std::thread::Builder::new()
            .name("subtitle-draw".to_owned())
            .spawn(move || run(&own, quiet));
        match started {
            Ok(_) => Ok(Self(shared)),
            Err(_) => Err(lock(&shared).renderer.take()),
        }
    }

    /// A video that plays needs all of a long script soon.
    pub fn set_playing(&self, is_playing: bool) {
        lock(&self.0).is_playing = is_playing;
        self.0.1.notify_all();
    }

    /// Everything drawn from now on is drawn from this script, unless a newer one comes first.
    pub fn read_script(&self, serial: u64, script: RenderSnapshot) {
        lock(&self.0).script = Some((serial, script));
        self.0.1.notify_all();
    }

    /// Takes the place of a waiting order for the same frame, of any waiting sought frame when it
    /// is one, and of the shown frame when it is that. Returns the sought frame it replaced.
    pub fn order(&self, order: Order) -> Option<i64> {
        let mut desk = lock(&self.0);
        let is_sought = matches!(order.of, Of::Sought(_));
        let is_underway = is_sought && desk.current.is_some_and(|known| known.of == order.of);
        if is_underway || desk.has(&order) {
            return None;
        }
        let mut replaced = None;
        desk.orders.retain(|known| match (known.of, order.of) {
            (Of::Sought(frame), Of::Sought(_)) => {
                replaced = Some(frame);
                false
            }
            (Of::Shown(_), Of::Shown(_)) => false,
            (known, new) => known != new,
        });
        if desk.closing {
            desk.finished.drawn.push_back(not_drawn(order));
        } else {
            desk.orders.push(order);
        }
        self.0.1.notify_all();
        replaced
    }

    pub fn forget(&self, unwanted: impl Fn(Of) -> bool) {
        let mut desk = lock(&self.0);
        desk.orders.retain(|order| !unwanted(order.of));
        let drawn = &mut desk.finished.drawn;
        drawn.retain(|drawn| !unwanted(drawn.order.of));
    }

    /// Leaves out the frames before `target` that nobody has begun to draw, but the newest of them.
    pub fn leave_out_late(&self, target: i64) -> Vec<i64> {
        let mut desk = lock(&self.0);
        let late = |order: &Order| match order.of {
            Of::Ahead(frame) if frame <= target => Some(frame),
            _ => None,
        };
        let newest = desk.orders.iter().filter_map(late).max();
        let mut left_out = Vec::new();
        desk.orders.retain(|order| match late(order) {
            Some(frame) if Some(frame) != newest => {
                left_out.push(frame);
                false
            }
            _ => true,
        });
        left_out
    }

    /// Everything finished since the last call, waiting up to `patience` for the first of it.
    pub fn collect(&self, patience: Duration) -> Finished {
        let mut desk = lock(&self.0);
        if !patience.is_zero() {
            let has_nothing = |desk: &mut Desk| {
                let finished = &desk.finished;
                finished.drawn.is_empty() && finished.refused_script.is_none() && !desk.closing
            };
            let waited = self.0.1.wait_timeout_while(desk, patience, has_nothing);
            desk = waited.unwrap_or_else(|e| e.into_inner()).0;
        }
        std::mem::take(&mut desk.finished)
    }

    /// Draws a picture for whoever asked for it and not for the screen, also when the video closes
    /// meanwhile.
    fn picture(&self, drawing: Drawing) -> Receiver<Option<OverlayFrame>> {
        let (answer, picture) = channel();
        let mut desk = lock(&self.0);
        if !desk.closing {
            desk.pictures.push_back(Picture { drawing, answer });
            self.0.1.notify_all();
        }
        picture
    }
}

impl Drop for DrawThread {
    fn drop(&mut self) {
        let mut desk = lock(&self.0);
        desk.closing = true;
        desk.script = None;
        desk.orders.clear();
        self.0.1.notify_all();
    }
}

fn not_drawn(order: Order) -> Drawn {
    Drawn {
        order,
        overlay: None,
        took: Duration::ZERO,
        read_script_first: false,
    }
}

struct ClosesDesk<'a>(&'a Shared);

impl Drop for ClosesDesk<'_> {
    fn drop(&mut self) {
        let mut desk = lock(self.0);
        desk.closing = true;
        desk.pictures.clear();
        let orders = std::mem::take(&mut desk.orders);
        let current = desk.current.take();
        let unfinished = current.into_iter().chain(orders).map(not_drawn);
        desk.finished.drawn.extend(unfinished);
        self.0.1.notify_all();
    }
}

fn run(shared: &Shared, quiet: Duration) {
    let _closes = ClosesDesk(shared);
    let Some(mut renderer) = lock(shared).renderer.take() else {
        return;
    };
    let mut script = Script::default();
    loop {
        let (job, is_playing) = {
            let mut desk = lock(shared);
            let mut is_quiet = false;
            loop {
                if let Some(job) = desk.next_job(&script, is_quiet) {
                    break (job, desk.is_playing);
                }
                if desk.closing {
                    return;
                }
                if script.has_more() {
                    let waited = shared.1.wait_timeout(desk, quiet);
                    let (woken, timeout) = waited.unwrap_or_else(|e| e.into_inner());
                    desk = woken;
                    is_quiet = timeout.timed_out();
                } else {
                    desk = shared.1.wait(desk).unwrap_or_else(|e| e.into_inner());
                }
            }
        };
        let started = Instant::now();
        match job {
            Job::Picture(Picture { drawing, answer }) => {
                script.read_for(drawing.time_us, renderer.as_mut());
                let _ = answer.send(script.draw(drawing, renderer.as_mut()));
            }
            Job::Draw(order) => {
                let time_us = order.drawing.time_us;
                let read_before = script.reading.take();
                let is_moving = is_playing && matches!(order.of, Of::Ahead(_));
                if is_moving && !script.can_draw(time_us) {
                    script.read_whole(renderer.as_mut());
                }
                script.read_for(time_us, renderer.as_mut());
                let overlay = script.draw(order.drawing, renderer.as_mut());
                let read_now = script.reading.take();
                script.report_refusal(shared);
                let mut desk = lock(shared);
                desk.current = None;
                desk.finished.drawn.push_back(Drawn {
                    order: Order {
                        script: script.serial,
                        ..order
                    },
                    overlay,
                    took: started.elapsed() + read_before.unwrap_or_default(),
                    read_script_first: read_before.or(read_now).is_some(),
                });
                shared.1.notify_all();
            }
            Job::Script(serial, snapshot) => {
                script = Script {
                    serial,
                    unread: Some(snapshot),
                    ..Script::default()
                };
                if !script.is_worth_an_excerpt() {
                    script.read_whole(renderer.as_mut());
                }
                script.report_refusal(shared);
            }
            Job::ReadAhead => {
                script.read_whole(renderer.as_mut());
                script.reading = None;
                script.report_refusal(shared);
            }
        }
    }
}

/// After this long without anything to draw, nobody is typing. A slow renderer that begins to read
/// a long script only when the video plays would miss the first frames.
const QUIET: Duration = Duration::from_secs(1);
/// A script that takes longer to read than most frames take to draw.
const WORTH_AN_EXCERPT: usize = 256 * 1024;

/// The newest script and how much of it the renderer has read: of a long one only what is on screen
/// around a frame, until the video plays on from there or nobody edits it for a while.
#[derive(Default)]
struct Script {
    serial: u64,
    unread: Option<RenderSnapshot>,
    drawable: Option<RangeInclusive<i64>>,
    refused: Option<(u64, String)>,
    reading: Option<Duration>,
}

impl Script {
    fn is_worth_an_excerpt(&self) -> bool {
        let unread = self.unread.as_ref();
        unread.is_some_and(|snapshot| snapshot.script.len() >= WORTH_AN_EXCERPT)
    }

    /// Whether something was drawn from a part of the script only.
    fn has_more(&self) -> bool {
        self.unread.is_some() && self.drawable.is_some()
    }

    fn can_draw(&self, time_us: i64) -> bool {
        let drawable = self.drawable.as_ref();
        drawable.is_some_and(|times| times.contains(&time_us))
    }

    fn read_whole(&mut self, renderer: &mut dyn SubtitleRendererPort) {
        if let Some(snapshot) = self.unread.take() {
            self.read(snapshot, i64::MIN..=i64::MAX, renderer);
        }
    }

    fn read_for(&mut self, time_us: i64, renderer: &mut dyn SubtitleRendererPort) {
        let Some(snapshot) = self.unread.as_ref().filter(|_| !self.can_draw(time_us)) else {
            return;
        };
        let excerpt = RenderSnapshot {
            script: excerpt::around(&snapshot.script, time_us),
            fonts: snapshot.fonts.clone(),
            default_family: snapshot.default_family.clone(),
            system_fonts: snapshot.system_fonts,
        };
        self.read(excerpt, excerpt::drawable_around(time_us), renderer);
    }

    fn read(
        &mut self,
        snapshot: RenderSnapshot,
        times: RangeInclusive<i64>,
        renderer: &mut dyn SubtitleRendererPort,
    ) {
        let started = Instant::now();
        match renderer.prepare(snapshot) {
            Ok(_) => self.drawable = Some(times),
            Err(error) => {
                self.drawable = None;
                self.unread = None;
                self.refused = Some((self.serial, format!("{error:?}")));
            }
        }
        self.reading = Some(started.elapsed());
    }

    fn report_refusal(&mut self, shared: &Shared) {
        if let Some(refused) = self.refused.take() {
            lock(shared).finished.refused_script = Some(refused);
            shared.1.notify_all();
        }
    }

    fn draw(
        &self,
        drawing: Drawing,
        renderer: &mut dyn SubtitleRendererPort,
    ) -> Option<OverlayFrame> {
        let overlay = self
            .can_draw(drawing.time_us)
            .then(|| render_overlay(renderer, drawing.time_us, drawing.size))?;
        overlay.ok()
    }
}

/// Where a session's subtitle renderer runs: on the caller's thread, or on its own.
pub(crate) enum RendererSeat {
    Here(Box<dyn SubtitleRendererPort>),
    Thread(DrawThread),
}

impl RendererSeat {
    pub fn on_a_thread(self) -> Option<Self> {
        match self {
            Self::Here(renderer) => match DrawThread::start(renderer, QUIET) {
                Ok(thread) => Some(Self::Thread(thread)),
                Err(renderer) => renderer.map(Self::Here),
            },
            Self::Thread(_) => Some(self),
        }
    }

    pub fn thread(&self) -> Option<&DrawThread> {
        match self {
            Self::Here(_) => None,
            Self::Thread(thread) => Some(thread),
        }
    }

    pub fn picture(&mut self, drawing: Drawing) -> Receiver<Option<OverlayFrame>> {
        match self {
            Self::Here(renderer) => {
                let (answer, picture) = channel();
                let overlay = render_overlay(renderer.as_mut(), drawing.time_us, drawing.size);
                let _ = answer.send(overlay.ok());
                picture
            }
            Self::Thread(thread) => thread.picture(drawing),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlay::{RenderError, overlay_size_for};

    struct TellsWhatItReads(Sender<usize>);

    impl SubtitleRendererPort for TellsWhatItReads {
        fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
            let script = String::from_utf8(snapshot.script).unwrap();
            let _ = self.0.send(script.matches("Dialogue:").count());
            Ok(1)
        }

        fn render(&mut self, _: i64, _: i32, _: i32) -> Result<OverlayFrame, RenderError> {
            Ok(OverlayFrame::default())
        }
    }

    fn draw(thread: &DrawThread, script: u64, of: Of) {
        let (Of::Sought(frame) | Of::Shown(frame) | Of::Ahead(frame)) = of;
        let drawing = Drawing {
            time_us: frame * 40_000,
            size: overlay_size_for(640, 360, None),
        };
        thread.order(Order {
            of,
            drawing,
            script,
        });
        while thread.collect(Duration::from_secs(60)).drawn.is_empty() {}
    }

    #[test]
    fn a_long_script_is_read_whole_only_to_play_or_when_nobody_edits() {
        let event = |n: usize| {
            let time = format!("{}:{:02}:{:02}", n / 3600, n / 60 % 60, n % 60);
            format!("Dialogue: 0,{time}.00,{time}.50,Sign,,0,0,0,,text\n")
        };
        let long = RenderSnapshot {
            script: (0..9000).map(event).collect::<String>().into_bytes(),
            fonts: Vec::new(),
            default_family: String::new(),
            system_fonts: true,
        };
        let start = |quiet| {
            let (tell, reads) = channel();
            let thread = DrawThread::start(Box::new(TellsWhatItReads(tell)), quiet);
            (thread.ok().expect("a thread starts"), reads)
        };

        let (thread, reads) = start(Duration::from_secs(3600));
        for script in 1..3 {
            thread.read_script(script, long.clone());
            draw(&thread, script, Of::Ahead(3));
            draw(&thread, script, Of::Shown(0));
            draw(&thread, script, Of::Ahead(4));
            assert_eq!(reads.try_iter().collect::<Vec<_>>(), [4]);
        }
        thread.set_playing(true);
        assert_eq!(reads.recv(), Ok(9000), "without a frame that needs it");
        draw(&thread, 2, Of::Ahead(5000));
        thread.set_playing(false);
        draw(&thread, 2, Of::Sought(100_000));
        assert_eq!(reads.try_iter().count(), 0);

        let (thread, reads) = start(Duration::ZERO);
        thread.read_script(1, long);
        draw(&thread, 1, Of::Shown(0));
        assert_eq!(reads.iter().take(2).collect::<Vec<_>>(), [4, 9000]);
    }
}
