#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Scrollbar {
    pub position: i32,
    pub page: i32,
    pub range: i32,
}

#[derive(Debug, Clone)]
pub struct AudioView {
    has_source: bool,
    rate: i32,
    count: i64,
    w: i32,
    h: i32,
    timeline: i32,
    samples: i32,
    samples_percent: i32,
    scale: f32,
    position: i64,
    position_sample: i64,
    bar: Scrollbar,
}

impl Default for AudioView {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioView {
    pub const ZOOM_WIDTH: i32 = 500;

    pub fn new() -> Self {
        Self {
            has_source: false,
            rate: 0,
            count: 0,
            w: 0,
            h: 0,
            timeline: 0,
            samples: 0,
            samples_percent: 100,
            scale: 1.0,
            position: 0,
            position_sample: 0,
            bar: Scrollbar::default(),
        }
    }

    pub fn set_source(&mut self, sample_rate: i32, sample_count: i64) {
        self.rate = sample_rate;
        self.count = sample_count;
        self.has_source = true;
    }

    pub fn clear_source(&mut self) {
        self.rate = 0;
        self.count = 0;
        self.has_source = false;
    }

    pub fn has_source(&self) -> bool {
        self.has_source
    }

    pub fn resize(
        &mut self,
        client_width: i32,
        client_height: i32,
        timeline_height: i32,
        scrollbar_thickness: i32,
    ) {
        self.w = client_width;
        self.timeline = timeline_height;
        self.h = client_height - timeline_height;
        self.update_samples();
        if self.samples != 0 && self.has_source {
            let pos = self.position_sample / i64::from(self.samples);
            self.update_position(pos, false, scrollbar_thickness);
        }
        self.update_samples();
        if self.has_source {
            self.update_scrollbar(scrollbar_thickness);
        }
    }

    pub fn set_samples_percent(
        &mut self,
        percent: i32,
        update: bool,
        pivot: f32,
        scrollbar_thickness: i32,
    ) {
        let percent = percent.clamp(1, 100);
        if self.samples_percent == percent {
            return;
        }
        self.samples_percent = percent;
        if update {
            let old_samples = self.samples;
            self.update_samples();
            self.position_sample +=
                ((old_samples - self.samples) as f32 * Self::ZOOM_WIDTH as f32 * pivot) as i64;
            if self.position_sample < 0 {
                self.position_sample = 0;
            }
            self.update_samples();
            self.update_scrollbar(scrollbar_thickness);
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    pub fn update_samples(&mut self) {
        if !self.has_source {
            return;
        }
        if self.w != 0 {
            let total_samples = self.count;
            let max = (self.rate * 120) / Self::ZOOM_WIDTH;
            self.samples =
                (f64::from(max) * (f64::from(self.samples_percent) / 100.0).powi(3)) as i32;
            if self.samples <= 0 {
                self.samples = 1;
            }
            let length = i64::from(Self::ZOOM_WIDTH) * i64::from(self.samples);
            if self.position_sample + length > total_samples {
                self.position_sample = (total_samples - length).max(0);
                if self.samples != 0 {
                    self.position = self.position_sample / i64::from(self.samples);
                }
            }
        }
    }

    pub fn update_position(&mut self, mut pos: i64, is_sample: bool, scrollbar_thickness: i32) {
        if !self.has_source || self.samples <= 0 {
            return;
        }
        let samples = i64::from(self.samples);
        if is_sample {
            pos /= samples;
        }
        let len = self.count / samples;
        if pos < 0 {
            pos = 0;
        }
        if pos >= len {
            pos = len - 1;
        }
        self.position = pos;
        self.position_sample = pos * samples;
        self.update_scrollbar(scrollbar_thickness);
    }

    pub fn set_position(&mut self, pos: i32) {
        self.position = i64::from(pos);
        self.position_sample = i64::from(pos) * i64::from(self.samples);
    }

    pub fn update_scrollbar(&mut self, scrollbar_thickness: i32) -> Scrollbar {
        if !self.has_source || self.samples <= 0 {
            return Scrollbar::default();
        }
        let mut page = self.w / 12;
        let len = (self.count / i64::from(self.samples) / 12) as i32 + scrollbar_thickness;
        if page > len {
            page = len;
            self.position_sample = 0;
        }
        self.position = self.position_sample / i64::from(self.samples);
        self.bar = Scrollbar {
            position: (self.position / 12) as i32,
            page,
            range: len,
        };
        self.bar
    }

    pub fn scrollbar(&self) -> Scrollbar {
        self.bar
    }

    pub fn make_visible(
        &mut self,
        start_show: i32,
        end_show: i32,
        force: bool,
        move_to_end: bool,
        scrollbar_thickness: i32,
    ) {
        if !self.has_source || self.samples <= 0 {
            return;
        }
        let start_pos = self.sample_at_ms(i64::from(start_show));
        let end_pos = self.sample_at_ms(i64::from(end_show));
        let start_x = self.x_at_ms(i64::from(start_show)) as i32;
        let end_x = self.x_at_ms(i64::from(end_show)) as i32;
        let w = self.w;
        let samples = i64::from(self.samples);
        if force || (start_x < 50 && end_x < w) || (end_x > w - 50 && start_x > 0) {
            if start_x < 50 || end_x >= w - 50 {
                if move_to_end && (end_x >= w - 50 || end_x < 50) {
                    self.update_position(
                        end_pos - i64::from(w - 50) * samples,
                        true,
                        scrollbar_thickness,
                    );
                } else if !move_to_end {
                    self.update_position(start_pos - 50 * samples, true, scrollbar_thickness);
                }
            } else {
                self.update_position(
                    (start_pos + end_pos - i64::from(w) * samples) / 2,
                    true,
                    scrollbar_thickness,
                );
            }
        }
        self.update_samples();
    }

    pub fn centre_on(&mut self, ms: i32, scrollbar_thickness: i32) {
        if !self.has_source || self.samples <= 0 {
            return;
        }
        let target =
            self.sample_at_ms(i64::from(ms)) - i64::from(self.w) * i64::from(self.samples) / 2;
        self.update_position(target, true, scrollbar_thickness);
        self.update_samples();
    }

    pub fn make_visible_karaoke(
        &mut self,
        start_show: i32,
        end_show: i32,
        scrollbar_thickness: i32,
    ) {
        if !self.has_source || self.samples <= 0 {
            return;
        }
        let start_pos = self.sample_at_ms(i64::from(start_show));
        let end_pos = self.sample_at_ms(i64::from(end_show));
        let start_x = self.x_at_ms(i64::from(start_show)) as i32;
        let end_x = self.x_at_ms(i64::from(end_show)) as i32;
        if start_x < 50 || end_x > self.w - 100 {
            self.update_position(
                (start_pos + end_pos - i64::from(self.w) * i64::from(self.samples)) / 2,
                true,
                scrollbar_thickness,
            );
        }
        self.update_samples();
    }

    pub fn x_at_ms(&self, ms: i64) -> f32 {
        if self.samples == 0 {
            return 0.0;
        }
        ((((ms * i64::from(self.rate)) as f64 / 1000.0) - self.position_sample as f64)
            / f64::from(self.samples)) as f32
    }

    pub fn ms_at_x(&self, x: i64) -> i32 {
        if self.rate == 0 {
            return 0;
        }
        ((self.position_sample + (x * i64::from(self.samples))) * 1000 / i64::from(self.rate))
            as i32
    }

    pub fn sample_at_ms(&self, ms: i64) -> i64 {
        ms * i64::from(self.rate) / 1000
    }

    pub fn x_at_sample(&self, n: i64) -> f32 {
        if self.samples != 0 {
            ((n as f64 / f64::from(self.samples)) - self.position as f64) as f32
        } else {
            0.0
        }
    }

    pub fn sample_at_x(&self, x: i32) -> i64 {
        (i64::from(x) + self.position) * i64::from(self.samples)
    }

    pub fn width(&self) -> i32 {
        self.w
    }

    pub fn height(&self) -> i32 {
        self.h
    }

    pub fn timeline_height(&self) -> i32 {
        self.timeline
    }

    pub fn samples(&self) -> i32 {
        self.samples
    }

    pub fn samples_percent(&self) -> i32 {
        self.samples_percent
    }

    pub fn scale(&self) -> f32 {
        self.scale
    }

    pub fn position(&self) -> i64 {
        self.position
    }

    pub fn position_sample(&self) -> i64 {
        self.position_sample
    }

    pub fn sample_rate(&self) -> i32 {
        self.rate
    }

    pub fn sample_count(&self) -> i64 {
        self.count
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioLineSpan {
    pub start_ms: i32,
    pub end_ms: i32,
    pub visible: bool,
}

impl AudioLineSpan {
    pub const fn new(start_ms: i32, end_ms: i32, visible: bool) -> Self {
        Self {
            start_ms,
            end_ms,
            visible,
        }
    }
}

pub fn legacy_key_from_position(lines: &[AudioLineSpan], position: i32, delta: i32) -> i32 {
    let count = lines.len() as i32;
    if position > count {
        return 0;
    }
    let mut visible_lines = 0;
    if delta > 0 {
        for i in (position + 1).max(0)..count {
            if lines[i as usize].visible {
                visible_lines += 1;
            }
            if delta == visible_lines {
                return i;
            }
        }
        return legacy_key_from_position(lines, count, -1);
    }
    if delta < 0 && position > 0 {
        for i in (0..position.min(count)).rev() {
            if lines[i as usize].visible {
                visible_lines -= 1;
            }
            if delta == visible_lines {
                return i;
            }
        }
        for (i, line) in lines.iter().enumerate() {
            if line.visible {
                return i as i32;
            }
        }
        return -1;
    }
    position
}

pub fn legacy_inactive_lines(mode: i32, lines: &[AudioLineSpan], active: i32) -> Vec<(i32, i32)> {
    let mut out = Vec::new();
    let count = lines.len() as i32;
    if mode == 0 || active < 0 || active >= count {
        return out;
    }
    let (from, to) = if mode == 1 {
        (
            legacy_key_from_position(lines, active, -1),
            legacy_key_from_position(lines, active, 1),
        )
    } else {
        (0, count - 1)
    };
    for j in from..=to {
        if j == active || j < 0 || j >= count {
            continue;
        }
        let line = lines[j as usize];
        if !line.visible {
            continue;
        }
        out.push((line.start_ms, line.end_ms));
    }
    out
}

pub fn line_selection_with_duration(
    lines: &[AudioLineSpan],
    active: i32,
    previous_active: i32,
    default_duration_ms: i32,
) -> (i32, i32) {
    let line = lines[active as usize];
    if line.start_ms != 0 || line.end_ms != 0 {
        return (line.start_ms, line.end_ms);
    }
    let is_next_line = previous_active + 1 == active;
    let previous = legacy_key_from_position(lines, active, -1);
    let start = if is_next_line && active != previous && previous >= 0 {
        lines[previous as usize].end_ms
    } else {
        line.start_ms
    };
    (start, start.saturating_add(default_duration_ms.max(0)))
}

pub fn legacy_line_selection(
    lines: &[AudioLineSpan],
    active: i32,
    previous_active: i32,
) -> (i32, i32) {
    line_selection_with_duration(lines, active, previous_active, 5000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pcm::audio_scale_from_slider;

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    #[test]
    fn samples_per_column_at_known_zooms() {
        let at = |rate: i32, percent: i32| {
            let mut view = AudioView::new();
            view.set_samples_percent(percent, false, 0.5, 0);
            view.set_source(rate, 1_000_000_000);
            view.resize(800, 150, 22, 16);
            view.samples()
        };
        assert_eq!(at(48_000, 100), 11_520);
        assert_eq!(at(48_000, 50), 1440);
        assert_eq!(at(44_100, 50), 1323);
        assert_eq!(at(48_000, 10), 11);
        assert_eq!(at(48_000, 1), 1);
        assert_eq!(audio_scale_from_slider(50), 1.0);
    }

    #[test]
    fn time_and_column_conversions() {
        let view = minute_view();
        assert_eq!(view.width(), 1000);
        assert_eq!(view.height(), 128);
        assert_eq!(view.samples(), 1440);
        assert_eq!(view.x_at_ms(1000), 1000.0 * 48.0 / 1440.0);
        assert_eq!(view.ms_at_x(100), 3000);
        assert_eq!(view.sample_at_ms(1001), 48_048);
        assert_eq!(view.sample_at_x(10), 14_400);
    }

    #[test]
    fn follows_the_active_line() {
        let mut view = minute_view();
        view.make_visible(30_000, 32_000, false, false, 16);
        assert_eq!(view.position(), 950);
        assert_eq!(view.position_sample(), 950 * 1440);
        assert_eq!(view.x_at_ms(30_000), 50.0);
        view.make_visible(31_000, 32_000, false, false, 16);
        assert_eq!(view.position(), 950);
        view.make_visible(31_000, 32_000, true, false, 16);
        assert_eq!(
            view.position(),
            (1_488_000 + 1_536_000 - 1000 * 1440) / 2 / 1440
        );
        view.make_visible(50_000, 52_000, false, true, 16);
        assert_eq!(view.position(), (2_496_000 - 950 * 1440) / 1440);
        let bar = view.update_scrollbar(16);
        assert_eq!(bar.page, 83);
        assert_eq!(bar.range, 2000 / 12 + 16);
        assert_eq!(bar.position, (view.position() / 12) as i32);
    }

    #[test]
    fn follows_a_line_past_the_32_bit_sample_count() {
        const HOUR_MS: i32 = 3_600_000;
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 3600 * 20);
        view.resize(1000, 150, 22, 16);
        for hours in [7, 13] {
            let start = hours * HOUR_MS;
            let is_shown = |view: &AudioView| {
                let (from, to) = (
                    view.x_at_ms(i64::from(start)),
                    view.x_at_ms(i64::from(start) + 2000),
                );
                from >= 0.0 && to <= view.width() as f32
            };
            view.set_position(0);
            view.make_visible_karaoke(start, start + 2000, 16);
            assert!(is_shown(&view), "karaoke at {hours} h");
            view.make_visible(start, start + 2000, true, false, 16);
            assert!(is_shown(&view), "forced at {hours} h");
            view.set_position(0);
            view.make_visible(start, start + 2000, true, true, 16);
            assert!(is_shown(&view), "line end at {hours} h");
        }
    }

    #[test]
    fn keeps_following_the_height_after_a_square_canvas() {
        let mut view = minute_view();
        view.resize(400, 422, 22, 16);
        view.resize(400, 300, 22, 16);
        assert_eq!(view.height(), 278);
    }

    #[test]
    fn short_audio_stays_at_the_start() {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 240_000);
        view.resize(1000, 150, 22, 16);
        view.make_visible(4000, 4500, false, false, 16);
        assert_eq!(view.position_sample(), 0);
        let bar = view.update_scrollbar(16);
        assert_eq!(bar.page, 240_000 / 1440 / 12 + 16);
        assert_eq!(bar.range, bar.page);
    }

    #[test]
    fn centres_on_a_time() {
        let mut view = minute_view();
        view.centre_on(30_000, 16);
        assert!((view.x_at_ms(30_000) - view.width() as f32 / 2.0).abs() <= 1.0);
        view.centre_on(100, 16);
        assert_eq!(view.position(), 0);
    }

    #[test]
    fn inactive_lines_and_selections() {
        let lines = [
            AudioLineSpan {
                start_ms: 0,
                end_ms: 1000,
                visible: true,
            },
            AudioLineSpan {
                start_ms: 1500,
                end_ms: 1800,
                visible: false,
            },
            AudioLineSpan {
                start_ms: 2000,
                end_ms: 3000,
                visible: true,
            },
            AudioLineSpan {
                start_ms: 0,
                end_ms: 0,
                visible: true,
            },
            AudioLineSpan {
                start_ms: 5000,
                end_ms: 6000,
                visible: true,
            },
        ];
        assert_eq!(legacy_key_from_position(&lines, 2, -1), 0);
        assert_eq!(legacy_key_from_position(&lines, 2, 1), 3);
        assert_eq!(legacy_key_from_position(&lines, 4, 1), 4);
        assert_eq!(legacy_key_from_position(&lines, 0, -1), 0);
        assert_eq!(legacy_inactive_lines(1, &lines, 2), vec![(0, 1000), (0, 0)]);
        assert_eq!(
            legacy_inactive_lines(2, &lines, 2),
            vec![(0, 1000), (0, 0), (5000, 6000)]
        );
        assert!(legacy_inactive_lines(0, &lines, 2).is_empty());
        assert_eq!(legacy_line_selection(&lines, 2, 0), (2000, 3000));
        assert_eq!(legacy_line_selection(&lines, 3, 2), (3000, 8000));
        assert_eq!(legacy_line_selection(&lines, 3, 0), (0, 5000));
    }
}
