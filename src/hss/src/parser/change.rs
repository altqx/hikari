use super::{ParsedBlockItem, Parser, RawLine, parse_i64_triple, parse_yes_no, record_comments};
use crate::diagnostics::{HssDiagnosticKind, HssSeverity};
use crate::generated_change::{
    ChangeBlock, ChangePlace, Changed, LineChange, SourceTimes, parse_place,
};
use crate::id::HssId;
use crate::model::{BlockMeta, HssBlock};
use crate::time::parse_hss_time;
use std::collections::HashMap;

const FIELDS: [&str; 20] = [
    "source",
    "by",
    "node",
    "at",
    "unit",
    "source-times",
    "start",
    "end",
    "was-style",
    "style",
    "was-layer",
    "layer",
    "was-actor",
    "actor",
    "was-effect",
    "effect",
    "was-margins",
    "margins",
    "comment",
    "was-text",
];

/// The fields of one block as read, by key. Each is taken out once.
struct Fields<'a> {
    head: RawLine<'a>,
    read: HashMap<&'a str, (String, RawLine<'a>)>,
}

impl<'a> Fields<'a> {
    fn text(&mut self, key: &str) -> Option<String> {
        self.read.remove(key).map(|(text, _)| text)
    }
}

impl<'a> Parser<'a> {
    fn missing(&mut self, key: &str, fields: &Fields<'a>) {
        let kind = HssDiagnosticKind::MissingRequiredField {
            key: key.to_owned(),
        };
        self.push_diag(
            HssSeverity::Error,
            kind,
            fields.head.pos(1),
            fields.head.text,
        );
    }

    fn value<T>(
        &mut self,
        fields: &mut Fields<'a>,
        key: &str,
        read: impl Fn(&str) -> Option<T>,
    ) -> Option<T> {
        let (raw, line) = fields.read.remove(key)?;
        let value = read(&raw);
        if value.is_none() {
            let kind = HssDiagnosticKind::InvalidFieldValue {
                key: key.to_owned(),
                raw,
            };
            self.push_diag(HssSeverity::Error, kind, line.pos(1), line.text);
        }
        value
    }

    fn pair<T>(
        &mut self,
        fields: &mut Fields<'a>,
        was_key: &str,
        key: &str,
        read: impl Fn(&str) -> Option<T>,
    ) -> Option<Changed<T>> {
        match (
            fields.read.contains_key(was_key),
            fields.read.contains_key(key),
        ) {
            (false, false) => return None,
            (true, false) => self.missing(key, fields),
            (false, true) => self.missing(was_key, fields),
            (true, true) => {}
        }
        let was = self.value(fields, was_key, &read);
        let now = self.value(fields, key, &read);
        Some(Changed {
            was: was?,
            now: now?,
        })
    }

    fn id_field(&mut self, fields: &mut Fields<'a>, key: &str) -> HssId {
        let id = match fields.read.remove(key) {
            Some((raw, line)) => return self.parse_id_or_fallback(&raw, line, 1),
            None => HssId::parse("aaaaaaaa"),
        };
        self.missing(key, fields);
        id.expect("valid fallback id")
    }

    pub(super) fn parse_change_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 9);
        let mut fields = Fields {
            head: head_line,
            read: HashMap::new(),
        };
        let mut is_after_text = false;
        for item in self.collect_block_items(raw_items, &mut meta) {
            let (key, text, line, comments) = match item {
                ParsedBlockItem::TextLine {
                    text,
                    line,
                    comments,
                } => (">", text, line, comments),
                ParsedBlockItem::Flag {
                    key: "removed",
                    line,
                    comments,
                } => ("removed", String::new(), line, comments),
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } if FIELDS.contains(&key) && body.is_empty() => {
                    (key, value.unwrap_or_default(), line, comments)
                }
                other => {
                    self.handle_extension_or_unknown(other, &mut meta);
                    continue;
                }
            };
            if is_after_text {
                let kind = if key == ">" {
                    HssDiagnosticKind::LineMultipleText
                } else {
                    HssDiagnosticKind::LineTextNotLast
                };
                self.push_diag(HssSeverity::Error, kind, line.pos(1), line.text);
            }
            is_after_text |= key == ">";
            if fields.read.contains_key(key) {
                let kind = HssDiagnosticKind::RepeatedKey {
                    key: key.to_owned(),
                };
                self.push_diag(HssSeverity::Warning, kind, line.pos(1), line.text);
                continue;
            }
            record_comments(&mut meta, key, comments);
            fields.read.insert(key, (text, line));
        }

        let fields = &mut fields;
        let source = self.id_field(fields, "source");
        let by = self.id_field(fields, "by");
        let text = |raw: &str| Some(raw.to_owned());
        let number = |raw: &str| raw.parse::<i64>().ok();
        let moved_by = |raw: &str| parse_hss_time(raw, true).ok();
        let place = ChangePlace {
            node: fields.text("node"),
            parts: self.value(fields, "at", parse_place).unwrap_or_default(),
            unit: fields.text("unit"),
            source_times: self.value(fields, "source-times", |raw| {
                let (start, end) = raw.split_once(' ')?;
                Some(SourceTimes {
                    start: parse_hss_time(start, false).ok()?,
                    end: parse_hss_time(end, false).ok()?,
                })
            }),
        };
        let change = LineChange {
            removed: fields.text("removed").is_some(),
            start: self.value(fields, "start", moved_by),
            end: self.value(fields, "end", moved_by),
            style: self.pair(fields, "was-style", "style", text),
            layer: self.pair(fields, "was-layer", "layer", number),
            actor: self.pair(fields, "was-actor", "actor", text),
            effect: self.pair(fields, "was-effect", "effect", text),
            margins: self.pair(fields, "was-margins", "margins", |raw| {
                parse_i64_triple(raw).map(<[i64; 3]>::from)
            }),
            comment: self.value(fields, "comment", parse_yes_no),
            text: self.pair(fields, "was-text", ">", text),
        };
        HssBlock::Change(ChangeBlock {
            id,
            source,
            by,
            place,
            change,
            meta,
        })
    }
}
