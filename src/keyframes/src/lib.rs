#![forbid(unsafe_code)]

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Aegisub,
    Xvid,
    Divx,
    X264,
}

/// The keyframes a keyframe file lists; empty for an unknown format.
///
/// Reads Aegisub's "# keyframe format v1" (each later line read as C's `atoi`, so its "fps" line
/// counts as frame 0; a number past `i32` saturates), XviD/ffmpeg/avconv 2-pass stats, x264 stats
/// and DivX "##map version". Lines end at `\n`, one `\r` before it is dropped, and empty lines are
/// skipped.
pub fn parse(text: &[u8]) -> Vec<i32> {
    let mut lines = lines(text)
        .map(|line| line.strip_suffix(b"\r").unwrap_or(line))
        .filter(|line| !line.is_empty());
    let Some(format) = lines.next().and_then(format_of) else {
        return Vec::new();
    };
    if format == Format::Aegisub {
        return lines.map(atoi).collect();
    }
    let mut keyframes = Vec::new();
    let mut frame = 0;
    for line in lines {
        match frame_type(format, line) {
            Some(b'i') => {
                keyframes.push(frame);
                frame += 1;
            }
            Some(b'p' | b'b') => frame += 1,
            _ => {}
        }
    }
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

fn frame_type(format: Format, line: &[u8]) -> Option<u8> {
    match format {
        Format::Aegisub => None,
        Format::Xvid => line.first().copied(),
        Format::Divx => find(line, b"IPB").map(|_| b'i'),
        Format::X264 => find(line, b"type:")
            .and_then(|at| line.get(at + 5))
            .map(u8::to_ascii_lowercase),
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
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

    // parity: KeyframesOracle.BothParsersReadTheGoldensAsRecorded
    #[test]
    fn every_golden_reads_as_the_cpp_parser_read_it() {
        let goldens: Vec<_> = include_str!("../goldens.txt")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .collect();
        assert_eq!(goldens.len(), 26);
        for line in goldens {
            let (input, frames) = line.split_once(' ').unwrap();
            assert_eq!(parse(&bytes_of(input)), frames_of(frames), "{input}");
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
