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
