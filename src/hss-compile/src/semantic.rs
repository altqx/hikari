use std::collections::HashSet;
use std::path::{Path, PathBuf};

use hikari_hss::{
    BlockMeta, HssBlock, HssDocument, IncludeResolver, StyleBlock, TemplateClass, format_hss_time,
    parse_hss,
};
use hikari_subtitle::DocumentTime;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SemanticWarning {
    pub file: PathBuf,
    pub line: usize,
    pub column: usize,
    pub kind: SemanticWarningKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SemanticWarningKind {
    ReversedTimestamp { start: String, end: String },
    UndefinedStyle { style: String },
}

impl SemanticWarningKind {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::ReversedTimestamp { .. } => "reversed_timestamp",
            Self::UndefinedStyle { .. } => "undefined_style",
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::ReversedTimestamp { start, end } => {
                format!("End time ({end}) is before start time ({start}).")
            }
            Self::UndefinedStyle { style } => format!("Undefined style `{style}`."),
        }
    }
}

pub(crate) fn collect_warnings(
    root_file: &Path,
    root_source: &[u8],
    root_doc: &HssDocument,
    resolved_styles: &[StyleBlock],
    loaded_paths: &[String],
    resolver: Option<&dyn IncludeResolver>,
) -> Vec<SemanticWarning> {
    let defined: HashSet<&str> = resolved_styles
        .iter()
        .map(|style| style.name.as_str())
        .collect();
    let mut warnings = Vec::new();
    check_document(root_file, root_source, root_doc, &defined, &mut warnings);

    if let Some(resolver) = resolver {
        let mut seen = HashSet::new();
        for rel in loaded_paths {
            if !rel.to_ascii_lowercase().ends_with(".hss") || !seen.insert(rel.as_str()) {
                continue;
            }
            if let Ok(bytes) = resolver.load(rel) {
                let parsed = parse_hss(&bytes);
                let file = root_file.with_file_name(rel);
                check_document(&file, &bytes, &parsed.document, &defined, &mut warnings);
            }
        }
    }

    warnings.dedup();
    warnings
}

fn check_document(
    file: &Path,
    source: &[u8],
    doc: &HssDocument,
    defined_styles: &HashSet<&str>,
    out: &mut Vec<SemanticWarning>,
) {
    let is_defined = |name: &str| -> bool {
        name.is_empty()
            || defined_styles.contains(name)
            || name
                .strip_suffix("-furigana")
                .is_some_and(|base| defined_styles.contains(base))
    };

    let reversed = |meta: &BlockMeta, start: DocumentTime, end: DocumentTime| {
        (end.microseconds() < start.microseconds()).then(|| SemanticWarning {
            file: file.to_path_buf(),
            line: block_head_line(source, meta),
            column: 1,
            kind: SemanticWarningKind::ReversedTimestamp {
                start: format_hss_time(start),
                end: format_hss_time(end),
            },
        })
    };
    let undefined = |meta: &BlockMeta, key: &str, style: &str| {
        (!is_defined(style)).then(|| SemanticWarning {
            file: file.to_path_buf(),
            line: block_field_line(source, meta, key, style),
            column: 1,
            kind: SemanticWarningKind::UndefinedStyle {
                style: style.to_owned(),
            },
        })
    };

    for block in &doc.blocks {
        match block {
            HssBlock::Line(line) => {
                out.extend(reversed(&line.meta, line.start, line.end));
                out.extend(undefined(&line.meta, "style", &line.style));
            }
            HssBlock::Karaoke(kara) => {
                out.extend(reversed(&kara.meta, kara.start, kara.end));
                out.extend(undefined(&kara.meta, "style", &kara.style));
                if let Some(style) = &kara.kanji_style {
                    out.extend(undefined(&kara.meta, "kanji-style", style));
                }
                if let Some(style) = &kara.translation_style {
                    out.extend(undefined(&kara.meta, "translation-style", style));
                }
            }
            HssBlock::Chapter(ch) => {
                if let Some(end) = ch.end {
                    out.extend(reversed(&ch.meta, ch.start, end));
                }
            }
            HssBlock::Template(tpl) => {
                if !tpl.all && tpl.class != TemplateClass::Once {
                    for style in &tpl.styles {
                        out.extend(undefined(&tpl.meta, "style", style));
                    }
                }
            }
            HssBlock::Graph(graph) => {
                if let Some(style) = &graph.style {
                    out.extend(undefined(&graph.meta, "style", style));
                }
            }
            HssBlock::Change(change) => {
                if let Some(style) = &change.change.style {
                    out.extend(undefined(&change.meta, "style", &style.now));
                }
            }
            _ => {}
        }
    }
}

fn line_of_offset(source: &[u8], offset: usize) -> usize {
    let clamped = offset.min(source.len());
    source[..clamped].iter().filter(|&&b| b == b'\n').count() + 1
}

fn block_slice<'a>(source: &'a [u8], meta: &BlockMeta) -> (usize, &'a str) {
    let start = meta.span.offset.min(source.len());
    let end = meta.span.end().min(source.len()).max(start);
    let base_line = line_of_offset(source, start);
    let text = std::str::from_utf8(&source[start..end]).unwrap_or("");
    (base_line, text)
}

fn block_head_line(source: &[u8], meta: &BlockMeta) -> usize {
    let (base_line, text) = block_slice(source, meta);
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed.starts_with('@') || trimmed.starts_with('[') {
            return base_line + idx;
        }
    }
    base_line
}

fn block_field_line(source: &[u8], meta: &BlockMeta, key: &str, value: &str) -> usize {
    let (base_line, text) = block_slice(source, meta);
    let exact = format!("{key}: {value}");
    let prefix = format!("{key}:");
    let mut fallback = None;
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim_end_matches('\r');
        if trimmed == exact {
            return base_line + idx;
        }
        if fallback.is_none() && trimmed.starts_with(&prefix) {
            fallback = Some(base_line + idx);
        }
    }
    fallback.unwrap_or_else(|| block_head_line(source, meta))
}
