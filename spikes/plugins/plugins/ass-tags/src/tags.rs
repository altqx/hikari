use serde::Serialize;

const FADES: &[(u32, u32)] = &[(200, 200), (300, 300), (500, 500), (0, 500), (500, 0)];

const NAMES: &[&str] = &[
    "fscx", "fscy", "bord", "shad", "blur", "move", "fsp", "fad", "frz", "pos", "org", "kf", "ko",
    "fn", "fs", "fr", "be", "an", "k", "K", "b", "i",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CompletionItem {
    pub label: String,
    pub insert: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub snippet: Option<bool>,
    pub from: usize,
    pub to: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct HoverInfo {
    pub text: String,
    pub from: usize,
    pub to: usize,
}

pub fn units_of(text: &str, bytes: usize) -> usize {
    let mut units = 0;
    for &b in &text.as_bytes()[..bytes.min(text.len())] {
        if !(0x80..0xC0).contains(&b) {
            units += if b >= 0xF0 { 2 } else { 1 };
        }
    }
    units
}

pub fn bytes_of(text: &str, units: usize) -> usize {
    let bytes = text.as_bytes();
    let mut seen = 0;
    let mut i = 0;
    while seen < units && i < bytes.len() {
        let b = bytes[i];
        let len = if b < 0x80 {
            1
        } else if b < 0xE0 {
            2
        } else if b < 0xF0 {
            3
        } else {
            4
        };
        seen += if len == 4 { 2 } else { 1 };
        i += len;
    }
    i.min(bytes.len())
}

fn in_block(before: &str) -> bool {
    let open = before.rfind('{');
    let close = before.rfind('}');
    match (open, close) {
        (Some(o), Some(c)) => c < o,
        (Some(_), None) => true,
        _ => false,
    }
}

fn fades<F>(args: &str, offset: usize, t: &F) -> Vec<CompletionItem>
where
    F: Fn(&str, &[&str]) -> String,
{
    let from = offset.saturating_sub(args.len());
    let mut items = Vec::new();
    if args.is_empty() {
        items.push(CompletionItem {
            label: t("fade-snippet", &[]),
            insert: "${1:200},${2:200})".into(),
            detail: None,
            snippet: Some(true),
            from,
            to: offset,
        });
    }
    for &(a, b) in FADES {
        let insert = format!("{a},{b})");
        if insert.starts_with(args) {
            let a_s = a.to_string();
            let b_s = b.to_string();
            items.push(CompletionItem {
                label: format!("{a},{b}"),
                insert,
                detail: Some(t("fade-preset", &[&a_s, &b_s])),
                snippet: None,
                from,
                to: offset,
            });
        }
    }
    items
}

fn fonts<F, S>(name: &str, offset: usize, t: &F, style_fonts: S) -> Vec<CompletionItem>
where
    F: Fn(&str, &[&str]) -> String,
    S: FnOnce() -> Vec<String>,
{
    let from = offset.saturating_sub(units_of(name, name.len()));
    let typed = name.to_ascii_lowercase();
    let mut items = Vec::new();
    for font in style_fonts() {
        if font.to_ascii_lowercase().starts_with(&typed) {
            items.push(CompletionItem {
                label: font.clone(),
                insert: font,
                detail: Some(t("font", &[])),
                snippet: None,
                from,
                to: offset,
            });
        }
    }
    items
}

pub fn complete<F, S>(
    text: &str,
    offset: usize,
    t: &F,
    style_fonts: S,
) -> Option<Vec<CompletionItem>>
where
    F: Fn(&str, &[&str]) -> String,
    S: FnOnce() -> Vec<String>,
{
    let before = &text[..bytes_of(text, offset)];
    if !in_block(before) {
        return None;
    }
    if let Some(pos) = before.rfind("\\fad(") {
        let args = &before[pos + 5..];
        if args.bytes().all(|b| b.is_ascii_digit() || b == b',') {
            return Some(fades(args, offset, t));
        }
    }
    if let Some(pos) = before.rfind("\\fn") {
        let name = &before[pos + 3..];
        if !name.contains('\\') && !name.contains('}') {
            return Some(fonts(name, offset, t, style_fonts));
        }
    }
    None
}

fn key_of(name: &str) -> &str {
    match name {
        "fr" => "frz",
        "kf" | "ko" | "K" => "k",
        other => other,
    }
}

fn format_lua_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        format!("{v}")
    }
}

fn parse_numbers(args: &str, min_count: usize) -> Option<Vec<String>> {
    let mut out = Vec::new();
    for part in args.split(',') {
        let n: f64 = part.trim().parse().ok()?;
        if !n.is_finite() {
            return None;
        }
        out.push(format_lua_number(n));
    }
    (out.len() >= min_count).then_some(out)
}

fn describe<F>(name: &str, arg: &str, t: &F) -> Option<String>
where
    F: Fn(&str, &[&str]) -> String,
{
    let key = key_of(name);
    if key == "fn" {
        return (!arg.is_empty()).then(|| t("fn", &[arg]));
    }
    if matches!(key, "fad" | "pos" | "org" | "move") {
        let rest = arg.strip_prefix('(')?;
        let inner = rest.strip_suffix(')').unwrap_or(rest);
        let min_count = if key == "move" { 4 } else { 2 };
        let nums = parse_numbers(inner, min_count)?;
        let refs: Vec<&str> = nums.iter().map(String::as_str).collect();
        return Some(t(key, &refs));
    }
    let value: f64 = arg.trim().parse().ok()?;
    if !value.is_finite() {
        return None;
    }
    if matches!(key, "b" | "i") {
        let label = if value == 1.0 {
            t("on", &[])
        } else if value == 0.0 {
            t("off", &[])
        } else {
            arg.to_owned()
        };
        return Some(t(key, &[&label]));
    }
    if key == "k" {
        let ms = (value * 10.0).floor() as i64;
        let ms_s = ms.to_string();
        return Some(t("k", &[&ms_s]));
    }
    if key == "an" && !(1.0..=9.0).contains(&value) || (key == "an" && value.fract() != 0.0) {
        return None;
    }
    Some(t(key, &[arg]))
}

pub fn hover<F>(text: &str, offset: usize, t: &F) -> Option<HoverInfo>
where
    F: Fn(&str, &[&str]) -> String,
{
    let at = bytes_of(text, offset);
    if at >= text.len() {
        return None;
    }
    let after_one = text
        .ceil_char_boundary(at + 1)
        .min(text.len());
    let before = &text[..after_one];
    if !in_block(before) {
        return None;
    }
    let start = before.rfind('\\')?;
    let rest = &text[start + 1..];
    let tag_len = rest
        .find(['\\', '}'])
        .unwrap_or(rest.len());
    if at >= start + 1 + tag_len {
        return None;
    }
    let tag = &rest[..tag_len];
    for &name in NAMES {
        if let Some(arg) = tag.strip_prefix(name) {
            let about = describe(name, arg, t)?;
            return Some(HoverInfo {
                text: about,
                from: units_of(text, start),
                to: units_of(text, start + 1 + tag_len),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn translator() -> impl Fn(&str, &[&str]) -> String {
        let map: HashMap<String, String> =
            serde_json::from_str(include_str!("../i18n/en.json")).expect("valid en.json");
        move |key: &str, args: &[&str]| {
            let mut out = map.get(key).cloned().unwrap_or_else(|| key.to_owned());
            for (i, arg) in args.iter().enumerate() {
                out = out.replace(&format!("%{}", i + 1), arg);
            }
            out
        }
    }

    fn fonts() -> Vec<String> {
        vec!["Arial".into(), "Noto Sans".into(), "Arial Black".into()]
    }

    fn labels(items: Option<Vec<CompletionItem>>) -> Vec<String> {
        items
            .unwrap_or_default()
            .into_iter()
            .map(|i| i.label)
            .collect()
    }

    #[test]
    fn offsets_count_utf16_units_both_ways() {
        let text = "é😀{\\b1}";
        assert_eq!(units_of(text, "é😀".len()), 3);
        assert_eq!(bytes_of(text, 3), "é😀".len());
    }

    #[test]
    fn fade_arguments_offer_snippet_and_presets() {
        let t = translator();
        let items = complete("{\\fad(}", 6, &t, fonts).unwrap();
        assert_eq!(
            items[0],
            CompletionItem {
                label: "Fade in and out".into(),
                insert: "${1:200},${2:200})".into(),
                detail: None,
                snippet: Some(true),
                from: 6,
                to: 6,
            }
        );
        assert_eq!(
            items[1],
            CompletionItem {
                label: "200,200".into(),
                insert: "200,200)".into(),
                detail: Some("200 ms in, 200 ms out".into()),
                snippet: None,
                from: 6,
                to: 6,
            }
        );
        assert_eq!(items.len(), 6);
    }

    #[test]
    fn typed_fade_digits_narrow_presets_and_widen_range() {
        let t = translator();
        assert_eq!(
            labels(complete("{\\fad(5}", 7, &t, fonts)),
            vec!["500,500", "500,0"]
        );
        assert_eq!(complete("{\\fad(5}", 7, &t, fonts).unwrap()[0].from, 6);
    }

    #[test]
    fn fn_offers_styles_fonts_matching_prefix() {
        let t = translator();
        assert_eq!(
            labels(complete("{\\fn}", 4, &t, fonts)),
            vec!["Arial", "Noto Sans", "Arial Black"]
        );
        let items = complete("x😀{\\fnar}", 9, &t, fonts).unwrap();
        assert_eq!(labels(Some(items.clone())), vec!["Arial", "Arial Black"]);
        assert_eq!(items[0].from, 7);
        assert_eq!(items[0].to, 9);
        assert_eq!(items[0].detail.as_deref(), Some("A Style's font"));
    }

    #[test]
    fn nothing_is_offered_outside_an_override_block() {
        let t = translator();
        assert_eq!(complete("\\fad(", 5, &t, fonts), None);
        assert_eq!(complete("{\\b1}\\fn", 8, &t, fonts), None);
        assert_eq!(complete("{\\b1}", 4, &t, fonts), None);
    }

    #[test]
    fn hover_explains_tag_under_pointer_with_range() {
        let t = translator();
        let text = "{\\b1\\fad(200,300)\\fnNoto Sans}Hi";
        assert_eq!(
            hover(text, 6, &t),
            Some(HoverInfo {
                text: "Fade: 200 ms in, 300 ms out".into(),
                from: 4,
                to: 17,
            })
        );
        assert_eq!(
            hover(text, 2, &t),
            Some(HoverInfo {
                text: "Bold: on".into(),
                from: 1,
                to: 4,
            })
        );
        assert_eq!(
            hover(text, 20, &t),
            Some(HoverInfo {
                text: "Font: Noto Sans".into(),
                from: 17,
                to: 29,
            })
        );
    }

    #[test]
    fn hovers_read_numbers_karaoke_and_aliases() {
        let t = translator();
        assert_eq!(hover("{\\fscx120}", 2, &t).unwrap().text, "Width: 120%");
        assert_eq!(hover("{\\fs40}", 2, &t).unwrap().text, "Font size: 40");
        assert_eq!(hover("{\\fr45}", 2, &t).unwrap().text, "Rotation: 45°");
        assert_eq!(hover("{\\kf35}", 2, &t).unwrap().text, "Karaoke: 350 ms");
        assert_eq!(hover("{\\i0}", 2, &t).unwrap().text, "Italic: off");
        assert_eq!(
            hover("{\\move(1,2,3,4)}", 2, &t).unwrap().text,
            "Move from 1, 2 to 3, 4"
        );
        assert_eq!(
            hover("{\\an7}", 2, &t).unwrap().text,
            "Alignment: numpad 7"
        );
    }

    #[test]
    fn no_hover_off_tag_unknown_tag_or_bad_arguments() {
        let t = translator();
        assert_eq!(hover("{\\b1}Hi", 6, &t), None);
        assert_eq!(hover("{\\b1}", 4, &t), None);
        assert_eq!(hover("{\\frx10}", 2, &t), None);
        assert_eq!(hover("{\\iclip(1,2,3,4)}", 2, &t), None);
        assert_eq!(hover("{\\an12}", 2, &t), None);
        assert_eq!(hover("{\\pos(1)}", 2, &t), None);
        assert_eq!(hover("{\\xyz}", 2, &t), None);
        assert_eq!(hover("", 0, &t), None);
    }
}
