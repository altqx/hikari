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
    pub start: usize,
    pub length: usize,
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
    let report = serde_json::from_str::<JsonValue>(text).ok()?;
    let number = |of: &JsonValue, key: &str| of[key].as_f64().unwrap_or_default();
    let integer = |of: &JsonValue, key: &str| of[key].as_i64().unwrap_or_default() as i32;
    let count = |of: &JsonValue, key: &str| of[key].as_i64().unwrap_or_default().max(0) as usize;
    let string = |of: &JsonValue, key: &str| of[key].as_str().unwrap_or_default().to_owned();
    let entries = |key: &str| report[key].as_array().into_iter().flatten();
    if report["report"] != "karaoke-templater" || report["version"].as_i64() != Some(1) {
        return None;
    }
    Some(KaraokeReport {
        selected: report["mode"] == "selected",
        seconds: number(&report, "seconds"),
        prepare_seconds: number(&report, "prepare_seconds"),
        karaoke_lines: integer(&report, "karaoke_lines"),
        generated: integer(&report, "generated"),
        problems: integer(&report, "problems"),
        templates: entries("templates")
            .filter(|template| template.is_object())
            .map(|template| KaraokeReportTemplate {
                line: integer(template, "line"),
                effect: string(template, "effect"),
                style: string(template, "style"),
                seconds: number(template, "seconds"),
                generated: integer(template, "generated"),
            })
            .collect(),
        issues: entries("issues")
            .map(|issue| KaraokeReportIssue {
                line: integer(issue, "line"),
                message: string(issue, "message"),
                start: count(issue, "start"),
                length: count(issue, "length"),
            })
            .collect(),
    })
}
