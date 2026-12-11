use crate::audio_karaoke::AudioKaraoke;

pub const CALIBRATION_BEATS: i32 = 16;
pub const CALIBRATION_PRACTICE: i32 = 4;
pub const CALIBRATION_INTERVAL_MS: i32 = 600;
pub const CALIBRATION_MIN_COUNTED: i32 = 6;

pub const GAP_MERGE_MS: i32 = 30;
pub const REWIND_MS: i32 = 2000;
pub const PREROLL_MS: i32 = 1000;
pub const MIN_SYLLABLE_MS: i32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LatencyCalibration {
    pub latency_ms: i32,
    pub spread_ms: i32,
    pub counted: i32,
    pub enough: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KaraokeTapMode {
    #[default]
    Hold,
    Press,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TapSyllable {
    pub text: Vec<u16>,
    pub tag: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TapTimed {
    pub text: Vec<u16>,
    pub tag: Vec<u16>,
    pub end_ms: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TapResult {
    pub start_ms: i32,
    pub end_ms: i32,
    pub syllables: Vec<TapTimed>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TapSpan {
    pub start_ms: i32,
    pub end_ms: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapSyllableState {
    Tapped,
    Held,
    Next,
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TapEvent {
    None,
    Started,
    Ended,
    LineDone,
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(f64::total_cmp);
    let n = values.len();
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

fn median_deviation(values: &[f64], centre: f64) -> f64 {
    let devs: Vec<f64> = values.iter().map(|&x| (x - centre).abs()).collect();
    median(devs)
}

fn is_blank(text: &[u16]) -> bool {
    text.iter()
        .all(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == 0x3000)
}

fn without_empty_blocks(text: &[u16]) -> Vec<u16> {
    let mut out = text.to_vec();
    let mut i = 0;
    while i + 1 < out.len() {
        if out[i] == b'{' as u16 && out[i + 1] == b'}' as u16 {
            out.drain(i..i + 2);
            i = i.saturating_sub(1);
        } else {
            i += 1;
        }
    }
    out
}

pub fn tap_song_ms(position_ms: f64, latency_ms: i32, speed: f64) -> i32 {
    let ms = position_ms - f64::from(latency_ms) * speed;
    ((ms / 10.0).round() as i32 * 10).max(0)
}

pub fn calibrate_latency(
    beats_ms: &[f64],
    presses_ms: &[f64],
    practice: i32,
) -> LatencyCalibration {
    let mut result = LatencyCalibration::default();
    if beats_ms.is_empty() {
        return result;
    }
    let mut interval = f64::from(CALIBRATION_INTERVAL_MS);
    for i in 1..beats_ms.len() {
        interval = interval.min(beats_ms[i] - beats_ms[i - 1]);
    }
    let mut used = vec![false; beats_ms.len()];
    let mut delays = Vec::new();
    for &press in presses_ms {
        let mut nearest = 0usize;
        for i in 1..beats_ms.len() {
            if (press - beats_ms[i]).abs() < (press - beats_ms[nearest]).abs() {
                nearest = i;
            }
        }
        let delay = press - beats_ms[nearest];
        if (nearest as i32) < practice || used[nearest] || delay.abs() > interval / 2.0 {
            continue;
        }
        used[nearest] = true;
        delays.push(delay);
    }
    if delays.is_empty() {
        return result;
    }
    let centre = median(delays.clone());
    let limit = 3.0 * median_deviation(&delays, centre).max(5.0);
    let kept: Vec<f64> = delays
        .into_iter()
        .filter(|&d| (d - centre).abs() <= limit)
        .collect();
    let latency = median(kept.clone());
    result.latency_ms = latency.round() as i32;
    result.spread_ms = median_deviation(&kept, latency).round() as i32;
    result.counted = kept.len() as i32;
    result.enough = result.counted >= CALIBRATION_MIN_COUNTED;
    result
}

#[derive(Debug, Clone, Default)]
pub struct KaraokeTap {
    mode: KaraokeTapMode,
    syllables: Vec<TapSyllable>,
    spans: Vec<TapSpan>,
    held: Option<i32>,
    held_key: i32,
    line_start_ms: i32,
    done: bool,
}

impl KaraokeTap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn targets(karaoke: &AudioKaraoke) -> Vec<TapSyllable> {
        let mut out: Vec<TapSyllable> = Vec::new();
        let mut leading: Vec<u16> = Vec::new();
        for i in 0..karaoke.count() {
            let text = without_empty_blocks(&karaoke.syllables()[i as usize]);
            let tag = karaoke.tags()[i as usize].clone();
            let stripped = karaoke.stripped(i);
            if stripped.is_empty() && text.is_empty() {
                continue;
            }
            if is_blank(&stripped) {
                if let Some(last) = out.last_mut() {
                    last.text.extend_from_slice(&text);
                } else {
                    leading.extend_from_slice(&text);
                }
                continue;
            }
            let mut combined = Vec::with_capacity(leading.len() + text.len());
            combined.extend_from_slice(&leading);
            combined.extend_from_slice(&text);
            out.push(TapSyllable {
                text: combined,
                tag,
            });
            leading.clear();
        }
        if !leading.is_empty()
            && let Some(last) = out.last_mut()
        {
            last.text.extend_from_slice(&leading);
        }
        out
    }

    pub fn begin(&mut self, syllables: Vec<TapSyllable>, line_start_ms: i32) {
        self.syllables = syllables;
        self.line_start_ms = line_start_ms;
        self.revert();
    }

    pub fn set_mode(&mut self, mode: KaraokeTapMode) {
        if mode != self.mode {
            self.held = None;
        }
        self.mode = mode;
    }

    pub fn mode(&self) -> KaraokeTapMode {
        self.mode
    }

    pub fn revert(&mut self) {
        self.spans.clear();
        self.held = None;
        self.done = false;
    }

    pub fn last_boundary(&self) -> i32 {
        if let Some(held) = self.held {
            return held;
        }
        self.spans.last().map_or(0, |s| s.end_ms)
    }

    fn start_next(&mut self, song_ms: i32) {
        if let Some(last) = self.spans.last_mut()
            && song_ms - last.end_ms < GAP_MERGE_MS
        {
            last.end_ms = song_ms;
        }
        self.held = Some(song_ms);
    }

    fn finish_held(&mut self, song_ms: i32) {
        let Some(start) = self.held.take() else {
            return;
        };
        self.spans.push(TapSpan {
            start_ms: start,
            end_ms: song_ms.max(start + MIN_SYLLABLE_MS),
        });
        if self.tapped() == self.count() {
            self.done = true;
        }
    }

    pub fn press(&mut self, key: i32, song_ms: i32) -> TapEvent {
        if self.done || self.syllables.is_empty() {
            return TapEvent::None;
        }
        let song_ms = song_ms.max(self.last_boundary());
        if self.held.is_some() {
            if self.mode == KaraokeTapMode::Hold && key == self.held_key {
                return TapEvent::None;
            }
            self.finish_held(song_ms);
            if self.done {
                return TapEvent::LineDone;
            }
        }
        self.start_next(song_ms);
        self.held_key = key;
        TapEvent::Started
    }

    pub fn release(&mut self, key: i32, song_ms: i32) -> TapEvent {
        if self.mode != KaraokeTapMode::Hold || self.held.is_none() || key != self.held_key {
            return TapEvent::None;
        }
        let start = self.held.unwrap_or(song_ms);
        self.finish_held(song_ms.max(start));
        if self.done {
            TapEvent::LineDone
        } else {
            TapEvent::Ended
        }
    }

    pub fn undo(&mut self) -> i32 {
        if self.done {
            return self
                .spans
                .last()
                .map_or(0, |s| (s.start_ms - REWIND_MS).max(0));
        }
        let mut from = None;
        if let Some(held) = self.held.take() {
            from = Some(held);
        }
        if let Some(last) = self.spans.pop() {
            from = Some(last.start_ms);
        }
        let base = from.unwrap_or(self.line_start_ms);
        (base - REWIND_MS).max(0)
    }

    pub fn undo_line(&mut self) -> i32 {
        let mut from = self.line_start_ms;
        if let Some(first) = self.spans.first() {
            from = from.min(first.start_ms);
        } else if let Some(held) = self.held {
            from = from.min(held);
        }
        self.revert();
        (from - REWIND_MS).max(0)
    }

    pub fn stop(&mut self) {
        self.held = None;
    }

    pub fn finish(&mut self, song_ms: i32) -> TapEvent {
        let Some(start) = self.held else {
            return TapEvent::None;
        };
        self.finish_held(song_ms.max(start));
        if self.done {
            TapEvent::LineDone
        } else {
            TapEvent::Ended
        }
    }

    pub fn resume_ms(&self) -> i32 {
        if let Some(last) = self.spans.last() {
            (last.end_ms - REWIND_MS).max(0)
        } else {
            (self.line_start_ms - PREROLL_MS).max(0)
        }
    }

    pub fn count(&self) -> i32 {
        self.syllables.len() as i32
    }

    pub fn tapped(&self) -> i32 {
        self.spans.len() as i32
    }

    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    pub fn done(&self) -> bool {
        self.done
    }

    pub fn needs_split(&self) -> bool {
        self.syllables.len() < 2
    }

    pub fn syllables(&self) -> &[TapSyllable] {
        &self.syllables
    }

    pub fn states(&self) -> Vec<TapSyllableState> {
        let mut out = Vec::with_capacity(self.syllables.len());
        let tapped = self.tapped();
        for i in 0..self.count() {
            if i < tapped {
                out.push(TapSyllableState::Tapped);
            } else if i == tapped {
                out.push(if self.held.is_some() {
                    TapSyllableState::Held
                } else {
                    TapSyllableState::Next
                });
            } else {
                out.push(TapSyllableState::Waiting);
            }
        }
        out
    }

    pub fn spans(&self, now_ms: i32) -> Vec<TapSpan> {
        let mut out = self.spans.clone();
        if let Some(held) = self.held {
            out.push(TapSpan {
                start_ms: held,
                end_ms: now_ms.max(held),
            });
        }
        out
    }

    pub fn result(&self) -> TapResult {
        let mut r = TapResult::default();
        if self.spans.is_empty() {
            return r;
        }
        r.start_ms = self.spans[0].start_ms;
        r.end_ms = self.spans[self.spans.len() - 1].end_ms;
        for i in 0..self.spans.len() {
            if i > 0 && self.spans[i].start_ms > self.spans[i - 1].end_ms {
                r.syllables.push(TapTimed {
                    text: Vec::new(),
                    tag: self.syllables[i - 1].tag.clone(),
                    end_ms: self.spans[i].start_ms,
                });
            }
            r.syllables.push(TapTimed {
                text: self.syllables[i].text.clone(),
                tag: self.syllables[i].tag.clone(),
                end_ms: self.spans[i].end_ms,
            });
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio_karaoke::KaraokeLine;
    use crate::karaoke_split::KaraokeSplitRules;

    const SPACE: i32 = 32;
    const KEY_J: i32 = 74;

    fn u16s(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn syl(text: &str, tag: &str) -> TapSyllable {
        TapSyllable {
            text: u16s(text),
            tag: u16s(tag),
        }
    }

    fn timed(text: &str, tag: &str, end_ms: i32) -> TapTimed {
        TapTimed {
            text: u16s(text),
            tag: u16s(tag),
            end_ms,
        }
    }

    fn kimi() -> Vec<TapSyllable> {
        vec![syl("ki", "k"), syl("mi", "k"), syl("no", "kf")]
    }

    struct DeterministicNormal {
        state: u64,
        sigma: f64,
    }

    impl DeterministicNormal {
        fn new(seed: u64, sigma: f64) -> Self {
            Self {
                state: seed.max(1),
                sigma,
            }
        }

        fn next_u01(&mut self) -> f64 {
            let mut x = self.state;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.state = x;
            ((x >> 11) as f64 + 0.5) / ((1u64 << 53) as f64)
        }

        fn next(&mut self) -> f64 {
            let u1 = self.next_u01().clamp(1e-12, 1.0 - 1e-12);
            let u2 = self.next_u01();
            let z = (-2.0 * u1.ln()).sqrt() * (2.0 * std::f64::consts::PI * u2).cos();
            z * self.sigma
        }
    }

    // parity: KaraokeTap.HoldTapsEachSyllableAndTheLine
    #[test]
    fn hold_taps_each_syllable_and_the_line() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 1000);
        assert_eq!(tap.press(SPACE, 1200), TapEvent::Started);
        assert_eq!(
            tap.states(),
            vec![
                TapSyllableState::Held,
                TapSyllableState::Waiting,
                TapSyllableState::Waiting,
            ]
        );
        assert_eq!(tap.release(SPACE, 1500), TapEvent::Ended);
        assert_eq!(tap.states()[1], TapSyllableState::Next);
        tap.press(SPACE, 1500);
        tap.release(SPACE, 1800);
        tap.press(SPACE, 1900);
        assert_eq!(
            tap.spans(2000),
            vec![
                TapSpan {
                    start_ms: 1200,
                    end_ms: 1500
                },
                TapSpan {
                    start_ms: 1500,
                    end_ms: 1800
                },
                TapSpan {
                    start_ms: 1900,
                    end_ms: 2000
                },
            ]
        );
        assert_eq!(tap.release(SPACE, 2250), TapEvent::LineDone);
        assert!(tap.done());
        let r = tap.result();
        assert_eq!(r.start_ms, 1200);
        assert_eq!(r.end_ms, 2250);
        assert_eq!(
            r.syllables,
            vec![
                timed("ki", "k", 1500),
                timed("mi", "k", 1800),
                timed("", "k", 1900),
                timed("no", "kf", 2250),
            ]
        );
        assert_eq!(tap.press(SPACE, 2400), TapEvent::None);
    }

    // parity: KaraokeTap.ShortGapsJoinTheSyllableBefore
    #[test]
    fn short_gaps_join_the_syllable_before() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 0);
        tap.press(SPACE, 100);
        tap.release(SPACE, 300);
        tap.press(SPACE, 320);
        tap.release(SPACE, 500);
        tap.press(SPACE, 530);
        tap.release(SPACE, 700);
        assert_eq!(
            tap.result().syllables,
            vec![
                timed("ki", "k", 320),
                timed("mi", "k", 500),
                timed("", "k", 530),
                timed("no", "kf", 700),
            ]
        );
    }

    // parity: KaraokeTap.AnotherKeyRollsOnWhileOneIsHeld
    #[test]
    fn another_key_rolls_on_while_one_is_held() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 0);
        tap.press(SPACE, 100);
        assert_eq!(tap.press(SPACE, 150), TapEvent::None);
        assert_eq!(tap.release(KEY_J, 180), TapEvent::None);
        assert_eq!(tap.press(KEY_J, 200), TapEvent::Started);
        assert_eq!(tap.release(SPACE, 220), TapEvent::None);
        assert_eq!(tap.release(KEY_J, 260), TapEvent::Ended);
        assert_eq!(
            tap.spans(0),
            vec![
                TapSpan {
                    start_ms: 100,
                    end_ms: 200
                },
                TapSpan {
                    start_ms: 200,
                    end_ms: 260
                },
            ]
        );
    }

    // parity: KaraokeTap.PressLeavesNoGaps
    #[test]
    fn press_leaves_no_gaps() {
        let mut tap = KaraokeTap::new();
        tap.set_mode(KaraokeTapMode::Press);
        tap.begin(kimi(), 0);
        assert_eq!(tap.press(SPACE, 100), TapEvent::Started);
        assert_eq!(tap.release(SPACE, 150), TapEvent::None);
        assert_eq!(tap.press(SPACE, 400), TapEvent::Started);
        assert_eq!(tap.press(SPACE, 700), TapEvent::Started);
        assert!(!tap.done());
        assert_eq!(tap.press(SPACE, 950), TapEvent::LineDone);
        assert_eq!(
            tap.result(),
            TapResult {
                start_ms: 100,
                end_ms: 950,
                syllables: vec![
                    timed("ki", "k", 400),
                    timed("mi", "k", 700),
                    timed("no", "kf", 950),
                ],
            }
        );
    }

    // parity: KaraokeTap.TimeNeverRunsBackwards
    #[test]
    fn time_never_runs_backwards() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 0);
        tap.press(SPACE, 500);
        tap.release(SPACE, 400);
        tap.press(SPACE, 300);
        tap.release(SPACE, 900);
        assert_eq!(
            tap.spans(0),
            vec![
                TapSpan {
                    start_ms: 500,
                    end_ms: 510
                },
                TapSpan {
                    start_ms: 510,
                    end_ms: 900
                },
            ]
        );
    }

    // parity: KaraokeTap.UndoRewinds
    #[test]
    fn undo_rewinds() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 10_000);
        assert_eq!(tap.undo(), 8000);
        tap.press(SPACE, 10_200);
        tap.release(SPACE, 10_500);
        tap.press(SPACE, 10_600);
        tap.release(SPACE, 10_900);
        tap.press(SPACE, 11_000);
        assert_eq!(tap.undo(), 8600);
        assert_eq!(tap.tapped(), 1);
        assert!(!tap.holding());
        assert_eq!(tap.states()[1], TapSyllableState::Next);
        assert_eq!(tap.undo(), 8200);
        assert_eq!(tap.tapped(), 0);
        tap.press(SPACE, 9900);
        tap.release(SPACE, 10_100);
        assert_eq!(tap.undo_line(), 7900);
        assert_eq!(tap.tapped(), 0);
        assert_eq!(tap.undo_line(), 8000);
        tap.begin(kimi(), 500);
        assert_eq!(tap.undo(), 0);
    }

    // parity: KaraokeTap.StopResumeAndRevert
    #[test]
    fn stop_resume_and_revert() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 5000);
        assert_eq!(tap.resume_ms(), 4000);
        tap.press(SPACE, 5100);
        tap.release(SPACE, 5400);
        tap.press(SPACE, 5500);
        tap.stop();
        assert!(!tap.holding());
        assert_eq!(tap.tapped(), 1);
        assert_eq!(tap.resume_ms(), 3400);
        tap.revert();
        assert_eq!(tap.tapped(), 0);
        assert_eq!(tap.resume_ms(), 4000);
    }

    // parity: KaraokeTap.ThePlayingsEndEndsTheHeldSyllable
    #[test]
    fn the_playings_end_ends_the_held_syllable() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 5000);
        assert_eq!(tap.finish(5050), TapEvent::None);
        tap.press(SPACE, 5100);
        tap.release(SPACE, 5400);
        tap.press(SPACE, 5500);
        assert_eq!(tap.finish(5800), TapEvent::Ended);
        assert!(!tap.holding());
        assert_eq!(tap.tapped(), 2);
        assert_eq!(
            tap.spans(0).last().copied(),
            Some(TapSpan {
                start_ms: 5500,
                end_ms: 5800
            })
        );
        assert_eq!(tap.release(SPACE, 5900), TapEvent::None);

        tap.begin(kimi(), 5000);
        tap.set_mode(KaraokeTapMode::Press);
        tap.press(SPACE, 5100);
        tap.press(SPACE, 5400);
        tap.press(SPACE, 5700);
        assert_eq!(tap.finish(6000), TapEvent::LineDone);
        assert!(tap.done());
        assert_eq!(tap.result().end_ms, 6000);
    }

    // parity: KaraokeTap.ChangingTheModeDropsTheHeldSyllable
    #[test]
    fn changing_the_mode_drops_the_held_syllable() {
        let mut tap = KaraokeTap::new();
        tap.begin(kimi(), 5000);
        tap.set_mode(KaraokeTapMode::Press);
        tap.press(SPACE, 5100);
        tap.press(SPACE, 5400);
        assert!(tap.holding());
        tap.set_mode(KaraokeTapMode::Hold);
        assert!(!tap.holding());
        assert_eq!(tap.tapped(), 1);
        assert_eq!(tap.press(SPACE, 9000), TapEvent::Started);
        assert_eq!(tap.release(SPACE, 9300), TapEvent::Ended);
        assert_eq!(
            tap.spans(0).last().copied(),
            Some(TapSpan {
                start_ms: 9000,
                end_ms: 9300
            })
        );
        tap.set_mode(KaraokeTapMode::Hold);
        tap.press(SPACE, 9400);
        tap.set_mode(KaraokeTapMode::Hold);
        assert!(tap.holding());
    }

    // parity: KaraokeTap.TargetsFromTheKaraokeModel
    #[test]
    fn targets_from_the_karaoke_model() {
        let mut karaoke = AudioKaraoke::new();
        karaoke.split(
            &KaraokeLine {
                text: u16s("{\\k20}ki{\\k30}mi {\\k5}{\\k20} {\\kf20}no"),
                start_ms: 0,
                end_ms: 950,
            },
            false,
            &KaraokeSplitRules::default(),
            &crate::karaoke_split::KaraokeCharClass::default(),
        );
        assert_eq!(karaoke.count(), 5);
        let targets = KaraokeTap::targets(&karaoke);
        assert_eq!(targets.len(), 3);
        assert_eq!(targets[0], syl("ki", "k"));
        assert_eq!(targets[1].text, u16s("mi  "));
        assert_eq!(targets[2], syl("no", "kf"));

        let mut tap = KaraokeTap::new();
        tap.begin(targets, 0);
        assert!(!tap.needs_split());
        karaoke.split(
            &KaraokeLine {
                text: u16s("hibiku"),
                start_ms: 0,
                end_ms: 950,
            },
            false,
            &KaraokeSplitRules::default(),
            &crate::karaoke_split::KaraokeCharClass::default(),
        );
        tap.begin(KaraokeTap::targets(&karaoke), 0);
        assert!(tap.needs_split());
    }

    // parity: KaraokeTap.SongTimeAllowsForTheLatencyAtEachSpeed
    #[test]
    fn song_time_allows_for_the_latency_at_each_speed() {
        assert_eq!(tap_song_ms(10_000.0, 0, 1.0), 10_000);
        assert_eq!(tap_song_ms(10_004.0, 0, 1.0), 10_000);
        assert_eq!(tap_song_ms(10_005.0, 0, 1.0), 10_010);
        assert_eq!(tap_song_ms(10_000.0, 85, 1.0), 9_920);
        assert_eq!(tap_song_ms(10_000.0, 85, 0.5), 9_960);
        assert_eq!(tap_song_ms(10_000.0, 80, 0.25), 9_980);
        assert_eq!(tap_song_ms(10_000.0, -40, 0.5), 10_020);
        assert_eq!(tap_song_ms(30.0, 85, 1.0), 0);
    }

    // parity: KaraokeTap.TapsLandWithinTheCalibratedLatency
    #[test]
    fn taps_land_within_the_calibrated_latency() {
        let starts = [12_000, 12_310, 12_580, 12_900];
        let ends = [12_260, 12_540, 12_800, 13_300];
        let speed = 0.5;
        let reaction_ms = 85;
        let mut jitter = DeterministicNormal::new(277, 8.0);
        let mut beats = Vec::new();
        let mut presses = Vec::new();
        for i in 0..CALIBRATION_BEATS {
            let beat = 1000.0 + f64::from(i * CALIBRATION_INTERVAL_MS);
            beats.push(beat);
            presses.push(beat + f64::from(reaction_ms) + jitter.next());
        }
        let cal = calibrate_latency(&beats, &presses, CALIBRATION_PRACTICE);
        assert!(cal.enough);
        assert!((cal.latency_ms - reaction_ms).abs() <= 6);
        let mut tap = KaraokeTap::new();
        tap.begin(
            vec![syl("a", "k"), syl("b", "k"), syl("c", "k"), syl("d", "k")],
            12_000,
        );
        for i in 0..starts.len() {
            let press_pos = f64::from(starts[i]) + (f64::from(reaction_ms) + jitter.next()) * speed;
            let rel_pos = f64::from(ends[i]) + (f64::from(reaction_ms) + jitter.next()) * speed;
            tap.press(SPACE, tap_song_ms(press_pos, cal.latency_ms, speed));
            tap.release(SPACE, tap_song_ms(rel_pos, cal.latency_ms, speed));
        }
        assert!(tap.done());
        let spans = tap.spans(0);
        for i in 0..starts.len() {
            assert!((spans[i].start_ms - starts[i]).abs() <= 20, "index {i}");
            assert!((spans[i].end_ms - ends[i]).abs() <= 20, "index {i}");
        }
    }

    // parity: KaraokeTap.CalibrationCountsAndDropsOutliers
    #[test]
    fn calibration_counts_and_drops_outliers() {
        let beats: Vec<f64> = (0..16).map(|i| f64::from(i) * 600.0).collect();
        let mut presses = vec![20.0, 640.0, 1150.0];
        let delays = [
            90.0, 80.0, 85.0, 95.0, 88.0, 82.0, 400.0, 86.0, 84.0, 87.0, 91.0, 79.0,
        ];
        for (i, &delay) in delays.iter().enumerate() {
            presses.push(beats[i + 4] + if delay > 300.0 { -250.0 } else { delay });
        }
        presses.push(beats[15] + 90.0);
        presses.push(beats[15] + 95.0);
        let cal = calibrate_latency(&beats, &presses, CALIBRATION_PRACTICE);
        assert_eq!(cal.counted, 11);
        assert!(cal.enough);
        assert_eq!(cal.latency_ms, 86);
        assert_eq!(cal.spread_ms, 4);

        let cal = calibrate_latency(
            &beats,
            &[beats[5] + 80.0, beats[6] + 90.0],
            CALIBRATION_PRACTICE,
        );
        assert!(!cal.enough);
        assert_eq!(cal.counted, 2);
        assert_eq!(cal.latency_ms, 85);
        assert_eq!(
            calibrate_latency(&beats, &[], CALIBRATION_PRACTICE),
            LatencyCalibration::default()
        );
    }
}
