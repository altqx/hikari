use hikari_ass::load_ass;
use hikari_document::{DEFAULT_ASS_SCRIPT, DocumentTime, SubtitleDocument};
use hikari_subtitle::{Line, SharedLine};
use serde_json::Value;

use crate::host::{ApiHost, FormatInfo};

pub fn built_in_formats() -> Vec<FormatInfo> {
    let entry =
        |id: &str, title: &str, exts: &[&str], can_import: bool, can_export: bool| FormatInfo {
            id: id.to_owned(),
            plugin: String::new(),
            name: title.to_owned(),
            extensions: exts.iter().map(|s| (*s).to_owned()).collect(),
            can_import,
            can_export,
        };
    vec![
        entry(
            "ass",
            "Advanced SubStation Alpha",
            &["ass", "ssa"],
            true,
            true,
        ),
        entry("srt", "SubRip", &["srt"], true, true),
        entry("vtt", "WebVTT", &["vtt"], false, true),
        entry("sbv", "YouTube SBV", &["sbv"], false, true),
        entry("text", "Plain text", &["txt"], true, true),
        entry("microdvd", "MicroDVD", &["sub"], true, true),
        entry("mpl2", "MPL2", &["txt"], true, true),
        entry("tmplayer", "TMPlayer", &["txt"], true, true),
        entry("ttml", "TTML (IMSC1)", &["ttml"], true, true),
        entry("dfxp", "DFXP", &["dfxp"], false, true),
        entry(
            "srv3",
            "YouTube timed text (srv3)",
            &["ytt", "srv3"],
            true,
            true,
        ),
        entry("lrc", "LRC lyrics", &["lrc"], true, false),
        entry("krc", "KRC lyrics", &["krc"], true, false),
        entry("qrc", "QRC lyrics", &["qrc"], true, false),
    ]
}

pub fn all_formats(host: &ApiHost<'_>) -> Vec<FormatInfo> {
    let mut out = built_in_formats();
    if let Some(plugins) = host.plugins.as_deref() {
        out.extend(plugins.formats());
    }
    out
}

/// Builds a fresh ASS `SubtitleDocument` from a plugin format importer's `{lines, styles, info}` JSON.
pub fn document_from_import(imported: &Value) -> Result<SubtitleDocument, String> {
    let Some(obj) = imported.as_object() else {
        return Err("imported value must be an object".to_owned());
    };
    let Some(lines) = obj.get("lines").and_then(Value::as_array) else {
        return Err("lines: expected an array".to_owned());
    };

    let mut doc = SubtitleDocument::new(load_ass(DEFAULT_ASS_SCRIPT).document);
    let existing_ids: Vec<_> = doc.lines().map(|l| l.id).collect();
    for id in existing_ids {
        doc.remove_line(id);
    }

    if let Some(info_val) = obj.get("info") {
        let Some(info_map) = info_val.as_object() else {
            return Err("info: expected an object".to_owned());
        };
        for (k, v) in info_map {
            let Some(val_str) = v.as_str() else {
                return Err(format!("info.{k}: expected a string"));
            };
            doc.set_script_info(k.as_bytes(), val_str.as_bytes().to_vec());
        }
    }

    if let Some(styles_val) = obj.get("styles") {
        let Some(styles_arr) = styles_val.as_array() else {
            return Err("styles: expected an array".to_owned());
        };
        if !styles_arr.is_empty() {
            doc.remove_style(b"Default");
            for (i, st) in styles_arr.iter().enumerate() {
                let Some(st_obj) = st.as_object() else {
                    return Err(format!("styles[{i}]: expected an object"));
                };
                let Some(name) = st_obj.get("name").and_then(Value::as_str) else {
                    return Err(format!("styles[{i}].name: expected a string"));
                };
                if name.is_empty() {
                    return Err(format!("styles[{i}].name: must not be empty"));
                }
                let font = st_obj
                    .get("font")
                    .and_then(Value::as_str)
                    .unwrap_or("Arial");
                let size = st_obj
                    .get("size")
                    .and_then(Value::as_f64)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "48".to_owned());
                let fields: Vec<Vec<u8>> = vec![
                    name.as_bytes().to_vec(),
                    font.as_bytes().to_vec(),
                    size.into_bytes(),
                    b"&H00FFFFFF".to_vec(),
                    b"&H000000FF".to_vec(),
                    b"&H00000000".to_vec(),
                    b"&H00000000".to_vec(),
                    b"0".to_vec(),
                    b"0".to_vec(),
                    b"0".to_vec(),
                    b"0".to_vec(),
                    b"100".to_vec(),
                    b"100".to_vec(),
                    b"0".to_vec(),
                    b"0".to_vec(),
                    b"1".to_vec(),
                    b"2".to_vec(),
                    b"2".to_vec(),
                    b"2".to_vec(),
                    b"10".to_vec(),
                    b"10".to_vec(),
                    b"10".to_vec(),
                    b"1".to_vec(),
                ];
                doc.append_style(fields);
            }
        }
    }

    for (i, item) in lines.iter().enumerate() {
        let Some(line_obj) = item.as_object() else {
            return Err(format!("lines[{i}]: expected an object"));
        };
        let mut line = Line {
            style: b"Default".to_vec(),
            ..Default::default()
        };
        if let Some(comment) = line_obj.get("comment") {
            line.comment = comment
                .as_bool()
                .ok_or_else(|| format!("lines[{i}].comment: expected a boolean"))?;
        }
        if let Some(layer) = line_obj.get("layer") {
            let n = layer
                .as_i64()
                .ok_or_else(|| format!("lines[{i}].layer: expected an integer"))?;
            if n < 0 {
                return Err(format!("lines[{i}].layer: must be >= 0"));
            }
            line.layer.value = n;
        }
        if let Some(start) = line_obj.get("start") {
            let ms = start
                .as_i64()
                .ok_or_else(|| format!("lines[{i}].start: expected an integer"))?;
            if ms < 0 {
                return Err(format!("lines[{i}].start: must be >= 0"));
            }
            line.start.value = DocumentTime::from_microseconds(ms * 1000);
        }
        if let Some(end) = line_obj.get("end") {
            let ms = end
                .as_i64()
                .ok_or_else(|| format!("lines[{i}].end: expected an integer"))?;
            if ms < 0 {
                return Err(format!("lines[{i}].end: must be >= 0"));
            }
            line.end.value = DocumentTime::from_microseconds(ms * 1000);
        }
        if let Some(style) = line_obj.get("style") {
            line.style = style
                .as_str()
                .ok_or_else(|| format!("lines[{i}].style: expected a string"))?
                .as_bytes()
                .to_vec();
        }
        if let Some(actor) = line_obj.get("actor") {
            line.actor = actor
                .as_str()
                .ok_or_else(|| format!("lines[{i}].actor: expected a string"))?
                .as_bytes()
                .to_vec();
        }
        if let Some(effect) = line_obj.get("effect") {
            line.effect = effect
                .as_str()
                .ok_or_else(|| format!("lines[{i}].effect: expected a string"))?
                .as_bytes()
                .to_vec();
        }
        if let Some(text) = line_obj.get("text") {
            line.text = text
                .as_str()
                .ok_or_else(|| format!("lines[{i}].text: expected a string"))?
                .as_bytes()
                .to_vec();
        }
        doc.append_line(&SharedLine::new(line));
    }

    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // parity: FormatImport.LinesStylesAndScriptInfoBecomeAnAssDocument
    #[test]
    fn lines_styles_and_script_info_become_ass_document() {
        let imported = json!({
            "info": { "Title": "Episode 1", "PlayResX": "1920" },
            "styles": [{ "name": "Main", "font": "Noto Sans", "size": 52 }],
            "lines": [
                { "start": 1000, "end": 3500, "style": "Main", "actor": "Hero", "text": "Hello" },
                { "comment": true, "start": 4000, "end": 5000, "text": "Note" }
            ]
        });
        let doc = document_from_import(&imported).unwrap();
        assert_eq!(doc.script_info(b"Title"), Some(b"Episode 1".as_slice()));
        assert_eq!(doc.script_info(b"PlayResX"), Some(b"1920".as_slice()));
        let lines: Vec<_> = doc.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].text, b"Hello");
        assert_eq!(lines[0].style, b"Main");
        assert_eq!(lines[0].start.value.microseconds(), 1_000_000);
        assert!(lines[1].comment);
    }

    // parity: FormatImport.WhatDoesNotFitIsNamedWhereTheImporterPutIt
    #[test]
    fn what_does_not_fit_is_named() {
        let bad_line = json!({ "lines": [{ "start": -5, "text": "x" }] });
        let err = document_from_import(&bad_line).err().expect("bad start");
        assert!(err.contains("lines[0].start"), "got: {err}");

        let bad_info = json!({ "lines": [], "info": { "Title": 123 } });
        let err2 = document_from_import(&bad_info).err().expect("bad info");
        assert!(err2.contains("info.Title"), "got: {err2}");

        let bad_style = json!({ "lines": [], "styles": [{ "name": "" }] });
        let err3 = document_from_import(&bad_style).err().expect("bad style");
        assert!(err3.contains("styles[0].name"), "got: {err3}");
    }
}
