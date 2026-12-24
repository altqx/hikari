use crate::overlay::{OverlayFrame, OverlaySize, RenderSnapshot};
use crate::subtitle_render::{SubtitleRendererPort, render_overlay};
use std::collections::VecDeque;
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
}

#[derive(Default)]
struct Desk {
    renderer: Option<Box<dyn SubtitleRendererPort>>,
    script: Option<(u64, RenderSnapshot)>,
    orders: Vec<Order>,
    current: Option<Order>,
    pictures: VecDeque<Picture>,
    finished: Finished,
    closing: bool,
}

impl Desk {
    fn next_job(&mut self) -> Option<Job> {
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
        let order = self.orders.remove(next?);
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
    ) -> Result<Self, Option<Box<dyn SubtitleRendererPort>>> {
        let shared = Arc::new(Shared::default());
        lock(&shared).renderer = Some(renderer);
        let own = Arc::clone(&shared);
        let started = std::thread::Builder::new()
            .name("subtitle-draw".to_owned())
            .spawn(move || run(&own));
        match started {
            Ok(_) => Ok(Self(shared)),
            Err(_) => Err(lock(&shared).renderer.take()),
        }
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

fn run(shared: &Shared) {
    let _closes = ClosesDesk(shared);
    let Some(mut renderer) = lock(shared).renderer.take() else {
        return;
    };
    let mut script = 0;
    let mut can_draw = false;
    let mut reading = None;
    loop {
        let job = {
            let mut desk = lock(shared);
            loop {
                if let Some(job) = desk.next_job() {
                    break job;
                }
                if desk.closing {
                    return;
                }
                desk = shared.1.wait(desk).unwrap_or_else(|e| e.into_inner());
            }
        };
        let started = Instant::now();
        let mut draw = |drawing: Drawing| {
            let overlay = can_draw
                .then(|| render_overlay(renderer.as_mut(), drawing.time_us, drawing.size))?;
            overlay.ok()
        };
        match job {
            Job::Picture(Picture { drawing, answer }) => {
                let _ = answer.send(draw(drawing));
            }
            Job::Draw(order) => {
                let overlay = draw(order.drawing);
                let reading = reading.take();
                let mut desk = lock(shared);
                desk.current = None;
                desk.finished.drawn.push_back(Drawn {
                    order: Order { script, ..order },
                    overlay,
                    took: started.elapsed() + reading.unwrap_or_default(),
                    read_script_first: reading.is_some(),
                });
                shared.1.notify_all();
            }
            Job::Script(serial, snapshot) => {
                let read = renderer.prepare(snapshot);
                script = serial;
                can_draw = read.is_ok();
                reading = Some(started.elapsed());
                if let Err(error) = read {
                    let refused = (serial, format!("{error:?}"));
                    lock(shared).finished.refused_script = Some(refused);
                    shared.1.notify_all();
                }
            }
        }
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
            Self::Here(renderer) => match DrawThread::start(renderer) {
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
