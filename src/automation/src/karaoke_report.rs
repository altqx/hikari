use serde_json::Value as JsonValue;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraokeReportTemplate {
    pub line: i32,
    pub effect: String,
    pub style: String,
    pub seconds: f64,
    pub generated: i32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraokeReport {
    pub selected: bool,
    pub seconds: f64,
    pub prepare_seconds: f64,
    pub karaoke_lines: i32,
    pub generated: i32,
    pub problems: i32,
    pub templates: Vec<KaraokeReportTemplate>,
}

pub fn read_karaoke_report(text: &str) -> Option<KaraokeReport> {
    if text.is_empty() {
        return None;
    }
    let val = serde_json::from_str::<JsonValue>(text).ok()?;
    let obj = val.as_object()?;
    if obj.get("report").and_then(JsonValue::as_str) != Some("karaoke-templater")
        || obj.get("version").and_then(JsonValue::as_i64) != Some(1)
    {
        return None;
    }
    let mut r = KaraokeReport {
        selected: obj.get("mode").and_then(JsonValue::as_str) == Some("selected"),
        seconds: obj
            .get("seconds")
            .and_then(JsonValue::as_f64)
            .unwrap_or(0.0),
        prepare_seconds: obj
            .get("prepare_seconds")
            .and_then(JsonValue::as_f64)
            .unwrap_or(0.0),
        karaoke_lines: obj
            .get("karaoke_lines")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0) as i32,
        generated: obj
            .get("generated")
            .and_then(JsonValue::as_i64)
            .unwrap_or(0) as i32,
        problems: obj.get("problems").and_then(JsonValue::as_i64).unwrap_or(0) as i32,
        templates: Vec::new(),
    };
    if let Some(arr) = obj.get("templates").and_then(JsonValue::as_array) {
        for item in arr {
            let Some(t) = item.as_object() else {
                continue;
            };
            r.templates.push(KaraokeReportTemplate {
                line: t.get("line").and_then(JsonValue::as_i64).unwrap_or(0) as i32,
                effect: t
                    .get("effect")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_owned(),
                style: t
                    .get("style")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_owned(),
                seconds: t.get("seconds").and_then(JsonValue::as_f64).unwrap_or(0.0),
                generated: t.get("generated").and_then(JsonValue::as_i64).unwrap_or(0) as i32,
            });
        }
    }
    Some(r)
}

pub fn format_report_duration(seconds: f64) -> String {
    if seconds < 1.0 {
        if seconds < 0.01 {
            format!("{:.1} ms", seconds * 1000.0)
        } else {
            format!("{:.0} ms", seconds * 1000.0)
        }
    } else {
        format!("{seconds:.2} s")
    }
}

pub fn karaoke_report_summary(r: &KaraokeReport) -> String {
    let mut text = format!(
        "Karaoke template: {} line(s) generated from {} karaoke line(s) in {}.",
        r.generated,
        r.karaoke_lines,
        format_report_duration(r.seconds)
    );
    if r.problems > 0 {
        text.push_str(&format!(
            " {} template problem(s): see the log.",
            r.problems
        ));
    }
    text
}

pub fn karaoke_report_details(r: &KaraokeReport) -> String {
    let mut lines = Vec::with_capacity(r.templates.len() + 2);
    lines.push(karaoke_report_summary(r));
    lines.push(format!(
        "Measuring the karaoke lines: {}",
        format_report_duration(r.prepare_seconds)
    ));
    let mut slowest = r.templates.clone();
    slowest.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    for t in slowest {
        let is_code = t
            .effect
            .as_bytes()
            .get(..4)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"code"));
        if is_code {
            lines.push(format!(
                "Code line {} ({}, {}): {}",
                t.line,
                t.effect,
                t.style,
                format_report_duration(t.seconds)
            ));
        } else {
            lines.push(format!(
                "Template line {} ({}, {}): {}, {} line(s) generated",
                t.line,
                t.effect,
                t.style,
                format_report_duration(t.seconds),
                t.generated
            ));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_handles_multibyte_utf8_effects_without_panicking() {
        let report = KaraokeReport {
            selected: false,
            seconds: 0.5,
            prepare_seconds: 0.1,
            karaoke_lines: 1,
            generated: 2,
            problems: 0,
            templates: vec![
                KaraokeReportTemplate {
                    line: 1,
                    effect: "日本語".to_owned(),
                    style: "Default".to_owned(),
                    seconds: 0.2,
                    generated: 1,
                },
                KaraokeReportTemplate {
                    line: 2,
                    effect: "éabc".to_owned(),
                    style: "Default".to_owned(),
                    seconds: 0.1,
                    generated: 1,
                },
                KaraokeReportTemplate {
                    line: 3,
                    effect: "CODE once".to_owned(),
                    style: "Default".to_owned(),
                    seconds: 0.3,
                    generated: 0,
                },
            ],
        };
        let details = karaoke_report_details(&report);
        assert!(details.contains("Code line 3 (CODE once, Default): 300 ms"));
        assert!(details.contains("Template line 1 (日本語, Default): 200 ms, 1 line(s) generated"));
        assert!(details.contains("Template line 2 (éabc, Default): 100 ms, 1 line(s) generated"));
    }
}
