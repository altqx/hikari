use std::collections::BTreeMap;

use crate::ids::{
    FIRST_SCRIPT_HOTKEY_ID, HotkeyKey, HotkeyWindow, audio_default_hotkeys, hotkey_id_of,
    hotkey_symbol, is_retired_hotkey, main_default_hotkeys,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hotkey {
    pub name: String,
    pub accel: String,
}

pub type HotkeyMap = BTreeMap<HotkeyKey, Hotkey>;

/// Overlays the default bindings for either the main or audio hotkey table onto `map`.
pub fn load_default_hotkeys(map: &mut HotkeyMap, audio: bool) {
    let rows = if audio {
        audio_default_hotkeys()
    } else {
        main_default_hotkeys()
    };
    for def in rows {
        map.insert(
            HotkeyKey {
                id: def.id,
                window: def.window,
            },
            Hotkey {
                name: def.name.to_owned(),
                accel: def.accel.to_owned(),
            },
        );
    }
}

/// Returns a [`HotkeyMap`] containing both main and audio default bindings.
pub fn default_hotkeys() -> HotkeyMap {
    let mut map = HotkeyMap::new();
    load_default_hotkeys(&mut map, false);
    load_default_hotkeys(&mut map, true);
    map
}

/// Returns the default accelerator for `key`, or `""` when unbound by default.
pub fn default_hotkey(key: HotkeyKey) -> &'static str {
    let rows = if key.window == HotkeyWindow::Audio {
        audio_default_hotkeys()
    } else {
        main_default_hotkeys()
    };
    for def in rows {
        if def.id == key.id && def.window == key.window {
            return def.accel;
        }
    }
    ""
}

/// Removes all retired hotkey bindings from `map` and returns the removed entries.
pub fn drop_retired_hotkeys(map: &mut HotkeyMap) -> Vec<(HotkeyKey, Hotkey)> {
    let keys: Vec<HotkeyKey> = map
        .keys()
        .copied()
        .filter(|key| is_retired_hotkey(key.id))
        .collect();
    let mut dropped = Vec::with_capacity(keys.len());
    for key in keys {
        if let Some(hotkey) = map.remove(&key) {
            dropped.push((key, hotkey));
        }
    }
    dropped
}

/// Serializes `map` into legacy `Hotkeys.txt` / `AudioHotkeys.txt` lines (`<SYMBOL or id> <letter>=<accel>`).
pub fn hotkey_lines(map: &HotkeyMap, audio: bool) -> Vec<String> {
    let mut out = Vec::new();
    for (key, hotkey) in map {
        if (!audio && key.window == HotkeyWindow::Audio)
            || (audio && key.window != HotkeyWindow::Audio)
            || key.id < 100
            || key.id >= FIRST_SCRIPT_HOTKEY_ID
            || hotkey.accel.is_empty()
        {
            continue;
        }
        let symbol = match hotkey_symbol(key.id) {
            Some(sym) => sym.to_owned(),
            None => key.id.to_string(),
        };
        out.push(format!(
            "{} {}={}",
            symbol,
            key.window.letter(),
            hotkey.accel
        ));
    }
    out
}

/// Parses a numeric hotkey label using Windows `_wtoi` (clamp to `i32`) or Linux `atoi` (64-bit wrap to `i32`).
pub fn hotkey_label_number(label: &str, windows: bool) -> i32 {
    let bytes = label.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
        i += 1;
    }
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    if windows {
        let limit = i64::from(i32::MAX) + 1;
        let mut mag = 0i64;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            mag = (mag * 10 + i64::from(bytes[i] - b'0')).min(limit);
            i += 1;
        }
        if negative {
            if mag >= limit {
                i32::MIN
            } else {
                -(mag as i32)
            }
        } else if mag >= limit {
            i32::MAX
        } else {
            mag as i32
        }
    } else {
        // glibc 64-bit strtol -> int truncation: clamp at i64::MAX / i64::MIN, then cast to i32.
        let mut val: u64 = 0;
        let max_pos = i64::MAX as u64;
        let max_neg = (i64::MAX as u64) + 1;
        let bound = if negative { max_neg } else { max_pos };
        let mut overflow = false;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            let d = u64::from(bytes[i] - b'0');
            if !overflow {
                match val.checked_mul(10).and_then(|v| v.checked_add(d)) {
                    Some(next) if next <= bound => val = next,
                    _ => {
                        val = bound;
                        overflow = true;
                    }
                }
            }
            i += 1;
        }
        let signed = if negative {
            if val == max_neg {
                i64::MIN
            } else {
                -(val as i64)
            }
        } else {
            val as i64
        };
        signed as i32
    }
}

/// Key for raw legacy hotkey lines where an unrecognized window letter maps to `None` (`-1` in `qt-final`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RawHotkeyKey {
    pub id: i32,
    pub window: Option<HotkeyWindow>,
}

/// Parses `<SYMBOL or id> <letter>=<accel>` lines, keeping entries whose window letter is unrecognized as `window: None`.
pub fn read_hotkey_lines_raw<S: AsRef<str>>(
    lines: &[S],
    windows: bool,
) -> BTreeMap<RawHotkeyKey, Hotkey> {
    let mut out = BTreeMap::new();
    for raw in lines {
        let token = raw.as_ref().trim();
        if token.is_empty() || token.starts_with("Script") {
            continue;
        }
        let (label, rest) = match token.find(' ') {
            Some(space) => (token[..space].trim(), token[space + 1..].trim()),
            None => (token, ""),
        };
        let window = rest.chars().next().and_then(HotkeyWindow::from_letter);
        let accel = rest.get(2..).unwrap_or("");
        if accel.is_empty() {
            continue;
        }
        let digits = label
            .strip_prefix('-')
            .or_else(|| label.strip_prefix('+'))
            .unwrap_or(label);
        let is_number = digits.bytes().all(|b| b.is_ascii_digit());
        let id = if is_number {
            hotkey_label_number(label, windows)
        } else {
            hotkey_id_of(label).unwrap_or(0)
        };
        out.insert(
            RawHotkeyKey { id, window },
            Hotkey {
                name: String::new(),
                accel: accel.to_owned(),
            },
        );
    }
    out
}

/// Parses `<SYMBOL or id> <G|S|E|V|A|N>=<accel>` lines into `map` using platform numeric-label semantics.
pub fn read_hotkey_lines<S: AsRef<str>>(map: &mut HotkeyMap, lines: &[S]) {
    read_hotkey_lines_for_platform(map, lines, cfg!(windows));
}

/// Parses `<SYMBOL or id> <G|S|E|V|A|N>=<accel>` lines into `map`, selecting Windows or Linux numeric parsing.
/// Unknown window letters are skipped because `HotkeyWindow` is typed; use [`read_hotkey_lines_raw`] to inspect them.
pub fn read_hotkey_lines_for_platform<S: AsRef<str>>(
    map: &mut HotkeyMap,
    lines: &[S],
    windows: bool,
) {
    for (raw_key, hotkey) in read_hotkey_lines_raw(lines, windows) {
        if let Some(window) = raw_key.window {
            map.insert(
                HotkeyKey {
                    id: raw_key.id,
                    window,
                },
                hotkey,
            );
        }
    }
}
