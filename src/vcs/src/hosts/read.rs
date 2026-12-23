use serde_json::Value;

use crate::error::{VcsFailure, VcsProblem};

pub(super) fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

/// The site answered, but without what was asked for.
pub(super) fn missing() -> VcsFailure {
    let message = "The site doesn't show this to your account.";
    VcsFailure::new(VcsProblem::NoFile, message)
}

fn days_since_1970(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Reads a time such as `2026-12-22T13:34:11+01:00` as seconds since 1970.
pub(super) fn unix_time(value: &Value) -> Option<i64> {
    let text = value.as_str()?;
    let number = |from: usize, to: usize| text.get(from..to)?.parse::<i64>().ok();
    let days = days_since_1970(number(0, 4)?, number(5, 7)?, number(8, 10)?);
    let seconds = number(11, 13)? * 3600 + number(14, 16)? * 60 + number(17, 19)?;
    let zone = text
        .get(19..)?
        .trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    let ahead = match zone.split_at_checked(1)? {
        ("Z", _) => 0,
        (sign @ ("+" | "-"), zone) => {
            let (hours, minutes) = zone.split_once(':')?;
            let ahead = hours.parse::<i64>().ok()? * 3600 + minutes.parse::<i64>().ok()? * 60;
            if sign == "+" { ahead } else { -ahead }
        }
        _ => return None,
    };
    Some(days * 86_400 + seconds - ahead)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn times_are_read_with_their_zone() {
        for (text, seconds) in [
            ("1970-01-01T00:00:00Z", 0),
            ("2024-02-29T12:30:15.123Z", 1_709_209_815),
            ("2026-12-22T13:34:11+01:00", 1_797_942_851),
            ("2000-03-01T00:00:00-05:30", 951_888_600),
        ] {
            assert_eq!(unix_time(&json!(text)), Some(seconds), "{text}");
        }
        assert_eq!(unix_time(&json!("2026-12-22")), None);
    }
}
