/// The ways that mkvmerge splits an output, each with an example of its places.
pub const SPLIT_MODES: [(&str, &str); 7] = [
    ("size", "4G"),
    ("duration", "00:20:00"),
    ("timestamps", "00:05:00,00:21:30"),
    ("parts", "00:01:30-00:20:00"),
    ("parts-frames", "1-28800"),
    ("frames", "14400"),
    ("chapters", "all"),
];

/// The mode and the places of `size:4G`. `None` when mkvmerge wouldn't take it.
pub fn split_parts(split: &str) -> Option<(&'static str, &str)> {
    let (mode, places) = split.split_once(':')?;
    let (mode, _) = SPLIT_MODES.into_iter().find(|(known, _)| *known == mode)?;
    let is_plain = |c: char| c.is_ascii_alphanumeric() || ":.,-+".contains(c);
    (!places.is_empty() && places.chars().all(is_plain)).then_some((mode, places))
}

/// mkvmerge joins `parts:` into one file when every part after the first starts with a plus.
pub(super) fn makes_one_file(split: &str) -> bool {
    let places = split.split_once(':').map_or("", |(_, places)| places);
    keeps_only_some(split) && places.split(',').skip(1).all(|part| part.starts_with('+'))
}

pub(super) fn keeps_only_some(split: &str) -> bool {
    let mode = split.split(':').next().unwrap_or_default();
    ["parts", "parts-frames"].contains(&mode.to_ascii_lowercase().as_str())
}

/// Whether `mkvmerge --split` refuses to split tracks with this codec (notably FLAC).
pub fn is_unsplittable_split_codec(codec: &str) -> bool {
    codec.trim().to_ascii_lowercase().contains("flac")
}

/// Parses a single-part `parts:<start>-<end>` expression into `(start_ms, end_ms)`.
pub fn parse_single_part_range_ms(split: &str) -> Option<(i64, i64)> {
    let (mode, places) = split_parts(split)?;
    if mode != "parts" || places.contains(',') {
        return None;
    }
    let (start_raw, end_raw) = places.split_once('-')?;
    if end_raw.contains('-') {
        return None;
    }
    let start_ms = parse_mkvmerge_timestamp_ms(start_raw)?;
    let end_ms = parse_mkvmerge_timestamp_ms(end_raw)?;
    (end_ms > start_ms).then_some((start_ms, end_ms))
}

fn parse_mkvmerge_timestamp_ms(raw: &str) -> Option<i64> {
    if raw.is_empty() || raw.starts_with('+') {
        return None;
    }
    let (hms, frac) = match raw.split_once('.') {
        Some((l, r)) => (l, Some(r)),
        None => (raw, None),
    };
    let parts: Vec<&str> = hms.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [s] => (0i64, 0i64, s.parse::<i64>().ok()?),
        [m, s] => (0i64, m.parse::<i64>().ok()?, s.parse::<i64>().ok()?),
        [h, m, s] => (
            h.parse::<i64>().ok()?,
            m.parse::<i64>().ok()?,
            s.parse::<i64>().ok()?,
        ),
        _ => return None,
    };
    if hours < 0 || minutes < 0 || seconds < 0 {
        return None;
    }
    let millis = match frac {
        None => 0i64,
        Some(f) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => {
            let mut padded = f.to_owned();
            while padded.len() < 3 {
                padded.push('0');
            }
            padded[..3].parse::<i64>().ok()?
        }
        Some(_) => return None,
    };
    hours
        .checked_mul(3_600_000)?
        .checked_add(minutes.checked_mul(60_000)?)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(millis)
}
