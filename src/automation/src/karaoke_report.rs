use serde_json::Value as JsonValue;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct KaraokeReportTemplate {
    pub line: i32,
    pub effect: String,
    pub style: String,
    pub seconds: f64,
    pub generated: i32,
}

/// Something a template Line said while it ran.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaraokeReportIssue {
    pub line: i32,
    pub message: String,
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
    pub issues: Vec<KaraokeReportIssue>,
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
        issues: Vec::new(),
    };
    let issues = obj.get("issues").and_then(JsonValue::as_array);
    r.issues = issues
        .into_iter()
        .flatten()
        .map(|issue| KaraokeReportIssue {
            line: issue.get("line").and_then(JsonValue::as_i64).unwrap_or(0) as i32,
            message: issue
                .get("message")
                .and_then(JsonValue::as_str)
                .unwrap_or_default()
                .to_owned(),
        })
        .collect();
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
