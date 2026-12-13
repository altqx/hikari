use std::cmp::Ordering;

use hikari_subtitle::{
    Document, FrameRate, GroupMarker, LineId, LineVisibility, Provenance, Record, SharedLine,
    StyleValues, SubtitleFormat, style_raw_fields,
};

use crate::clipboard_rows::{
    Dialogue, LegacyFormat, PasteConversion, convert_dialogue, from_line, get_raw, has_drawing,
    to_line,
};
use crate::line_formats::{apply_frame_rate, load_line_formats};
use crate::reader::load_ass;
use crate::srt::load_srt;
use crate::text::find;

#[derive(Debug, Clone, PartialEq)]
pub struct ConversionOptions {
    pub fps: f64,
    pub video_fps: f64,
    pub prefix: Vec<u8>,
    pub new_end_times: bool,
    pub time_per_character: i32,
    pub resolution_width: Vec<u8>,
    pub resolution_height: Vec<u8>,
    pub style: StyleValues,
}

impl Default for ConversionOptions {
    fn default() -> Self {
        Self {
            fps: 23.976,
            video_fps: 23.976,
            prefix: Vec::new(),
            new_end_times: false,
            time_per_character: 110,
            resolution_width: b"1280".to_vec(),
            resolution_height: b"720".to_vec(),
            style: StyleValues::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ConversionReport {
    pub comments_removed: i32,
    pub duplicates_removed: i32,
    pub empty_removed: i32,
    pub drawings_cleared: i32,
    pub text_changed: i32,
    pub fields_dropped: i32,
    pub markers_dropped: i32,
    pub times_changed: i32,
    pub reordered: bool,
    pub header_dropped: bool,
}

#[derive(Clone)]
pub struct ConversionResult {
    pub document: Document<SharedLine>,
    pub report: ConversionReport,
}

fn utf16_len(bytes: &[u8]) -> i64 {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.encode_utf16().count() as i64,
        Err(_) => String::from_utf8_lossy(bytes).encode_utf16().count() as i64,
    }
}

/// Converts `source` to `target`, preserving surviving `LineId`s when lines read back one-to-one.
pub fn convert_document(
    source: &Document<SharedLine>,
    target: SubtitleFormat,
    options: &ConversionOptions,
) -> Option<ConversionResult> {
    convert_document_with_collate(source, target, options, |a, b| a.cmp(b))
}

/// Converts `source` to `target`, using `collate` as the sort's text tiebreak.
pub fn convert_document_with_collate(
    source: &Document<SharedLine>,
    target: SubtitleFormat,
    options: &ConversionOptions,
    mut collate: impl FnMut(&[u8], &[u8]) -> Ordering,
) -> Option<ConversionResult> {
    let source_format = source.parts().format;
    if target == source_format
        || target == SubtitleFormat::PlainText
        || !options.fps.is_finite()
        || options.fps < 1.0
    {
        return None;
    }

    let target_fmt = LegacyFormat::from_subtitle_format(target);
    let source_fmt = LegacyFormat::from_subtitle_format(source_format);
    let target_type = target_fmt as i32;
    let from_type = source_fmt as i32;

    let mut report = ConversionReport::default();
    let conversion = PasteConversion {
        style: options.style.name.clone(),
        prefix: options.prefix.clone(),
        fps: options.fps as f32,
    };

    #[derive(Clone)]
    struct Item {
        id: LineId,
        d: Dialogue,
    }

    let items: Vec<Item> = source
        .lines()
        .map(|line| Item {
            id: line.id,
            d: from_line(line, source_format),
        })
        .collect();

    let mut out: Vec<Item> = Vec::with_capacity(items.len());
    let mut last_index: Option<usize> = None;

    for orig in &items {
        if target_type > LegacyFormat::Ass as i32
            && from_type < LegacyFormat::Srt as i32
            && orig.d.comment
        {
            report.comments_removed += 1;
            continue;
        }
        let mut item = orig.clone();
        let before = item.d.clone();
        convert_dialogue(&mut item.d, target_fmt, &conversion);
        if item.d.text != before.text {
            report.text_changed += 1;
        }
        if from_type < LegacyFormat::Srt as i32 && target_type >= LegacyFormat::Srt as i32 {
            if find(&before.text, b"\\p").is_some()
                && has_drawing(&before.text)
                && item.d.text.is_empty()
            {
                report.drawings_cleared += 1;
            }
            if before.layer != 0
                || before.style != b"Default"
                || !before.actor.is_empty()
                || before.margin_left != 0
                || before.margin_right != 0
                || before.margin_vertical != 0
                || !before.effect.is_empty()
            {
                report.fields_dropped += 1;
            }
            if before.bookmark
                || before.visibility != LineVisibility::Visible
                || before.group != GroupMarker::None
            {
                report.markers_dropped += 1;
            }
        } else if target_type < LegacyFormat::Srt as i32 {
            report.fields_dropped += 1;
        }
        if (options.new_end_times && target_fmt != LegacyFormat::Tmp)
            || source_fmt == LegacyFormat::Tmp
        {
            if let Some(prev) = last_index {
                let last = &mut out[prev].d;
                if last.end.ms > item.d.start.ms {
                    last.end = item.d.start;
                }
            }
            let length = utf16_len(&item.d.text);
            let mut new_end = i64::from(options.time_per_character).saturating_mul(length);
            if new_end < 1000 {
                new_end = 1000;
            }
            new_end = new_end.saturating_add(item.d.start.ms);
            item.d.end.ms = new_end.max(0);
            if item.d.end.form == LegacyFormat::Mdvd {
                let video_fps = if options.video_fps.is_finite() && options.video_fps > 0.0 {
                    options.video_fps as f32
                } else {
                    23.976f32
                };
                item.d.end.frame = ((item.d.end.ms as f32) * (video_fps / 1000.0f32)).ceil() as i64;
            }
        }
        out.push(item);
        last_index = Some(out.len() - 1);
    }

    let mut j = 0usize;
    for orig in &items {
        if j >= out.len() {
            break;
        }
        if orig.id != out[j].id {
            continue;
        }
        if orig.d.start.ms != out[j].d.start.ms || orig.d.end.ms != out[j].d.end.ms {
            report.times_changed += 1;
        }
        j += 1;
    }

    if source_fmt == LegacyFormat::Ass {
        report.header_dropped = target_fmt != LegacyFormat::Ass;
        let before_ids: Vec<LineId> = out.iter().map(|item| item.id).collect();
        out.sort_by(|a, b| {
            a.d.start
                .ms
                .cmp(&b.d.start.ms)
                .then_with(|| a.d.end.ms.cmp(&b.d.end.ms))
                .then_with(|| collate(&a.d.text, &b.d.text))
        });
        for (item, before_id) in out.iter().zip(before_ids.iter()) {
            if item.id != *before_id {
                report.reordered = true;
                break;
            }
        }
        let mut last = 0usize;
        let mut i = 1usize;
        while i < out.len() {
            if out[last].d.start.ms == out[i].d.start.ms
                && out[last].d.end.ms == out[i].d.end.ms
                && out[last].d.text == out[i].d.text
            {
                out.remove(i - 1);
                report.duplicates_removed += 1;
                last = i - 1;
                continue;
            }
            if out[i].d.text.is_empty() {
                out.remove(i);
                report.empty_removed += 1;
                continue;
            }
            last = i;
            i += 1;
        }
    }

    let mut text = Vec::new();
    if target_fmt == LegacyFormat::Ass {
        let resx = if options.resolution_width.is_empty() {
            b"1280".as_slice()
        } else {
            options.resolution_width.as_slice()
        };
        let resy = if options.resolution_height.is_empty() {
            b"720".as_slice()
        } else {
            options.resolution_height.as_slice()
        };
        text.extend_from_slice(b"[Script Info]\r\nTitle: HikariSub Ass File\r\nPlayResX: ");
        text.extend_from_slice(resx);
        text.extend_from_slice(b"\r\nPlayResY: ");
        text.extend_from_slice(resy);
        text.extend_from_slice(
            b"\r\nScaledBorderAndShadow: yes\r\nWrapStyle: 0\r\nScriptType: v4.00+\r\n\
              Last Style Storage: Default\r\nYCbCr Matrix: TV.601\r\n\r\n[V4+ Styles]\r\n\
              Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
              BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
              BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n\
              Style: ",
        );
        let fields = style_raw_fields(&options.style);
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                text.push(b',');
            }
            text.extend_from_slice(field);
        }
        text.extend_from_slice(
            b"\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, \
              MarginV, Effect, Text\r\n",
        );
    }
    for (i, item) in out.iter().enumerate() {
        if target_fmt == LegacyFormat::Srt {
            text.extend_from_slice((i + 1).to_string().as_bytes());
            text.extend_from_slice(b"\r\n");
        }
        let line = to_line(&item.d, target);
        text.extend_from_slice(&get_raw(item.d.clone(), &line, false));
    }

    let mut parts = match target {
        SubtitleFormat::Ass => load_ass(&text).document,
        SubtitleFormat::Srt => load_srt(&text).document,
        _ => load_line_formats(&text).document,
    };
    if target != SubtitleFormat::Ass && target != SubtitleFormat::Srt {
        parts.format = target;
    }

    let read_back_count = parts.lines().count();
    let mut next_id = source.parts().next_line_id;
    let mut k = 0usize;
    let one_to_one = read_back_count == out.len();
    for s in 0..parts.sections.len() {
        parts.sections.update_records(s, |records| {
            records.update(|record| match record {
                Record::Line(line) => {
                    let mut cloned = (**line).clone();
                    cloned.id = if one_to_one {
                        let id = out[k].id;
                        k += 1;
                        id
                    } else {
                        let id = LineId(next_id);
                        next_id += 1;
                        id
                    };
                    Some(Record::Line(SharedLine::new(cloned)))
                }
                _ => None,
            })
        });
    }
    parts.next_line_id = next_id;

    let mut document = Document::new(parts);
    if target == SubtitleFormat::MicroDvd
        && let Ok(rate) = FrameRate::make(
            (options.fps * 1000.0).round() as i64,
            1000,
            Provenance::Exact,
        )
    {
        apply_frame_rate(&mut document, rate);
    }

    Some(ConversionResult { document, report })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subtitle_load::encode_subtitle;
    use crate::writer::SaveOptions;

    const K_ASS: &str = "[Script Info]\nPlayResX: 640\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\i1}Later{\\i0} line\\Nsecond\n\
        Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,note\n\
        Dialogue: 2,0:00:01.00,0:00:02.00,Sign,Ann,0,0,0,,First\n\
        Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\p1}m 0 0 l 1 1{\\p0}\n\
        Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\i1}Later{\\i0} line\\Nsecond\n";

    fn encoded(doc: &Document<SharedLine>) -> String {
        String::from_utf8(encode_subtitle(doc.parts(), SaveOptions::default())).expect("utf8")
    }

    fn options() -> ConversionOptions {
        let mut o = ConversionOptions::default();
        o.style.name = b"Default".to_vec();
        o.style.fontname = b"Garamond".to_vec();
        o.style.fontsize = b"40".to_vec();
        o.style.scale_x = b"100".to_vec();
        o.style.scale_y = b"100".to_vec();
        o.style.spacing = b"0".to_vec();
        o.style.angle = b"0".to_vec();
        o.style.outline_width = b"2".to_vec();
        o.style.shadow = b"2".to_vec();
        o.style.alignment = b"2".to_vec();
        o.style.margin_left = b"20".to_vec();
        o.style.margin_right = b"20".to_vec();
        o.style.margin_vertical = b"20".to_vec();
        o.style.encoding = b"1".to_vec();
        o
    }

    // parity: Conversion.AssToSrtDropsCommentsDrawingsAndDuplicates
    #[test]
    fn ass_to_srt_drops_comments_drawings_and_duplicates() {
        let ass = Document::new(load_ass(K_ASS.as_bytes()).document);
        let ids: Vec<LineId> = ass.lines().map(|l| l.id).collect();
        let r = convert_document(&ass, SubtitleFormat::Srt, &options()).expect("converted");
        assert_eq!(r.document.parts().format, SubtitleFormat::Srt);
        assert_eq!(
            encoded(&r.document),
            "1\r\n00:00:01,000 --> 00:00:02,000\r\nFirst\r\n\r\n\
             2\r\n00:00:05,000 --> 00:00:06,000\r\n<i>Later</i> line\r\nsecond\r\n\r\n"
        );
        let lines: Vec<_> = r.document.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].id, ids[2]);
        assert_eq!(lines[1].id, ids[4]);
        assert_eq!(
            r.report,
            ConversionReport {
                comments_removed: 1,
                duplicates_removed: 1,
                empty_removed: 1,
                drawings_cleared: 1,
                text_changed: 3,
                fields_dropped: 1,
                markers_dropped: 0,
                times_changed: 0,
                reordered: true,
                header_dropped: true,
            }
        );
    }

    // parity: Conversion.AssToLineFormats
    #[test]
    fn ass_to_line_formats() {
        let ass = Document::new(load_ass(K_ASS.as_bytes()).document);
        let mdvd = convert_document(&ass, SubtitleFormat::MicroDvd, &options()).expect("mdvd");
        assert_eq!(
            encoded(&mdvd.document),
            "{24}{48}First\r\n{120}{144}Later line|second\r\n"
        );
        assert!(mdvd.document.parts().frame_rate.is_some());
        assert_eq!(
            mdvd.document
                .lines()
                .next()
                .unwrap()
                .start
                .value
                .microseconds(),
            1_001_001
        );
        let tmp = convert_document(&ass, SubtitleFormat::TmPlayer, &options()).expect("tmp");
        assert_eq!(
            encoded(&tmp.document),
            "00:00:01:First\r\n00:00:05:Later line|second\r\n"
        );
        let mpl2 = convert_document(&ass, SubtitleFormat::Mpl2, &options()).expect("mpl2");
        assert_eq!(
            encoded(&mpl2.document),
            "[10][20]First\r\n[50][60]Later line|second\r\n"
        );
    }

    // parity: Conversion.SrtToAssWithTheConversionStyleAndPrefix
    #[test]
    fn srt_to_ass_with_the_conversion_style_and_prefix() {
        let srt = Document::new(
            load_srt(b"1\r\n00:00:01,234 --> 00:00:02,000\r\n<i>Hi</i>\r\nthere\r\n\r\n").document,
        );
        let mut o = options();
        o.prefix = b"{\\an8}".to_vec();
        o.resolution_width = b"1920".to_vec();
        o.resolution_height = b"1080".to_vec();
        let r = convert_document(&srt, SubtitleFormat::Ass, &o).expect("ass");
        let file = encoded(&r.document);
        assert!(
            file.contains("PlayResX: 1920\r\nPlayResY: 1080\r\n"),
            "{file}"
        );
        assert!(file.contains("\r\nStyle: Default,Garamond,40,"), "{file}");
        assert!(
            file.contains(
                "Dialogue: 0,0:00:01.23,0:00:02.00,Default,,0,0,0,,{\\an8}{\\i1}Hi{\\i0}\\Nthere\r\n"
            ),
            "{file}"
        );
        assert_eq!(r.report.times_changed, 1);
        assert_eq!(r.report.fields_dropped, 1);
        assert_eq!(
            r.document.lines().next().unwrap().id,
            srt.lines().next().unwrap().id
        );
    }

    // parity: Conversion.NewEndTimesFromTheTextLength
    #[test]
    fn new_end_times_from_the_text_length() {
        let tmp = Document::new(
            load_line_formats(b"00:00:01:short\n00:00:01:a longer line of text here\n").document,
        );
        let r = convert_document(&tmp, SubtitleFormat::Ass, &options()).expect("ass");
        let file = encoded(&r.document);
        assert!(
            file.contains(
                "Dialogue: 0,0:00:01.00,0:00:01.00,Default,,0,0,0,,short\r\n\
                 Dialogue: 0,0:00:01.00,0:00:03.86,Default,,0,0,0,,a longer line of text here\r\n"
            ),
            "{file}"
        );
        let ass = Document::new(load_ass(K_ASS.as_bytes()).document);
        let mut o = options();
        o.new_end_times = true;
        o.time_per_character = 200;
        let mpl2 = convert_document(&ass, SubtitleFormat::Mpl2, &o).expect("mpl2");
        assert_eq!(
            encoded(&mpl2.document),
            "[10][20]First\r\n[50][10]Later line|second\r\n[50][84]Later line|second\r\n"
        );
        let tmp_out = convert_document(&ass, SubtitleFormat::TmPlayer, &o).expect("tmp");
        assert_eq!(
            encoded(&tmp_out.document),
            "00:00:01:First\r\n00:00:05:Later line|second\r\n"
        );
    }

    // parity: Conversion.RefusedForTheSameFormatPlainTextOrAnInvalidFps
    #[test]
    fn refused_for_the_same_format_plain_text_or_an_invalid_fps() {
        let ass = Document::new(load_ass(K_ASS.as_bytes()).document);
        assert!(convert_document(&ass, SubtitleFormat::Ass, &options()).is_none());
        assert!(convert_document(&ass, SubtitleFormat::PlainText, &options()).is_none());
        let mut o = options();
        o.fps = 0.5;
        assert!(convert_document(&ass, SubtitleFormat::Srt, &o).is_none());
        o.fps = f64::NAN;
        assert!(convert_document(&ass, SubtitleFormat::MicroDvd, &o).is_none());
        o.fps = f64::INFINITY;
        assert!(convert_document(&ass, SubtitleFormat::MicroDvd, &o).is_none());
    }
}
