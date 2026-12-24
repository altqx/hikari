mod change;

use crate::diagnostics::{
    HssDiagnostic, HssDiagnosticKind, HssPosition, HssSeverity, ReadOnlyReason,
};
use crate::id::HssId;
use crate::model::{
    AssBlock, AssExtraDataEntry, BlockMeta, CURRENT_ENGINE, CURRENT_VERSION, ChapterBlock,
    Collisions, EditionBlock, EffectBlock, EffectKind, ExtraItem, GraphBlock, GroupBlock,
    HashedFile, HssBlock, HssDocument, HssHeader, IncludeSpec, KanjiGroup, KaraokeBlock,
    KaraokeHighlight, KaraokeSyllable, KaraokeTag, LineBlock, LineOrigin, MotionBlock, MotionFrame,
    MuxAttachmentBlock, MuxBlock, MuxChaptersSource, MuxTrackBlock, NoteBlock, NoteKind, ParsedHss,
    PluginBlock, StandaloneComment, StyleBlock, TemplateBlock, TemplateClass, TemplateKind,
    TemplateLoop, TemplaterKind, TextDirection, UnknownBlock, VideoCheck,
};
use crate::time::{canonical_ass_colour, parse_hss_number, parse_hss_time};
use hikari_subtitle::{DocumentTime, LineStatus, SourceSpan, TextEncoding};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Hard allocation and size bounds enforced while parsing untrusted `.hss` input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseLimits {
    pub max_input_bytes: usize,
    pub max_blocks: usize,
    pub max_fields_per_block: usize,
    pub max_body_lines: usize,
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: 256 * 1024 * 1024,
            max_blocks: 2_000_000,
            max_fields_per_block: 100_000,
            max_body_lines: 500_000,
        }
    }
}

#[derive(Clone, Copy)]
struct RawLine<'a> {
    line_no: usize,
    offset: usize,
    text: &'a str,
    terminator_len: u8,
}

impl RawLine<'_> {
    fn end_offset(&self) -> usize {
        self.offset + self.text.len()
    }

    fn pos(&self, col: usize) -> HssPosition {
        HssPosition {
            line: self.line_no,
            column: col,
            byte_offset: self.offset + col.saturating_sub(1),
        }
    }
}

/// Parses a `.hss` byte slice using default safety limits.
pub fn parse_hss(input: &[u8]) -> ParsedHss {
    parse_hss_with_limits(input, ParseLimits::default())
}

/// Parses a `.hss` byte slice with explicit allocation bounds.
pub fn parse_hss_with_limits(input: &[u8], limits: ParseLimits) -> ParsedHss {
    let source: Arc<[u8]> = Arc::from(input);
    let mut diagnostics = Vec::new();
    let mut read_only = Vec::new();

    if input.len() > limits.max_input_bytes {
        diagnostics.push(HssDiagnostic {
            severity: HssSeverity::Error,
            kind: HssDiagnosticKind::InputTooLarge {
                limit: limits.max_input_bytes,
                actual: input.len(),
            },
            pos: HssPosition {
                line: 1,
                column: 1,
                byte_offset: 0,
            },
            excerpt: String::new(),
        });
        read_only.push(ReadOnlyReason::ParseErrors);
        return ParsedHss {
            document: HssDocument {
                source,
                encoding: TextEncoding::Utf8,
                version: CURRENT_VERSION,
                read_only,
                header: HssHeader::with_defaults(),
                blocks: Vec::new(),
            },
            diagnostics,
        };
    }

    let (encoding, bom_len) = if input.starts_with(&[0xEF, 0xBB, 0xBF]) {
        (TextEncoding::Utf8WithBom, 3)
    } else {
        (TextEncoding::Utf8, 0)
    };

    let Ok(text) = std::str::from_utf8(&input[bom_len..]) else {
        diagnostics.push(HssDiagnostic {
            severity: HssSeverity::Error,
            kind: HssDiagnosticKind::InvalidUtf8,
            pos: HssPosition {
                line: 1,
                column: 1,
                byte_offset: bom_len,
            },
            excerpt: String::new(),
        });
        read_only.push(ReadOnlyReason::ParseErrors);
        return ParsedHss {
            document: HssDocument {
                source,
                encoding,
                version: CURRENT_VERSION,
                read_only,
                header: HssHeader::with_defaults(),
                blocks: Vec::new(),
            },
            diagnostics,
        };
    };

    let lines = split_lines(text, bom_len);
    let mut parser = Parser {
        lines: &lines,
        idx: 0,
        limits,
        diagnostics,
        read_only,
    };

    let document = parser.parse_document(source, encoding);
    ParsedHss {
        document,
        diagnostics: parser.diagnostics,
    }
}

fn split_lines(text: &str, base_offset: usize) -> Vec<RawLine<'_>> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0usize;
    let mut line_no = 1usize;

    while start < bytes.len() {
        let rel_nl = memchr::memchr(b'\n', &bytes[start..]);
        let (content_end, next_start, term_len) = match rel_nl {
            Some(pos) => {
                let nl = start + pos;
                if nl > start && bytes[nl - 1] == b'\r' {
                    (nl - 1, nl + 1, 2u8)
                } else {
                    (nl, nl + 1, 1u8)
                }
            }
            None => (bytes.len(), bytes.len(), 0u8),
        };
        lines.push(RawLine {
            line_no,
            offset: base_offset + start,
            text: &text[start..content_end],
            terminator_len: term_len,
        });
        start = next_start;
        line_no += 1;
    }
    lines
}

struct Parser<'a> {
    lines: &'a [RawLine<'a>],
    idx: usize,
    limits: ParseLimits,
    diagnostics: Vec<HssDiagnostic>,
    read_only: Vec<ReadOnlyReason>,
}

impl<'a> Parser<'a> {
    fn push_diag(
        &mut self,
        severity: HssSeverity,
        kind: HssDiagnosticKind,
        pos: HssPosition,
        excerpt: &str,
    ) {
        if severity == HssSeverity::Error && !self.read_only.contains(&ReadOnlyReason::ParseErrors)
        {
            self.read_only.push(ReadOnlyReason::ParseErrors);
        }
        self.diagnostics.push(HssDiagnostic {
            severity,
            kind,
            pos,
            excerpt: excerpt.chars().take(120).collect(),
        });
    }

    fn push_read_only(&mut self, reason: ReadOnlyReason) {
        if !self.read_only.contains(&reason) {
            self.read_only.push(reason);
        }
    }

    fn parse_document(&mut self, source: Arc<[u8]>, encoding: TextEncoding) -> HssDocument {
        let mut header = HssHeader::with_defaults();
        let mut version = CURRENT_VERSION;
        let mut blocks = Vec::new();

        for line in self.lines {
            if is_conflict_marker(line.text) {
                self.push_read_only(ReadOnlyReason::GitConflictMarkers);
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::GitConflictMarker,
                    line.pos(1),
                    line.text,
                );
            }
        }

        if self.lines.is_empty() {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::MissingHeader,
                HssPosition {
                    line: 1,
                    column: 1,
                    byte_offset: 0,
                },
                "",
            );
            return HssDocument {
                source,
                encoding,
                version,
                read_only: std::mem::take(&mut self.read_only),
                header,
                blocks,
            };
        }

        let first = self.lines[0];
        let header_start = first.offset;
        let mut header_end = first.end_offset();
        let mut header_term = first.terminator_len;
        if let Some(rest) = first.text.strip_prefix("HikariSub Source ") {
            if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
                match rest.parse::<u32>() {
                    Ok(v) => {
                        version = v;
                        if v > CURRENT_VERSION {
                            self.push_read_only(ReadOnlyReason::HigherVersion(v));
                            self.push_diag(
                                HssSeverity::Error,
                                HssDiagnosticKind::UnsupportedVersion { found: v },
                                first.pos(18),
                                first.text,
                            );
                        }
                    }
                    Err(_) => {
                        self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::InvalidHeader,
                            first.pos(1),
                            first.text,
                        );
                    }
                }
            } else {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidHeader,
                    first.pos(1),
                    first.text,
                );
            }
            self.idx = 1;
        } else {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::MissingHeader,
                first.pos(1),
                first.text,
            );
        }

        let mut seen_header_keys: HashSet<String> = HashSet::new();
        let mut pending_comments: Vec<RawLine<'a>> = Vec::new();
        let mut post_header_standalone: Vec<Vec<RawLine<'a>>> = Vec::new();
        let mut saw_blank_after_header = false;

        while self.idx < self.lines.len() {
            let line = self.lines[self.idx];
            if line.text.is_empty() {
                if !pending_comments.is_empty() && saw_blank_after_header {
                    post_header_standalone.push(std::mem::take(&mut pending_comments));
                } else if !pending_comments.is_empty() {
                    header_end = pending_comments.last().unwrap().end_offset();
                    header_term = pending_comments.last().unwrap().terminator_len;
                    for c in pending_comments.drain(..) {
                        header.meta.trailing_comments.push(c.text.to_owned());
                    }
                }
                saw_blank_after_header = true;
                self.idx += 1;
                continue;
            }

            if line.text.starts_with('#') {
                pending_comments.push(line);
                self.idx += 1;
                continue;
            }

            if is_block_head(line.text) {
                break;
            }

            if is_conflict_marker(line.text) {
                self.idx += 1;
                continue;
            }

            if saw_blank_after_header {
                let is_header_field =
                    split_field_line(line.text).is_some_and(|(k, _)| is_valid_key(k));
                if !is_header_field {
                    break;
                }
                post_header_standalone.clear();
                saw_blank_after_header = false;
            }

            let attached: Vec<String> = pending_comments
                .drain(..)
                .map(|l| l.text.to_owned())
                .collect();
            self.parse_header_line(line, attached, &mut header, &mut seen_header_keys);
            header_end = line.end_offset();
            header_term = line.terminator_len;
            self.idx += 1;
        }

        if self.idx >= self.lines.len() && !saw_blank_after_header && !pending_comments.is_empty() {
            header_end = pending_comments.last().unwrap().end_offset();
            header_term = pending_comments.last().unwrap().terminator_len;
            for c in pending_comments.drain(..) {
                header.meta.trailing_comments.push(c.text.to_owned());
            }
        }

        for group in post_header_standalone {
            let span = span_of_lines(&group);
            blocks.push(HssBlock::Comment(StandaloneComment {
                lines: group.iter().map(|l| l.text.to_owned()).collect(),
                span,
                edited: false,
            }));
        }

        header.meta.span = SourceSpan {
            offset: header_start,
            length: header_end.saturating_sub(header_start),
            terminator_length: header_term,
        };

        while self.idx < self.lines.len() {
            let line = self.lines[self.idx];
            if line.text.is_empty() {
                if !pending_comments.is_empty() {
                    let span = span_of_lines(&pending_comments);
                    blocks.push(HssBlock::Comment(StandaloneComment {
                        lines: pending_comments.iter().map(|l| l.text.to_owned()).collect(),
                        span,
                        edited: false,
                    }));
                    pending_comments.clear();
                }
                self.idx += 1;
                continue;
            }
            if line.text.starts_with('#') {
                pending_comments.push(line);
                self.idx += 1;
                continue;
            }
            if is_conflict_marker(line.text) {
                self.idx += 1;
                continue;
            }

            if blocks.len() >= self.limits.max_blocks {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::BlockLimitExceeded {
                        limit: self.limits.max_blocks,
                    },
                    line.pos(1),
                    line.text,
                );
                break;
            }

            let leading = std::mem::take(&mut pending_comments);
            if let Some(block) = self.parse_block(leading) {
                blocks.push(block);
            }
        }

        if !pending_comments.is_empty() {
            let span = span_of_lines(&pending_comments);
            blocks.push(HssBlock::Comment(StandaloneComment {
                lines: pending_comments.iter().map(|l| l.text.to_owned()).collect(),
                span,
                edited: false,
            }));
        }

        let mut doc = HssDocument {
            source,
            encoding,
            version,
            read_only: Vec::new(),
            header,
            blocks,
        };

        self.validate_document(&mut doc);
        doc.read_only = std::mem::take(&mut self.read_only);
        doc
    }

    fn parse_header_line(
        &mut self,
        line: RawLine<'a>,
        attached_comments: Vec<String>,
        header: &mut HssHeader,
        seen: &mut HashSet<String>,
    ) {
        let Some((key, value_opt)) = split_field_line(line.text) else {
            if is_valid_key(line.text) {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::HeaderFlagNotAllowed {
                        key: line.text.to_owned(),
                    },
                    line.pos(1),
                    line.text,
                );
            } else {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::SyntaxError,
                    line.pos(1),
                    line.text,
                );
            }
            return;
        };

        if !is_valid_key(key) {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::SyntaxError,
                line.pos(1),
                line.text,
            );
            return;
        }

        if value_opt.is_none()
            && self
                .lines
                .get(self.idx + 1)
                .is_some_and(|next| next.text.starts_with("  "))
        {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::HeaderBodyNotAllowed {
                    key: key.to_owned(),
                },
                line.pos(1),
                line.text,
            );
            while self
                .lines
                .get(self.idx + 1)
                .is_some_and(|next| next.text.starts_with("  "))
            {
                self.idx += 1;
            }
            return;
        }

        let val = value_opt.unwrap_or("");
        if key.starts_with("x-") {
            header.meta.x_items.push(ExtraItem::Field {
                key: key.to_owned(),
                value: value_opt.map(ToOwned::to_owned),
                body: Vec::new(),
                comments: attached_comments,
            });
            return;
        }

        let repeatable = matches!(
            key,
            "requires" | "automation" | "export-step" | "font-file" | "graphic-file" | "include"
        );
        if repeatable {
            record_repeated_comments(&mut header.meta, key, attached_comments);
        } else {
            record_comments(&mut header.meta, key, attached_comments);
        }
        if !repeatable && !seen.insert(key.to_owned()) {
            self.push_diag(
                HssSeverity::Warning,
                HssDiagnosticKind::RepeatedKey {
                    key: key.to_owned(),
                },
                line.pos(1),
                line.text,
            );
            return;
        }

        match key {
            "requires" => {
                header.requires.push(val.to_owned());
                self.push_read_only(ReadOnlyReason::UnknownRequiredFeature(val.to_owned()));
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::UnknownRequiredFeature {
                        feature: val.to_owned(),
                    },
                    line.pos(1),
                    line.text,
                );
            }
            "seed" => match HssId::parse(val) {
                Ok(id) => header.seed = Some(id),
                Err(_) => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidId {
                        raw: val.to_owned(),
                    },
                    line.pos(7),
                    line.text,
                ),
            },
            "engine" => match val.parse::<u32>() {
                Ok(level) if level >= 1 => {
                    header.engine = level;
                    if level > CURRENT_ENGINE {
                        self.push_read_only(ReadOnlyReason::HigherEngine(level));
                        self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::UnsupportedEngine {
                                found: level,
                                max_supported: CURRENT_ENGINE,
                            },
                            line.pos(9),
                            line.text,
                        );
                    }
                }
                _ => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidNumber {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(9),
                    line.text,
                ),
            },
            "title" => header.title = Some(val.to_owned()),
            "original-script" => header.original_script = Some(val.to_owned()),
            "original-translation" => header.original_translation = Some(val.to_owned()),
            "original-editing" => header.original_editing = Some(val.to_owned()),
            "original-timing" => header.original_timing = Some(val.to_owned()),
            "synch-point" => header.synch_point = Some(val.to_owned()),
            "updated-by" => header.updated_by = Some(val.to_owned()),
            "update-details" => header.update_details = Some(val.to_owned()),
            "episode" => header.episode = Some(val.to_owned()),
            "language" => header.language = Some(val.to_owned()),
            "source-language" => header.source_language = Some(val.to_owned()),
            "playres" => match parse_u32_pair(val) {
                Some(pair) => header.playres = Some(pair),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(10),
                    line.text,
                ),
            },
            "layoutres" => match parse_u32_pair(val) {
                Some(pair) => header.layoutres = Some(pair),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(12),
                    line.text,
                ),
            },
            "wrap" => match val.parse::<u8>() {
                Ok(w) if w <= 3 => header.wrap = w,
                _ => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(7),
                    line.text,
                ),
            },
            "scaled-border" => match parse_yes_no(val) {
                Some(b) => header.scaled_border = b,
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(16),
                    line.text,
                ),
            },
            "ycbcr" => header.ycbcr = Some(val.to_owned()),
            "collisions" => match val {
                "normal" => header.collisions = Collisions::Normal,
                "reverse" => header.collisions = Collisions::Reverse,
                _ => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(13),
                    line.text,
                ),
            },
            "kerning" => match parse_yes_no(val) {
                Some(b) => header.kerning = Some(b),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(10),
                    line.text,
                ),
            },
            "timer" => match parse_hss_number(val) {
                Some(n) => header.timer = Some(n),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidNumber {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(8),
                    line.text,
                ),
            },
            "cps" => match parse_u32_pair(val) {
                Some(pair) => header.cps = Some(pair),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(6),
                    line.text,
                ),
            },
            "line-length" => match val.parse::<u32>() {
                Ok(n) => header.line_length = Some(n),
                Err(_) => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidNumber {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(14),
                    line.text,
                ),
            },
            "max-lines" => match val.parse::<u32>() {
                Ok(n) => header.max_lines = Some(n),
                Err(_) => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidNumber {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(12),
                    line.text,
                ),
            },
            "video" => header.video = Some(val.to_owned()),
            "audio" => header.audio = Some(val.to_owned()),
            "keyframes" => header.keyframes = Some(val.to_owned()),
            "timecodes" => header.timecodes = Some(val.to_owned()),
            "video-check" => match parse_video_check(val) {
                Some(vc) => header.video_check = Some(vc),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(14),
                    line.text,
                ),
            },
            "video-aspect" => match parse_hss_number(val) {
                Some(n) if n > 0.0 => header.video_aspect = Some(n),
                _ => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidNumber {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(15),
                    line.text,
                ),
            },
            "honya" => header.honya = Some(val.to_owned()),
            "automation" => header.automation.push(val.to_owned()),
            "export-step" => header.export_steps.push(val.to_owned()),
            "font-file" => match parse_hashed_file(val) {
                Some(hf) => header.font_files.push(hf),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(12),
                    line.text,
                ),
            },
            "graphic-file" => match parse_hashed_file(val) {
                Some(hf) => header.graphic_files.push(hf),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(15),
                    line.text,
                ),
            },
            "include" => match parse_include_spec(val) {
                Some(spec) => header.includes.push(spec),
                None => self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: key.to_owned(),
                        raw: val.to_owned(),
                    },
                    line.pos(10),
                    line.text,
                ),
            },
            _ => {
                header.meta.unknown_items.push(ExtraItem::Field {
                    key: key.to_owned(),
                    value: value_opt.map(ToOwned::to_owned),
                    body: Vec::new(),
                    comments: Vec::new(),
                });
                self.push_diag(
                    HssSeverity::Info,
                    HssDiagnosticKind::UnknownField {
                        key: key.to_owned(),
                    },
                    line.pos(1),
                    line.text,
                );
            }
        }
    }

    fn parse_block(&mut self, leading: Vec<RawLine<'a>>) -> Option<HssBlock> {
        let head_line = self.lines[self.idx];
        let block_start = leading.first().map_or(head_line.offset, |l| l.offset);
        let leading_comments: Vec<String> = leading.iter().map(|l| l.text.to_owned()).collect();
        self.idx += 1;

        let mut raw_items: Vec<RawLine<'a>> = Vec::new();
        let mut last_line = head_line;

        while self.idx < self.lines.len() {
            let line = self.lines[self.idx];
            if line.text.is_empty() {
                if self.next_nonempty_is_indented(self.idx + 1)
                    && raw_items.last().is_some_and(|prev| {
                        split_field_line(prev.text)
                            .is_some_and(|(k, v)| is_valid_key(k) && v.is_none())
                            || prev.text.starts_with("  ")
                            || prev.text.is_empty()
                    })
                {
                    raw_items.push(line);
                    self.idx += 1;
                    continue;
                }
                break;
            }
            if is_conflict_marker(line.text) {
                self.idx += 1;
                continue;
            }
            raw_items.push(line);
            last_line = line;
            self.idx += 1;
        }

        let span = SourceSpan {
            offset: block_start,
            length: last_line.end_offset().saturating_sub(block_start),
            terminator_length: last_line.terminator_len,
        };

        let mut meta = BlockMeta {
            span,
            edited: false,
            leading_comments,
            ..BlockMeta::default()
        };

        if let Some(rest) = head_line.text.strip_prefix('@') {
            return Some(self.parse_line_block(head_line, rest, &raw_items, meta));
        }

        if let Some((kind, label, title)) = parse_named_head(head_line.text) {
            return match kind {
                "karaoke" => {
                    Some(self.parse_karaoke_block(head_line, label, title, &raw_items, meta))
                }
                "style" => Some(self.parse_style_block(head_line, label, &raw_items, meta)),
                "group" => Some(self.parse_group_block(head_line, label, title, &raw_items, meta)),
                "note" => Some(self.parse_note_block(head_line, label, title, &raw_items, meta)),
                "edition" => Some(self.parse_edition_block(head_line, label, &raw_items, meta)),
                "chapter" => {
                    Some(self.parse_chapter_block(head_line, label, title, &raw_items, meta))
                }
                "template" => Some(self.parse_template_block(head_line, label, &raw_items, meta)),
                "graph" => Some(self.parse_graph_block(head_line, label, title, &raw_items, meta)),
                "effect" => {
                    Some(self.parse_effect_block(head_line, label, title, &raw_items, meta))
                }
                "motion" => Some(self.parse_motion_block(head_line, label, &raw_items, meta)),
                "change" => Some(self.parse_change_block(head_line, label, &raw_items, meta)),
                "mux" => Some(self.parse_mux_block(&raw_items, meta)),
                "mux-track" => Some(self.parse_mux_track_block(head_line, label, &raw_items, meta)),
                "mux-attachment" => {
                    Some(self.parse_mux_attachment_block(head_line, label, &raw_items, meta))
                }
                "plugin" => Some(self.parse_plugin_block(head_line, label, &raw_items, meta)),
                "ass" => Some(self.parse_ass_block(&raw_items, meta)),
                other => {
                    self.push_diag(
                        HssSeverity::Info,
                        HssDiagnosticKind::UnknownBlockKind {
                            kind: other.to_owned(),
                        },
                        head_line.pos(2),
                        head_line.text,
                    );
                    let parsed = self.parse_generic_items(&raw_items, &mut meta);
                    Some(HssBlock::Unknown(UnknownBlock {
                        kind: other.to_owned(),
                        label: label.map(ToOwned::to_owned),
                        title: title.map(ToOwned::to_owned),
                        items: parsed,
                        raw_lines: raw_items.iter().map(|l| l.text.to_owned()).collect(),
                        meta,
                    }))
                }
            };
        }

        self.push_diag(
            HssSeverity::Error,
            HssDiagnosticKind::SyntaxError,
            head_line.pos(1),
            head_line.text,
        );
        None
    }

    fn next_nonempty_is_indented(&self, mut pos: usize) -> bool {
        while pos < self.lines.len() {
            let t = self.lines[pos].text;
            if !t.is_empty() {
                return t.starts_with("  ");
            }
            pos += 1;
        }
        false
    }

    fn parse_id_or_fallback(&mut self, raw: &str, line: RawLine<'a>, col: usize) -> HssId {
        match HssId::parse(raw) {
            Ok(id) => id,
            Err(_) => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidId {
                        raw: raw.to_owned(),
                    },
                    line.pos(col),
                    line.text,
                );
                HssId::parse("aaaaaaaa").expect("valid fallback id")
            }
        }
    }

    fn parse_time_or_zero(
        &mut self,
        raw: &str,
        allow_negative: bool,
        line: RawLine<'a>,
        col: usize,
    ) -> DocumentTime {
        match parse_hss_time(raw, allow_negative) {
            Ok(t) => t,
            Err(crate::time::TimeParseError::NegativeNotAllowed) => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::NegativeTimeNotAllowed {
                        raw: raw.to_owned(),
                    },
                    line.pos(col),
                    line.text,
                );
                DocumentTime::from_microseconds(0)
            }
            Err(_) => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidTime {
                        raw: raw.to_owned(),
                    },
                    line.pos(col),
                    line.text,
                );
                DocumentTime::from_microseconds(0)
            }
        }
    }

    fn collect_block_items(
        &mut self,
        raw_items: &[RawLine<'a>],
        meta: &mut BlockMeta,
    ) -> Vec<ParsedBlockItem<'a>> {
        let mut items = Vec::new();
        let mut pending_comments: Vec<String> = Vec::new();
        let mut i = 0usize;

        while i < raw_items.len() {
            if items.len() >= self.limits.max_fields_per_block {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::FieldLimitExceeded {
                        limit: self.limits.max_fields_per_block,
                    },
                    raw_items[i].pos(1),
                    raw_items[i].text,
                );
                break;
            }
            let line = raw_items[i];
            if line.text.starts_with('#') {
                pending_comments.push(line.text.to_owned());
                i += 1;
                continue;
            }
            if let Some(rest) = line.text.strip_prefix("> ") {
                items.push(ParsedBlockItem::TextLine {
                    text: rest.to_owned(),
                    line,
                    comments: std::mem::take(&mut pending_comments),
                });
                i += 1;
                continue;
            }
            if line.text == ">" {
                items.push(ParsedBlockItem::TextLine {
                    text: String::new(),
                    line,
                    comments: std::mem::take(&mut pending_comments),
                });
                i += 1;
                continue;
            }
            if let Some(rest) = line.text.strip_prefix("~ ") {
                let mut sub = Vec::new();
                i += 1;
                while i < raw_items.len() && raw_items[i].text.starts_with("  ") {
                    sub.push(raw_items[i]);
                    i += 1;
                }
                items.push(ParsedBlockItem::Syllable {
                    rest,
                    line,
                    sub_lines: sub,
                    comments: std::mem::take(&mut pending_comments),
                });
                continue;
            }
            if line.text == "/" {
                items.push(ParsedBlockItem::WordBreak {
                    line,
                    comments: std::mem::take(&mut pending_comments),
                });
                i += 1;
                continue;
            }
            if let Some((key, value_opt)) = split_field_line(line.text) {
                if !is_valid_key(key) {
                    self.push_diag(
                        HssSeverity::Error,
                        HssDiagnosticKind::SyntaxError,
                        line.pos(1),
                        line.text,
                    );
                    i += 1;
                    continue;
                }
                let mut body = Vec::new();
                if value_opt.is_none() {
                    let mut j = i + 1;
                    while j < raw_items.len() {
                        let next = raw_items[j];
                        if let Some(stripped) = next.text.strip_prefix("  ") {
                            if body.len() >= self.limits.max_body_lines {
                                self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::BodyLineLimitExceeded {
                                        limit: self.limits.max_body_lines,
                                    },
                                    next.pos(1),
                                    next.text,
                                );
                                break;
                            }
                            body.push(stripped.to_owned());
                            j += 1;
                        } else if next.text.is_empty() {
                            let mut look = j + 1;
                            while look < raw_items.len() && raw_items[look].text.is_empty() {
                                look += 1;
                            }
                            if look < raw_items.len() && raw_items[look].text.starts_with("  ") {
                                if body.len() >= self.limits.max_body_lines {
                                    self.push_diag(
                                        HssSeverity::Error,
                                        HssDiagnosticKind::BodyLineLimitExceeded {
                                            limit: self.limits.max_body_lines,
                                        },
                                        next.pos(1),
                                        next.text,
                                    );
                                    break;
                                }
                                body.push(String::new());
                                j += 1;
                            } else {
                                break;
                            }
                        } else {
                            break;
                        }
                    }
                    i = j;
                } else {
                    i += 1;
                }
                items.push(ParsedBlockItem::Field {
                    key,
                    value: value_opt.map(ToOwned::to_owned),
                    body,
                    line,
                    comments: std::mem::take(&mut pending_comments),
                });
                continue;
            }
            if is_valid_key(line.text) {
                items.push(ParsedBlockItem::Flag {
                    key: line.text,
                    line,
                    comments: std::mem::take(&mut pending_comments),
                });
                i += 1;
                continue;
            }

            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::SyntaxError,
                line.pos(1),
                line.text,
            );
            i += 1;
        }

        if !pending_comments.is_empty() {
            meta.trailing_comments.extend(pending_comments);
        }
        items
    }

    fn parse_generic_items(
        &mut self,
        raw_items: &[RawLine<'a>],
        meta: &mut BlockMeta,
    ) -> Vec<ExtraItem> {
        let items = self.collect_block_items(raw_items, meta);
        let mut out = Vec::new();
        for item in items {
            match item {
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    comments,
                    ..
                } => out.push(ExtraItem::Field {
                    key: key.to_owned(),
                    value,
                    body,
                    comments,
                }),
                ParsedBlockItem::Flag { key, comments, .. } => out.push(ExtraItem::Flag {
                    key: key.to_owned(),
                    comments,
                }),
                ParsedBlockItem::TextLine { line, .. }
                | ParsedBlockItem::Syllable { line, .. }
                | ParsedBlockItem::WordBreak { line, .. } => {
                    self.push_diag(
                        HssSeverity::Error,
                        HssDiagnosticKind::SyntaxError,
                        line.pos(1),
                        line.text,
                    );
                }
            }
        }
        out
    }

    fn handle_extension_or_unknown(&mut self, item: ParsedBlockItem<'a>, meta: &mut BlockMeta) {
        match item {
            ParsedBlockItem::Field {
                key,
                value,
                body,
                line,
                comments,
            } => {
                if key.starts_with("x-") {
                    meta.x_items.push(ExtraItem::Field {
                        key: key.to_owned(),
                        value,
                        body,
                        comments,
                    });
                } else {
                    meta.unknown_items.push(ExtraItem::Field {
                        key: key.to_owned(),
                        value,
                        body,
                        comments,
                    });
                    self.push_diag(
                        HssSeverity::Info,
                        HssDiagnosticKind::UnknownField {
                            key: key.to_owned(),
                        },
                        line.pos(1),
                        line.text,
                    );
                }
            }
            ParsedBlockItem::Flag {
                key,
                line,
                comments,
            } => {
                if key.starts_with("x-") {
                    meta.x_items.push(ExtraItem::Flag {
                        key: key.to_owned(),
                        comments,
                    });
                } else {
                    meta.unknown_items.push(ExtraItem::Flag {
                        key: key.to_owned(),
                        comments,
                    });
                    self.push_diag(
                        HssSeverity::Info,
                        HssDiagnosticKind::UnknownFlag {
                            flag: key.to_owned(),
                        },
                        line.pos(1),
                        line.text,
                    );
                }
            }
            ParsedBlockItem::TextLine { line, .. }
            | ParsedBlockItem::Syllable { line, .. }
            | ParsedBlockItem::WordBreak { line, .. } => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::SyntaxError,
                    line.pos(1),
                    line.text,
                );
            }
        }
    }

    fn parse_line_block(
        &mut self,
        head_line: RawLine<'a>,
        rest: &str,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let mut parts = rest.split(' ');
        let raw_id = parts.next().unwrap_or("");
        let raw_start = parts.next().unwrap_or("");
        let raw_end = parts.next().unwrap_or("");
        if parts.next().is_some() || raw_id.is_empty() || raw_start.is_empty() || raw_end.is_empty()
        {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::SyntaxError,
                head_line.pos(1),
                head_line.text,
            );
        }
        let id = self.parse_id_or_fallback(raw_id, head_line, 2);
        let start = self.parse_time_or_zero(raw_start, false, head_line, 3 + raw_id.len());
        let end = self.parse_time_or_zero(
            raw_end,
            false,
            head_line,
            4 + raw_id.len() + raw_start.len(),
        );

        let mut block = LineBlock {
            id,
            start,
            end,
            style: String::new(),
            layer: 0,
            actor: String::new(),
            speaker: None,
            effect: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            group: None,
            comment: false,
            bookmark: false,
            hidden: false,
            forced: false,
            sound: false,
            status: None,
            origin: None,
            source: None,
            run_order: None,
            plane: None,
            motion_set: None,
            motion_original: None,
            text_format: None,
            text: String::new(),
            meta: BlockMeta::default(),
        };

        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        let mut text_count = 0usize;
        let item_count = items.len();

        for (idx, item) in items.into_iter().enumerate() {
            match item {
                ParsedBlockItem::TextLine {
                    text,
                    line,
                    comments,
                } => {
                    if !comments.is_empty() {
                        meta.field_comments.push((">".to_owned(), comments));
                    }
                    text_count += 1;
                    if text_count == 1 {
                        block.text = text;
                    } else {
                        self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::LineMultipleText,
                            line.pos(1),
                            line.text,
                        );
                    }
                    if idx + 1 != item_count {
                        self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::LineTextNotLast,
                            line.pos(1),
                            line.text,
                        );
                    }
                }
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => {
                    if !comments.is_empty()
                        && matches!(key, "comment" | "bookmark" | "hidden" | "forced" | "sound")
                    {
                        meta.field_comments.push((key.to_owned(), comments.clone()));
                    }
                    match key {
                        "comment" => block.comment = true,
                        "bookmark" => block.bookmark = true,
                        "hidden" => block.hidden = true,
                        "forced" => block.forced = true,
                        "sound" => block.sound = true,
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Flag {
                                key,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "style" => {
                            record_comments(&mut meta, key, comments);
                            block.style = val.to_owned();
                        }
                        "layer" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<i64>() {
                                Ok(n) => block.layer = n,
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "actor" => {
                            record_comments(&mut meta, key, comments);
                            block.actor = val.to_owned();
                        }
                        "speaker" => {
                            record_comments(&mut meta, key, comments);
                            block.speaker = Some(val.to_owned());
                        }
                        "effect" => {
                            record_comments(&mut meta, key, comments);
                            block.effect = val.to_owned();
                        }
                        "margins" => {
                            record_comments(&mut meta, key, comments);
                            match parse_i64_triple(val) {
                                Some((l, r, v)) => {
                                    block.margin_left = l;
                                    block.margin_right = r;
                                    block.margin_vertical = v;
                                }
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "group" => {
                            record_comments(&mut meta, key, comments);
                            match HssId::parse(val) {
                                Ok(gid) => block.group = Some(gid),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidId {
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "status" => {
                            record_comments(&mut meta, key, comments);
                            match LineStatus::parse(val) {
                                Some(st) => block.status = Some(st),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "origin" => {
                            record_comments(&mut meta, key, comments);
                            match LineOrigin::parse(val) {
                                Some(or) => block.origin = Some(or),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "source" => {
                            record_comments(&mut meta, key, comments);
                            block.source = Some(val.to_owned());
                        }
                        "run-order" => {
                            record_comments(&mut meta, key, comments);
                            block.run_order = Some(val.to_owned());
                        }
                        "plane" => {
                            record_comments(&mut meta, key, comments);
                            block.plane = Some(val.to_owned());
                        }
                        "motion-set" => {
                            record_comments(&mut meta, key, comments);
                            block.motion_set = Some(val.to_owned());
                        }
                        "motion-original" => {
                            record_comments(&mut meta, key, comments);
                            block.motion_original = Some(val.to_owned());
                        }
                        "text-format" => {
                            record_comments(&mut meta, key, comments);
                            if val != "ass" {
                                self.push_read_only(ReadOnlyReason::UnsupportedTextFormat(
                                    val.to_owned(),
                                ));
                                self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::UnsupportedTextFormat {
                                        format: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                );
                            }
                            block.text_format = Some(val.to_owned());
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }

        if text_count == 0 {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::LineMissingText,
                head_line.pos(1),
                head_line.text,
            );
        }
        if !seen.contains("style") {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::MissingRequiredField {
                    key: "style".to_owned(),
                },
                head_line.pos(1),
                head_line.text,
            );
        }
        block.meta = meta;
        HssBlock::Line(block)
    }

    fn parse_style_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let name = match label {
            Some(n) if !n.is_empty() => n.to_owned(),
            _ => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::SyntaxError,
                    head_line.pos(1),
                    head_line.text,
                );
                String::new()
            }
        };
        let mut style = StyleBlock::new(name, 0.0, String::new());
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();

        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key: "vertical",
                    comments,
                    ..
                } => {
                    record_comments(&mut meta, "vertical", comments);
                    style.vertical = true;
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "font" => {
                            record_comments(&mut meta, key, comments);
                            match val.split_once(' ') {
                                Some((sz, fam)) if !fam.is_empty() => match parse_hss_number(sz) {
                                    Some(n) => {
                                        style.font_size = n;
                                        style.font_name = fam.to_owned();
                                    }
                                    None => self.push_diag(
                                        HssSeverity::Error,
                                        HssDiagnosticKind::InvalidNumber {
                                            key: key.to_owned(),
                                            raw: sz.to_owned(),
                                        },
                                        line.pos(1),
                                        line.text,
                                    ),
                                },
                                _ => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "colours" => {
                            record_comments(&mut meta, key, comments);
                            let cols: Vec<&str> = val.split(' ').collect();
                            if cols.len() == 4
                                && let (Some(c0), Some(c1), Some(c2), Some(c3)) = (
                                    canonical_ass_colour(cols[0]),
                                    canonical_ass_colour(cols[1]),
                                    canonical_ass_colour(cols[2]),
                                    canonical_ass_colour(cols[3]),
                                )
                            {
                                style.primary_colour = c0;
                                style.secondary_colour = c1;
                                style.outline_colour = c2;
                                style.back_colour = c3;
                            } else {
                                self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidColour {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                );
                            }
                        }
                        "face" => {
                            record_comments(&mut meta, key, comments);
                            for tok in val.split(' ').filter(|t| !t.is_empty()) {
                                match tok {
                                    "bold" => style.bold = true,
                                    "italic" => style.italic = true,
                                    "underline" => style.underline = true,
                                    "strikeout" => style.strikeout = true,
                                    _ => self.push_diag(
                                        HssSeverity::Error,
                                        HssDiagnosticKind::InvalidFieldValue {
                                            key: key.to_owned(),
                                            raw: tok.to_owned(),
                                        },
                                        line.pos(1),
                                        line.text,
                                    ),
                                }
                            }
                        }
                        "weight" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<i32>() {
                                Ok(w) => style.weight = Some(w),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "scale" => {
                            record_comments(&mut meta, key, comments);
                            match parse_f64_pair(val) {
                                Some((x, y)) => {
                                    style.scale_x = x;
                                    style.scale_y = y;
                                }
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "spacing" => {
                            record_comments(&mut meta, key, comments);
                            match parse_hss_number(val) {
                                Some(n) => style.spacing = n,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "angle" => {
                            record_comments(&mut meta, key, comments);
                            match parse_hss_number(val) {
                                Some(n) => style.angle = n,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "border" => {
                            record_comments(&mut meta, key, comments);
                            let parts: Vec<&str> = val.split(' ').collect();
                            if parts.len() == 3
                                && let (Ok(bs), Some(o), Some(s)) = (
                                    parts[0].parse::<i32>(),
                                    parse_hss_number(parts[1]),
                                    parse_hss_number(parts[2]),
                                )
                            {
                                style.border_style = bs;
                                style.outline = o;
                                style.shadow = s;
                            } else {
                                self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                );
                            }
                        }
                        "align" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<u8>() {
                                Ok(a) if (1..=9).contains(&a) => style.align = a,
                                _ => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "margins" => {
                            record_comments(&mut meta, key, comments);
                            match parse_i64_triple(val) {
                                Some((l, r, v)) => {
                                    style.margin_left = l;
                                    style.margin_right = r;
                                    style.margin_vertical = v;
                                }
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "encoding" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<i32>() {
                                Ok(e) => style.encoding = e,
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "srv3" => {
                            record_comments(&mut meta, key, comments);
                            style.srv3 = Some(val.to_owned());
                        }
                        "direction" => {
                            record_comments(&mut meta, key, comments);
                            match val {
                                "auto" => style.direction = TextDirection::Auto,
                                "ltr" => style.direction = TextDirection::Ltr,
                                "rtl" => style.direction = TextDirection::Rtl,
                                _ => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }

        if !seen.contains("font") {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::MissingRequiredField {
                    key: "font".to_owned(),
                },
                head_line.pos(1),
                head_line.text,
            );
        }
        style.meta = meta;
        HssBlock::Style(style)
    }

    fn parse_group_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        title: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 8);
        let mut group = GroupBlock {
            id,
            name: title.unwrap_or("").to_owned(),
            parent: None,
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Field {
                    key: "parent",
                    value,
                    line,
                    comments,
                    ..
                } => {
                    if !seen.insert("parent".to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: "parent".to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    record_comments(&mut meta, "parent", comments);
                    let val = value.as_deref().unwrap_or("");
                    match HssId::parse(val) {
                        Ok(pid) => group.parent = Some(pid),
                        Err(_) => self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::InvalidId {
                                raw: val.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        group.meta = meta;
        HssBlock::Group(group)
    }

    fn parse_karaoke_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        title: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 10);
        let times: Vec<&str> = title
            .unwrap_or("")
            .split(' ')
            .filter(|s| !s.is_empty())
            .collect();
        if times.len() != 2 {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::SyntaxError,
                head_line.pos(1),
                head_line.text,
            );
        }
        let start =
            self.parse_time_or_zero(times.first().copied().unwrap_or(""), false, head_line, 1);
        let end = self.parse_time_or_zero(times.get(1).copied().unwrap_or(""), false, head_line, 1);

        let mut block = KaraokeBlock {
            id,
            start,
            end,
            style: String::new(),
            layer: 0,
            actor: String::new(),
            effect: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            group: None,
            comment: false,
            tag: KaraokeTag::K,
            syllables: Vec::new(),
            kanji_style: None,
            kanji: Vec::new(),
            kanji_skip: false,
            translation_style: None,
            translation: None,
            meta: BlockMeta::default(),
        };

        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        let mut prev_offset: Option<u64> = None;
        let duration_cs = (end.microseconds() - start.microseconds()).max(0) as u64 / 10_000;

        for item in items {
            match item {
                ParsedBlockItem::Syllable {
                    rest,
                    line,
                    sub_lines,
                    comments,
                } => {
                    let (off_str, syl_text) = match rest.split_once(' ') {
                        Some((o, t)) => (o, t),
                        None => (rest, ""),
                    };
                    let offset_cs = match off_str.parse::<u64>() {
                        Ok(o) => o,
                        Err(_) => {
                            self.push_diag(
                                HssSeverity::Error,
                                HssDiagnosticKind::InvalidNumber {
                                    key: "~".to_owned(),
                                    raw: off_str.to_owned(),
                                },
                                line.pos(3),
                                line.text,
                            );
                            0
                        }
                    };
                    if let Some(prev) = prev_offset
                        && offset_cs < prev
                    {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::SyllableOrderDecreasing,
                            line.pos(1),
                            line.text,
                        );
                    }
                    prev_offset = Some(offset_cs);
                    if offset_cs > duration_cs && end.microseconds() >= start.microseconds() {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::SyllablePastBlockEnd,
                            line.pos(1),
                            line.text,
                        );
                    }
                    let mut highlights = Vec::new();
                    let mut fx = None;
                    let mut extra_fields = Vec::new();
                    for sub in sub_lines {
                        let inner = sub.text.strip_prefix("  ").unwrap_or(sub.text);
                        if let Some(hl_rest) = inner.strip_prefix("+ ") {
                            let (h_off, h_read) = match hl_rest.split_once(' ') {
                                Some((o, r)) => (o, r.strip_prefix('|').map(ToOwned::to_owned)),
                                None => (hl_rest, None),
                            };
                            match h_off.parse::<u64>() {
                                Ok(o) => highlights.push(KaraokeHighlight {
                                    offset_cs: o,
                                    reading: h_read,
                                }),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: "+".to_owned(),
                                        raw: h_off.to_owned(),
                                    },
                                    sub.pos(5),
                                    sub.text,
                                ),
                            }
                        } else if let Some((sk, sv)) = split_field_line(inner) {
                            let v = sv.unwrap_or("").to_owned();
                            if sk == "fx" {
                                fx = Some(v);
                            } else {
                                extra_fields.push((sk.to_owned(), v));
                            }
                        } else {
                            self.push_diag(
                                HssSeverity::Error,
                                HssDiagnosticKind::SyntaxError,
                                sub.pos(1),
                                sub.text,
                            );
                        }
                    }
                    block.syllables.push(KaraokeSyllable {
                        offset_cs,
                        text: syl_text.to_owned(),
                        highlights,
                        fx,
                        word_break_after: false,
                        extra_fields,
                        leading_comments: comments,
                        word_break_comments: Vec::new(),
                    });
                }
                ParsedBlockItem::WordBreak { line, comments } => {
                    if let Some(last) = block.syllables.last_mut() {
                        last.word_break_after = true;
                        last.word_break_comments = comments;
                    } else {
                        self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::SyntaxError,
                            line.pos(1),
                            line.text,
                        );
                    }
                }
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => match key {
                    "comment" => {
                        record_comments(&mut meta, key, comments);
                        block.comment = true;
                    }
                    "kanji-skip" => {
                        record_comments(&mut meta, key, comments);
                        block.kanji_skip = true;
                    }
                    _ => self.handle_extension_or_unknown(
                        ParsedBlockItem::Flag {
                            key,
                            line,
                            comments,
                        },
                        &mut meta,
                    ),
                },
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "style" => {
                            record_comments(&mut meta, key, comments);
                            block.style = val.to_owned();
                        }
                        "layer" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<i64>() {
                                Ok(n) => block.layer = n,
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "actor" => {
                            record_comments(&mut meta, key, comments);
                            block.actor = val.to_owned();
                        }
                        "effect" => {
                            record_comments(&mut meta, key, comments);
                            block.effect = val.to_owned();
                        }
                        "margins" => {
                            record_comments(&mut meta, key, comments);
                            match parse_i64_triple(val) {
                                Some((l, r, v)) => {
                                    block.margin_left = l;
                                    block.margin_right = r;
                                    block.margin_vertical = v;
                                }
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "group" => {
                            record_comments(&mut meta, key, comments);
                            match HssId::parse(val) {
                                Ok(gid) => block.group = Some(gid),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidId {
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "tag" => {
                            record_comments(&mut meta, key, comments);
                            match KaraokeTag::parse(val) {
                                Some(t) => block.tag = t,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "kanji-style" => {
                            record_comments(&mut meta, key, comments);
                            block.kanji_style = Some(val.to_owned());
                        }
                        "kanji" => {
                            record_comments(&mut meta, key, comments);
                            for kline in body {
                                let (count, text) = kline.split_once(' ').unwrap_or((&kline, ""));
                                match count.parse::<u32>() {
                                    Ok(syllable_count) => block.kanji.push(KanjiGroup {
                                        syllable_count,
                                        text: text.to_owned(),
                                    }),
                                    Err(_) => self.push_diag(
                                        HssSeverity::Error,
                                        HssDiagnosticKind::InvalidNumber {
                                            key: "kanji".to_owned(),
                                            raw: count.to_owned(),
                                        },
                                        line.pos(1),
                                        &kline,
                                    ),
                                }
                            }
                        }
                        "translation-style" => {
                            record_comments(&mut meta, key, comments);
                            block.translation_style = Some(val.to_owned());
                        }
                        "translation" => {
                            record_comments(&mut meta, key, comments);
                            block.translation = Some(val.to_owned());
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }

        if !seen.contains("style") {
            self.push_diag(
                HssSeverity::Error,
                HssDiagnosticKind::MissingRequiredField {
                    key: "style".to_owned(),
                },
                head_line.pos(1),
                head_line.text,
            );
        }
        block.meta = meta;
        HssBlock::Karaoke(block)
    }

    fn parse_note_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        title: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 7);
        let time = title
            .filter(|t| !t.is_empty())
            .map(|t| self.parse_time_or_zero(t, false, head_line, 1));
        let mut note = NoteBlock {
            id,
            time,
            line: None,
            kind: NoteKind::Note,
            section: None,
            author: None,
            done: false,
            text_lines: Vec::new(),
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::TextLine { text, comments, .. } => {
                    if !comments.is_empty() {
                        meta.field_comments.push((">".to_owned(), comments));
                    }
                    note.text_lines.push(text);
                }
                ParsedBlockItem::Flag {
                    key: "done",
                    comments,
                    ..
                } => {
                    record_comments(&mut meta, "done", comments);
                    note.done = true;
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "line" => {
                            record_comments(&mut meta, key, comments);
                            match HssId::parse(val) {
                                Ok(lid) => note.line = Some(lid),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidId {
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "kind" => {
                            record_comments(&mut meta, key, comments);
                            match NoteKind::parse(val) {
                                Some(k) => note.kind = k,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "section" => {
                            record_comments(&mut meta, key, comments);
                            note.section = Some(val.to_owned());
                        }
                        "author" => {
                            record_comments(&mut meta, key, comments);
                            note.author = Some(val.to_owned());
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        note.meta = meta;
        HssBlock::Note(note)
    }

    fn parse_edition_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 10);
        let mut ed = EditionBlock {
            id,
            name: None,
            localized_names: Vec::new(),
            default: false,
            hidden: false,
            ordered: false,
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => match key {
                    "default" => {
                        record_comments(&mut meta, key, comments);
                        ed.default = true;
                    }
                    "hidden" => {
                        record_comments(&mut meta, key, comments);
                        ed.hidden = true;
                    }
                    "ordered" => {
                        record_comments(&mut meta, key, comments);
                        ed.ordered = true;
                    }
                    _ => self.handle_extension_or_unknown(
                        ParsedBlockItem::Flag {
                            key,
                            line,
                            comments,
                        },
                        &mut meta,
                    ),
                },
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key == "name" {
                        if !seen.insert(key.to_owned()) {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::RepeatedKey {
                                    key: key.to_owned(),
                                },
                                line.pos(1),
                                line.text,
                            );
                            continue;
                        }
                        record_comments(&mut meta, key, comments);
                        ed.name = Some(value.unwrap_or_default());
                    } else if let Some(lang) = key.strip_prefix("name.") {
                        if !seen.insert(key.to_owned()) {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::RepeatedKey {
                                    key: key.to_owned(),
                                },
                                line.pos(1),
                                line.text,
                            );
                            continue;
                        }
                        record_comments(&mut meta, key, comments);
                        ed.localized_names
                            .push((lang.to_owned(), value.unwrap_or_default()));
                    } else {
                        self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        );
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        ed.meta = meta;
        HssBlock::Edition(ed)
    }

    fn parse_chapter_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        title: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 10);
        let start = self.parse_time_or_zero(title.unwrap_or(""), false, head_line, 1);
        let mut ch = ChapterBlock {
            id,
            start,
            name: None,
            localized_names: Vec::new(),
            end: None,
            parent: None,
            hidden: false,
            disabled: false,
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => match key {
                    "hidden" => {
                        record_comments(&mut meta, key, comments);
                        ch.hidden = true;
                    }
                    "disabled" => {
                        record_comments(&mut meta, key, comments);
                        ch.disabled = true;
                    }
                    _ => self.handle_extension_or_unknown(
                        ParsedBlockItem::Flag {
                            key,
                            line,
                            comments,
                        },
                        &mut meta,
                    ),
                },
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    if key == "name" {
                        record_comments(&mut meta, key, comments);
                        ch.name = Some(val.to_owned());
                    } else if let Some(lang) = key.strip_prefix("name.") {
                        record_comments(&mut meta, key, comments);
                        ch.localized_names.push((lang.to_owned(), val.to_owned()));
                    } else if key == "end" {
                        record_comments(&mut meta, key, comments);
                        ch.end = Some(self.parse_time_or_zero(val, false, line, 6));
                    } else if key == "parent" {
                        record_comments(&mut meta, key, comments);
                        match HssId::parse(val) {
                            Ok(pid) => ch.parent = Some(pid),
                            Err(_) => self.push_diag(
                                HssSeverity::Error,
                                HssDiagnosticKind::InvalidId {
                                    raw: val.to_owned(),
                                },
                                line.pos(1),
                                line.text,
                            ),
                        }
                    } else {
                        self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        );
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        ch.meta = meta;
        HssBlock::Chapter(ch)
    }

    fn parse_template_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 11);
        let mut tpl = TemplateBlock {
            id,
            kind: TemplateKind::Template,
            class: TemplateClass::Syl,
            name: None,
            templater: TemplaterKind::Aegisub,
            styles: Vec::new(),
            all: false,
            actors: Vec::new(),
            fx: None,
            fxgroup: None,
            if_cond: None,
            unless_cond: None,
            keeptags: false,
            notext: false,
            noblank: false,
            multi: false,
            char_flag: false,
            nok0: false,
            keepspace: false,
            nomerge: false,
            prefix: false,
            loops: Vec::new(),
            layer: 0,
            seed: None,
            extra: None,
            body: Vec::new(),
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => match key {
                    "all" => {
                        record_comments(&mut meta, key, comments);
                        tpl.all = true;
                    }
                    "keeptags" => {
                        record_comments(&mut meta, key, comments);
                        tpl.keeptags = true;
                    }
                    "notext" => {
                        record_comments(&mut meta, key, comments);
                        tpl.notext = true;
                    }
                    "noblank" => {
                        record_comments(&mut meta, key, comments);
                        tpl.noblank = true;
                    }
                    "multi" => {
                        record_comments(&mut meta, key, comments);
                        tpl.multi = true;
                    }
                    "char" => {
                        record_comments(&mut meta, key, comments);
                        tpl.char_flag = true;
                    }
                    "nok0" => {
                        record_comments(&mut meta, key, comments);
                        tpl.nok0 = true;
                    }
                    "keepspace" => {
                        record_comments(&mut meta, key, comments);
                        tpl.keepspace = true;
                    }
                    "nomerge" => {
                        record_comments(&mut meta, key, comments);
                        tpl.nomerge = true;
                    }
                    "prefix" => {
                        record_comments(&mut meta, key, comments);
                        tpl.prefix = true;
                    }
                    _ => self.handle_extension_or_unknown(
                        ParsedBlockItem::Flag {
                            key,
                            line,
                            comments,
                        },
                        &mut meta,
                    ),
                },
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    let repeatable = matches!(key, "style" | "actor" | "loop");
                    if !repeatable && !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "kind" => {
                            record_comments(&mut meta, key, comments);
                            match TemplateKind::parse(val) {
                                Some(k) => tpl.kind = k,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "class" => {
                            record_comments(&mut meta, key, comments);
                            match TemplateClass::parse(val) {
                                Some(c) => tpl.class = c,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "name" => {
                            record_comments(&mut meta, key, comments);
                            tpl.name = Some(val.to_owned());
                        }
                        "templater" => {
                            record_comments(&mut meta, key, comments);
                            match TemplaterKind::parse(val) {
                                Some(t) => tpl.templater = t,
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "style" => {
                            record_repeated_comments(&mut meta, key, comments);
                            tpl.styles.push(val.to_owned());
                        }
                        "actor" => {
                            record_repeated_comments(&mut meta, key, comments);
                            tpl.actors.push(val.to_owned());
                        }
                        "fx" => {
                            record_comments(&mut meta, key, comments);
                            tpl.fx = Some(val.to_owned());
                        }
                        "fxgroup" => {
                            record_comments(&mut meta, key, comments);
                            tpl.fxgroup = Some(val.to_owned());
                        }
                        "if" => {
                            record_comments(&mut meta, key, comments);
                            tpl.if_cond = Some(val.to_owned());
                        }
                        "unless" => {
                            record_comments(&mut meta, key, comments);
                            tpl.unless_cond = Some(val.to_owned());
                        }
                        "loop" => {
                            record_repeated_comments(&mut meta, key, comments);
                            match parse_template_loop(val) {
                                Some(lp) => tpl.loops.push(lp),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "layer" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<i64>() {
                                Ok(n) => tpl.layer = n,
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "seed" => {
                            record_comments(&mut meta, key, comments);
                            match HssId::parse(val) {
                                Ok(s) => tpl.seed = Some(s),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidId {
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "extra" => {
                            record_comments(&mut meta, key, comments);
                            tpl.extra = Some(val.to_owned());
                        }
                        "body" => {
                            record_comments(&mut meta, key, comments);
                            if let Some(v) = value {
                                tpl.body = vec![v];
                            } else {
                                tpl.body = body;
                            }
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        tpl.meta = meta;
        HssBlock::Template(tpl)
    }

    fn parse_graph_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        title: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 8);
        let mut graph = GraphBlock {
            id,
            name: title.unwrap_or("").to_owned(),
            style: None,
            seed: None,
            body: Vec::new(),
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "style" => {
                            record_comments(&mut meta, key, comments);
                            graph.style = Some(val.to_owned());
                        }
                        "seed" => {
                            record_comments(&mut meta, key, comments);
                            match HssId::parse(val) {
                                Ok(s) => graph.seed = Some(s),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidId {
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "body" => {
                            record_comments(&mut meta, key, comments);
                            if let Some(v) = value {
                                graph.body = vec![v];
                            } else {
                                graph.body = body;
                            }
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        graph.meta = meta;
        HssBlock::Graph(graph)
    }

    fn parse_effect_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        title: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 9);
        let kind = EffectKind::parse(title.unwrap_or(""));
        let mut eff = EffectBlock {
            id,
            kind,
            sources: Vec::new(),
            seed: None,
            items: Vec::new(),
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Field {
                    key: "source",
                    value,
                    line,
                    comments,
                    ..
                } => {
                    record_repeated_comments(&mut meta, "source", comments);
                    let val = value.as_deref().unwrap_or("");
                    match HssId::parse(val) {
                        Ok(sid) => eff.sources.push(sid),
                        Err(_) => self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::InvalidId {
                                raw: val.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        ),
                    }
                }
                ParsedBlockItem::Field {
                    key: "seed",
                    value,
                    line,
                    comments,
                    ..
                } => {
                    if !seen.insert("seed".to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: "seed".to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    record_comments(&mut meta, "seed", comments);
                    let val = value.as_deref().unwrap_or("");
                    match HssId::parse(val) {
                        Ok(s) => eff.seed = Some(s),
                        Err(_) => self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::InvalidId {
                                raw: val.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        ),
                    }
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    comments,
                    ..
                } if key.starts_with("x-") => {
                    meta.x_items.push(ExtraItem::Field {
                        key: key.to_owned(),
                        value,
                        body,
                        comments,
                    });
                }
                ParsedBlockItem::Flag { key, comments, .. } if key.starts_with("x-") => {
                    meta.x_items.push(ExtraItem::Flag {
                        key: key.to_owned(),
                        comments,
                    });
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if is_known_effect_field(&eff.kind, key) {
                        eff.items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                    } else {
                        self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        );
                    }
                }
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => {
                    if is_known_effect_flag(&eff.kind, key) {
                        eff.items.push(ExtraItem::Flag {
                            key: key.to_owned(),
                            comments,
                        });
                    } else {
                        self.handle_extension_or_unknown(
                            ParsedBlockItem::Flag {
                                key,
                                line,
                                comments,
                            },
                            &mut meta,
                        );
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        eff.meta = meta;
        HssBlock::Effect(eff)
    }

    fn parse_motion_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let id = self.parse_id_or_fallback(label.unwrap_or(""), head_line, 9);
        let mut motion = MotionBlock {
            id,
            sources: Vec::new(),
            fps: None,
            size: None,
            frames: None,
            reference: 1,
            frame_times: None,
            playres: None,
            follow: None,
            absolute: false,
            origin: false,
            clips_only: false,
            linear: false,
            keep_transforms: false,
            scale_tags: None,
            blur_scale: None,
            clip_follow: None,
            generator: None,
            track: Vec::new(),
            clip_track: Vec::new(),
            include_offset: DocumentTime::default(),
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => match key {
                    "absolute" => {
                        record_comments(&mut meta, key, comments);
                        motion.absolute = true;
                    }
                    "origin" => {
                        record_comments(&mut meta, key, comments);
                        motion.origin = true;
                    }
                    "clips-only" => {
                        record_comments(&mut meta, key, comments);
                        motion.clips_only = true;
                    }
                    "linear" => {
                        record_comments(&mut meta, key, comments);
                        motion.linear = true;
                    }
                    "keep-transforms" => {
                        record_comments(&mut meta, key, comments);
                        motion.keep_transforms = true;
                    }
                    _ => self.handle_extension_or_unknown(
                        ParsedBlockItem::Flag {
                            key,
                            line,
                            comments,
                        },
                        &mut meta,
                    ),
                },
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if key != "source" && !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "source" => {
                            record_repeated_comments(&mut meta, key, comments);
                            match HssId::parse(val) {
                                Ok(sid) => motion.sources.push(sid),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidId {
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "fps" => {
                            record_comments(&mut meta, key, comments);
                            match parse_hss_number(val) {
                                Some(n) => motion.fps = Some(n),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "size" => {
                            record_comments(&mut meta, key, comments);
                            match parse_u32_pair(val) {
                                Some(p) => motion.size = Some(p),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "frames" => {
                            record_comments(&mut meta, key, comments);
                            match parse_i64_pair(val) {
                                Some(p) => motion.frames = Some(p),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "reference" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<i64>() {
                                Ok(r) => motion.reference = r,
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "frame-times" => {
                            record_comments(&mut meta, key, comments);
                            motion.frame_times = Some(val.to_owned());
                        }
                        "playres" => {
                            record_comments(&mut meta, key, comments);
                            match parse_u32_pair(val) {
                                Some(p) => motion.playres = Some(p),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "follow" => {
                            record_comments(&mut meta, key, comments);
                            motion.follow = Some(
                                val.split(' ')
                                    .filter(|s| !s.is_empty())
                                    .map(ToOwned::to_owned)
                                    .collect(),
                            );
                        }
                        "scale-tags" => {
                            record_comments(&mut meta, key, comments);
                            motion.scale_tags = Some(
                                val.split(' ')
                                    .filter(|s| !s.is_empty())
                                    .map(ToOwned::to_owned)
                                    .collect(),
                            );
                        }
                        "blur-scale" => {
                            record_comments(&mut meta, key, comments);
                            match parse_hss_number(val) {
                                Some(n) => motion.blur_scale = Some(n),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "clip-follow" => {
                            record_comments(&mut meta, key, comments);
                            motion.clip_follow = Some(
                                val.split(' ')
                                    .filter(|s| !s.is_empty())
                                    .map(ToOwned::to_owned)
                                    .collect(),
                            );
                        }
                        "generator" => {
                            record_comments(&mut meta, key, comments);
                            match val.parse::<u32>() {
                                Ok(g) => motion.generator = Some(g),
                                Err(_) => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidNumber {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "track" => {
                            record_comments(&mut meta, key, comments);
                            for row in body {
                                match parse_motion_frame(&row) {
                                    Some(f) => motion.track.push(f),
                                    None => self.push_diag(
                                        HssSeverity::Error,
                                        HssDiagnosticKind::InvalidFieldValue {
                                            key: "track".to_owned(),
                                            raw: row.clone(),
                                        },
                                        line.pos(1),
                                        &row,
                                    ),
                                }
                            }
                        }
                        "clip-track" => {
                            record_comments(&mut meta, key, comments);
                            for row in body {
                                match parse_motion_frame(&row) {
                                    Some(f) => motion.clip_track.push(f),
                                    None => self.push_diag(
                                        HssSeverity::Error,
                                        HssDiagnosticKind::InvalidFieldValue {
                                            key: "clip-track".to_owned(),
                                            raw: row.clone(),
                                        },
                                        line.pos(1),
                                        &row,
                                    ),
                                }
                            }
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        motion.meta = meta;
        HssBlock::Motion(motion)
    }

    fn parse_mux_block(&mut self, raw_items: &[RawLine<'a>], mut meta: BlockMeta) -> HssBlock {
        let mut mux = MuxBlock::default();
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key,
                    line,
                    comments,
                } => match key {
                    "legacy-font-types" => {
                        record_comments(&mut meta, key, comments);
                        mux.legacy_font_types = true;
                    }
                    "subset-fonts" => {
                        record_comments(&mut meta, key, comments);
                        mux.subset_fonts = true;
                    }
                    _ => self.handle_extension_or_unknown(
                        ParsedBlockItem::Flag {
                            key,
                            line,
                            comments,
                        },
                        &mut meta,
                    ),
                },
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if key != "append" && !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "source" => {
                            record_comments(&mut meta, key, comments);
                            mux.source = Some(val.to_owned());
                        }
                        "append" => {
                            record_repeated_comments(&mut meta, key, comments);
                            mux.append.push(val.to_owned());
                        }
                        "output" => {
                            record_comments(&mut meta, key, comments);
                            mux.output = Some(val.to_owned());
                        }
                        "title" => {
                            record_comments(&mut meta, key, comments);
                            mux.title = Some(val.to_owned());
                        }
                        "chapters" => {
                            record_comments(&mut meta, key, comments);
                            match MuxChaptersSource::parse(val) {
                                Some(c) => mux.chapters = Some(c),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "global-tags" => {
                            record_comments(&mut meta, key, comments);
                            mux.global_tags = Some(val.to_owned());
                        }
                        "segment-info" => {
                            record_comments(&mut meta, key, comments);
                            mux.segment_info = Some(val.to_owned());
                        }
                        "split" => {
                            record_comments(&mut meta, key, comments);
                            mux.split = Some(val.to_owned());
                        }
                        "options" => {
                            record_comments(&mut meta, key, comments);
                            mux.options = Some(val.to_owned());
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        mux.meta = meta;
        HssBlock::Mux(mux)
    }

    fn parse_mux_track_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let key_str = match label {
            Some(k) if !k.is_empty() => k.to_owned(),
            _ => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::SyntaxError,
                    head_line.pos(1),
                    head_line.text,
                );
                String::new()
            }
        };
        let mut track = MuxTrackBlock {
            key: key_str,
            drop: false,
            name: None,
            language: None,
            default: None,
            forced: None,
            enabled: None,
            hearing_impaired: None,
            visual_impaired: None,
            text_descriptions: None,
            original: None,
            commentary: None,
            delay: None,
            stretch: None,
            default_duration: None,
            timestamps: None,
            character_set: None,
            cues: None,
            compression: None,
            tags: None,
            options: None,
            extra_properties: Vec::new(),
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key: "drop",
                    comments,
                    ..
                } => {
                    record_comments(&mut meta, "drop", comments);
                    track.drop = true;
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "name" => {
                            record_comments(&mut meta, key, comments);
                            track.name = Some(val.to_owned());
                        }
                        "language" => {
                            record_comments(&mut meta, key, comments);
                            track.language = Some(val.to_owned());
                        }
                        "default" | "forced" | "enabled" | "hearing-impaired"
                        | "visual-impaired" | "text-descriptions" | "original" | "commentary" => {
                            record_comments(&mut meta, key, comments);
                            match parse_yes_no(val) {
                                Some(b) => match key {
                                    "default" => track.default = Some(b),
                                    "forced" => track.forced = Some(b),
                                    "enabled" => track.enabled = Some(b),
                                    "hearing-impaired" => track.hearing_impaired = Some(b),
                                    "visual-impaired" => track.visual_impaired = Some(b),
                                    "text-descriptions" => track.text_descriptions = Some(b),
                                    "original" => track.original = Some(b),
                                    "commentary" => track.commentary = Some(b),
                                    _ => {}
                                },
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "delay" => {
                            record_comments(&mut meta, key, comments);
                            track.delay = Some(self.parse_time_or_zero(val, true, line, 8));
                        }
                        "stretch" => {
                            record_comments(&mut meta, key, comments);
                            track.stretch = Some(val.to_owned());
                        }
                        "default-duration" => {
                            record_comments(&mut meta, key, comments);
                            track.default_duration = Some(val.to_owned());
                        }
                        "timestamps" => {
                            record_comments(&mut meta, key, comments);
                            track.timestamps = Some(val.to_owned());
                        }
                        "character-set" => {
                            record_comments(&mut meta, key, comments);
                            track.character_set = Some(val.to_owned());
                        }
                        "cues" => {
                            record_comments(&mut meta, key, comments);
                            track.cues = Some(val.to_owned());
                        }
                        "compression" => {
                            record_comments(&mut meta, key, comments);
                            track.compression = Some(val.to_owned());
                        }
                        "tags" => {
                            record_comments(&mut meta, key, comments);
                            track.tags = Some(val.to_owned());
                        }
                        "options" => {
                            record_comments(&mut meta, key, comments);
                            track.options = Some(val.to_owned());
                        }
                        _ => {
                            track.extra_properties.push(ExtraItem::Field {
                                key: key.to_owned(),
                                value,
                                body,
                                comments,
                            });
                        }
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        track.meta = meta;
        HssBlock::MuxTrack(track)
    }

    fn parse_mux_attachment_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let name = match label {
            Some(n) if !n.is_empty() => n.to_owned(),
            _ => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::SyntaxError,
                    head_line.pos(1),
                    head_line.text,
                );
                String::new()
            }
        };
        let mut att = MuxAttachmentBlock {
            name,
            file: None,
            mime: None,
            description: None,
            drop: false,
            meta: BlockMeta::default(),
        };
        let items = self.collect_block_items(raw_items, &mut meta);
        let mut seen: HashSet<String> = HashSet::new();
        for item in items {
            match item {
                ParsedBlockItem::Flag {
                    key: "drop",
                    comments,
                    ..
                } => {
                    record_comments(&mut meta, "drop", comments);
                    att.drop = true;
                }
                ParsedBlockItem::Field {
                    key,
                    value,
                    body,
                    line,
                    comments,
                } => {
                    if key.starts_with("x-") {
                        meta.x_items.push(ExtraItem::Field {
                            key: key.to_owned(),
                            value,
                            body,
                            comments,
                        });
                        continue;
                    }
                    if !seen.insert(key.to_owned()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::RepeatedKey {
                                key: key.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    }
                    let val = value.as_deref().unwrap_or("");
                    match key {
                        "file" => {
                            record_comments(&mut meta, key, comments);
                            match parse_hashed_file(val) {
                                Some(hf) => att.file = Some(hf),
                                None => self.push_diag(
                                    HssSeverity::Error,
                                    HssDiagnosticKind::InvalidFieldValue {
                                        key: key.to_owned(),
                                        raw: val.to_owned(),
                                    },
                                    line.pos(1),
                                    line.text,
                                ),
                            }
                        }
                        "mime" => {
                            record_comments(&mut meta, key, comments);
                            att.mime = Some(val.to_owned());
                        }
                        "description" => {
                            record_comments(&mut meta, key, comments);
                            att.description = Some(val.to_owned());
                        }
                        _ => self.handle_extension_or_unknown(
                            ParsedBlockItem::Field {
                                key,
                                value,
                                body,
                                line,
                                comments,
                            },
                            &mut meta,
                        ),
                    }
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        att.meta = meta;
        HssBlock::MuxAttachment(att)
    }

    fn parse_plugin_block(
        &mut self,
        head_line: RawLine<'a>,
        label: Option<&str>,
        raw_items: &[RawLine<'a>],
        mut meta: BlockMeta,
    ) -> HssBlock {
        let plugin_id = match label {
            Some(pid) if is_valid_plugin_id(pid) => pid.to_owned(),
            other => {
                self.push_diag(
                    HssSeverity::Error,
                    HssDiagnosticKind::InvalidFieldValue {
                        key: "plugin".to_owned(),
                        raw: other.unwrap_or("").to_owned(),
                    },
                    head_line.pos(1),
                    head_line.text,
                );
                other.unwrap_or("").to_owned()
            }
        };
        let items = self.parse_generic_items(raw_items, &mut meta);
        HssBlock::Plugin(PluginBlock {
            plugin_id,
            items,
            meta,
        })
    }

    fn parse_ass_block(&mut self, raw_items: &[RawLine<'a>], mut meta: BlockMeta) -> HssBlock {
        let mut ass = AssBlock::default();
        let items = self.collect_block_items(raw_items, &mut meta);
        for item in items {
            match item {
                ParsedBlockItem::Field {
                    key: "info",
                    value,
                    comments,
                    ..
                } => {
                    record_repeated_comments(&mut meta, "info", comments);
                    ass.info.push(value.unwrap_or_default());
                }
                ParsedBlockItem::Field {
                    key: "data",
                    value,
                    line,
                    comments,
                    ..
                } => {
                    record_repeated_comments(&mut meta, "data", comments);
                    let val = value.as_deref().unwrap_or("");
                    let mut parts = val.splitn(3, ' ');
                    let (Some(lid), Some(k), Some(enc)) =
                        (parts.next(), parts.next(), parts.next())
                    else {
                        self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::InvalidFieldValue {
                                key: "data".to_owned(),
                                raw: val.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        );
                        continue;
                    };
                    match HssId::parse(lid) {
                        Ok(line_id) => ass.data.push(AssExtraDataEntry {
                            line_id,
                            key: k.to_owned(),
                            encoded_value: enc.to_owned(),
                        }),
                        Err(_) => self.push_diag(
                            HssSeverity::Error,
                            HssDiagnosticKind::InvalidId {
                                raw: lid.to_owned(),
                            },
                            line.pos(1),
                            line.text,
                        ),
                    }
                }
                ParsedBlockItem::Field {
                    key: "section",
                    body,
                    comments,
                    ..
                } => {
                    record_repeated_comments(&mut meta, "section", comments);
                    ass.sections.push(body);
                }
                other => self.handle_extension_or_unknown(other, &mut meta),
            }
        }
        ass.meta = meta;
        HssBlock::Ass(ass)
    }

    fn validate_document(&mut self, doc: &mut HssDocument) {
        let mut seen_ids: HashSet<HssId> = HashSet::new();
        for block in &mut doc.blocks {
            if let Some(id) = block.id().cloned()
                && !seen_ids.insert(id.clone())
            {
                let mut fresh = HssId::generate().unwrap_or_else(|_| id.clone());
                while !seen_ids.insert(fresh.clone()) {
                    if let Ok(next) = HssId::generate() {
                        fresh = next;
                    } else {
                        break;
                    }
                }
                let span_offset = block.meta().map_or(0, |m| m.span.offset);
                reassign_block_id(block, fresh.clone());
                if let Some(meta) = block.meta_mut() {
                    meta.edited = true;
                }
                self.push_diag(
                    HssSeverity::Warning,
                    HssDiagnosticKind::DuplicateId {
                        original: id,
                        reassigned: fresh,
                    },
                    self.pos_for_offset(span_offset),
                    "",
                );
            }
        }

        let mut group_ids: HashSet<HssId> = HashSet::new();
        let mut line_or_kara_ids: HashSet<HssId> = HashSet::new();
        let mut edition_ids: HashSet<HssId> = HashSet::new();
        let mut chapter_ids: HashSet<HssId> = HashSet::new();
        let mut chapter_parents: HashMap<HssId, HssId> = HashMap::new();
        let mut style_names: HashSet<String> = HashSet::new();
        let mut plugin_ids: HashSet<String> = HashSet::new();
        let mut default_editions = 0usize;
        let mut generated_lines: HashSet<HssId> = HashSet::new();

        for block in &doc.blocks {
            match block {
                HssBlock::Style(s) => {
                    if !style_names.insert(s.name.clone()) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::DuplicateStyle {
                                name: s.name.clone(),
                            },
                            self.pos_for_offset(s.meta.span.offset),
                            &s.name,
                        );
                    }
                }
                HssBlock::Group(g) => {
                    group_ids.insert(g.id.clone());
                }
                HssBlock::Line(l) => {
                    line_or_kara_ids.insert(l.id.clone());
                }
                HssBlock::Karaoke(k) => {
                    line_or_kara_ids.insert(k.id.clone());
                }
                HssBlock::Edition(e) => {
                    edition_ids.insert(e.id.clone());
                    if e.default {
                        default_editions += 1;
                        if default_editions > 1 {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::DuplicateDefaultEdition,
                                self.pos_for_offset(e.meta.span.offset),
                                e.id.as_str(),
                            );
                        }
                    }
                }
                HssBlock::Chapter(c) => {
                    chapter_ids.insert(c.id.clone());
                    if let Some(p) = &c.parent {
                        chapter_parents.insert(c.id.clone(), p.clone());
                    }
                }
                HssBlock::Plugin(p) if !plugin_ids.insert(p.plugin_id.clone()) => {
                    self.push_diag(
                        HssSeverity::Warning,
                        HssDiagnosticKind::DuplicatePlugin {
                            plugin_id: p.plugin_id.clone(),
                        },
                        self.pos_for_offset(p.meta.span.offset),
                        &p.plugin_id,
                    );
                }
                _ => {}
            }
        }

        let makers = doc.blocks.iter().filter(|block| {
            matches!(
                block,
                HssBlock::Template(_)
                    | HssBlock::Graph(_)
                    | HssBlock::Effect(_)
                    | HssBlock::Motion(_)
            )
        });
        let maker_ids: HashSet<HssId> = makers.filter_map(HssBlock::id).cloned().collect();
        let in_parent_cycle = ids_in_parent_cycles(&chapter_parents);
        let editions = doc.blocks.iter().filter_map(|block| match block {
            HssBlock::Edition(edition) => Some(edition),
            _ => None,
        });
        let default_edition = editions.clone().find(|edition| edition.default);
        let default_edition = default_edition.or_else(|| editions.clone().next());
        let default_edition = default_edition.map(|edition| &edition.id);
        let ordered_editions: HashSet<&HssId> = editions
            .filter(|edition| edition.ordered)
            .map(|edition| &edition.id)
            .collect();
        for block in &doc.blocks {
            match block {
                HssBlock::Group(g) => {
                    if let Some(p) = &g.parent {
                        self.check_ref("parent", p, &group_ids, g.meta.span.offset);
                    }
                }
                HssBlock::Line(l) => {
                    if let Some(g) = &l.group {
                        self.check_ref("group", g, &group_ids, l.meta.span.offset);
                    }
                }
                HssBlock::Karaoke(k) => {
                    if let Some(g) = &k.group {
                        self.check_ref("group", g, &group_ids, k.meta.span.offset);
                    }
                }
                HssBlock::Note(n) => {
                    if let Some(l) = &n.line {
                        self.check_ref("line", l, &line_or_kara_ids, n.meta.span.offset);
                    }
                }
                HssBlock::Effect(e) => {
                    for s in &e.sources {
                        self.check_ref("source", s, &line_or_kara_ids, e.meta.span.offset);
                        if !generated_lines.insert(s.clone()) {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::DuplicateGeneratorForLine { line_id: s.clone() },
                                self.pos_for_offset(e.meta.span.offset),
                                s.as_str(),
                            );
                        }
                    }
                }
                HssBlock::Motion(m) => {
                    for s in &m.sources {
                        self.check_ref("source", s, &line_or_kara_ids, m.meta.span.offset);
                        if !generated_lines.insert(s.clone()) {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::DuplicateGeneratorForLine { line_id: s.clone() },
                                self.pos_for_offset(m.meta.span.offset),
                                s.as_str(),
                            );
                        }
                    }
                }
                HssBlock::Change(c) => {
                    let offset = c.meta.span.offset;
                    self.check_ref("source", &c.source, &line_or_kara_ids, offset);
                    if doc.header.includes.is_empty() {
                        self.check_ref("by", &c.by, &maker_ids, offset);
                    }
                }
                HssBlock::Chapter(c) => {
                    let edition = edition_of(&c.id, &chapter_parents, &edition_ids);
                    let edition = edition.or(default_edition);
                    if c.end.is_none() && edition.is_some_and(|id| ordered_editions.contains(id)) {
                        self.push_diag(
                            HssSeverity::Warning,
                            HssDiagnosticKind::ChapterWithoutEndInOrderedEdition {
                                chapter_id: c.id.clone(),
                            },
                            self.pos_for_offset(c.meta.span.offset),
                            c.id.as_str(),
                        );
                    }
                    if let Some(parent) = &c.parent {
                        if !edition_ids.contains(parent) && !chapter_ids.contains(parent) {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::InvalidChapterParent {
                                    chapter_id: c.id.clone(),
                                    target: parent.clone(),
                                },
                                self.pos_for_offset(c.meta.span.offset),
                                parent.as_str(),
                            );
                        } else if in_parent_cycle.contains(&c.id) {
                            self.push_diag(
                                HssSeverity::Warning,
                                HssDiagnosticKind::ChapterParentCycle {
                                    chapter_id: c.id.clone(),
                                },
                                self.pos_for_offset(c.meta.span.offset),
                                c.id.as_str(),
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        for block in &doc.blocks {
            let HssBlock::Graph(graph) = block else {
                continue;
            };
            let scope = graph.scope();
            for block in &doc.blocks {
                if let HssBlock::Line(line) = block
                    && generated_lines.contains(&line.id)
                    && scope.is_meant_for(line)
                {
                    self.push_diag(
                        HssSeverity::Warning,
                        HssDiagnosticKind::DuplicateGeneratorForLine {
                            line_id: line.id.clone(),
                        },
                        self.pos_for_offset(graph.meta.span.offset),
                        line.id.as_str(),
                    );
                }
            }
        }
    }

    fn pos_for_offset(&self, offset: usize) -> HssPosition {
        let idx = self
            .lines
            .partition_point(|l| l.offset <= offset)
            .saturating_sub(1);
        if let Some(line) = self.lines.get(idx) {
            HssPosition {
                line: line.line_no,
                column: offset.saturating_sub(line.offset) + 1,
                byte_offset: offset,
            }
        } else {
            HssPosition {
                line: 1,
                column: 1,
                byte_offset: offset,
            }
        }
    }

    fn check_ref(&mut self, field: &str, target: &HssId, valid: &HashSet<HssId>, offset: usize) {
        if !valid.contains(target) {
            let pos = self.pos_for_offset(offset);
            self.push_diag(
                HssSeverity::Warning,
                HssDiagnosticKind::DanglingReference {
                    field: field.to_owned(),
                    target: target.clone(),
                },
                pos,
                target.as_str(),
            );
        }
    }
}

enum ParsedBlockItem<'a> {
    Field {
        key: &'a str,
        value: Option<String>,
        body: Vec<String>,
        line: RawLine<'a>,
        comments: Vec<String>,
    },
    Flag {
        key: &'a str,
        line: RawLine<'a>,
        comments: Vec<String>,
    },
    TextLine {
        text: String,
        line: RawLine<'a>,
        comments: Vec<String>,
    },
    Syllable {
        rest: &'a str,
        line: RawLine<'a>,
        sub_lines: Vec<RawLine<'a>>,
        comments: Vec<String>,
    },
    WordBreak {
        line: RawLine<'a>,
        comments: Vec<String>,
    },
}

fn reassign_block_id(block: &mut HssBlock, new_id: HssId) {
    match block {
        HssBlock::Group(b) => b.id = new_id,
        HssBlock::Line(b) => b.id = new_id,
        HssBlock::Karaoke(b) => b.id = new_id,
        HssBlock::Note(b) => b.id = new_id,
        HssBlock::Edition(b) => b.id = new_id,
        HssBlock::Chapter(b) => b.id = new_id,
        HssBlock::Template(b) => b.id = new_id,
        HssBlock::Graph(b) => b.id = new_id,
        HssBlock::Effect(b) => b.id = new_id,
        HssBlock::Motion(b) => b.id = new_id,
        HssBlock::Change(b) => b.id = new_id,
        _ => {}
    }
}

fn record_comments(meta: &mut BlockMeta, key: &str, comments: Vec<String>) {
    if !comments.is_empty() {
        meta.field_comments.push((key.to_owned(), comments));
    }
}

fn record_repeated_comments(meta: &mut BlockMeta, key: &str, comments: Vec<String>) {
    meta.field_comments.push((key.to_owned(), comments));
}

fn span_of_lines(lines: &[RawLine<'_>]) -> SourceSpan {
    let first = lines[0];
    let last = lines[lines.len() - 1];
    SourceSpan {
        offset: first.offset,
        length: last.end_offset().saturating_sub(first.offset),
        terminator_length: last.terminator_len,
    }
}

fn is_conflict_marker(text: &str) -> bool {
    text.starts_with("<<<<<<<") || text == "=======" || text.starts_with(">>>>>>>")
}

fn is_block_head(text: &str) -> bool {
    text.starts_with('@') || text.starts_with('[')
}

fn parse_named_head(text: &str) -> Option<(&str, Option<&str>, Option<&str>)> {
    let rest = text.strip_prefix('[')?;
    let close = rest.find(']')?;
    let inside = &rest[..close];
    let after = &rest[close + 1..];
    let title = if after.is_empty() {
        None
    } else {
        Some(after.strip_prefix(' ')?)
    };
    let (kind, label) = match inside.split_once(' ') {
        Some((k, l)) => (k, Some(l)),
        None => (inside, None),
    };
    if !is_valid_kind(kind) {
        return None;
    }
    Some((kind, label, title))
}

fn is_valid_kind(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

pub(crate) fn is_valid_key(s: &str) -> bool {
    let (base, lang) = match s.split_once('.') {
        Some((b, l)) => (b, Some(l)),
        None => (s, None),
    };
    if !is_valid_kind(base) {
        return false;
    }
    if let Some(tag) = lang {
        let tb = tag.as_bytes();
        if tb.is_empty() || !tb[0].is_ascii_alphanumeric() {
            return false;
        }
        if !tb.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-') {
            return false;
        }
    }
    true
}

fn is_valid_plugin_id(s: &str) -> bool {
    let Some((first, rest)) = s.split_once('.') else {
        return false;
    };
    is_valid_kind(first)
        && !rest.is_empty()
        && rest.as_bytes()[0].is_ascii_lowercase()
        && rest
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'.')
}

fn split_field_line(text: &str) -> Option<(&str, Option<&str>)> {
    let colon = text.find(':')?;
    let key = &text[..colon];
    let after = &text[colon + 1..];
    if after.is_empty() {
        Some((key, None))
    } else if let Some(val) = after.strip_prefix(' ') {
        Some((key, Some(val)))
    } else {
        None
    }
}

fn parse_yes_no(s: &str) -> Option<bool> {
    match s {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    }
}

fn parse_u32_pair(s: &str) -> Option<(u32, u32)> {
    let (a, b) = s.split_once(' ')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn parse_i64_pair(s: &str) -> Option<(i64, i64)> {
    let (a, b) = s.split_once(' ')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

fn parse_i64_triple(s: &str) -> Option<(i64, i64, i64)> {
    let mut it = s.split(' ');
    let a = it.next()?.parse().ok()?;
    let b = it.next()?.parse().ok()?;
    let c = it.next()?.parse().ok()?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

fn parse_f64_pair(s: &str) -> Option<(f64, f64)> {
    let (a, b) = s.split_once(' ')?;
    Some((parse_hss_number(a)?, parse_hss_number(b)?))
}

fn parse_hashed_file(s: &str) -> Option<HashedFile> {
    let (path, hash) = s.rsplit_once(' ')?;
    if path.is_empty()
        || hash.len() != 64
        || !hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    Some(HashedFile {
        path: path.to_owned(),
        sha256: hash.to_owned(),
    })
}

/// `None` for a chapter that goes to the default edition.
fn edition_of<'a>(
    chapter: &'a HssId,
    parents: &'a HashMap<HssId, HssId>,
    editions: &HashSet<HssId>,
) -> Option<&'a HssId> {
    const MAX_DEPTH: usize = 64;
    let above = std::iter::successors(Some(chapter), |id| parents.get(*id));
    above.take(MAX_DEPTH + 1).find(|id| editions.contains(*id))
}

fn ids_in_parent_cycles(parents: &HashMap<HssId, HssId>) -> HashSet<&HssId> {
    let mut ends: HashMap<&HssId, bool> = HashMap::new();
    for start in parents.keys() {
        let mut chain = Vec::new();
        let mut on_chain = HashSet::new();
        let mut current = start;
        let chain_ends = loop {
            if let Some(&known) = ends.get(current) {
                break known;
            }
            if !on_chain.insert(current) {
                break false;
            }
            chain.push(current);
            match parents.get(current) {
                Some(parent) => current = parent,
                None => break true,
            }
        };
        ends.extend(chain.into_iter().map(|id| (id, chain_ends)));
    }
    ends.into_iter()
        .filter_map(|(id, chain_ends)| (!chain_ends).then_some(id))
        .collect()
}

fn parse_include_spec(s: &str) -> Option<IncludeSpec> {
    if s.is_empty() {
        return None;
    }
    if let Some((path, maybe_offset)) = s.rsplit_once(' ')
        && let Ok(offset) = parse_hss_time(maybe_offset, true)
        && !path.is_empty()
    {
        return Some(IncludeSpec {
            path: path.to_owned(),
            offset,
        });
    }
    Some(IncludeSpec {
        path: s.to_owned(),
        offset: DocumentTime::from_microseconds(0),
    })
}

fn parse_video_check(s: &str) -> Option<VideoCheck> {
    let mut it = s.split(' ');
    let frames = it.next()?.parse::<u64>().ok()?;
    let fps = it.next()?.to_owned();
    let duration_str = it.next()?;
    if it.next().is_some() || fps.is_empty() {
        return None;
    }
    let duration = parse_hss_time(duration_str, false).ok()?;
    Some(VideoCheck {
        frames,
        fps,
        duration,
    })
}

fn parse_template_loop(s: &str) -> Option<TemplateLoop> {
    if let Ok(count) = s.parse::<u32>() {
        return Some(TemplateLoop { name: None, count });
    }
    let (name, count_s) = s.rsplit_once(' ')?;
    if name.is_empty() {
        return None;
    }
    Some(TemplateLoop {
        name: Some(name.to_owned()),
        count: count_s.parse().ok()?,
    })
}

fn parse_motion_frame(s: &str) -> Option<MotionFrame> {
    let mut it = s.split(' ');
    let x = parse_hss_number(it.next()?)?;
    let y = parse_hss_number(it.next()?)?;
    let scale_x = parse_hss_number(it.next()?)?;
    let scale_y = parse_hss_number(it.next()?)?;
    let rotation = parse_hss_number(it.next()?)?;
    if it.next().is_some() {
        return None;
    }
    Some(MotionFrame {
        x,
        y,
        scale_x,
        scale_y,
        rotation,
    })
}

fn is_known_effect_field(kind: &EffectKind, key: &str) -> bool {
    match kind {
        EffectKind::Gradient => matches!(
            key,
            "mode"
                | "tag"
                | "from"
                | "to"
                | "skew"
                | "strip"
                | "overlap"
                | "accel"
                | "blend"
                | "shape"
                | "mask"
                | "spacing"
                | "thickness"
                | "centre"
                | "hole"
                | "spikes"
        ),
        EffectKind::Layers => matches!(
            key,
            "glow"
                | "under"
                | "border-blur"
                | "fade-fix"
                | "second-border"
                | "steps"
                | "near"
                | "far"
                | "default-blur"
        ),
        EffectKind::Frames => key == "animations",
        EffectKind::Other(_) => false,
    }
}

fn is_known_effect_flag(kind: &EffectKind, key: &str) -> bool {
    match kind {
        EffectKind::Gradient => matches!(key, "merge" | "measured"),
        EffectKind::Layers => matches!(key, "border" | "shadow"),
        EffectKind::Frames | EffectKind::Other(_) => false,
    }
}
