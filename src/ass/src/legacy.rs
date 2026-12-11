use crate::text::{find_byte, is_space, remove_all, trim, trim_right, wx_sub_string};
use hikari_subtitle::{GroupMarker, Line, LineVisibility};

/// C `strtol` on a 64-bit long, then truncated to `int`, as HikariSub legacy reads numbers.
pub fn atoi(text: &[u8]) -> i64 {
    let mut i = 0;
    while i < text.len() && is_space(text[i]) {
        i += 1;
    }
    let mut negative = false;
    if i < text.len() && (text[i] == b'+' || text[i] == b'-') {
        negative = text[i] == b'-';
        i += 1;
    }
    let limit = i64::MAX as u64;
    let mut magnitude: u64 = 0;
    let mut saturated = false;
    while i < text.len() && text[i].is_ascii_digit() {
        let digit = u64::from(text[i] - b'0');
        if magnitude > (limit + u64::from(negative) - digit) / 10 {
            saturated = true;
        } else {
            magnitude = magnitude * 10 + digit;
        }
        i += 1;
    }
    let as_long = if saturated {
        if negative { i64::MIN } else { i64::MAX }
    } else if negative {
        if magnitude == limit + 1 {
            i64::MIN
        } else {
            -(magnitude as i64)
        }
    } else {
        magnitude as i64
    };
    i64::from(as_long as i32)
}

/// Positional fields around the first `:`, as HikariSub legacy parses an ASS time.
pub fn ass_time_milliseconds(lexeme: &[u8]) -> i64 {
    let raw = trim_right(lexeme);
    if raw.is_empty() {
        return 0;
    }
    // MUST KILL: without a ':' the offsets wrap from npos on purpose
    let colon = find_byte(raw, b':').unwrap_or(usize::MAX);
    let at = |from: usize, to: usize| atoi(wx_sub_string(raw, from, to));
    let hours = at(0, colon.wrapping_sub(1));
    let minutes = at(colon.wrapping_add(1), colon.wrapping_add(2));
    let seconds = at(colon.wrapping_add(4), colon.wrapping_add(5));
    let centis = at(colon.wrapping_add(7), colon.wrapping_add(8));
    hours * 3_600_000 + minutes * 60_000 + seconds * 1_000 + centis * 10
}

/// True for a canonical `h:mm:ss.cc`, surrounding whitespace allowed.
pub fn is_canonical_ass_time(lexeme: &[u8]) -> bool {
    let t = trim(lexeme);
    let Some(colon) = find_byte(t, b':') else {
        return false;
    };
    if colon == 0 || t.len() != colon + 9 {
        return false;
    }
    let digits = |from: usize, count: usize| t[from..from + count].iter().all(u8::is_ascii_digit);
    digits(0, colon)
        && digits(colon + 1, 2)
        && t[colon + 3] == b':'
        && digits(colon + 4, 2)
        && t[colon + 6] == b'.'
        && digits(colon + 7, 2)
}

fn take_marker(rest: &mut &[u8], marker: &[u8]) -> bool {
    match rest.strip_prefix(marker) {
        Some(after) => {
            *rest = after;
            true
        }
        None => false,
    }
}

fn take_stacked_groups(actor: &mut Vec<u8>, line: &mut Line) -> bool {
    let mut rest: &[u8] = actor;
    let mut memberships = Vec::new();
    loop {
        if take_marker(&mut rest, b"[tree_opened]") {
            memberships.push(GroupMarker::Opened);
        } else if take_marker(&mut rest, b"[tree_closed]") {
            memberships.push(GroupMarker::Closed);
        } else {
            break;
        }
    }
    let description = take_marker(&mut rest, b"[tree_description]");
    if memberships.len() + usize::from(description) < 2 {
        return false;
    }
    let taken = actor.len() - rest.len();
    actor.drain(..taken);
    line.set_group_markers(memberships, description);
    true
}

/// The Actor field without its leading markers: the first marker kind found (every copy, as legacy does), or a
/// nested line group's stacked tree markers and then any `[bookmark]`. Trimmed.
pub fn actor_markers(field: &[u8], line: &mut Line) -> Vec<u8> {
    let mut actor = field.to_vec();
    if take_stacked_groups(&mut actor, line) {
        if actor.first() == Some(&b'[') && remove_all(&mut actor, b"[bookmark]") {
            line.bookmark = true;
        }
    } else if actor.first() == Some(&b'[') {
        if remove_all(&mut actor, b"[bookmark]") {
            line.bookmark = true;
        } else if remove_all(&mut actor, b"[hidden]") {
            line.visibility = LineVisibility::Hidden;
        } else if remove_all(&mut actor, b"[visible]") {
            line.visibility = LineVisibility::VisibleBlock;
        } else if remove_all(&mut actor, b"[tree_closed]") {
            line.group = GroupMarker::Closed;
            line.visibility = LineVisibility::Hidden;
        } else if remove_all(&mut actor, b"[tree_opened]") {
            line.group = GroupMarker::Opened;
        } else if remove_all(&mut actor, b"[tree_description]") {
            line.group = GroupMarker::Description;
        }
    }
    trim(&actor).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: LegacyAtoi.BehavesLikeWxAtoi
    #[test]
    fn atoi_reads_like_strtol_then_truncates_to_int() {
        assert_eq!(atoi(b"  42abc"), 42);
        assert_eq!(atoi(b"-7"), -7);
        assert_eq!(atoi(b"+3"), 3);
        assert_eq!(atoi(b"abc"), 0);
        assert_eq!(atoi(b""), 0);
        assert_eq!(atoi(b"x1"), 0);
        assert_eq!(atoi(b"4294967297"), 1);
        assert_eq!(atoi(b"99999999999999999999"), -1);
        assert_eq!(atoi(b"-99999999999999999999"), 0);
    }

    // parity: LegacyTime.PositionalParseMatchesSubsTime
    #[test]
    fn ass_times_are_read_positionally() {
        assert_eq!(ass_time_milliseconds(b"0:00:01.00"), 1_000);
        assert_eq!(ass_time_milliseconds(b"0:00:01.50"), 1_500);
        assert_eq!(ass_time_milliseconds(b"1:02:03.04"), 3_723_040);
        assert_eq!(ass_time_milliseconds(b"1:02:03.45"), 3_723_450);
        assert_eq!(ass_time_milliseconds(b"10:00:00.00"), 36_000_000);
        assert_eq!(ass_time_milliseconds(b" 0:00:02.50"), 2_500);
        assert_eq!(ass_time_milliseconds(b"0:00:01.5"), 1_050);
        assert_eq!(ass_time_milliseconds(b""), 0);
        assert_eq!(ass_time_milliseconds(b"   "), 0);
        assert!(is_canonical_ass_time(b" 0:00:01.50 "));
        assert!(!is_canonical_ass_time(b"0:00:01.5"));
        assert!(!is_canonical_ass_time(b"0:0:01.50"));
        assert!(!is_canonical_ass_time(b":00:01.50"));
    }

    #[test]
    fn only_the_first_marker_kind_is_removed() {
        let mut line = Line::default();
        assert_eq!(
            actor_markers(b"[hidden][bookmark] Name", &mut line),
            b"[hidden] Name"
        );
        assert!(line.bookmark);
        assert_eq!(line.visibility, LineVisibility::Visible);
    }

    #[test]
    fn stacked_tree_markers_make_a_nested_group() {
        let mut line = Line::default();
        assert_eq!(
            actor_markers(b"[tree_opened][tree_closed][bookmark]A", &mut line),
            b"A"
        );
        assert_eq!(line.group, GroupMarker::Closed);
        assert_eq!(line.outer_groups, vec![GroupMarker::Opened]);
        assert_eq!(line.visibility, LineVisibility::Hidden);
        assert!(line.bookmark);
    }
}
