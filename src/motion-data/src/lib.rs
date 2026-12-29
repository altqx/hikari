#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

mod motion_data;
mod motion_fit;
mod motion_tags;
mod number;
mod settings;

pub use hikari_tools::AegisubFrameTimes as FrameTimes;
pub use motion_data::{
    DeriveFailure, DeriveProblem, ExtendFailure, ExtendProblem, ExtendedTrack, LineVisible,
    MotionCheck, MotionFollow, MotionOptions, MotionProblem, MotionTarget, SeriesFits,
    apply_motion, check_extend, check_motion, derive_motion, extend_track, extend_tracked_lines,
    extrapolate_move, extrapolate_moves, follow_track, is_animated, motion_target, revert_motion,
    shift_at, worst_confidence,
};
pub use motion_fit::{
    ExtendAt, Extension, FitConfidence, PolynomialFit, extend_values, fit_polynomial,
};
pub use settings::{ExtendTrackingOptions, MotionSettings};

use std::fmt::Write;

use hikari_visual_tools::printf;
use number::number;

const HEADER: &[u8] = b"Adobe After Effects 6.0 Keyframe Data";

/// After Effects 6.0 keyframe data, one row a frame. Rotation is in After Effects' degrees, the
/// opposite sense of `\frz`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub x: Vec<f64>,
    pub y: Vec<f64>,
    pub scale_x: Vec<f64>,
    pub scale_y: Vec<f64>,
    pub rotation: Vec<f64>,
    pub fps: f64,
    pub width: i32,
    pub height: i32,
}

impl Track {
    pub fn frames(&self) -> i32 {
        self.x.len() as i32
    }
}

#[derive(Clone, Copy)]
enum Section {
    None,
    Position,
    Scale,
    Rotation,
}

/// `None` unless the text starts with the After Effects header, has a positive source size below
/// 2^31 and position, scale and rotation all hold the same, non-zero number of frames.
pub fn parse(text: &[u8]) -> Option<Track> {
    let lines: Vec<&[u8]> = text
        .split(|&c| c == b'\r' || c == b'\n')
        .filter(|line| !line.is_empty())
        .collect();
    if !lines.first().is_some_and(|line| contains(line, HEADER)) {
        return None;
    }
    let width = setting(&lines, b"Source Width");
    let height = setting(&lines, b"Source Height");
    let mut out = Track {
        width: dimension(width?)?,
        height: dimension(height?)?,
        fps: setting(&lines, b"Units Per Second").unwrap_or(0.0),
        ..Track::default()
    };
    let mut section = Section::None;
    for line in &lines {
        if !is_blank(line[0]) {
            section = match *line {
                b"Position" => Section::Position,
                b"Scale" => Section::Scale,
                b"Rotation" => Section::Rotation,
                _ => Section::None,
            };
            continue;
        }
        let parts = fields(line);
        if parts.len() < 2 || number(parts[0]).is_none() {
            continue;
        }
        let a = number(parts[1])?;
        let b = parts.get(2).and_then(|part| number(part));
        match section {
            Section::Position => {
                out.y.push(b?);
                out.x.push(a);
            }
            Section::Scale => {
                out.scale_x.push(a);
                out.scale_y.push(b.unwrap_or(a));
            }
            Section::Rotation => out.rotation.push(a),
            Section::None => {}
        }
    }
    let frames = out.x.len();
    (frames != 0 && out.scale_x.len() == frames && out.rotation.len() == frames).then_some(out)
}

/// The text After Effects writes for `track`: position rows pair `x` with `y`, scale rows pair
/// `scale_x` with `scale_y`, so the shorter of each pair sets its row count.
pub fn write(track: &Track) -> Vec<u8> {
    let mut out = String::from("Adobe After Effects 6.0 Keyframe Data\n\n");
    let _ = writeln!(out, "\tUnits Per Second\t{}", printf::general(track.fps));
    let _ = writeln!(out, "\tSource Width\t{}", track.width);
    let _ = writeln!(out, "\tSource Height\t{}", track.height);
    out += "\tSource Pixel Aspect Ratio\t1\n\tComp Pixel Aspect Ratio\t1\n\n";
    out += "Position\n\tFrame\tX pixels\tY pixels\tZ pixels\n";
    for (frame, (x, y)) in track.x.iter().zip(&track.y).enumerate() {
        let _ = writeln!(
            out,
            "\t{frame}\t{}\t{}\t0",
            printf::fixed(*x),
            printf::fixed(*y)
        );
    }
    out += "\nScale\n\tFrame\tX percent\tY percent\tZ percent\n";
    for (frame, (x, y)) in track.scale_x.iter().zip(&track.scale_y).enumerate() {
        let _ = writeln!(
            out,
            "\t{frame}\t{}\t{}\t0",
            printf::fixed(*x),
            printf::fixed(*y)
        );
    }
    out += "\nRotation\n\tFrame\tDegrees\n";
    for (frame, degrees) in track.rotation.iter().enumerate() {
        let _ = writeln!(out, "\t{frame}\t{}", printf::fixed(*degrees));
    }
    out += "\nEnd of Keyframe Data\n";
    out.into_bytes()
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

fn is_blank(c: u8) -> bool {
    c == b' ' || c == b'\t'
}

fn fields(line: &[u8]) -> Vec<&[u8]> {
    line.split(|&c| is_blank(c))
        .filter(|field| !field.is_empty())
        .collect()
}

/// The value of the first line whose fields, but the last, join to `label` (ASCII case aside),
/// even when that value is no number.
fn setting(lines: &[&[u8]], label: &[u8]) -> Option<f64> {
    lines.iter().find_map(|line| {
        let parts = fields(line);
        let (value, words) = parts.split_last().filter(|(_, words)| !words.is_empty())?;
        words
            .join(&b' ')
            .eq_ignore_ascii_case(label)
            .then(|| number(value))
    })?
}

fn dimension(value: f64) -> Option<i32> {
    (value > 0.0 && value < 2_147_483_648.0).then_some(value as i32)
}

#[cfg(test)]
mod tests;
