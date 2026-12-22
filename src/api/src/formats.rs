use hikari_ass::load_ass;
use hikari_document::{
    DEFAULT_ASS_SCRIPT, DocumentId, DocumentSession, Selection, SubtitleDocument,
};
use serde_json::{Value, json};

use crate::host::{ApiHost, DocumentHost, FormatInfo, WorkspaceDocument};
use crate::registry::{Api, Caller, Registry};
use crate::schema::validate;
use crate::write_ops::op_document_apply;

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

struct ImportEdits {
    edits: Vec<Value>,
    /// Each edit's JSON pointer into the import.
    from: Vec<String>,
}

impl ImportEdits {
    fn add(&mut self, edit: Value, from: String) {
        self.edits.push(edit);
        self.from.push(from);
    }
}

fn import_edits(imported: &Value) -> Result<ImportEdits, String> {
    let (lines, styles, info) = (
        imported.get("lines"),
        imported.get("styles"),
        imported.get("info"),
    );
    if !imported.is_object()
        || lines.is_some_and(|v| !v.is_array())
        || styles.is_some_and(|v| !v.is_array())
        || info.is_some_and(|v| !v.is_object())
    {
        return Err("the importer must return {lines = {…}, styles = {…}, info = {…}}".to_owned());
    }
    let items = |list: Option<&Value>| list.and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out = ImportEdits {
        edits: Vec::new(),
        from: Vec::new(),
    };
    let styles = items(styles);
    let mut own_default = false;
    for (i, style) in styles.iter().enumerate() {
        let Some(name) = style.get("name").and_then(Value::as_str) else {
            return Err(format!("/styles/{i}: a Style needs a name"));
        };
        own_default |= name == "Default";
        out.add(
            json!({ "op": "set_style", "name": name, "fields": style }),
            format!("/styles/{i}"),
        );
    }
    if !styles.is_empty() && !own_default {
        out.add(
            json!({ "op": "delete_style", "name": "Default" }),
            "/styles".to_owned(),
        );
    }
    for (key, value) in info.and_then(Value::as_object).into_iter().flatten() {
        out.add(
            json!({ "op": "set_info", "key": key, "value": value }),
            format!("/info/{key}"),
        );
    }
    for (i, line) in items(lines).into_iter().enumerate() {
        out.add(
            json!({ "op": "insert_line", "fields": line }),
            format!("/lines/{i}"),
        );
    }
    Ok(out)
}

fn empty_script() -> &'static [u8] {
    let line = DEFAULT_ASS_SCRIPT
        .windows(b"Dialogue:".len())
        .rposition(|text| text == b"Dialogue:")
        .unwrap_or(DEFAULT_ASS_SCRIPT.len());
    &DEFAULT_ASS_SCRIPT[..line]
}

const IMPORT: DocumentId = DocumentId(1);

struct ImportDocument(DocumentSession);

impl DocumentHost for ImportDocument {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        Vec::new()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        Some(IMPORT)
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        (document == IMPORT).then_some(&self.0)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        (document == IMPORT).then_some(&mut self.0)
    }

    fn select(&mut self, _document: DocumentId, _selection: Selection) -> bool {
        false
    }

    fn committed(&mut self, _document: DocumentId) {}
}

/// Builds a fresh ASS document from a plugin importer's `{lines, styles, info}`: Lines in `insert_line`'s fields,
/// Styles in `set_style`'s fields with their name, Script Info as text by key. The default Style stays unless
/// Styles come. The error names what doesn't fit.
pub fn document_from_import(imported: &Value) -> Result<SubtitleDocument, String> {
    let ImportEdits { edits, from } = import_edits(imported)?;
    let edit = json!({ "$ref": "#/$defs/Edit" });
    for (edited, from) in edits.iter().zip(&from) {
        if let Some(failure) = validate(&edit, edited, Registry::global().defs()) {
            let path = failure.path.as_str();
            let inner = match path {
                "/value" => "",
                _ => path.strip_prefix("/fields").unwrap_or(path),
            };
            return Err(format!("{from}{inner}: {}", failure.message));
        }
    }

    let empty = SubtitleDocument::new(load_ass(empty_script()).document);
    let mut document = ImportDocument(DocumentSession::new(empty, false));
    if !edits.is_empty() {
        let params = json!({
            "revision": document.0.revision(),
            "name": "Import",
            "edits": edits,
        });
        let mut host = ApiHost {
            documents: Some(&mut document),
            ..ApiHost::default()
        };
        op_document_apply(&mut Api::new(), &mut host, &Caller::default(), &params)
            .map_err(|error| error.message)?;
    }
    Ok(document.0.document().clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::{SaveOptions, encode_ass};

    fn ass_of(document: &SubtitleDocument) -> String {
        String::from_utf8(encode_ass(document.parts(), SaveOptions::default())).unwrap()
    }

    #[test]
    fn lines_styles_and_script_info_become_ass_document() {
        let document = document_from_import(&json!({
            "lines": [
                { "start": 1000, "end": 2500, "style": "Sign", "text": "Hello" },
                { "start": 3000, "end": 4000, "text": "Bye", "comment": true }
            ],
            "styles": [{ "name": "Sign", "fontname": "Verdana", "fontsize": "30" }],
            "info": { "Title": "Imported", "PlayResX": "1920" }
        }))
        .unwrap();
        let ass = ass_of(&document);
        for part in [
            "Title: Imported",
            "PlayResX: 1920",
            "Style: Sign,Verdana,30,",
            "Dialogue: 0,0:00:01.00,0:00:02.50,Sign,,0,0,0,,Hello",
            "Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Bye",
        ] {
            assert!(ass.contains(part), "{part} in {ass}");
        }
        assert!(!ass.contains("Style: Default,"), "{ass}");
        assert_eq!(document.lines().count(), 2);

        let empty = document_from_import(&json!({})).unwrap();
        assert_eq!(empty.lines().count(), 0);
        assert!(ass_of(&empty).contains("Style: Default,"));
    }

    #[test]
    fn what_does_not_fit_is_named() {
        let at = |imported: Value| document_from_import(&imported).err().expect("refused");
        let start = at(json!({ "lines": [{ "text": "a" }, { "start": "soon" }] }));
        assert!(start.starts_with("/lines/1/start: "), "{start}");
        let unknown = at(json!({ "lines": [{ "id": 4, "text": "a" }] }));
        assert!(unknown.starts_with("/lines/0"), "{unknown}");
        let title = at(json!({ "lines": [], "info": { "Title": 123 } }));
        assert!(title.starts_with("/info/Title: "), "{title}");
        assert_eq!(
            at(json!({ "styles": [{ "fontname": "Arial" }] })),
            "/styles/0: a Style needs a name"
        );
        let nameless = at(json!({ "lines": [], "styles": [{ "name": "" }] }));
        assert!(nameless.starts_with("/styles/0"), "{nameless}");
        assert_eq!(
            at(json!({ "lines": {} })),
            "the importer must return {lines = {…}, styles = {…}, info = {…}}"
        );
    }
}
