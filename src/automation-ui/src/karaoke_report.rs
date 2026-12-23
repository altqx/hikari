use hikari_automation::KaraokeReport;
use hikari_i18n::{FluentArgs, I18n};

const MILLISECONDS: &str = "automation-ms";
const SECONDS: &str = "automation-s";

fn text(i18n: &I18n, id: &str, count: Option<i64>, args: &[&str]) -> String {
    let mut named = FluentArgs::new();
    if let Some(count) = count {
        named.set("count", count);
    }
    for (at, arg) in args.iter().enumerate() {
        named.set(format!("arg{}", at + 1), *arg);
    }
    i18n.format(id, &named)
}

fn duration(i18n: &I18n, seconds: f64) -> String {
    let ms = seconds * 1000.0;
    if seconds < 0.01 {
        text(i18n, MILLISECONDS, None, &[&format!("{ms:.1}")])
    } else if seconds < 1.0 {
        text(i18n, MILLISECONDS, None, &[&format!("{ms:.0}")])
    } else {
        text(i18n, SECONDS, None, &[&format!("{seconds:.2}")])
    }
}

/// What a templater run made, in one line for the status bar.
pub(crate) fn summary(i18n: &I18n, report: &KaraokeReport) -> String {
    let mut summary = text(
        i18n,
        "automation-karaoke-template-line-s-generated",
        Some(report.generated.into()),
        &[
            &report.karaoke_lines.to_string(),
            &duration(i18n, report.seconds),
        ],
    );
    if report.problems > 0 {
        summary.push(' ');
        summary.push_str(&text(
            i18n,
            "automation-template-problem-s-see-the",
            Some(report.problems.into()),
            &[],
        ));
    }
    summary
}

/// The summary and the time each template took, slowest first, for the Log.
pub(crate) fn details(i18n: &I18n, report: &KaraokeReport) -> String {
    let mut lines = vec![
        summary(i18n, report),
        text(
            i18n,
            "automation-measuring-the-karaoke-lines",
            None,
            &[&duration(i18n, report.prepare_seconds)],
        ),
    ];
    let mut slowest: Vec<_> = report.templates.iter().collect();
    slowest.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
    lines.extend(slowest.into_iter().map(|template| {
        let args = [
            &*template.line.to_string(),
            &template.effect,
            &template.style,
            &duration(i18n, template.seconds),
        ];
        if template.effect.to_lowercase().starts_with("code") {
            text(i18n, "automation-code-line", None, &args)
        } else {
            let id = "automation-template-line-line-s-generated";
            text(i18n, id, Some(template.generated.into()), &args)
        }
    }));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use hikari_automation::read_karaoke_report;

    use super::*;

    #[test]
    fn a_report_lists_the_slowest_template_first() {
        let report = read_karaoke_report(concat!(
            r#"{"report":"karaoke-templater","version":1,"mode":"all","seconds":1.5,"prepare_seconds":0.25,"#,
            r#""karaoke_lines":2,"generated":30,"problems":1,"templates":["#,
            r#"{"line":1,"effect":"code once","style":"Default","seconds":0.0004,"generated":0},"#,
            r#"{"line":2,"effect":"日本語","style":"Romaji","seconds":0.75,"generated":1}]}"#
        ))
        .expect("a report");
        assert_eq!(
            details(&I18n::bundled(), &report),
            "Karaoke template: 30 lines generated from 2 karaoke line(s) in 1.50 s. \
             1 template problem: see the log.\n\
             Measuring the karaoke lines: 250 ms\n\
             Template line 2 (日本語, Romaji): 750 ms, 1 line generated\n\
             Code line 1 (code once, Default): 0.4 ms"
        );
    }
}
