use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hikari_os_hooks::{UserLocaleFormats, user_locale_formats};
use hikari_workspace::{LocalTime, local_day_start, system_local_time};
use icu_calendar::{Date, Gregorian};
use icu_datetime::fieldsets::{T, YMD};
use icu_datetime::input::Time;
use icu_datetime::{FixedCalendarDateTimeFormatter, NoCalendarFormatter};
use icu_locale_core::Locale;

/// The locale Qt's `QLocale::system()` reads time formats from: `LC_ALL`, `LC_TIME`, then `LANG`.
fn system_locale() -> Locale {
    let from_env = ["LC_ALL", "LC_TIME", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.is_empty()))
        .filter(|raw| raw != "C" && raw != "POSIX");
    from_env
        .and_then(|raw| {
            let tag = raw.split(['.', '@']).next()?.replace('_', "-");
            Locale::try_from_str(&tag).ok()
        })
        .or_else(|| sys_locale::get_locale().and_then(|tag| Locale::try_from_str(&tag).ok()))
        .unwrap_or(icu_locale_core::locale!("en-US"))
}

struct Formatters {
    user: Option<UserLocaleFormats>,
    time: Option<NoCalendarFormatter<T>>,
    date: Option<FixedCalendarDateTimeFormatter<Gregorian, YMD>>,
}

thread_local! {
    static FORMATTERS: Formatters = {
        let locale = system_locale();
        Formatters {
            user: user_locale_formats(),
            time: NoCalendarFormatter::try_new(locale.clone().into(), T::hm()).ok(),
            date: FixedCalendarDateTimeFormatter::try_new(locale.into(), YMD::short()).ok(),
        }
    };
}

fn time_of(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
}

pub(crate) fn local(ms: i64) -> LocalTime {
    system_local_time(time_of(ms))
}

pub(crate) fn day_start_ms(days_back: i64, now: i64) -> i64 {
    local_day_start(time_of(now), days_back)
        .and_then(|start| start.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| since.as_millis() as i64)
}

/// `QLocale::system().toString(time, QLocale::ShortFormat)`.
pub(crate) fn short_time(t: &LocalTime) -> String {
    FORMATTERS.with(|f| {
        if let Some(user) = &f.user {
            return format_picture(&user.short_time, t, user);
        }
        match (&f.time, Time::try_new(t.hour, t.minute, 0, 0)) {
            (Some(formatter), Ok(time)) => formatter.format(&time).to_string(),
            _ => format!("{:02}:{:02}", t.hour, t.minute),
        }
    })
}

/// `QLocale::system().toString(date, QLocale::ShortFormat)`, Gregorian as in Qt.
pub(crate) fn short_date(t: &LocalTime) -> String {
    FORMATTERS.with(|f| {
        if let Some(user) = &f.user {
            return format_picture(&user.short_date, t, user);
        }
        match (&f.date, Date::try_new_gregorian(t.year, t.month, t.day)) {
            (Some(formatter), Ok(date)) => formatter.format(&date).to_string(),
            _ => format!("{:04}-{:02}-{:02}", t.year, t.month, t.day),
        }
    })
}

/// Monday = 0, the order of Windows' `LOCALE_SDAYNAME1..7`.
fn weekday(t: &LocalTime) -> usize {
    let y = i64::from(t.year) - i64::from(t.month <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(t.month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(t.day) - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    (days + 3).rem_euclid(7) as usize
}

/// Formats `t` with a Windows date/time picture (`GetDateFormatEx` / `GetTimeFormatEx` syntax).
fn format_picture(picture: &str, t: &LocalTime, names: &UserLocaleFormats) -> String {
    let name = |list: &[String], index: usize| list.get(index).cloned().unwrap_or_default();
    let hour12 = match t.hour % 12 {
        0 => 12,
        h => h,
    };
    let designator = if t.hour < 12 { &names.am } else { &names.pm };
    let chars: Vec<char> = picture.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        out.push('\'');
                        i += 2;
                        continue;
                    }
                    break;
                }
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let run = chars[i..].iter().take_while(|&&x| x == c).count();
        let piece = match (c, run) {
            ('d', 1) => t.day.to_string(),
            ('d', 2) => format!("{:02}", t.day),
            ('d', 3) => name(&names.day_abbreviations, weekday(t)),
            ('d', _) => name(&names.day_names, weekday(t)),
            ('M', 1) => t.month.to_string(),
            ('M', 2) => format!("{:02}", t.month),
            ('M', 3) => name(&names.month_abbreviations, usize::from(t.month) - 1),
            ('M', _) => name(&names.month_names, usize::from(t.month) - 1),
            ('y', 1) => (t.year.rem_euclid(100)).to_string(),
            ('y', 2) => format!("{:02}", t.year.rem_euclid(100)),
            ('y', _) => t.year.to_string(),
            ('g', _) => String::new(),
            ('h', 1) => hour12.to_string(),
            ('h', _) => format!("{hour12:02}"),
            ('H', 1) => t.hour.to_string(),
            ('H', _) => format!("{:02}", t.hour),
            ('m', 1) => t.minute.to_string(),
            ('m', _) => format!("{:02}", t.minute),
            ('s', 1) => t.second.to_string(),
            ('s', _) => format!("{:02}", t.second),
            ('t', 1) => designator
                .chars()
                .next()
                .map(String::from)
                .unwrap_or_default(),
            ('t', _) => designator.clone(),
            _ => chars[i..i + run].iter().collect(),
        };
        out.push_str(&piece);
        i += run;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_pictures_format_like_get_date_format() {
        let names = UserLocaleFormats {
            month_names: (1..=12).map(|m| format!("Month{m}")).collect(),
            month_abbreviations: (1..=12).map(|m| format!("M{m}")).collect(),
            day_names: [
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
                "Sunday",
            ]
            .map(String::from)
            .to_vec(),
            day_abbreviations: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
                .map(String::from)
                .to_vec(),
            am: "AM".into(),
            pm: "PM".into(),
            ..UserLocaleFormats::default()
        };
        let t = LocalTime {
            year: 2026,
            month: 12,
            day: 14,
            hour: 0,
            minute: 5,
            second: 9,
        };
        assert_eq!(format_picture("M/d/yyyy", &t, &names), "12/14/2026");
        assert_eq!(format_picture("dd.MM.yy", &t, &names), "14.12.26");
        assert_eq!(format_picture("ddd, MMM d", &t, &names), "Mon, M12 14");
        assert_eq!(
            format_picture("dddd d MMMM", &t, &names),
            "Monday 14 Month12"
        );
        assert_eq!(format_picture("h:mm tt", &t, &names), "12:05 AM");
        assert_eq!(format_picture("HH:mm:ss", &t, &names), "00:05:09");
        assert_eq!(
            format_picture("H'h'mm 'o''clock'", &t, &names),
            "0h05 o'clock"
        );
    }
}
