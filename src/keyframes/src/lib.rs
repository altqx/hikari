#![forbid(unsafe_code)]

use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Aegisub,
    Xvid,
    Divx,
    X264,
}

/// Reads and parses a keyframe file from disk in fixed-size chunks without loading the whole file.
pub fn parse_file(path: &Path) -> io::Result<Vec<i32>> {
    parse_reader(File::open(path)?)
}

/// Streams and parses keyframes from `reader` in fixed-size chunks.
pub fn parse_reader<R: Read>(mut reader: R) -> io::Result<Vec<i32>> {
    const CHUNK: usize = 256 * 1024;
    let mut buf = vec![0u8; CHUNK];
    let mut filled = 0usize;
    let mut eof = false;

    let mut format: Option<Format> = None;
    let mut keyframes = Vec::new();
    let mut frame = 0i32;

    loop {
        if !eof {
            if filled == buf.len() {
                buf.resize(buf.len() * 2, 0);
            }
            let n = reader.read(&mut buf[filled..])?;
            if n == 0 {
                eof = true;
            } else {
                filled += n;
            }
        }

        let complete_end = if eof {
            filled
        } else if let Some(last_nl) = memchr::memrchr(b'\n', &buf[..filled]) {
            last_nl + 1
        } else {
            continue;
        };

        let mut slice = &buf[..complete_end];
        if format.is_none() {
            let mut pos = 0usize;
            while pos < slice.len() {
                let end = memchr::memchr(b'\n', &slice[pos..]).map_or(slice.len(), |i| pos + i);
                let raw = &slice[pos..end];
                pos = end.saturating_add(1);
                let line = raw.strip_suffix(b"\r").unwrap_or(raw);
                if !line.is_empty() {
                    let Some(detected) = format_of(line) else {
                        return Ok(Vec::new());
                    };
                    format = Some(detected);
                    break;
                }
            }
            slice = slice.get(pos..).unwrap_or(&[]);
        }

        if let Some(fmt) = format {
            match fmt {
                Format::Aegisub => {
                    for line in lines(slice) {
                        let line = line.strip_suffix(b"\r").unwrap_or(line);
                        if !line.is_empty() {
                            keyframes.push(atoi(line));
                        }
                    }
                }
                Format::X264 => parse_x264_chunk(slice, &mut keyframes, &mut frame),
                Format::Divx => parse_divx_chunk(slice, &mut keyframes, &mut frame),
                Format::Xvid => parse_xvid_chunk(slice, &mut keyframes, &mut frame),
            }
        }

        let leftover = filled - complete_end;
        if leftover > 0 {
            buf.copy_within(complete_end..filled, 0);
        }
        filled = leftover;
        if eof {
            break;
        }
    }
    Ok(keyframes)
}

/// Aegisub's "# keyframe format v1" file listing `frames`, one per line.
pub fn format(frames: &[i64]) -> String {
    let mut out = String::from("# keyframe format v1\nfps 0\n");
    for frame in frames {
        out.push_str(&frame.to_string());
        out.push('\n');
    }
    out
}

/// The keyframes a keyframe file lists; empty for an unknown format.
///
/// Reads Aegisub's "# keyframe format v1" (each later line read as C's `atoi`, so its "fps" line
/// counts as frame 0; a number past `i32` saturates), XviD/ffmpeg/avconv 2-pass stats, x264 stats
/// and DivX "##map version". Lines end at `\n`, one `\r` before it is dropped, and empty lines are
/// skipped.
pub fn parse(text: &[u8]) -> Vec<i32> {
    let mut pos = 0usize;
    let header = loop {
        if pos >= text.len() {
            return Vec::new();
        }
        let end = memchr::memchr(b'\n', &text[pos..]).map_or(text.len(), |i| pos + i);
        let raw = &text[pos..end];
        pos = end.saturating_add(1);
        let line = raw.strip_suffix(b"\r").unwrap_or(raw);
        if !line.is_empty() {
            break line;
        }
    };
    let Some(format) = format_of(header) else {
        return Vec::new();
    };
    let rest = text.get(pos..).unwrap_or(&[]);
    match format {
        Format::Aegisub => lines(rest)
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
            .filter(|line| !line.is_empty())
            .map(atoi)
            .collect(),
        Format::X264 => parse_x264(rest),
        Format::Divx => parse_divx(rest),
        Format::Xvid => parse_xvid(rest),
    }
}

fn parse_x264_chunk(rest: &[u8], keyframes: &mut Vec<i32>, frame: &mut i32) {
    let mut pos = 0usize;
    while pos < rest.len() {
        let Some(rel) = memchr::memchr(b'y', &rest[pos..]) else {
            break;
        };
        let y_at = pos + rel;
        if y_at >= 1 && rest.get(y_at - 1..y_at + 4) == Some(b"type:") {
            let after = y_at + 4;
            let line_end = memchr::memchr(b'\n', &rest[after..]).map_or(rest.len(), |n| after + n);
            let tail = &rest[after..line_end];
            let tail = tail.strip_suffix(b"\r").unwrap_or(tail);
            if let Some(&kind) = tail.first() {
                match kind | 0x20 {
                    b'i' => {
                        keyframes.push(*frame);
                        *frame += 1;
                    }
                    b'p' | b'b' => *frame += 1,
                    _ => {}
                }
            }
            pos = line_end.saturating_add(1);
        } else {
            pos = y_at + 1;
        }
    }
}

fn parse_x264(rest: &[u8]) -> Vec<i32> {
    let mut keyframes = Vec::with_capacity((rest.len() / 8192).max(16));
    let mut frame = 0i32;
    parse_x264_chunk(rest, &mut keyframes, &mut frame);
    keyframes
}

fn parse_divx_chunk(rest: &[u8], keyframes: &mut Vec<i32>, frame: &mut i32) {
    let finder = memchr::memmem::Finder::new(b"IPB");
    for line in lines(rest) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if !line.is_empty() && finder.find(line).is_some() {
            keyframes.push(*frame);
            *frame += 1;
        }
    }
}

fn parse_divx(rest: &[u8]) -> Vec<i32> {
    let mut keyframes = Vec::new();
    let mut frame = 0i32;
    parse_divx_chunk(rest, &mut keyframes, &mut frame);
    keyframes
}

fn parse_xvid_chunk(rest: &[u8], keyframes: &mut Vec<i32>, frame: &mut i32) {
    for line in lines(rest) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match line.first().copied() {
            Some(b'i') => {
                keyframes.push(*frame);
                *frame += 1;
            }
            Some(b'p' | b'b') => *frame += 1,
            _ => {}
        }
    }
}

fn parse_xvid(rest: &[u8]) -> Vec<i32> {
    let mut keyframes = Vec::new();
    let mut frame = 0i32;
    parse_xvid_chunk(rest, &mut keyframes, &mut frame);
    keyframes
}

fn lines(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = Some(text);
    std::iter::from_fn(move || {
        let text = rest?;
        let Some(end) = memchr::memchr(b'\n', text) else {
            rest = None;
            return Some(text);
        };
        rest = text.get(end + 1..);
        text.get(..end)
    })
}

fn format_of(header: &[u8]) -> Option<Format> {
    const XVID: [&[u8]; 3] = [
        b"# XviD 2pass stat file",
        b"# ffmpeg 2-pass log file, using xvid codec",
        b"# avconv 2-pass log file, using xvid codec",
    ];
    if header == b"# keyframe format v1" {
        Some(Format::Aegisub)
    } else if XVID.iter().any(|start| header.starts_with(start)) {
        Some(Format::Xvid)
    } else if header.starts_with(b"##map version") {
        Some(Format::Divx)
    } else if header.starts_with(b"#options:") {
        Some(Format::X264)
    } else {
        None
    }
}

fn atoi(line: &[u8]) -> i32 {
    let start = line
        .iter()
        .position(|byte| !b" \t\n\x0b\x0c\r".contains(byte))
        .unwrap_or(line.len());
    let (negative, digits) = match &line[start..] {
        [b'-', rest @ ..] => (true, rest),
        [b'+', rest @ ..] => (false, rest),
        rest => (false, rest),
    };
    let limit = i64::from(i32::MAX) + 1;
    let magnitude = digits
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .fold(0_i64, |value, digit| {
            (value * 10 + i64::from(digit - b'0')).min(limit)
        });
    let value = if negative { -magnitude } else { magnitude };
    i32::try_from(value.clamp(i64::from(i32::MIN), i64::from(i32::MAX))).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_keyframes_read_back_like_aegisub() {
        let text = format(&[0, 24, 300]);
        assert_eq!(text, "# keyframe format v1\nfps 0\n0\n24\n300\n");
        assert_eq!(parse(text.as_bytes()), vec![0, 0, 24, 300]);
    }

    fn bytes_of(hex: &str) -> Vec<u8> {
        if hex == "-" {
            return Vec::new();
        }
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    }

    fn frames_of(list: &str) -> Vec<i32> {
        if list == "-" {
            return Vec::new();
        }
        list.split(',').map(|n| n.parse().unwrap()).collect()
    }

    #[test]
    fn every_golden_reads_as_the_cpp_parser_read_it() {
        let goldens: Vec<_> = include_str!("../goldens.txt")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect();
        assert_eq!(goldens.len(), 26);
        for line in goldens {
            let (input, frames) = line.split_once(' ').unwrap();
            let bytes = bytes_of(input);
            let expected = frames_of(frames);
            assert_eq!(parse(&bytes), expected, "{input}");
            struct TinyReader<'a> {
                rest: &'a [u8],
            }
            impl Read for TinyReader<'_> {
                fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                    let n = self.rest.len().min(buf.len()).min(7);
                    buf[..n].copy_from_slice(&self.rest[..n]);
                    self.rest = &self.rest[n..];
                    Ok(n)
                }
            }
            assert_eq!(
                parse_reader(TinyReader { rest: &bytes }).unwrap(),
                expected,
                "streaming {input}"
            );
        }
    }

    #[test]
    fn aegisub_numbers_read_as_atoi_and_saturate_past_i32() {
        let text = b"# keyframe format v1\nfps 23.976\n 42abc\n-17\n99999999999\n-99999999999\n";
        assert_eq!(parse(text), [0, 42, -17, i32::MAX, i32::MIN]);
    }

    #[test]
    fn a_line_ends_at_its_newline_wherever_it_falls() {
        for pad in 0..24 {
            for end in [&b"\n"[..], b"\r\n"] {
                for final_newline in [false, true] {
                    let mut stats = b"#options: x".to_vec();
                    let mut numbers = b"# keyframe format v1".to_vec();
                    stats.extend_from_slice(end);
                    numbers.extend_from_slice(end);
                    let mut expected_stats = Vec::new();
                    let mut expected_numbers = Vec::new();
                    for frame in 0..20 {
                        let width = (pad + frame) % 24;
                        let kind = if frame % 7 == 0 { 'I' } else { 'p' };
                        stats.extend(std::iter::repeat_n(b'a', width));
                        stats.extend_from_slice(format!(" type:{kind}").as_bytes());
                        numbers.extend(std::iter::repeat_n(b' ', width));
                        numbers.extend_from_slice(format!("{frame}").as_bytes());
                        if frame < 19 || final_newline {
                            stats.extend_from_slice(end);
                            numbers.extend_from_slice(end);
                        }
                        if frame % 5 == 4 && frame < 19 {
                            stats.extend_from_slice(end);
                            numbers.extend_from_slice(end);
                        }
                        let frame = i32::try_from(frame).unwrap();
                        if kind == 'I' {
                            expected_stats.push(frame);
                        }
                        expected_numbers.push(frame);
                    }
                    assert_eq!(
                        parse(&stats),
                        expected_stats,
                        "stats, pad {pad}, end {end:?}"
                    );
                    assert_eq!(
                        parse(&numbers),
                        expected_numbers,
                        "numbers, pad {pad}, end {end:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn stats_count_i_p_and_b_frames_and_list_the_i_frames() {
        assert_eq!(parse(b"# XviD 2pass stat file\ni\np\nb\ni\n"), [0, 3]);
        assert_eq!(parse(b"#options: x\ntype:I\ntype:B\ntype:i\n"), [0, 2]);
        assert_eq!(parse(b"##map version 2\nIPB\nP frame\nIPB\n"), [0, 1]);
        assert!(parse(b"unknown\ni\n").is_empty());
    }
}
