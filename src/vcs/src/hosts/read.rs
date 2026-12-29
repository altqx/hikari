use serde_json::Value;

use crate::error::{VcsFailure, VcsProblem};

pub(super) fn text(value: &Value, name: &str) -> String {
    value[name].as_str().unwrap_or_default().to_owned()
}

pub(super) fn missing() -> VcsFailure {
    let message = "The site doesn't show this to your account.";
    VcsFailure::new(VcsProblem::NoFile, message)
}

pub(super) fn unix_time(value: &Value) -> Option<i64> {
    let time: jiff::Timestamp = value.as_str()?.parse().ok()?;
    Some(time.as_second())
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
