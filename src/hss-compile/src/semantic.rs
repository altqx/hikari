use std::collections::HashSet;
use std::path::{Path, PathBuf};

use hikari_hss::{
    BlockMeta, HssBlock, HssDocument, IncludeResolver, StyleBlock, TemplateClass, format_hss_time,
    parse_hss,
};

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

    for block in &doc.blocks {
        match block {
            HssBlock::Line(line) => {
                if line.end.microseconds() < line.start.microseconds() {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_head_line(source, &line.meta),
                        column: 1,
                        kind: SemanticWarningKind::ReversedTimestamp {
                            start: format_hss_time(line.start),
                            end: format_hss_time(line.end),
                        },
                    });
                }
                if !is_defined(&line.style) {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_field_line(source, &line.meta, "style", &line.style),
                        column: 1,
                        kind: SemanticWarningKind::UndefinedStyle {
                            style: line.style.clone(),
                        },
                    });
                }
            }
            HssBlock::Karaoke(kara) => {
                if kara.end.microseconds() < kara.start.microseconds() {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_head_line(source, &kara.meta),
                        column: 1,
                        kind: SemanticWarningKind::ReversedTimestamp {
                            start: format_hss_time(kara.start),
                            end: format_hss_time(kara.end),
                        },
                    });
                }
                if !is_defined(&kara.style) {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_field_line(source, &kara.meta, "style", &kara.style),
                        column: 1,
                        kind: SemanticWarningKind::UndefinedStyle {
                            style: kara.style.clone(),
                        },
                    });
                }
                if let Some(style) = &kara.kanji_style
                    && !is_defined(style)
                {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_field_line(source, &kara.meta, "kanji-style", style),
                        column: 1,
                        kind: SemanticWarningKind::UndefinedStyle {
                            style: style.clone(),
                        },
                    });
                }
                if let Some(style) = &kara.translation_style
                    && !is_defined(style)
                {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_field_line(source, &kara.meta, "translation-style", style),
                        column: 1,
                        kind: SemanticWarningKind::UndefinedStyle {
                            style: style.clone(),
                        },
                    });
                }
            }
            HssBlock::Chapter(ch) => {
                if let Some(end) = ch.end
                    && end.microseconds() < ch.start.microseconds()
                {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_head_line(source, &ch.meta),
                        column: 1,
                        kind: SemanticWarningKind::ReversedTimestamp {
                            start: format_hss_time(ch.start),
                            end: format_hss_time(end),
                        },
                    });
                }
            }
            HssBlock::Template(tpl) => {
                if !tpl.all && tpl.class != TemplateClass::Once {
                    for style in &tpl.styles {
                        if !is_defined(style) {
                            out.push(SemanticWarning {
                                file: file.to_path_buf(),
                                line: block_field_line(source, &tpl.meta, "style", style),
                                column: 1,
                                kind: SemanticWarningKind::UndefinedStyle {
                                    style: style.clone(),
                                },
                            });
                        }
                    }
                }
            }
            HssBlock::Graph(graph) => {
                if let Some(style) = &graph.style
                    && !is_defined(style)
                {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_field_line(source, &graph.meta, "style", style),
                        column: 1,
                        kind: SemanticWarningKind::UndefinedStyle {
                            style: style.clone(),
                        },
                    });
                }
            }
            HssBlock::Change(change) => {
                if let Some(style) = &change.change.style
                    && !is_defined(&style.now)
                {
                    out.push(SemanticWarning {
                        file: file.to_path_buf(),
                        line: block_field_line(source, &change.meta, "style", &style.now),
                        column: 1,
                        kind: SemanticWarningKind::UndefinedStyle {
                            style: style.now.clone(),
                        },
                    });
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
