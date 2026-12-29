use std::path::{Path, PathBuf};
use std::time::SystemTime;

use jiff::tz::TimeZone;
use jiff::{Span, Timestamp};

use crate::legacy_dir::{self, LegacyDirFlags};

/// Local wall-clock timestamp components for formatting legacy autosave versions.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Ord, PartialOrd)]
pub struct LocalTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// One timestamped autosave file discovered in a legacy autosave folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacyAutosaveVersion {
    pub written: String,
    pub file: PathBuf,
}

/// Legacy autosave versions grouped under their stripped base filename, newest first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LegacyAutosaveFile {
    pub name: String,
    pub versions: Vec<LegacyAutosaveVersion>,
}

fn before_last(s: &str, delim: char) -> (&str, &str) {
    match s.rfind(delim) {
        Some(at) => (&s[..at], &s[at + delim.len_utf8()..]),
        None => ("", s),
    }
}

/// Converts a file modification timestamp to local wall-clock time.
pub fn system_local_time(time: SystemTime) -> LocalTime {
    let Ok(ts) = Timestamp::try_from(time) else {
        return LocalTime::default();
    };
    let zoned = ts.to_zoned_datetime(TimeZone::system());
    LocalTime {
        year: i32::from(zoned.year()),
        month: zoned.month() as u8,
        day: zoned.day() as u8,
        hour: zoned.hour() as u8,
        minute: zoned.minute() as u8,
        second: zoned.second() as u8,
    }
}

pub fn local_day_start(time: SystemTime, days_back: i64) -> Option<SystemTime> {
    day_start_in(TimeZone::system(), time, days_back)
}

fn day_start_in(zone: TimeZone, time: SystemTime, days_back: i64) -> Option<SystemTime> {
    let now = Timestamp::try_from(time).ok()?;
    let today = now.to_zoned_datetime(zone.clone()).date();
    let back = Span::new().try_days(days_back).ok()?;
    let day = today.checked_sub(back).ok()?;
    day.to_zoned_datetime(zone).ok()?.try_into().ok()
}

/// Read-only listing of legacy autosaves in `folder` using the system local timezone.
pub fn list_legacy_autosaves(folder: &Path, untitled: &str) -> Vec<LegacyAutosaveFile> {
    list_legacy_autosaves_with_clock(folder, untitled, system_local_time)
}

/// Read-only listing of legacy autosaves in `folder` using a custom time converter.
pub fn list_legacy_autosaves_with_clock(
    folder: &Path,
    untitled: &str,
    local_time: impl Fn(SystemTime) -> LocalTime,
) -> Vec<LegacyAutosaveFile> {
    let mut out: Vec<LegacyAutosaveFile> = Vec::new();
    let mut versions: Vec<Vec<(LocalTime, PathBuf)>> = Vec::new();
    let Some(files) =
        legacy_dir::entries(folder, "*", LegacyDirFlags::FILES | LegacyDirFlags::HIDDEN)
    else {
        return out;
    };

    for file in files {
        let Ok(meta) = std::fs::metadata(&file) else {
            continue;
        };
        if (meta.len() & 0xffff_ffff) == 0 {
            continue;
        }
        let Ok(modified) = meta.modified() else {
            continue;
        };
        let Some(file_name) = file.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let (rest, ext) = before_last(&file_name, '.');
        let (rest1, _file_num) = before_last(rest, '_');
        let (mut stripped, _tab_num) = before_last(rest1, '_');
        if stripped.is_empty() {
            if file_name.starts_with("DummySubs") {
                continue;
            }
            stripped = untitled;
        }
        let name = format!("{stripped}.{ext}");
        let when = local_time(modified);
        let index = match out.iter().position(|entry| entry.name == name) {
            Some(index) => index,
            None => {
                out.push(LegacyAutosaveFile {
                    name,
                    versions: Vec::new(),
                });
                versions.push(Vec::new());
                out.len() - 1
            }
        };
        let list = &mut versions[index];
        let at = list.iter().position(|(existing, _)| *existing <= when);
        if let Some(pos) = at {
            if list[pos].0 == when {
                continue;
            }
            list.insert(pos, (when, file));
        } else {
            list.push((when, file));
        }
    }

    for (entry, list) in out.iter_mut().zip(versions) {
        for (when, file) in list {
            let written = format!(
                "{:02}/{:02}/{:02}   {:02}:{:02}:{:02}",
                when.month, when.day, when.year, when.hour, when.minute, when.second
            );
            entry.versions.push(LegacyAutosaveVersion { written, file });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_day_starts_at_midnight_across_a_clock_change() {
        let at = |text: &str| SystemTime::try_from(text.parse::<Timestamp>().unwrap()).unwrap();
        for (now, days_back, start) in [
            ("2026-11-02T09:00:00Z", 0, "2026-11-01T23:00:00Z"),
            ("2026-11-02T09:00:00Z", 31, "2026-10-01T22:00:00Z"),
            ("2026-04-02T09:00:00Z", 6, "2026-03-26T23:00:00Z"),
        ] {
            let berlin = TimeZone::posix("CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
            let found = day_start_in(berlin, at(now), days_back);
            assert_eq!(found, Some(at(start)), "{days_back} days before {now}");
        }
    }
}
