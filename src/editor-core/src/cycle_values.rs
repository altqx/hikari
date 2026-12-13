use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};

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
    pub const ALL: [Self; 6] = [
        Self::Blur,
        Self::Bord,
        Self::Shad,
        Self::Alpha,
        Self::An,
        Self::Fsp,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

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

/// Live-parsed cycle value lists for all six `editing.cycleValues.*` tags.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleValuesConfig {
    lists: [Vec<Vec<u8>>; 6],
}

impl Default for CycleValuesConfig {
    fn default() -> Self {
        Self {
            lists: [
                CycleTagKind::Blur.default_values(),
                CycleTagKind::Bord.default_values(),
                CycleTagKind::Shad.default_values(),
                CycleTagKind::Alpha.default_values(),
                CycleTagKind::An.default_values(),
                CycleTagKind::Fsp.default_values(),
            ],
        }
    }
}

impl CycleValuesConfig {
    /// Reads all six `editing.cycleValues.*` keys from profile [`Settings`].
    pub fn from_settings<S: SettingsStorage>(settings: &Settings<S>) -> Self {
        Self {
            lists: CycleTagKind::ALL.map(|tag| {
                let raw = settings.text(tag.setting_id());
                parse_cycle_values(&raw, tag)
            }),
        }
    }

    /// Reads all six `editing.cycleValues.*` keys from [`Hub`] for `window`.
    pub fn from_hub(hub: &Hub, window: WindowId) -> Self {
        Self {
            lists: CycleTagKind::ALL.map(|tag| {
                let raw = hub.text(tag.setting_id(), window);
                parse_cycle_values(&raw, tag)
            }),
        }
    }

    pub fn values(&self, tag: CycleTagKind) -> &[Vec<u8>] {
        &self.lists[tag.index()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_settings::{Defaults, SettingValue};

    #[test]
    fn cycle_values_config_parses_all_six_keys_and_falls_back_when_blank() {
        let mut hub = Hub::new(Defaults::default());
        let win = WindowId(0);

        let initial = CycleValuesConfig::from_hub(&hub, win);
        for tag in CycleTagKind::ALL {
            assert_eq!(initial.values(tag), tag.default_values().as_slice());
        }

        hub.set(
            ids::EDITING_CYCLE_VALUES_BLUR,
            SettingValue::Text(" 0.2 , , 1.5 , 4 ".into()),
        )
        .expect("set blur");
        hub.set(
            ids::EDITING_CYCLE_VALUES_ALPHA,
            SettingValue::Text("  ,  ".into()),
        )
        .expect("set blank alpha");
        hub.set(
            ids::EDITING_CYCLE_VALUES_AN,
            SettingValue::Text("2, 8".into()),
        )
        .expect("set an");

        let updated = CycleValuesConfig::from_hub(&hub, win);
        assert_eq!(
            updated.values(CycleTagKind::Blur),
            &[b"0.2".to_vec(), b"1.5".to_vec(), b"4".to_vec()]
        );
        assert_eq!(
            updated.values(CycleTagKind::Alpha),
            CycleTagKind::Alpha.default_values().as_slice()
        );
        assert_eq!(
            updated.values(CycleTagKind::An),
            &[b"2".to_vec(), b"8".to_vec()]
        );
    }
}
