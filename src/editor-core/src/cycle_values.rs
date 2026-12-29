use hikari_settings::ids;

/// ASS override tag whose preset cycle list is configured under `editing.cycleValues.*`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CycleTagKind {
    Blur = 0,
    Bord = 1,
    Shad = 2,
    Alpha = 3,
    An = 4,
    Fsp = 5,
}

impl CycleTagKind {
    pub const fn setting_id(self) -> &'static str {
        match self {
            Self::Blur => ids::EDITING_CYCLE_VALUES_BLUR,
            Self::Bord => ids::EDITING_CYCLE_VALUES_BORD,
            Self::Shad => ids::EDITING_CYCLE_VALUES_SHAD,
            Self::Alpha => ids::EDITING_CYCLE_VALUES_ALPHA,
            Self::An => ids::EDITING_CYCLE_VALUES_AN,
            Self::Fsp => ids::EDITING_CYCLE_VALUES_FSP,
        }
    }

    pub fn default_values(self) -> Vec<Vec<u8>> {
        let items: &[&[u8]] = match self {
            Self::Blur => &[
                b"0.6", b"0.8", b"1", b"1.2", b"1.5", b"2", b"2.5", b"3", b"4", b"5", b"6", b"8",
                b"10", b"0.4", b"0.5",
            ],
            Self::Bord => &[
                b"0", b"1", b"1.5", b"2", b"2.5", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"10",
                b"11", b"12", b"15", b"20",
            ],
            Self::Shad => &[
                b"0", b"1", b"1.5", b"2", b"2.5", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"10",
                b"11", b"12",
            ],
            Self::Alpha => &[
                b"FF", b"00", b"10", b"30", b"60", b"80", b"A0", b"C0", b"E0",
            ],
            Self::An => &[b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"9"],
            Self::Fsp => &[
                b"0", b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"10", b"12", b"15", b"20",
                b"30",
            ],
        };
        items.iter().map(|s| s.to_vec()).collect()
    }
}

/// Parses a comma-separated `editing.cycleValues.*` list, falling back to `tag.default_values()` when empty.
pub fn parse_cycle_values(raw: &str, tag: CycleTagKind) -> Vec<Vec<u8>> {
    let values: Vec<Vec<u8>> = raw
        .split(',')
        .map(str::trim)
        .filter(|item| !item.is_empty())
        .map(|item| item.as_bytes().to_vec())
        .collect();
    if values.is_empty() {
        tag.default_values()
    } else {
        values
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_values_skip_blank_items_and_fall_back_when_all_are_blank() {
        assert_eq!(
            parse_cycle_values(" 0.2 , , 1.5 , 4 ", CycleTagKind::Blur),
            [b"0.2".to_vec(), b"1.5".to_vec(), b"4".to_vec()]
        );
        assert_eq!(
            parse_cycle_values("  ,  ", CycleTagKind::Alpha),
            CycleTagKind::Alpha.default_values()
        );
    }
}
