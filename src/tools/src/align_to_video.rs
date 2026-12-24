// Copyright (c) 2019, Charlie Jiang
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice,
//     this list of conditions and the following disclaimer.
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//   * Neither the name of the Aegisub Group nor the names of its contributors
//     may be used to endorse or promote products derived from this software
//     without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.

use crate::retime::US_PER_MS;
use crate::timebase::LegacyTimebase;
use hikari_cmath_sys::ExactMaths;
use hikari_document::{Command, CommandRefusal, DocumentSession};
use hikari_subtitle::{DocumentTime, SharedLine};
use std::collections::BTreeSet;

pub const DEFAULT_ALIGN_TOLERANCE: i32 = 20;
pub const MAX_ALIGN_TOLERANCE: i32 = 255;
const SHAPE_SLACK: i32 = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyColour {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct BgraFrame<'a> {
    pub width: i32,
    pub height: i32,
    pub stride: usize,
    pub bgra: &'a [u8],
    pub ycbcr: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPoint {
    pub x: i32,
    pub y: i32,
    pub colour: KeyColour,
    pub tolerance: i32,
}

impl KeyPoint {
    pub const fn new(x: i32, y: i32, colour: KeyColour) -> Self {
        Self {
            x,
            y,
            colour,
            tolerance: DEFAULT_ALIGN_TOLERANCE,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyShape {
    pub left: i32,
    pub right: i32,
    pub up: i32,
    pub down: i32,
}

#[derive(Debug, Clone, Copy)]
struct Lab {
    l: f64,
    a: f64,
    b: f64,
}

fn lab_curve(t: f64) -> f64 {
    if t > 0.008856 {
        t.exact_cbrt()
    } else {
        7.787 * t + 16.0 / 116.0
    }
}

fn lab(c: KeyColour) -> Lab {
    let r = f64::from(c.r);
    let g = f64::from(c.g);
    let b = f64::from(c.b);
    let x = (0.412453 * r + 0.357580 * g + 0.180423 * b) / 255.0 / 0.950456;
    let y = (0.212671 * r + 0.715160 * g + 0.072169 * b) / 255.0;
    let z = (0.019334 * r + 0.119193 * g + 0.950227 * b) / 255.0 / 1.088854;
    let fx = lab_curve(x);
    let fy = lab_curve(y);
    let fz = lab_curve(z);
    Lab {
        l: if y > 0.008856 {
            116.0 * fy - 16.0
        } else {
            903.3 * y
        },
        a: 500.0 * (fx - fy),
        b: 200.0 * (fy - fz),
    }
}

struct Matcher {
    key: Lab,
    tolerance: f64,
}

impl Matcher {
    fn new(key: KeyColour, tolerance: i32) -> Self {
        Self {
            key: lab(key),
            tolerance: f64::from(tolerance),
        }
    }

    fn matches(&self, c: KeyColour) -> bool {
        let p = lab(c);
        let dl = p.l - self.key.l;
        let da = p.a - self.key.a;
        let db = p.b - self.key.b;
        (dl * dl + da * da + db * db).sqrt() <= self.tolerance
    }
}

fn readable(frame: &BgraFrame<'_>) -> bool {
    if frame.ycbcr || frame.width < 0 || frame.height < 0 {
        return false;
    }
    let min_stride = (frame.width as usize).saturating_mul(4);
    frame.stride >= min_stride
        && frame.bgra.len() >= frame.stride.saturating_mul(frame.height as usize)
}

fn at(frame: &BgraFrame<'_>, x: i32, y: i32) -> KeyColour {
    let off = (y as usize) * frame.stride + (x as usize) * 4;
    KeyColour {
        r: frame.bgra[off + 2],
        g: frame.bgra[off + 1],
        b: frame.bgra[off],
    }
}

pub fn pixel_colour(frame: &BgraFrame<'_>, x: i32, y: i32) -> Option<KeyColour> {
    if !readable(frame) || x < 0 || y < 0 || x >= frame.width || y >= frame.height {
        return None;
    }
    Some(at(frame, x, y))
}

pub fn colours_match(a: KeyColour, b: KeyColour, tolerance: i32) -> bool {
    Matcher::new(a, tolerance).matches(b)
}

pub fn key_shape(frame: &BgraFrame<'_>, point: KeyPoint) -> Option<KeyShape> {
    let own = pixel_colour(frame, point.x, point.y)?;
    let matcher = Matcher::new(point.colour, point.tolerance);
    if !matcher.matches(own) {
        return None;
    }
    let mut shape = KeyShape {
        left: -1,
        right: frame.width,
        up: -1,
        down: frame.height,
    };
    for x in (point.x + 1)..frame.width {
        if !matcher.matches(at(frame, x, point.y)) {
            shape.right = x;
            break;
        }
    }
    for x in (0..point.x).rev() {
        if !matcher.matches(at(frame, x, point.y)) {
            shape.left = x;
            break;
        }
    }
    for y in (point.y + 1)..frame.height {
        if !matcher.matches(at(frame, point.x, y)) {
            shape.down = y;
            break;
        }
    }
    for y in (0..point.y).rev() {
        if !matcher.matches(at(frame, point.x, y)) {
            shape.up = y;
            break;
        }
    }
    Some(shape)
}

pub fn key_point_holds(frame: &BgraFrame<'_>, point: KeyPoint, reference: KeyShape) -> bool {
    let Some(shape) = key_shape(frame, point) else {
        return false;
    };
    let near = |a: i32, b: i32| (a - b).abs() <= SHAPE_SLACK;
    near(shape.left, reference.left)
        && near(shape.right, reference.right)
        && near(shape.up, reference.up)
        && near(shape.down, reference.down)
}

#[derive(Debug, Clone)]
pub struct AlignSearch {
    frame_count: i32,
    first: i32,
    last: i32,
    backwards: bool,
    checked: i32,
}

impl AlignSearch {
    pub fn new(picked: i32, frame_count: i32) -> Self {
        Self {
            frame_count,
            first: picked,
            last: picked,
            backwards: true,
            checked: 0,
        }
    }

    pub fn next(&self) -> Option<i32> {
        if self.backwards && self.first > 0 {
            return Some(self.first - 1);
        }
        if self.last >= 0 && self.last + 1 < self.frame_count {
            return Some(self.last + 1);
        }
        None
    }

    pub fn report(&mut self, holds: bool) {
        self.checked += 1;
        if self.backwards && self.first > 0 {
            if holds {
                self.first -= 1;
            } else {
                self.backwards = false;
            }
            return;
        }
        if holds {
            self.last += 1;
        } else {
            self.frame_count = self.last + 1;
        }
    }

    pub fn first(&self) -> i32 {
        self.first
    }

    pub fn last(&self) -> i32 {
        self.last
    }

    pub fn checked(&self) -> i32 {
        self.checked
    }
}

pub fn align_active_line(
    session: &mut DocumentSession,
    timebase: &LegacyTimebase,
    first: i32,
    last: i32,
) -> Result<(), CommandRefusal> {
    if session.draft_line().is_some() {
        session.commit_draft();
    }
    let active = session.selection().active.ok_or(CommandRefusal::Invalid)?;
    if timebase.is_empty() || first < 0 || last < first {
        return Err(CommandRefusal::Invalid);
    }
    let start =
        DocumentTime::from_microseconds(i64::from(timebase.start_time_for(first)) * US_PER_MS);
    let end = DocumentTime::from_microseconds(i64::from(timebase.end_time_for(last)) * US_PER_MS);
    let selection = session.selection().clone();
    let version = session.next_change_version();
    let mut changed = false;
    let command = Command::new(
        b"Aligning to video".to_vec(),
        session.revision(),
        BTreeSet::from([active]),
        false,
        |doc| {
            let Some(existing) = doc.line(active) else {
                return false;
            };
            changed = existing.start.value != start || existing.end.value != end;
            if changed {
                let mut updated = (**existing).clone();
                updated.start.value = start;
                updated.end.value = end;
                updated.edited = true;
                updated.change_version = version;
                doc.replace_line(SharedLine::new(updated));
            }
            changed
        },
    );
    match session.run_on_unlocked(command) {
        Ok(()) => {
            session.set_selection(selection);
            Ok(())
        }
        Err(CommandRefusal::Invalid) if !changed => Ok(()),
        Err(e) => Err(e),
    }
}
