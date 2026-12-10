#![allow(dead_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use roxmltree::Node;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsStatus {
    Finished,
    Unfinished,
    Vanished,
    Obsolete,
}

#[derive(Debug, Clone)]
pub struct TsMessage {
    pub context: String,
    pub source: String,
    pub comment: String,
    pub extracomment: String,
    pub numerus: bool,
    pub status: TsStatus,
    pub text: String,
    pub forms: Vec<String>,
}

impl TsMessage {
    pub fn key(&self) -> (String, String, String) {
        (
            self.context.clone(),
            self.source.clone(),
            self.comment.clone(),
        )
    }

    pub fn has_translation(&self) -> bool {
        if self.numerus {
            self.forms.iter().any(|f| !f.is_empty())
        } else {
            !self.text.is_empty()
        }
    }

    pub fn fluent_comments(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.comment.is_empty() {
            out.push(format!("disambiguation: {}", self.comment));
        }
        if !self.extracomment.is_empty() {
            out.push(self.extracomment.clone());
        }
        out
    }
}

pub fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("rust/crates/i18n sits three levels under repo root")
        .to_path_buf()
}

pub fn qt_locale_suffix(bcp47: &str) -> &'static str {
    match bcp47 {
        "en" => "en",
        "pl" => "pl",
        "ko-KR" => "ko_KR",
        "ta" => "ta",
        "th-TH" => "th_TH",
        other => panic!("unsupported locale: {other}"),
    }
}

pub fn parse_ts_file(path: &Path) -> Vec<TsMessage> {
    let xml = fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..roxmltree::ParsingOptions::default()
        },
    )
    .unwrap_or_else(|e| panic!("failed to parse XML {}: {e}", path.display()));
    let mut out = Vec::new();
    for ctx in doc
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("context"))
    {
        let context = ctx
            .children()
            .find(|n| n.has_tag_name("name"))
            .map(collect_text)
            .unwrap_or_default();
        for msg in ctx.children().filter(|n| n.has_tag_name("message")) {
            let source = msg
                .children()
                .find(|n| n.has_tag_name("source"))
                .map(collect_text)
                .unwrap_or_default();
            let comment = msg
                .children()
                .find(|n| n.has_tag_name("comment"))
                .map(collect_text)
                .unwrap_or_default();
            let extracomment = msg
                .children()
                .find(|n| n.has_tag_name("extracomment"))
                .map(collect_text)
                .unwrap_or_default();
            let numerus = msg.attribute("numerus") == Some("yes");
            let tr = msg
                .children()
                .find(|n| n.has_tag_name("translation"))
                .expect("message missing <translation>");
            let status = match tr.attribute("type") {
                None => TsStatus::Finished,
                Some("unfinished") => TsStatus::Unfinished,
                Some("vanished") => TsStatus::Vanished,
                Some("obsolete") => TsStatus::Obsolete,
                Some(other) => panic!(
                    "unexpected translation type `{other}` in {}",
                    path.display()
                ),
            };
            let (text, forms) = if numerus {
                let forms = tr
                    .children()
                    .filter(|n| n.has_tag_name("numerusform"))
                    .map(collect_text)
                    .collect();
                (String::new(), forms)
            } else {
                (collect_text(tr), Vec::new())
            };
            out.push(TsMessage {
                context: context.clone(),
                source,
                comment,
                extracomment,
                numerus,
                status,
                text,
                forms,
            });
        }
    }
    out
}

fn collect_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for child in node.children() {
        if child.is_text() {
            if let Some(t) = child.text() {
                out.push_str(t);
            }
        } else if child.has_tag_name("byte")
            && let Some(val) = child.attribute("value")
        {
            let byte = if let Some(hex) = val.strip_prefix('x') {
                u32::from_str_radix(hex, 16).expect("valid hex byte")
            } else {
                val.parse::<u32>().expect("valid decimal byte")
            };
            if let Some(ch) = char::from_u32(byte) {
                out.push(ch);
            }
        }
    }
    out
}

pub struct TsCorpus {
    pub en_plurals: BTreeMap<(String, String, String), TsMessage>,
    pub ui: BTreeMap<String, Vec<TsMessage>>,
    pub gettext: BTreeMap<String, Vec<TsMessage>>,
    pub ids: BTreeMap<(String, String, String), String>,
}

pub fn load_corpus(i18n_dir: &Path) -> TsCorpus {
    let en_list = parse_ts_file(&i18n_dir.join("hikarisub_en.ts"));
    let en_plurals: BTreeMap<_, _> = en_list.into_iter().map(|m| (m.key(), m)).collect();

    let mut ui = BTreeMap::new();
    let mut gettext = BTreeMap::new();
    let mut all_keys: Vec<(String, String, String)> = Vec::new();

    for &locale in &["pl", "ko-KR", "ta", "th-TH"] {
        let suffix = qt_locale_suffix(locale);
        let ui_msgs = parse_ts_file(&i18n_dir.join(format!("hikarisub_{suffix}.ts")));
        for m in &ui_msgs {
            all_keys.push(m.key());
        }
        ui.insert(locale.to_string(), ui_msgs);

        let gt_msgs = parse_ts_file(&i18n_dir.join(format!("hikarisub_gettext_{suffix}.ts")));
        for m in &gt_msgs {
            all_keys.push(m.key());
        }
        gettext.insert(locale.to_string(), gt_msgs);
    }

    let ids = hikari_i18n::id::assign_ids(
        all_keys
            .iter()
            .map(|(c, s, d)| (c.as_str(), s.as_str(), d.as_str())),
    );

    TsCorpus {
        en_plurals,
        ui,
        gettext,
        ids,
    }
}

pub fn substitute_qt_placeholders(template: &str, count: i64) -> String {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 16);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 1 < bytes.len() {
            let next = bytes[i + 1];
            if (b'1'..=b'6').contains(&next) {
                out.push_str("«arg");
                out.push(next as char);
                out.push('»');
                i += 2;
                continue;
            }
            if next == b'n' {
                out.push_str(&count.to_string());
                i += 2;
                continue;
            }
        }
        let ch = template[i..].chars().next().expect("valid utf-8");
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}
