use crate::generated_change::{ChangeBlock, Changed, place_text};
use crate::model::{
    AssBlock, BlockMeta, CURRENT_ENGINE, ChapterBlock, Collisions, EditionBlock, EffectBlock,
    ExtraItem, GraphBlock, GroupBlock, HssBlock, HssDocument, HssHeader, KaraokeBlock, KaraokeTag,
    LineBlock, MotionBlock, MuxAttachmentBlock, MuxBlock, MuxTrackBlock, NoteBlock, NoteKind,
    PluginBlock, StandaloneComment, StyleBlock, TemplateBlock, TemplateClass, TemplateKind,
    TemplaterKind, TextDirection, UnknownBlock,
};
use crate::time::{format_hss_number, format_hss_time};
use hikari_subtitle::SourceSpan;

/// Encodes an [`HssDocument`] to UTF-8 bytes with LF line endings and no BOM.
///
/// Unchanged headers and blocks are copied verbatim from `doc.source` (with CRLF normalized to LF);
/// only edited or newly created blocks are formatted canonically.
pub fn encode_hss(doc: &HssDocument) -> Vec<u8> {
    encode_with_blocks(doc, &doc.header, &doc.blocks)
}

/// Encodes `header` and `blocks` in place of `doc`'s own; the unedited ones among them must come from `doc`.
pub fn encode_with_blocks<'a>(
    doc: &HssDocument,
    header: &HssHeader,
    blocks: impl IntoIterator<Item = &'a HssBlock>,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(doc.source.len().max(256));
    push_header(&mut out, doc, header);
    for block in blocks {
        out.push(b'\n');
        push_block(&mut out, doc, block);
    }
    out
}

pub(crate) fn push_header(out: &mut Vec<u8>, doc: &HssDocument, header: &HssHeader) {
    if !header.meta.edited && span_valid(&doc.source, header.meta.span) {
        push_normalized_span(out, &doc.source, header.meta.span);
        out.push(b'\n');
    } else {
        write_canonical_header(out, doc.version, header);
    }
}

pub(crate) fn push_block(out: &mut Vec<u8>, doc: &HssDocument, block: &HssBlock) {
    let (edited, span) = match block {
        HssBlock::Comment(c) => (c.edited, c.span),
        _ => block
            .meta()
            .map_or((true, SourceSpan::default()), |m| (m.edited, m.span)),
    };
    if !edited && span_valid(&doc.source, span) {
        push_normalized_span(out, &doc.source, span);
        out.push(b'\n');
    } else {
        write_canonical_block(out, block);
    }
}

/// Encodes a single block in canonical `.hss` layout (for diffing, merging, and canonicalization).
pub fn encode_block(block: &HssBlock) -> Vec<u8> {
    let mut out = Vec::new();
    write_block(&mut out, block);
    out
}

pub(crate) fn write_block(out: &mut Vec<u8>, block: &HssBlock) {
    match block {
        HssBlock::Comment(c) => write_standalone_comment(out, c),
        _ => write_canonical_block(out, block),
    }
}

fn span_valid(source: &[u8], span: SourceSpan) -> bool {
    span.length > 0 && span.end() <= source.len()
}

fn push_normalized_span(out: &mut Vec<u8>, source: &[u8], span: SourceSpan) {
    let mut slice = &source[span.offset..span.end()];
    while slice.last() == Some(&b'\r') {
        slice = &slice[..slice.len() - 1];
    }
    let mut i = 0;
    while i < slice.len() {
        if slice[i] == b'\r' {
            let mut j = i;
            while j < slice.len() && slice[j] == b'\r' {
                j += 1;
            }
            if j < slice.len() && slice[j] == b'\n' {
                i = j;
                continue;
            }
            out.extend_from_slice(&slice[i..j]);
            i = j;
            continue;
        }
        out.push(slice[i]);
        i += 1;
    }
}

fn push_line(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(text.trim_end_matches('\r').as_bytes());
    out.push(b'\n');
}

fn push_comments(out: &mut Vec<u8>, comments: &[String]) {
    for c in comments {
        push_line(out, c);
    }
}

fn push_field(out: &mut Vec<u8>, meta: &BlockMeta, key: &str, value: &str) {
    push_nth_field(out, meta, key, 0, value);
}

fn push_nth_field(out: &mut Vec<u8>, meta: &BlockMeta, key: &str, nth: usize, value: &str) {
    push_comments(out, meta.comments_at(key, nth));
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(b": ");
    out.extend_from_slice(value.trim_end_matches('\r').as_bytes());
    out.push(b'\n');
}

fn push_flag(out: &mut Vec<u8>, meta: &BlockMeta, key: &str) {
    push_comments(out, meta.comments_for(key));
    push_line(out, key);
}

fn push_body_field(out: &mut Vec<u8>, meta: &BlockMeta, key: &str, body: &[String]) {
    push_nth_body_field(out, meta, key, 0, body);
}

fn push_nth_body_field(
    out: &mut Vec<u8>,
    meta: &BlockMeta,
    key: &str,
    nth: usize,
    body: &[String],
) {
    push_comments(out, meta.comments_at(key, nth));
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(b":\n");
    for line in body {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            out.push(b'\n');
        } else {
            out.extend_from_slice(b"  ");
            out.extend_from_slice(line.as_bytes());
            out.push(b'\n');
        }
    }
}

fn push_extra_items(out: &mut Vec<u8>, items: &[ExtraItem]) {
    for item in items {
        match item {
            ExtraItem::Field {
                key,
                value,
                body,
                comments,
            } => {
                push_comments(out, comments);
                if let Some(v) = value {
                    out.extend_from_slice(key.as_bytes());
                    out.extend_from_slice(b": ");
                    out.extend_from_slice(v.trim_end_matches('\r').as_bytes());
                    out.push(b'\n');
                } else {
                    out.extend_from_slice(key.as_bytes());
                    out.extend_from_slice(b":\n");
                    for line in body {
                        let line = line.trim_end_matches('\r');
                        if line.is_empty() {
                            out.push(b'\n');
                        } else {
                            out.extend_from_slice(b"  ");
                            out.extend_from_slice(line.as_bytes());
                            out.push(b'\n');
                        }
                    }
                }
            }
            ExtraItem::Flag { key, comments } => {
                push_comments(out, comments);
                push_line(out, key);
            }
        }
    }
}

fn write_standalone_comment(out: &mut Vec<u8>, c: &StandaloneComment) {
    for line in &c.lines {
        push_line(out, line);
    }
}

pub(crate) fn write_canonical_header(out: &mut Vec<u8>, version: u32, h: &HssHeader) {
    push_line(out, &format!("HikariSub Source {version}"));
    for (nth, req) in h.requires.iter().enumerate() {
        push_nth_field(out, &h.meta, "requires", nth, req);
    }
    if let Some(seed) = &h.seed {
        push_field(out, &h.meta, "seed", seed.as_str());
    }
    if h.engine != CURRENT_ENGINE && h.engine > 0 {
        push_field(out, &h.meta, "engine", &h.engine.to_string());
    }
    if let Some(v) = &h.title {
        push_field(out, &h.meta, "title", v);
    }
    if let Some(v) = &h.original_script {
        push_field(out, &h.meta, "original-script", v);
    }
    if let Some(v) = &h.original_translation {
        push_field(out, &h.meta, "original-translation", v);
    }
    if let Some(v) = &h.original_editing {
        push_field(out, &h.meta, "original-editing", v);
    }
    if let Some(v) = &h.original_timing {
        push_field(out, &h.meta, "original-timing", v);
    }
    if let Some(v) = &h.synch_point {
        push_field(out, &h.meta, "synch-point", v);
    }
    if let Some(v) = &h.updated_by {
        push_field(out, &h.meta, "updated-by", v);
    }
    if let Some(v) = &h.update_details {
        push_field(out, &h.meta, "update-details", v);
    }
    if let Some(v) = &h.episode {
        push_field(out, &h.meta, "episode", v);
    }
    if let Some(v) = &h.language {
        push_field(out, &h.meta, "language", v);
    }
    if let Some(v) = &h.source_language {
        push_field(out, &h.meta, "source-language", v);
    }
    if let Some((w, ht)) = h.playres {
        push_field(out, &h.meta, "playres", &format!("{w} {ht}"));
    }
    if let Some((w, ht)) = h.layoutres {
        push_field(out, &h.meta, "layoutres", &format!("{w} {ht}"));
    }
    if h.wrap != 0 {
        push_field(out, &h.meta, "wrap", &h.wrap.to_string());
    }
    if !h.scaled_border {
        push_field(out, &h.meta, "scaled-border", "no");
    }
    if let Some(v) = &h.ycbcr {
        push_field(out, &h.meta, "ycbcr", v);
    }
    if h.collisions == Collisions::Reverse {
        push_field(out, &h.meta, "collisions", "reverse");
    }
    if let Some(k) = h.kerning {
        push_field(out, &h.meta, "kerning", if k { "yes" } else { "no" });
    }
    if let Some(t) = h.timer {
        push_field(out, &h.meta, "timer", &format_hss_number(t));
    }
    if let Some((w, e)) = h.cps {
        push_field(out, &h.meta, "cps", &format!("{w} {e}"));
    }
    if let Some(n) = h.line_length {
        push_field(out, &h.meta, "line-length", &n.to_string());
    }
    if let Some(n) = h.max_lines {
        push_field(out, &h.meta, "max-lines", &n.to_string());
    }
    if let Some(v) = &h.video {
        push_field(out, &h.meta, "video", v);
    }
    if let Some(v) = &h.audio {
        push_field(out, &h.meta, "audio", v);
    }
    if let Some(v) = &h.keyframes {
        push_field(out, &h.meta, "keyframes", v);
    }
    if let Some(v) = &h.timecodes {
        push_field(out, &h.meta, "timecodes", v);
    }
    if let Some(vc) = &h.video_check {
        push_field(
            out,
            &h.meta,
            "video-check",
            &format!("{} {} {}", vc.frames, vc.fps, format_hss_time(vc.duration)),
        );
    }
    if let Some(ar) = h.video_aspect {
        push_field(out, &h.meta, "video-aspect", &format_hss_number(ar));
    }
    if let Some(v) = &h.honya {
        push_field(out, &h.meta, "honya", v);
    }
    for (nth, a) in h.automation.iter().enumerate() {
        push_nth_field(out, &h.meta, "automation", nth, a);
    }
    for (nth, e) in h.export_steps.iter().enumerate() {
        push_nth_field(out, &h.meta, "export-step", nth, e);
    }
    for (nth, f) in h.font_files.iter().enumerate() {
        push_nth_field(
            out,
            &h.meta,
            "font-file",
            nth,
            &format!("{} {}", f.path, f.sha256),
        );
    }
    for (nth, g) in h.graphic_files.iter().enumerate() {
        push_nth_field(
            out,
            &h.meta,
            "graphic-file",
            nth,
            &format!("{} {}", g.path, g.sha256),
        );
    }
    for (nth, inc) in h.includes.iter().enumerate() {
        if inc.offset.microseconds() == 0 {
            push_nth_field(out, &h.meta, "include", nth, &inc.path);
        } else {
            push_nth_field(
                out,
                &h.meta,
                "include",
                nth,
                &format!("{} {}", inc.path, format_hss_time(inc.offset)),
            );
        }
    }
    push_extra_items(out, &h.meta.x_items);
    push_extra_items(out, &h.meta.unknown_items);
    push_comments(out, &h.meta.trailing_comments);
}

fn write_canonical_block(out: &mut Vec<u8>, block: &HssBlock) {
    match block {
        HssBlock::Style(b) => write_style(out, b),
        HssBlock::Group(b) => write_group(out, b),
        HssBlock::Line(b) => write_line(out, b),
        HssBlock::Karaoke(b) => write_karaoke(out, b),
        HssBlock::Note(b) => write_note(out, b),
        HssBlock::Edition(b) => write_edition(out, b),
        HssBlock::Chapter(b) => write_chapter(out, b),
        HssBlock::Template(b) => write_template(out, b),
        HssBlock::Graph(b) => write_graph(out, b),
        HssBlock::Effect(b) => write_effect(out, b),
        HssBlock::Motion(b) => write_motion(out, b),
        HssBlock::Change(b) => write_change(out, b),
        HssBlock::Mux(b) => write_mux(out, b),
        HssBlock::MuxTrack(b) => write_mux_track(out, b),
        HssBlock::MuxAttachment(b) => write_mux_attachment(out, b),
        HssBlock::Plugin(b) => write_plugin(out, b),
        HssBlock::Ass(b) => write_ass(out, b),
        HssBlock::Unknown(b) => write_unknown(out, b),
        HssBlock::Comment(c) => write_standalone_comment(out, c),
    }
}

fn write_style(out: &mut Vec<u8>, b: &StyleBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[style {}]", b.name));
    push_field(
        out,
        &b.meta,
        "font",
        &format!("{} {}", format_hss_number(b.font_size), b.font_name),
    );
    if b.primary_colour != StyleBlock::DEFAULT_PRIMARY
        || b.secondary_colour != StyleBlock::DEFAULT_SECONDARY
        || b.outline_colour != StyleBlock::DEFAULT_OUTLINE
        || b.back_colour != StyleBlock::DEFAULT_BACK
    {
        push_field(
            out,
            &b.meta,
            "colours",
            &format!(
                "{} {} {} {}",
                b.primary_colour, b.secondary_colour, b.outline_colour, b.back_colour
            ),
        );
    }
    let mut face = Vec::new();
    if b.bold {
        face.push("bold");
    }
    if b.italic {
        face.push("italic");
    }
    if b.underline {
        face.push("underline");
    }
    if b.strikeout {
        face.push("strikeout");
    }
    if !face.is_empty() {
        push_field(out, &b.meta, "face", &face.join(" "));
    }
    if let Some(w) = b.weight
        && w != 0
        && w != -1
    {
        push_field(out, &b.meta, "weight", &w.to_string());
    }
    if b.scale_x != 100.0 || b.scale_y != 100.0 {
        push_field(
            out,
            &b.meta,
            "scale",
            &format!(
                "{} {}",
                format_hss_number(b.scale_x),
                format_hss_number(b.scale_y)
            ),
        );
    }
    if b.spacing != 0.0 {
        push_field(out, &b.meta, "spacing", &format_hss_number(b.spacing));
    }
    if b.angle != 0.0 {
        push_field(out, &b.meta, "angle", &format_hss_number(b.angle));
    }
    if b.border_style != 1 || b.outline != 2.0 || b.shadow != 2.0 {
        push_field(
            out,
            &b.meta,
            "border",
            &format!(
                "{} {} {}",
                b.border_style,
                format_hss_number(b.outline),
                format_hss_number(b.shadow)
            ),
        );
    }
    if b.align != 2 {
        push_field(out, &b.meta, "align", &b.align.to_string());
    }
    if b.margin_left != 10 || b.margin_right != 10 || b.margin_vertical != 10 {
        push_field(
            out,
            &b.meta,
            "margins",
            &format!("{} {} {}", b.margin_left, b.margin_right, b.margin_vertical),
        );
    }
    if b.encoding != 1 {
        push_field(out, &b.meta, "encoding", &b.encoding.to_string());
    }
    if let Some(srv3) = &b.srv3 {
        push_field(out, &b.meta, "srv3", srv3);
    }
    match b.direction {
        TextDirection::Auto => {}
        TextDirection::Ltr => push_field(out, &b.meta, "direction", "ltr"),
        TextDirection::Rtl => push_field(out, &b.meta, "direction", "rtl"),
    }
    if b.vertical {
        push_flag(out, &b.meta, "vertical");
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_group(out: &mut Vec<u8>, b: &GroupBlock) {
    push_comments(out, &b.meta.leading_comments);
    if b.name.is_empty() {
        push_line(out, &format!("[group {}]", b.id));
    } else {
        push_line(out, &format!("[group {}] {}", b.id, b.name));
    }
    if let Some(p) = &b.parent {
        push_field(out, &b.meta, "parent", p.as_str());
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_line(out: &mut Vec<u8>, b: &LineBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(
        out,
        &format!(
            "@{} {} {}",
            b.id,
            format_hss_time(b.start),
            format_hss_time(b.end)
        ),
    );
    push_field(out, &b.meta, "style", &b.style);
    if b.layer != 0 {
        push_field(out, &b.meta, "layer", &b.layer.to_string());
    }
    if !b.actor.is_empty() {
        push_field(out, &b.meta, "actor", &b.actor);
    }
    if let Some(sp) = &b.speaker {
        push_field(out, &b.meta, "speaker", sp);
    }
    if !b.effect.is_empty() {
        push_field(out, &b.meta, "effect", &b.effect);
    }
    if b.margin_left != 0 || b.margin_right != 0 || b.margin_vertical != 0 {
        push_field(
            out,
            &b.meta,
            "margins",
            &format!("{} {} {}", b.margin_left, b.margin_right, b.margin_vertical),
        );
    }
    if let Some(g) = &b.group {
        push_field(out, &b.meta, "group", g.as_str());
    }
    if b.comment {
        push_flag(out, &b.meta, "comment");
    }
    if b.bookmark {
        push_flag(out, &b.meta, "bookmark");
    }
    if b.hidden {
        push_flag(out, &b.meta, "hidden");
    }
    if b.forced {
        push_flag(out, &b.meta, "forced");
    }
    if b.sound {
        push_flag(out, &b.meta, "sound");
    }
    if let Some(st) = b.status {
        push_field(out, &b.meta, "status", st.as_str());
    }
    if let Some(or) = b.origin {
        push_field(out, &b.meta, "origin", or.as_str());
    }
    if let Some(src) = &b.source {
        push_field(out, &b.meta, "source", src);
    }
    if let Some(ro) = &b.run_order {
        push_field(out, &b.meta, "run-order", ro);
    }
    if let Some(pl) = &b.plane {
        push_field(out, &b.meta, "plane", pl);
    }
    if let Some(ms) = &b.motion_set {
        push_field(out, &b.meta, "motion-set", ms);
    }
    if let Some(mo) = &b.motion_original {
        push_field(out, &b.meta, "motion-original", mo);
    }
    if let Some(tf) = &b.text_format
        && tf != "ass"
    {
        push_field(out, &b.meta, "text-format", tf);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, b.meta.comments_for(">"));
    let text = b.text.trim_end_matches('\r');
    if text.is_empty() {
        push_line(out, ">");
    } else {
        out.extend_from_slice(b"> ");
        out.extend_from_slice(text.as_bytes());
        out.push(b'\n');
    }
    push_comments(out, &b.meta.trailing_comments);
}

fn write_karaoke(out: &mut Vec<u8>, b: &KaraokeBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(
        out,
        &format!(
            "[karaoke {}] {} {}",
            b.id,
            format_hss_time(b.start),
            format_hss_time(b.end)
        ),
    );
    push_field(out, &b.meta, "style", &b.style);
    if b.layer != 0 {
        push_field(out, &b.meta, "layer", &b.layer.to_string());
    }
    if !b.actor.is_empty() {
        push_field(out, &b.meta, "actor", &b.actor);
    }
    if !b.effect.is_empty() {
        push_field(out, &b.meta, "effect", &b.effect);
    }
    if b.margin_left != 0 || b.margin_right != 0 || b.margin_vertical != 0 {
        push_field(
            out,
            &b.meta,
            "margins",
            &format!("{} {} {}", b.margin_left, b.margin_right, b.margin_vertical),
        );
    }
    if let Some(g) = &b.group {
        push_field(out, &b.meta, "group", g.as_str());
    }
    if b.comment {
        push_flag(out, &b.meta, "comment");
    }
    if b.tag != KaraokeTag::K {
        push_field(out, &b.meta, "tag", b.tag.as_str());
    }
    for syl in &b.syllables {
        push_comments(out, &syl.leading_comments);
        if syl.text.is_empty() {
            push_line(out, &format!("~ {}", syl.offset_cs));
        } else {
            push_line(out, &format!("~ {} {}", syl.offset_cs, syl.text));
        }
        for hl in &syl.highlights {
            if let Some(r) = &hl.reading {
                push_line(out, &format!("  + {} |{r}", hl.offset_cs));
            } else {
                push_line(out, &format!("  + {}", hl.offset_cs));
            }
        }
        if let Some(fx) = &syl.fx {
            if fx.is_empty() {
                push_line(out, "  fx:");
            } else {
                push_line(out, &format!("  fx: {fx}"));
            }
        }
        for (k, v) in &syl.extra_fields {
            push_line(out, &format!("  {k}: {v}"));
        }
        if syl.word_break_after {
            push_comments(out, &syl.word_break_comments);
            push_line(out, "/");
        }
    }
    if let Some(ks) = &b.kanji_style {
        push_field(out, &b.meta, "kanji-style", ks);
    }
    if !b.kanji.is_empty() {
        let body: Vec<String> = b
            .kanji
            .iter()
            .map(|k| match k.text.as_str() {
                "" => k.syllable_count.to_string(),
                text => format!("{} {text}", k.syllable_count),
            })
            .collect();
        push_body_field(out, &b.meta, "kanji", &body);
    }
    if b.kanji_skip {
        push_flag(out, &b.meta, "kanji-skip");
    }
    if let Some(ts) = &b.translation_style {
        push_field(out, &b.meta, "translation-style", ts);
    }
    if let Some(t) = &b.translation {
        push_field(out, &b.meta, "translation", t);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_note(out: &mut Vec<u8>, b: &NoteBlock) {
    push_comments(out, &b.meta.leading_comments);
    if let Some(t) = b.time {
        push_line(out, &format!("[note {}] {}", b.id, format_hss_time(t)));
    } else {
        push_line(out, &format!("[note {}]", b.id));
    }
    if let Some(l) = &b.line {
        push_field(out, &b.meta, "line", l.as_str());
    }
    if b.kind != NoteKind::Note {
        push_field(out, &b.meta, "kind", b.kind.as_str());
    }
    if let Some(s) = &b.section {
        push_field(out, &b.meta, "section", s);
    }
    if let Some(a) = &b.author {
        push_field(out, &b.meta, "author", a);
    }
    if b.done {
        push_flag(out, &b.meta, "done");
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, b.meta.comments_for(">"));
    for line in &b.text_lines {
        let line = line.trim_end_matches('\r');
        if line.is_empty() {
            push_line(out, ">");
        } else {
            out.extend_from_slice(b"> ");
            out.extend_from_slice(line.as_bytes());
            out.push(b'\n');
        }
    }
    push_comments(out, &b.meta.trailing_comments);
}

fn write_edition(out: &mut Vec<u8>, b: &EditionBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[edition {}]", b.id));
    if let Some(n) = &b.name {
        push_field(out, &b.meta, "name", n);
    }
    for (lang, n) in &b.localized_names {
        push_field(out, &b.meta, &format!("name.{lang}"), n);
    }
    if b.default {
        push_flag(out, &b.meta, "default");
    }
    if b.hidden {
        push_flag(out, &b.meta, "hidden");
    }
    if b.ordered {
        push_flag(out, &b.meta, "ordered");
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_chapter(out: &mut Vec<u8>, b: &ChapterBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(
        out,
        &format!("[chapter {}] {}", b.id, format_hss_time(b.start)),
    );
    if let Some(n) = &b.name {
        push_field(out, &b.meta, "name", n);
    }
    for (lang, n) in &b.localized_names {
        push_field(out, &b.meta, &format!("name.{lang}"), n);
    }
    if let Some(e) = b.end {
        push_field(out, &b.meta, "end", &format_hss_time(e));
    }
    if let Some(p) = &b.parent {
        push_field(out, &b.meta, "parent", p.as_str());
    }
    if b.hidden {
        push_flag(out, &b.meta, "hidden");
    }
    if b.disabled {
        push_flag(out, &b.meta, "disabled");
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_template(out: &mut Vec<u8>, b: &TemplateBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[template {}]", b.id));
    if b.kind != TemplateKind::Template {
        push_field(out, &b.meta, "kind", b.kind.as_str());
    }
    if b.class != TemplateClass::Syl {
        push_field(out, &b.meta, "class", b.class.as_str());
    }
    if let Some(n) = &b.name {
        push_field(out, &b.meta, "name", n);
    }
    if b.templater != TemplaterKind::Aegisub {
        push_field(out, &b.meta, "templater", b.templater.as_str());
    }
    for (nth, s) in b.styles.iter().enumerate() {
        push_nth_field(out, &b.meta, "style", nth, s);
    }
    if b.all {
        push_flag(out, &b.meta, "all");
    }
    for (nth, a) in b.actors.iter().enumerate() {
        push_nth_field(out, &b.meta, "actor", nth, a);
    }
    if let Some(v) = &b.fx {
        push_field(out, &b.meta, "fx", v);
    }
    if let Some(v) = &b.fxgroup {
        push_field(out, &b.meta, "fxgroup", v);
    }
    if let Some(v) = &b.if_cond {
        push_field(out, &b.meta, "if", v);
    }
    if let Some(v) = &b.unless_cond {
        push_field(out, &b.meta, "unless", v);
    }
    for (flag, name) in [
        (b.keeptags, "keeptags"),
        (b.notext, "notext"),
        (b.noblank, "noblank"),
        (b.multi, "multi"),
        (b.char_flag, "char"),
        (b.nok0, "nok0"),
        (b.keepspace, "keepspace"),
        (b.nomerge, "nomerge"),
        (b.prefix, "prefix"),
    ] {
        if flag {
            push_flag(out, &b.meta, name);
        }
    }
    for (nth, lp) in b.loops.iter().enumerate() {
        if let Some(n) = &lp.name {
            push_nth_field(out, &b.meta, "loop", nth, &format!("{n} {}", lp.count));
        } else {
            push_nth_field(out, &b.meta, "loop", nth, &lp.count.to_string());
        }
    }
    if b.layer != 0 {
        push_field(out, &b.meta, "layer", &b.layer.to_string());
    }
    if let Some(s) = &b.seed {
        push_field(out, &b.meta, "seed", s.as_str());
    }
    if let Some(e) = &b.extra {
        push_field(out, &b.meta, "extra", e);
    }
    if !b.body.is_empty() {
        push_body_field(out, &b.meta, "body", &b.body);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_graph(out: &mut Vec<u8>, b: &GraphBlock) {
    push_comments(out, &b.meta.leading_comments);
    if b.name.is_empty() {
        push_line(out, &format!("[graph {}]", b.id));
    } else {
        push_line(out, &format!("[graph {}] {}", b.id, b.name));
    }
    if let Some(s) = &b.style {
        push_field(out, &b.meta, "style", s);
    }
    if let Some(s) = &b.seed {
        push_field(out, &b.meta, "seed", s.as_str());
    }
    if !b.body.is_empty() {
        push_body_field(out, &b.meta, "body", &b.body);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_effect(out: &mut Vec<u8>, b: &EffectBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[effect {}] {}", b.id, b.kind.as_str()));
    for (nth, s) in b.sources.iter().enumerate() {
        push_nth_field(out, &b.meta, "source", nth, s.as_str());
    }
    if let Some(s) = &b.seed {
        push_field(out, &b.meta, "seed", s.as_str());
    }
    push_extra_items(out, &b.items);
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn push_change<T>(
    out: &mut Vec<u8>,
    meta: &BlockMeta,
    [was_key, key]: [&str; 2],
    change: Option<&Changed<T>>,
    text: impl Fn(&T) -> String,
) {
    if let Some(change) = change {
        for (key, value) in [(was_key, &change.was), (key, &change.now)] {
            push_value(out, meta, key, &text(value));
        }
    }
}

fn push_value(out: &mut Vec<u8>, meta: &BlockMeta, key: &str, value: &str) {
    if value.is_empty() {
        push_body_field(out, meta, key, &[]);
    } else {
        push_field(out, meta, key, value);
    }
}

fn write_change(out: &mut Vec<u8>, b: &ChangeBlock) {
    let meta = &b.meta;
    push_comments(out, &meta.leading_comments);
    push_line(out, &format!("[change {}]", b.id));
    push_field(out, meta, "source", b.source.as_str());
    push_field(out, meta, "by", b.by.as_str());
    if let Some(node) = &b.place.node {
        push_value(out, meta, "node", node);
    }
    if !b.place.parts.is_empty() {
        push_field(out, meta, "at", &place_text(&b.place.parts));
    }
    if let Some(unit) = &b.place.unit {
        push_value(out, meta, "unit", unit);
    }
    if let Some(times) = b.place.source_times {
        let times = [times.start, times.end].map(format_hss_time).join(" ");
        push_field(out, meta, "source-times", &times);
    }
    let change = &b.change;
    if change.removed {
        push_flag(out, meta, "removed");
    }
    for (key, by) in [("start", change.start), ("end", change.end)] {
        if let Some(by) = by {
            push_field(out, meta, key, &format_hss_time(by));
        }
    }
    let style = change.style.as_ref();
    push_change(out, meta, ["was-style", "style"], style, String::clone);
    let layer = change.layer.as_ref();
    push_change(out, meta, ["was-layer", "layer"], layer, i64::to_string);
    let actor = change.actor.as_ref();
    push_change(out, meta, ["was-actor", "actor"], actor, String::clone);
    let effect = change.effect.as_ref();
    push_change(out, meta, ["was-effect", "effect"], effect, String::clone);
    let margins = change.margins.as_ref();
    push_change(out, meta, ["was-margins", "margins"], margins, |sides| {
        sides.map(|side| side.to_string()).join(" ")
    });
    if let Some(comment) = change.comment {
        push_field(out, meta, "comment", if comment { "yes" } else { "no" });
    }
    if let Some(text) = &change.text {
        push_value(out, meta, "was-text", &text.was);
    }
    push_extra_items(out, &meta.x_items);
    push_extra_items(out, &meta.unknown_items);
    push_comments(out, meta.comments_for(">"));
    if let Some(text) = &change.text {
        let mark = if text.now.is_empty() { ">" } else { "> " };
        push_line(out, &format!("{mark}{}", text.now));
    }
    push_comments(out, &meta.trailing_comments);
}

fn write_motion(out: &mut Vec<u8>, b: &MotionBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[motion {}]", b.id));
    for (nth, s) in b.sources.iter().enumerate() {
        push_nth_field(out, &b.meta, "source", nth, s.as_str());
    }
    if let Some(fps) = b.fps {
        push_field(out, &b.meta, "fps", &format_hss_number(fps));
    }
    if let Some((w, h)) = b.size {
        push_field(out, &b.meta, "size", &format!("{w} {h}"));
    }
    if let Some((a, z)) = b.frames {
        push_field(out, &b.meta, "frames", &format!("{a} {z}"));
    }
    if b.reference != 1 {
        push_field(out, &b.meta, "reference", &b.reference.to_string());
    }
    if let Some(ft) = &b.frame_times
        && ft != "video"
    {
        push_field(out, &b.meta, "frame-times", ft);
    }
    if let Some((w, h)) = b.playres {
        push_field(out, &b.meta, "playres", &format!("{w} {h}"));
    }
    if let Some(f) = &b.follow {
        push_field(out, &b.meta, "follow", &f.join(" "));
    }
    for (flag, name) in [
        (b.absolute, "absolute"),
        (b.origin, "origin"),
        (b.clips_only, "clips-only"),
        (b.linear, "linear"),
        (b.keep_transforms, "keep-transforms"),
    ] {
        if flag {
            push_flag(out, &b.meta, name);
        }
    }
    if let Some(st) = &b.scale_tags {
        push_field(out, &b.meta, "scale-tags", &st.join(" "));
    }
    if let Some(bs) = b.blur_scale
        && bs != 1.0
    {
        push_field(out, &b.meta, "blur-scale", &format_hss_number(bs));
    }
    if let Some(cf) = &b.clip_follow {
        push_field(out, &b.meta, "clip-follow", &cf.join(" "));
    }
    if let Some(g) = b.generator {
        push_field(out, &b.meta, "generator", &g.to_string());
    }
    if !b.track.is_empty() {
        let lines: Vec<String> = b
            .track
            .iter()
            .map(|f| {
                format!(
                    "{} {} {} {} {}",
                    format_hss_number(f.x),
                    format_hss_number(f.y),
                    format_hss_number(f.scale_x),
                    format_hss_number(f.scale_y),
                    format_hss_number(f.rotation)
                )
            })
            .collect();
        push_body_field(out, &b.meta, "track", &lines);
    }
    if !b.clip_track.is_empty() {
        let lines: Vec<String> = b
            .clip_track
            .iter()
            .map(|f| {
                format!(
                    "{} {} {} {} {}",
                    format_hss_number(f.x),
                    format_hss_number(f.y),
                    format_hss_number(f.scale_x),
                    format_hss_number(f.scale_y),
                    format_hss_number(f.rotation)
                )
            })
            .collect();
        push_body_field(out, &b.meta, "clip-track", &lines);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_mux(out: &mut Vec<u8>, b: &MuxBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, "[mux]");
    if let Some(v) = &b.source {
        push_field(out, &b.meta, "source", v);
    }
    for (nth, file) in b.append.iter().enumerate() {
        push_nth_field(out, &b.meta, "append", nth, file);
    }
    if let Some(v) = &b.output {
        push_field(out, &b.meta, "output", v);
    }
    if let Some(v) = &b.title {
        push_field(out, &b.meta, "title", v);
    }
    if let Some(c) = b.chapters {
        push_field(out, &b.meta, "chapters", c.as_str());
    }
    if b.legacy_font_types {
        push_flag(out, &b.meta, "legacy-font-types");
    }
    if b.subset_fonts {
        push_flag(out, &b.meta, "subset-fonts");
    }
    if let Some(v) = &b.global_tags {
        push_field(out, &b.meta, "global-tags", v);
    }
    if let Some(v) = &b.segment_info {
        push_field(out, &b.meta, "segment-info", v);
    }
    if let Some(v) = &b.split {
        push_field(out, &b.meta, "split", v);
    }
    if let Some(v) = &b.options {
        push_field(out, &b.meta, "options", v);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_mux_track(out: &mut Vec<u8>, b: &MuxTrackBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[mux-track {}]", b.key));
    if b.drop {
        push_flag(out, &b.meta, "drop");
    }
    if let Some(v) = &b.name {
        push_field(out, &b.meta, "name", v);
    }
    if let Some(v) = &b.language {
        push_field(out, &b.meta, "language", v);
    }
    for (opt, name) in [
        (b.default, "default"),
        (b.forced, "forced"),
        (b.enabled, "enabled"),
        (b.hearing_impaired, "hearing-impaired"),
        (b.visual_impaired, "visual-impaired"),
        (b.text_descriptions, "text-descriptions"),
        (b.original, "original"),
        (b.commentary, "commentary"),
    ] {
        if let Some(v) = opt {
            push_field(out, &b.meta, name, if v { "yes" } else { "no" });
        }
    }
    if let Some(d) = b.delay {
        push_field(out, &b.meta, "delay", &format_hss_time(d));
    }
    if let Some(v) = &b.stretch {
        push_field(out, &b.meta, "stretch", v);
    }
    if let Some(v) = &b.default_duration {
        push_field(out, &b.meta, "default-duration", v);
    }
    if let Some(v) = &b.timestamps {
        push_field(out, &b.meta, "timestamps", v);
    }
    if let Some(v) = &b.character_set {
        push_field(out, &b.meta, "character-set", v);
    }
    if let Some(v) = &b.cues {
        push_field(out, &b.meta, "cues", v);
    }
    if let Some(v) = &b.compression {
        push_field(out, &b.meta, "compression", v);
    }
    if let Some(v) = &b.tags {
        push_field(out, &b.meta, "tags", v);
    }
    if let Some(v) = &b.options {
        push_field(out, &b.meta, "options", v);
    }
    push_extra_items(out, &b.extra_properties);
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_mux_attachment(out: &mut Vec<u8>, b: &MuxAttachmentBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[mux-attachment {}]", b.name));
    if let Some(f) = &b.file {
        push_field(out, &b.meta, "file", &format!("{} {}", f.path, f.sha256));
    }
    if let Some(v) = &b.mime {
        push_field(out, &b.meta, "mime", v);
    }
    if let Some(v) = &b.description {
        push_field(out, &b.meta, "description", v);
    }
    if b.drop {
        push_flag(out, &b.meta, "drop");
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_plugin(out: &mut Vec<u8>, b: &PluginBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, &format!("[plugin {}]", b.plugin_id));
    push_extra_items(out, &b.items);
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_ass(out: &mut Vec<u8>, b: &AssBlock) {
    push_comments(out, &b.meta.leading_comments);
    push_line(out, "[ass]");
    for (nth, info) in b.info.iter().enumerate() {
        push_nth_field(out, &b.meta, "info", nth, info);
    }
    for (nth, d) in b.data.iter().enumerate() {
        push_nth_field(
            out,
            &b.meta,
            "data",
            nth,
            &format!("{} {} {}", d.line_id, d.key, d.encoded_value),
        );
    }
    for (nth, sec) in b.sections.iter().enumerate() {
        push_nth_body_field(out, &b.meta, "section", nth, sec);
    }
    push_extra_items(out, &b.meta.x_items);
    push_extra_items(out, &b.meta.unknown_items);
    push_comments(out, &b.meta.trailing_comments);
}

fn write_unknown(out: &mut Vec<u8>, b: &UnknownBlock) {
    push_comments(out, &b.meta.leading_comments);
    let mut head = format!("[{}", b.kind);
    if let Some(label) = &b.label {
        head.push(' ');
        head.push_str(label);
    }
    head.push(']');
    if let Some(title) = &b.title {
        head.push(' ');
        head.push_str(title);
    }
    push_line(out, &head);
    for line in &b.raw_lines {
        push_line(out, line);
    }
    push_comments(out, &b.meta.trailing_comments);
}
