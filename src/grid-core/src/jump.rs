const MAX_MS: i64 = 1000 * 60 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JumpTargetKind {
    Time,
    Frame,
    TimeStep,
    FrameStep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JumpTarget {
    pub kind: JumpTargetKind,
    pub value: i64,
}

fn parse_digits(text: &str) -> Option<i64> {
    if text.is_empty() || text.len() > 12 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<i64>().ok()
}

fn parse_time_ms(text: &str) -> Option<i64> {
    let mut parts: Vec<&str> = text.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let last = parts.last_mut()?;
    let mut fraction = 0i64;
    if let Some((whole, decimals)) = last.split_once('.') {
        if decimals.is_empty() || decimals.len() > 3 {
            return None;
        }
        fraction = parse_digits(decimals)?;
        for _ in decimals.len()..3 {
            fraction *= 10;
        }
        *last = whole;
    }
    let mut seconds = 0i64;
    for (i, part) in parts.iter().enumerate() {
        let value = parse_digits(part)?;
        if i > 0 && (part.len() > 2 || value >= 60) {
            return None;
        }
        seconds = seconds * 60 + value;
    }
    let ms = seconds.checked_mul(1000)?.checked_add(fraction)?;
    (ms <= MAX_MS).then_some(ms)
}

/// Parses a jump target: a time (`0:03:40.50`, `3:40`, `220.5`), a frame (`5200`),
/// a relative time step (`+5s`, `-1.5s`, `+1:00`), or a relative frame step (`+12f`).
pub fn parse_jump_target(text: &str) -> Option<JumpTarget> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    let first = text.as_bytes()[0];
    if first != b'+' && first != b'-' {
        if !text.contains(':') && !text.contains('.') {
            return parse_digits(text).map(|value| JumpTarget {
                kind: JumpTargetKind::Frame,
                value,
            });
        }
        return parse_time_ms(text).map(|value| JumpTarget {
            kind: JumpTargetKind::Time,
            value,
        });
    }
    let direction = if first == b'-' { -1 } else { 1 };
    let mut step = text[1..].trim();
    if step.is_empty() {
        return None;
    }
    let unit = step.as_bytes().last()?.to_ascii_lowercase();
    if unit == b'f' {
        let frames = parse_digits(step[..step.len() - 1].trim())?;
        return Some(JumpTarget {
            kind: JumpTargetKind::FrameStep,
            value: direction * frames,
        });
    }
    if unit == b's' {
        step = step[..step.len() - 1].trim();
    } else if !step.contains(':') {
        return None;
    }
    let ms = parse_time_ms(step)?;
    Some(JumpTarget {
        kind: JumpTargetKind::TimeStep,
        value: direction * ms,
    })
}

pub fn jump_frame(
    target: JumpTarget,
    frame_count: i64,
    shown_frame: i64,
    frame_at: impl Fn(i64) -> i64,
    time_of: impl Fn(i64) -> i64,
) -> i64 {
    let last = (frame_count - 1).max(0);
    let frame = match target.kind {
        JumpTargetKind::Frame => target.value,
        JumpTargetKind::FrameStep => shown_frame + target.value,
        JumpTargetKind::Time => frame_at(target.value),
        JumpTargetKind::TimeStep => frame_at((time_of(shown_frame) + target.value).max(0)),
    };
    frame.clamp(0, last)
}
