use hikari_document::SubtitleDocument;
use hikari_subtitle::{Line, LineVisibility, SubtitleFormat, TimeField};

/// Timing granularity used when matching lines across subtitle formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TimePrecision {
    Millisecond = 1,
    Centisecond = 10,
    Decisecond = 100,
    Second = 1000,
}

impl TimePrecision {
    pub const fn milliseconds(self) -> i64 {
        self as i64
    }

    pub const fn for_format(format: SubtitleFormat) -> Self {
        match format {
            SubtitleFormat::Srt | SubtitleFormat::MicroDvd => Self::Millisecond,
            SubtitleFormat::Ass | SubtitleFormat::PlainText => Self::Centisecond,
            SubtitleFormat::Mpl2 => Self::Decisecond,
            SubtitleFormat::TmPlayer => Self::Second,
        }
    }

    pub const fn coarser(self, other: Self) -> Self {
        if self.milliseconds() >= other.milliseconds() {
            self
        } else {
            other
        }
    }
}

/// A run of consecutive reference rows; `length == 0` marks the nearest line of a no-match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Occurrence {
    pub row: usize,
    pub length: usize,
}

pub fn legacy_milliseconds(time: &TimeField) -> i64 {
    time.value.microseconds() / 1000
}

pub fn seek_occurrences_for_line(reference: &SubtitleDocument, editing: &Line) -> Vec<Occurrence> {
    seek_occurrences(
        reference,
        legacy_milliseconds(&editing.start),
        legacy_milliseconds(&editing.end),
    )
}

/// Matches `editing` against `reference` at the coarser timing precision of their two formats.
pub fn seek_occurrences_for_documents(
    reference: &SubtitleDocument,
    editing_format: SubtitleFormat,
    editing: &Line,
) -> Vec<Occurrence> {
    seek_occurrences_for_precisions(
        reference,
        TimePrecision::for_format(reference.parts().format),
        TimePrecision::for_format(editing_format),
        editing,
    )
}

/// Matches `editing` against `reference` at the coarser of `reference_precision` and `editing_precision`.
pub fn seek_occurrences_for_precisions(
    reference: &SubtitleDocument,
    reference_precision: TimePrecision,
    editing_precision: TimePrecision,
    editing: &Line,
) -> Vec<Occurrence> {
    seek_occurrences_with_precision(
        reference,
        legacy_milliseconds(&editing.start),
        legacy_milliseconds(&editing.end),
        reference_precision.coarser(editing_precision),
    )
}

pub fn seek_occurrences(
    reference: &SubtitleDocument,
    start_time: i64,
    end_time: i64,
) -> Vec<Occurrence> {
    seek_occurrences_with_precision(
        reference,
        start_time,
        end_time,
        TimePrecision::for_format(reference.parts().format),
    )
}

pub fn seek_occurrences_with_precision(
    reference: &SubtitleDocument,
    start_time: i64,
    end_time: i64,
    precision: TimePrecision,
) -> Vec<Occurrence> {
    let step = precision.milliseconds();
    let mut preview_data: Vec<Occurrence> = Vec::new();
    let mut any_lines = false;
    let mut last_line = -2_i64;
    let mut start_min = i64::from(i32::MAX);
    let mut start_max = -1_i64;
    let mut end_min = i64::from(i32::MAX);
    let mut end_max = -1_i64;
    let mut key_start_min = 0_usize;
    let mut key_start_max = 0_usize;
    let mut key_end_min = 0_usize;
    let mut key_end_max = 0_usize;

    for (j, dial) in reference.lines().enumerate() {
        any_lines = true;
        if dial.visibility == LineVisibility::Hidden {
            continue;
        }
        let start = legacy_milliseconds(&dial.start);
        let end = legacy_milliseconds(&dial.end);
        if end_time.saturating_sub(start) >= step && end.saturating_sub(start_time) >= step {
            if last_line + 1 == j as i64 {
                last_line = j as i64;
                if let Some(last) = preview_data.last_mut() {
                    last.length = (j - last.row) + 1;
                }
            } else {
                last_line = j as i64;
                preview_data.push(Occurrence { row: j, length: 1 });
            }
        } else {
            if start > start_max && start <= start_time {
                start_max = start;
                key_start_max = j;
            } else if start < start_min && start > start_time {
                start_min = start;
                key_start_min = j;
            }
            if end > end_max && end <= end_time {
                end_max = end;
                key_end_max = j;
            } else if end < end_min && end > end_time {
                end_min = end;
                key_end_min = j;
            }
        }
    }

    if any_lines && last_line == -2 {
        let (best_start, mut best_j) =
            if (start_time - start_max).abs() > (start_time - start_min).abs() || start_max < 0 {
                (start_min, key_start_min)
            } else {
                (start_max, key_start_max)
            };
        let (best_end, best_je) =
            if (end_time - end_max).abs() > (end_time - end_min).abs() || end_max < 0 {
                (end_min, key_end_min)
            } else {
                (end_max, key_end_max)
            };
        if (start_time - best_start).abs() > (end_time - best_end).abs() {
            best_j = best_je;
        }
        preview_data.push(Occurrence {
            row: best_j,
            length: 0,
        });
    }
    preview_data
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinkedMatch {
    set: bool,
    candidates: Vec<Occurrence>,
    index: usize,
    nearest: Option<usize>,
}

impl LinkedMatch {
    pub fn set(&mut self, occurrences: &[Occurrence]) {
        self.set = true;
        self.candidates.clear();
        self.index = 0;
        self.nearest = None;
        for &occurrence in occurrences {
            if occurrence.length == 0 {
                self.nearest = Some(occurrence.row);
            } else {
                self.candidates.push(occurrence);
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }

    pub fn active(&self) -> bool {
        self.set
    }

    pub fn no_match(&self) -> bool {
        self.set && self.candidates.is_empty()
    }

    pub fn count(&self) -> usize {
        self.candidates.len()
    }

    pub fn index(&self) -> usize {
        self.index
    }

    pub fn candidates(&self) -> &[Occurrence] {
        &self.candidates
    }

    pub fn current(&self) -> Option<Occurrence> {
        self.candidates.get(self.index).copied()
    }

    pub fn nearest(&self) -> Option<usize> {
        self.nearest
    }

    pub fn step(&mut self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let next = self.index as isize + delta;
        if next < 0 || next >= self.candidates.len() as isize {
            return false;
        }
        self.index = next as usize;
        true
    }

    pub fn choose(&mut self, row: usize) -> bool {
        if let Some(pos) = self.candidates.iter().position(|c| c.row == row) {
            self.index = pos;
            true
        } else {
            false
        }
    }
}
