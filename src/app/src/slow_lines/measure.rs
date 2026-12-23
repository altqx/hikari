use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use hikari_ass::{SaveOptions, encode_ass};
use hikari_hss::{GeneratedAssLine, HssId};
use hikari_hss_session::{GeneratedView, SlowSource, SourcesAlone};
use hikari_motion_data::FrameTimes;
use hikari_video::frame_costs::{busiest_frames, frame_costs, missed_frames};
use hikari_video::overlay::{FontLease, OverlaySize, RenderSnapshot};
use hikari_video::subtitle_render::SubtitleRendererPort;

const FRAMES: usize = 24;
const FIRST_LOOK: usize = 4;
const LONGEST_LOOK: Duration = Duration::from_secs(2);
const LONGEST_SEARCH: Duration = Duration::from_secs(15);
const MISSES_SHOW: usize = 2;
const MOST_FRAMES: i64 = 500_000;
const MOST_REMEMBERED: usize = 20_000;

/// The time of a picture of each script drawn so far, `None` when it is quick enough.
#[derive(Clone, Default)]
pub(super) struct Remembered(Arc<Mutex<HashMap<u64, Option<f64>>>>);

impl Remembered {
    fn get(&self, key: u64) -> Option<Option<f64>> {
        let known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(&key).copied()
    }

    fn keep(&self, key: u64, slow: Option<f64>) {
        let mut known = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if known.len() >= MOST_REMEMBERED {
            known.clear();
        }
        known.insert(key, slow);
    }
}

/// The frames a source is measured on.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Busy {
    times_us: Vec<i64>,
    pub budget_ms: f64,
}

pub(super) fn busy_frames(lines: &[GeneratedAssLine], times: &FrameTimes) -> Option<Busy> {
    let shown = lines.iter().filter(|line| !line.comment);
    let spans: Vec<(i64, i64)> = shown
        .map(|line| (line.start.microseconds(), line.end.microseconds()))
        .map(|(start, end)| (start.div_euclid(1000), end.div_euclid(1000)))
        .collect();
    let start = spans.iter().map(|(start, _)| *start).min()?;
    let end = spans.iter().map(|(_, end)| *end).max()?;
    let first = times.frame_from_ms(start);
    let last = times.frame_from_ms(end).min(first + MOST_FRAMES);
    let starts: Vec<i64> = (first..last).map(|frame| times.start_of(frame)).collect();
    let frames = busiest_frames(&spans, &starts, FRAMES);
    let begins = *starts.get(frames.start)?;
    let ends = times.start_of(first + i64::try_from(frames.end).ok()?);
    let budget_ms = (ends - begins) as f64 / frames.len() as f64;
    let times_us = starts.get(frames)?.iter().map(|ms| ms * 1000).collect();
    (budget_ms > 0.0).then_some(Busy {
        times_us,
        budget_ms,
    })
}

fn average(costs: &[f64]) -> f64 {
    costs.iter().sum::<f64>() / costs.len().max(1) as f64
}

pub(super) struct Drawing {
    pub renderer: Box<dyn SubtitleRendererPort>,
    pub renderer_name: String,
    pub fonts: Vec<FontLease>,
    pub size: OverlaySize,
    pub options: SaveOptions,
    pub times: FrameTimes,
    pub remembered: Remembered,
    pub is_stopped: Box<dyn Fn() -> bool + Send>,
}

/// The drawing was stopped, or the renderer can't draw.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Unfinished;

impl Drawing {
    fn key(&self, script: &[u8], busy: &Busy) -> u64 {
        let mut key = DefaultHasher::new();
        (script, &busy.times_us, &self.renderer_name).hash(&mut key);
        let size = self.size;
        (size.width, size.height, size.video_width, size.video_height).hash(&mut key);
        for font in &self.fonts {
            (&font.family, font.bytes.as_ptr() as usize).hash(&mut key);
        }
        key.finish()
    }

    fn load(&mut self, script: Vec<u8>) -> Result<(), Unfinished> {
        let snapshot = RenderSnapshot {
            script,
            fonts: self.fonts.clone(),
            default_family: String::new(),
            system_fonts: true,
        };
        self.renderer.prepare(snapshot).map_err(|_| Unfinished)?;
        Ok(())
    }

    fn costs(&mut self, times_us: &[i64]) -> Result<Vec<f64>, Unfinished> {
        let is_stopped = &*self.is_stopped;
        let renderer = &mut *self.renderer;
        let costs = frame_costs(renderer, times_us, self.size, LONGEST_LOOK, is_stopped);
        let costs = costs.map_err(|_| Unfinished)?;
        if (self.is_stopped)() || costs.is_empty() {
            return Err(Unfinished);
        }
        Ok(costs)
    }

    fn script(&self, alone: &SourcesAlone, view: &GeneratedView, source: &HssId) -> Vec<u8> {
        encode_ass(alone.shown(view, source).parts(), self.options)
    }

    /// How long a picture of the source takes, when playback can't keep up with it.
    fn slow_frame_ms(&mut self, script: Vec<u8>, busy: &Busy) -> Result<Option<f64>, Unfinished> {
        let key = self.key(&script, busy);
        if let Some(known) = self.remembered.get(key) {
            return Ok(known);
        }
        self.load(script)?;
        let middle = busy.times_us.len().saturating_sub(FIRST_LOOK) / 2;
        let some = busy.times_us.iter().skip(middle).take(FIRST_LOOK);
        let some: Vec<i64> = some.copied().collect();
        let slowest = self.costs(&some)?.into_iter().fold(0.0, f64::max);
        let slow = if slowest * 2.0 < busy.budget_ms {
            None
        } else {
            let first = self.costs(&busy.times_us)?;
            let again = self.costs(&busy.times_us)?;
            let costs: Vec<f64> = first.iter().zip(&again).map(|(a, b)| a.min(*b)).collect();
            let is_slow = missed_frames(&costs, busy.budget_ms) >= MISSES_SHOW;
            is_slow.then(|| average(&costs))
        };
        self.remembered.keep(key, slow);
        Ok(slow)
    }

    /// The slow sources of `view`, those with the most Lines first. It gives up after a while;
    /// what it has drawn by then is remembered for the next time.
    pub fn slow_sources(
        &mut self,
        alone: &SourcesAlone,
        view: &GeneratedView,
    ) -> Result<Vec<(HssId, SlowSource, Busy)>, Unfinished> {
        let started = Instant::now();
        let mut sources: Vec<_> = view.lines.iter().collect();
        sources.sort_by_key(|(_, lines)| std::cmp::Reverse(lines.len()));
        let mut slow = Vec::new();
        for (source, lines) in sources {
            if (self.is_stopped)() {
                return Err(Unfinished);
            }
            if started.elapsed() > LONGEST_SEARCH {
                break;
            }
            let Some(busy) = busy_frames(lines, &self.times) else {
                continue;
            };
            let script = self.script(alone, view, source);
            if let Some(frame_ms) = self.slow_frame_ms(script, &busy)? {
                let found = SlowSource {
                    lines: lines.len(),
                    frame_ms,
                    budget_ms: busy.budget_ms,
                    ways: Vec::new(),
                    is_trying: true,
                };
                slow.push((source.clone(), found, busy));
            }
        }
        Ok(slow)
    }

    /// How long a picture of `source` takes with the Lines of `view`, on the frames in `busy`.
    pub fn frame_ms(
        &mut self,
        alone: &SourcesAlone,
        view: &GeneratedView,
        source: &HssId,
        busy: &Busy,
    ) -> Result<f64, Unfinished> {
        self.load(self.script(alone, view, source))?;
        Ok(average(&self.costs(&busy.times_us)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_document::SubtitleDocument;
    use hikari_hss_session::open_hss;
    use hikari_subtitle::DocumentTime;
    use hikari_video::overlay::{OverlayFrame, RenderCost, RenderError, overlay_size_for};
    use std::sync::atomic::{AtomicUsize, Ordering};

    const FILE: &str = "HikariSub Source 1

[style Sign]
font: 50 Arial

@aaaaaaaa 0:01 0:02
style: Sign
> Few

@bbbbbbbb 0:03 0:05
style: Sign
> Many
";

    /// Takes one millisecond for each Line of its script.
    struct EachLineTakesTime {
        lines: u64,
        scripts: Arc<AtomicUsize>,
    }

    impl SubtitleRendererPort for EachLineTakesTime {
        fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
            let script = String::from_utf8(snapshot.script).unwrap();
            self.lines = script.matches("Dialogue:").count() as u64;
            self.scripts.fetch_add(1, Ordering::Relaxed);
            Ok(1)
        }

        fn render(&mut self, _: i64, _: i32, _: i32) -> Result<OverlayFrame, RenderError> {
            Ok(OverlayFrame {
                cost: RenderCost {
                    milliseconds: self.lines as f64,
                    ..RenderCost::default()
                },
                ..OverlayFrame::default()
            })
        }
    }

    fn lines(count: usize, start: i64, end: i64) -> Vec<GeneratedAssLine> {
        let line = GeneratedAssLine {
            comment: false,
            layer: 0,
            start: DocumentTime::from_microseconds(start * 1000),
            end: DocumentTime::from_microseconds(end * 1000),
            style: "Sign".to_owned(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: "fx".to_owned(),
            text: "x".to_owned(),
            extradata: Vec::new(),
            place: None,
        };
        vec![line; count]
    }

    fn id(id: &str) -> HssId {
        HssId::parse(id).unwrap()
    }

    #[test]
    fn only_a_source_that_playback_cant_keep_up_with_is_slow_and_nothing_is_drawn_twice() {
        let document = SubtitleDocument::new(open_hss(FILE.as_bytes(), None).document);
        let alone = SourcesAlone::of(&document).unwrap();
        let view = GeneratedView {
            lines: Arc::new(
                [
                    (id("aaaaaaaa"), lines(1, 1000, 2000)),
                    (id("bbbbbbbb"), lines(120, 3000, 5000)),
                ]
                .into(),
            ),
            ..GeneratedView::default()
        };
        let scripts = Arc::<AtomicUsize>::default();
        let mut drawing = Drawing {
            renderer: Box::new(EachLineTakesTime {
                lines: 0,
                scripts: Arc::clone(&scripts),
            }),
            renderer_name: "test".to_owned(),
            fonts: Vec::new(),
            size: overlay_size_for(640, 360, None),
            options: SaveOptions::default(),
            times: FrameTimes::from_fps(20.0).unwrap(),
            remembered: Remembered::default(),
            is_stopped: Box::new(|| false),
        };
        let slow = drawing.slow_sources(&alone, &view).unwrap();
        assert_eq!(slow.len(), 1);
        let (source, found, busy) = &slow[0];
        assert_eq!((source, found.lines), (&id("bbbbbbbb"), 120));
        assert_eq!((found.frame_ms, found.budget_ms), (120.0, 50.0));

        let drawn = scripts.load(Ordering::Relaxed);
        assert_eq!(drawing.slow_sources(&alone, &view).unwrap().len(), 1);
        assert_eq!(scripts.load(Ordering::Relaxed), drawn);

        let mut fewer = view.clone();
        Arc::make_mut(&mut fewer.lines).insert(id("bbbbbbbb"), lines(10, 3000, 5000));
        let quicker = drawing.frame_ms(&alone, &fewer, source, busy).unwrap();
        assert_eq!(quicker, 10.0);

        drawing.is_stopped = Box::new(|| true);
        assert_eq!(drawing.slow_sources(&alone, &view), Err(Unfinished));
    }
}
