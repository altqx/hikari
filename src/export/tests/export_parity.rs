use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use hikari_ass::{SaveOptions, encode_ass, load_ass, load_subtitle};
use hikari_document::SubtitleDocument;
use hikari_export::{
    ExportFormat, ExportLoss, ExportOptions, ExportResult, SRV3_SOFT_SHADOW, Srv3StyleOptions,
    TtmlProfile, export_document, set_srv3_style_options,
};
use hikari_subtitle::{LineId, SubtitleFormat};

const DEFAULT_STYLE: &str = "Style: Default,Arial,72,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,60,60,54,1\n";

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo")
        .join("tests/fixtures/export")
}

fn read_fixture(name: &str) -> SubtitleDocument {
    let bytes = fs::read(fixtures_dir().join(format!("{name}.ass"))).expect("fixture");
    SubtitleDocument::new(load_ass(&bytes).document)
}

fn ass_with_styles(styles: &str, events: &str) -> SubtitleDocument {
    let file = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\
         \n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
         MarginL, MarginR, MarginV, Encoding\n{styles}\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n{events}"
    );
    SubtitleDocument::new(load_ass(file.as_bytes()).document)
}

fn ass(events: &str) -> SubtitleDocument {
    ass_with_styles(DEFAULT_STYLE, events)
}

fn exported(d: &SubtitleDocument, format: ExportFormat, options: &ExportOptions) -> String {
    String::from_utf8(export_document(d, format, options).bytes).expect("utf8")
}

fn ttml_options(profile: TtmlProfile, frames: bool) -> ExportOptions {
    ExportOptions {
        ttml_profile: profile,
        ttml_frames: frames,
        language: b"en".to_vec(),
        ..ExportOptions::default()
    }
}

fn goldens() -> Vec<(ExportFormat, &'static str, ExportOptions)> {
    vec![
        (ExportFormat::Srt, "srt", ExportOptions::default()),
        (ExportFormat::WebVtt, "vtt", ExportOptions::default()),
        (ExportFormat::Sbv, "sbv", ExportOptions::default()),
        (ExportFormat::PlainText, "txt", ExportOptions::default()),
        (ExportFormat::MicroDvd, "sub", ExportOptions::default()),
        (ExportFormat::Mpl2, "mpl2.txt", ExportOptions::default()),
        (ExportFormat::TMPlayer, "tmp.txt", ExportOptions::default()),
        (
            ExportFormat::Ttml,
            "ttml",
            ttml_options(TtmlProfile::Generic, false),
        ),
        (
            ExportFormat::Dfxp,
            "dfxp",
            ttml_options(TtmlProfile::Generic, true),
        ),
        (
            ExportFormat::Ttml,
            "netflix.ttml",
            ttml_options(TtmlProfile::Netflix, false),
        ),
    ]
}

fn losses_of(r: &ExportResult, id: LineId) -> u32 {
    r.notes
        .iter()
        .find(|n| n.line == id)
        .map_or(0, |n| n.losses)
}

fn elements<'a>(xml: &'a str, name: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let open = format!("<{name} ");
    let mut pos = 0;
    while let Some(rel) = xml[pos..].find(&open) {
        let at = pos + rel;
        let end = at + xml[at..].find('>').expect("close tag");
        out.push(&xml[at..end]);
        pos = at + 1;
    }
    out
}

fn attribute_of<'a>(element: &'a str, name: &str) -> &'a str {
    let key = format!(" {name}=\"");
    let Some(at) = element.find(&key) else {
        return "";
    };
    let start = at + key.len();
    let end = start + element[start..].find('"').expect("closing quote");
    &element[start..end]
}

fn percentages(value: &str) -> Vec<f64> {
    let mut out = Vec::new();
    for part in value.split_whitespace() {
        if part.len() < 2 || !part.ends_with('%') || part.starts_with('-') {
            return Vec::new();
        }
        out.push(part[..part.len() - 1].parse::<f64>().expect("percent"));
    }
    if out.len() == 2 { out } else { Vec::new() }
}

fn assert_imsc_layout(ttml: &str) {
    let mut boxes = Vec::new();
    for region in elements(ttml, "region") {
        let origin = percentages(attribute_of(region, "tts:origin"));
        let extent = percentages(attribute_of(region, "tts:extent"));
        assert_eq!(origin.len(), 2, "{region}");
        assert_eq!(extent.len(), 2, "{region}");
        assert!(origin[0] + extent[0] <= 100.0, "{region}");
        assert!(origin[1] + extent[1] <= 100.0, "{region}");
        boxes.push((origin[0], origin[1], extent[0], extent[1]));
    }
    assert!(boxes.len() <= 4);
    for i in 0..boxes.len() {
        for j in (i + 1)..boxes.len() {
            let a = boxes[i];
            let b = boxes[j];
            assert!(
                a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1,
                "regions {i} and {j} overlap"
            );
        }
    }
    for style in elements(ttml, "style") {
        let outline = attribute_of(style, "tts:textOutline");
        if !outline.is_empty() {
            assert!(outline.ends_with("em"), "{style}");
            let thickness = outline.rsplit(' ').next().unwrap();
            let val: f64 = thickness[..thickness.len() - 2].parse().expect("em");
            assert!(val <= 0.1, "{style}");
        }
    }
}

// parity: Export.FixturesMatchTheirGoldens
#[test]
fn fixtures_match_their_goldens() {
    let golden_dir = fixtures_dir().join("golden");
    for name in ["plain", "karaoke", "typesetting"] {
        let document = read_fixture(name);
        for (format, ext, options) in goldens() {
            let path = golden_dir.join(format!("{name}.{ext}"));
            let want = fs::read_to_string(&path).expect("golden");
            let got = exported(&document, format, &options);
            assert_eq!(got, want, "mismatch for {}", path.display());
        }
    }
}

// parity: Export.TheDocumentStaysAsItWas
#[test]
fn the_document_stays_as_it_was() {
    let document = read_fixture("typesetting");
    let before = encode_ass(document.parts(), SaveOptions::default());
    for (format, _, options) in goldens() {
        let _ = export_document(&document, format, &options);
    }
    assert_eq!(encode_ass(document.parts(), SaveOptions::default()), before);
}

// parity: Export.VttAndSbvCuesReadBack
#[test]
fn vtt_and_sbv_cues_read_back() {
    let document = read_fixture("plain");
    let sbv = exported(&document, ExportFormat::Sbv, &ExportOptions::default());
    let mut lines = sbv.lines();
    assert_eq!(lines.next(), Some("0:00:01.000,0:00:03.500"));
    assert_eq!(lines.next(), Some("Good morning."));

    let vtt = exported(&document, ExportFormat::WebVtt, &ExportOptions::default());
    assert!(vtt.starts_with("WEBVTT\n"));
    assert!(vtt.contains(
        "\n00:00:08.500 --> 00:00:10.000\n<c.Default><b>Hurry</b> &amp; bring the &lt;notes&gt;!</c>\n"
    ));
}

// parity: Export.CommentsAndEmptyLinesAreSkippedAndCounted
#[test]
fn comments_and_empty_lines_are_skipped_and_counted() {
    let r = export_document(
        &read_fixture("plain"),
        ExportFormat::Srt,
        &ExportOptions::default(),
    );
    assert_eq!(r.comments_skipped, 1);
    assert_eq!(r.empty_skipped, 1);
    assert_eq!(r.lines_written, 6);
}

// parity: Export.OnlyTheChosenLines
#[test]
fn only_the_chosen_lines() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Two\n");
    let o = ExportOptions {
        lines: Some(BTreeSet::from([d.lines().nth(1).unwrap().id])),
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::Srt, &o),
        "1\r\n00:00:03,000 --> 00:00:04,000\r\nTwo\r\n\r\n"
    );
}

// parity: Export.SrtTagsNestAndColoursAreOptional
#[test]
fn srt_tags_nest_and_colours_are_optional() {
    let d = ass(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1}a{\\i1}b{\\b0}c{\\c&H0000FF&}d\n",
    );
    assert_eq!(
        exported(&d, ExportFormat::Srt, &ExportOptions::default()),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\n<b>a<i>b</i></b><i>cd</i>\r\n\r\n"
    );
    let o = ExportOptions {
        srt_font_colour: true,
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::Srt, &o),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\n<b>a<i>b</i></b><i>c<font color=\"#FF0000\">d</font></i>\r\n\r\n"
    );
    let id = d.lines().next().unwrap().id;
    assert_ne!(
        losses_of(
            &export_document(&d, ExportFormat::Srt, &ExportOptions::default()),
            id
        ) & ExportLoss::Colour.bit(),
        0
    );
    assert_eq!(
        losses_of(&export_document(&d, ExportFormat::Srt, &o), id) & ExportLoss::Colour.bit(),
        0
    );
}

// parity: Export.SrtAlignmentTagsAreOptional
#[test]
fn srt_alignment_tags_are_optional() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}Top\n");
    assert_eq!(
        exported(&d, ExportFormat::Srt, &ExportOptions::default()),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\n{\\an8}Top\r\n\r\n"
    );
    let o = ExportOptions {
        srt_alignment_tags: false,
        ..ExportOptions::default()
    };
    let r = export_document(&d, ExportFormat::Srt, &o);
    assert_eq!(
        String::from_utf8(r.bytes.clone()).unwrap(),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\nTop\r\n\r\n"
    );
    assert_eq!(
        losses_of(&r, d.lines().next().unwrap().id),
        ExportLoss::Position.bit()
    );
}

// parity: Export.OverlapsMergeIntoOneCuePerStretch
#[test]
fn overlaps_merge_into_one_cue_per_stretch() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:04.00,Default,,0,0,0,,Bottom\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\an8}Top\n");
    let o = ExportOptions {
        merge_overlaps: true,
        ..ExportOptions::default()
    };
    let r = export_document(&d, ExportFormat::Srt, &o);
    assert_eq!(
        String::from_utf8(r.bytes.clone()).unwrap(),
        "1\r\n00:00:01,000 --> 00:00:02,000\r\nBottom\r\n\r\n\
         2\r\n00:00:02,000 --> 00:00:03,000\r\nTop\r\nBottom\r\n\r\n\
         3\r\n00:00:03,000 --> 00:00:04,000\r\nBottom\r\n\r\n"
    );
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    assert_ne!(losses_of(&r, ids[0]) & ExportLoss::Merged.bit(), 0);
    assert_ne!(losses_of(&r, ids[1]) & ExportLoss::Merged.bit(), 0);
    assert!(!exported(&d, ExportFormat::Srt, &ExportOptions::default()).contains("Top\r\nBottom"));
}

// parity: Export.VttCuesArePlacedFromAlignmentPositionAndMargins
#[test]
fn vtt_cues_are_placed_from_alignment_position_and_margins() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Bottom\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}Top\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an1}Left\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an9\\pos(1440,270)}Placed\n");
    let mut o = ExportOptions {
        vtt_styles: false,
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::WebVtt, &o),
        "WEBVTT\n\
         \n00:00:01.000 --> 00:00:02.000\nBottom\n\
         \n00:00:01.000 --> 00:00:02.000 line:5%,start\nTop\n\
         \n00:00:01.000 --> 00:00:02.000 line:95%,end position:3.12%,line-left align:left\nLeft\n\
         \n00:00:01.000 --> 00:00:02.000 line:25%,start position:75%,line-right align:right\nPlaced\n"
    );
    o.vtt_positions = false;
    let r = export_document(&d, ExportFormat::WebVtt, &o);
    assert!(
        !String::from_utf8(r.bytes.clone())
            .unwrap()
            .contains("line:")
    );
    assert_eq!(
        losses_of(&r, d.lines().nth(1).unwrap().id),
        ExportLoss::Position.bit()
    );
}

// parity: Export.VttKaraokeTimestampsAreOptional
#[test]
fn vtt_karaoke_timestamps_are_optional() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}ka{\\k30}ra{\\k50}oke\n");
    let mut o = ExportOptions {
        vtt_styles: false,
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::WebVtt, &o),
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nkaraoke\n"
    );
    let id = d.lines().next().unwrap().id;
    assert_eq!(
        losses_of(&export_document(&d, ExportFormat::WebVtt, &o), id),
        ExportLoss::Karaoke.bit()
    );
    o.vtt_karaoke = true;
    let r = export_document(&d, ExportFormat::WebVtt, &o);
    assert_eq!(
        String::from_utf8(r.bytes.clone()).unwrap(),
        "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\nka<00:00:01.200>ra<00:00:01.500>oke\n"
    );
    assert_eq!(losses_of(&r, id), 0);
}

// parity: Export.VttStylesBecomeCueClasses
#[test]
fn vtt_styles_become_cue_classes() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Plain {\\c&H00FF00&}green\n");
    assert_eq!(
        exported(&d, ExportFormat::WebVtt, &ExportOptions::default()),
        "WEBVTT\n\nSTYLE\n\
         ::cue(.Default) { color: #FFFFFF; font-family: \"Arial\"; background-color: transparent; }\n\
         ::cue(.c00ff00) { color: #00FF00; }\n\
         \n00:00:01.000 --> 00:00:02.000\n<c.Default>Plain <c.c00ff00>green</c></c>\n"
    );
}

// parity: Export.PlainTextTimesAndActorsAreOptional
#[test]
fn plain_text_times_and_actors_are_optional() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,Aoi,0,0,0,,Two\\Nrows\n");
    assert_eq!(
        exported(&d, ExportFormat::PlainText, &ExportOptions::default()),
        "Two rows\n"
    );
    let o = ExportOptions {
        text_times: true,
        text_actors: true,
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::PlainText, &o),
        "0:00:01.000\t0:00:02.000\tAoi: Two rows\n"
    );
}

// parity: Export.MicroDvdUsesTheFrameRate
#[test]
fn micro_dvd_uses_the_frame_rate() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}One{\\i0}\\NTwo\n");
    let mut o = ExportOptions {
        fps: 25.0,
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::MicroDvd, &o),
        "{25}{50}{y:i}One|Two\r\n"
    );
    o.fps = 0.0;
    assert_eq!(
        exported(&d, ExportFormat::MicroDvd, &o),
        "{24}{48}{y:i}One|Two\r\n"
    );
}

// parity: Export.TmPlayerClearsTheScreenAfterALine
#[test]
fn tm_player_clears_the_screen_after_a_line() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,One\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Two\n");
    assert_eq!(
        exported(&d, ExportFormat::TMPlayer, &ExportOptions::default()),
        "00:00:01:One\r\n00:00:03:Two\r\n00:00:04:\r\n"
    );
}

// parity: Export.TheReportListsEveryApproximation
#[test]
fn the_report_lists_every_approximation() {
    let d = read_fixture("typesetting");
    let r = export_document(&d, ExportFormat::WebVtt, &ExportOptions::default());
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    assert_eq!(losses_of(&r, ids[0]), 0);
    assert_eq!(
        losses_of(&r, ids[1]),
        ExportLoss::Font.bit() | ExportLoss::Rotation.bit()
    );
    assert_eq!(
        losses_of(&r, ids[2]),
        ExportLoss::Movement.bit() | ExportLoss::Fade.bit()
    );
    assert_eq!(
        losses_of(&r, ids[3]),
        ExportLoss::Clip.bit() | ExportLoss::Transform.bit() | ExportLoss::Outline.bit()
    );
    assert_eq!(losses_of(&r, ids[4]), ExportLoss::Drawing.bit());
    assert_eq!(losses_of(&r, ids[6]), ExportLoss::Effect.bit());

    let sbv = export_document(&d, ExportFormat::Sbv, &ExportOptions::default());
    assert_eq!(losses_of(&sbv, ids[0]), ExportLoss::Position.bit());
    assert_eq!(
        losses_of(&sbv, ids[2]),
        ExportLoss::Movement.bit()
            | ExportLoss::Fade.bit()
            | ExportLoss::Colour.bit()
            | ExportLoss::Position.bit()
    );
    assert_eq!(
        losses_of(&sbv, ids[7]),
        ExportLoss::Formatting.bit() | ExportLoss::Position.bit()
    );
}

// parity: Export.TtmlCarriesStylesRegionsAndInlineFormatting
#[test]
fn ttml_carries_styles_regions_and_inline_formatting() {
    let d = ass(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}One{\\i0} & <two>\\N{\\c&H0000FF&}red\n",
    );
    let o = ExportOptions {
        language: b"en".to_vec(),
        ..ExportOptions::default()
    };
    assert_eq!(
        exported(&d, ExportFormat::Ttml, &o),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<tt xmlns=\"http://www.w3.org/ns/ttml\" xmlns:ttp=\"http://www.w3.org/ns/ttml#parameter\" ",
            "xmlns:tts=\"http://www.w3.org/ns/ttml#styling\" xml:lang=\"en\" ",
            "ttp:profile=\"http://www.w3.org/ns/ttml/profile/imsc1/text\">\n",
            "  <head>\n",
            "    <styling>\n",
            "      <style xml:id=\"Default\" tts:fontFamily=\"Arial,proportionalSansSerif\" tts:fontSize=\"100%\" ",
            "tts:color=\"#FFFFFFFF\"/>\n",
            "    </styling>\n",
            "    <layout>\n",
            "      <region xml:id=\"bottom\" tts:origin=\"3.12% 65%\" tts:extent=\"93.75% 30%\" ",
            "tts:displayAlign=\"after\"/>\n",
            "    </layout>\n",
            "  </head>\n",
            "  <body>\n",
            "    <div>\n",
            "      <p begin=\"00:00:01.000\" end=\"00:00:02.000\" region=\"bottom\" style=\"Default\" ",
            "tts:textAlign=\"center\"><span tts:fontStyle=\"italic\">One</span> &amp; &lt;two&gt;<br/>",
            "<span tts:color=\"#FF0000\">red</span></p>\n",
            "    </div>\n",
            "  </body>\n",
            "</tt>\n",
        )
    );
    assert!(export_document(&d, ExportFormat::Ttml, &o).notes.is_empty());
}

// parity: Export.DfxpLeavesOutTheImscProfile
#[test]
fn dfxp_leaves_out_the_imsc_profile() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n");
    let mut ttml = exported(&d, ExportFormat::Ttml, &ExportOptions::default());
    let profile = " ttp:profile=\"http://www.w3.org/ns/ttml/profile/imsc1/text\"";
    let at = ttml.find(profile).expect("profile");
    ttml.replace_range(at..at + profile.len(), "");
    assert_eq!(
        exported(&d, ExportFormat::Dfxp, &ExportOptions::default()),
        ttml
    );
    assert!(ttml.contains(" xml:lang=\"\""));
}

// parity: Export.TtmlTimesInFramesFollowTheFrameRate
#[test]
fn ttml_times_in_frames_follow_the_frame_rate() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n");
    let mut o = ExportOptions {
        ttml_frames: true,
        ..ExportOptions::default()
    };
    for (fps, rate, times) in [
        (25.0, " ttp:frameRate=\"25\">", "begin=\"25f\" end=\"50f\""),
        (
            23.976,
            " ttp:frameRate=\"24\" ttp:frameRateMultiplier=\"1000 1001\">",
            "begin=\"24f\" end=\"48f\"",
        ),
        (
            30_000.0 / 1_001.0,
            " ttp:frameRate=\"30\" ttp:frameRateMultiplier=\"1000 1001\">",
            "begin=\"30f\" end=\"60f\"",
        ),
        (
            12.5,
            " ttp:frameRate=\"13\" ttp:frameRateMultiplier=\"25 26\">",
            "begin=\"13f\" end=\"25f\"",
        ),
    ] {
        o.fps = fps;
        let out = exported(&d, ExportFormat::Ttml, &o);
        assert!(out.contains(rate), "{fps}\n{out}");
        assert!(out.contains(times), "{fps}\n{out}");
    }
    o.ttml_frames = false;
    assert!(!exported(&d, ExportFormat::Ttml, &o).contains("ttp:frameRate"));
}

// parity: Export.TtmlPlacesLinesInRegionsThatNeverOverlap
#[test]
fn ttml_places_lines_in_regions_that_never_overlap() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Bottom\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}Top\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an4}Middle left\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an3\\pos(1800,500)}Placed\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,200,0,0,,Own margin\n");
    let r = export_document(&d, ExportFormat::Ttml, &ExportOptions::default());
    let out = String::from_utf8(r.bytes.clone()).unwrap();
    assert_imsc_layout(&out);
    let ps = elements(&out, "p");
    assert_eq!(ps.len(), 5);
    let want = [
        ("bottom", "center"),
        ("top", "center"),
        ("middle", "left"),
        ("middle", "right"),
        ("bottom", "center"),
    ];
    for (i, &(reg, align)) in want.iter().enumerate() {
        assert_eq!(attribute_of(ps[i], "region"), reg);
        assert_eq!(attribute_of(ps[i], "tts:textAlign"), align);
    }
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    for &id in &ids[..3] {
        assert_eq!(losses_of(&r, id), 0);
    }
    assert_eq!(losses_of(&r, ids[3]), ExportLoss::Position.bit());
    assert_eq!(losses_of(&r, ids[4]), ExportLoss::Position.bit());
}

// parity: Export.TtmlGoldensKeepTheImscLayoutRules
#[test]
fn ttml_goldens_keep_the_imsc_layout_rules() {
    let golden_dir = fixtures_dir().join("golden");
    for name in ["plain", "karaoke", "typesetting"] {
        for ext in ["ttml", "dfxp", "netflix.ttml"] {
            let text =
                fs::read_to_string(golden_dir.join(format!("{name}.{ext}"))).expect("golden");
            assert_imsc_layout(&text);
        }
    }
}

// parity: Export.NetflixTtmlKeepsItalicsOnly
#[test]
fn netflix_ttml_keeps_only_italics_and_top_or_bottom_in_frames() {
    let d = ass(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\b1\\i1\\c&H0000FF&}it\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\an8}top\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\an5}mid\n",
    );
    let o = ExportOptions {
        ttml_profile: TtmlProfile::Netflix,
        fps: 25.0,
        ..ExportOptions::default()
    };
    let r = export_document(&d, ExportFormat::Ttml, &o);
    let out = String::from_utf8(r.bytes.clone()).unwrap();
    assert_imsc_layout(&out);
    assert!(out.contains(" ttp:frameRate=\"25\">"));
    assert!(out.contains("<span tts:fontStyle=\"italic\">it</span>"));
    for absent in [
        "tts:color",
        "tts:fontWeight",
        "tts:fontFamily",
        "tts:fontSize",
        "<style",
        "middle",
    ] {
        assert!(!out.contains(absent), "unexpected {absent} in {out}");
    }
    let ps = elements(&out, "p");
    assert_eq!(ps.len(), 3);
    assert_eq!(attribute_of(ps[1], "region"), "top");
    assert_eq!(attribute_of(ps[2], "region"), "bottom");
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    assert_eq!(
        losses_of(&r, ids[0]),
        ExportLoss::Colour.bit() | ExportLoss::Formatting.bit()
    );
    assert_eq!(losses_of(&r, ids[1]), 0);
    assert_eq!(losses_of(&r, ids[2]), ExportLoss::Position.bit());
}

// parity: Export.TtmlIdsAndFontNamesAreEscaped
#[test]
fn ttml_ids_and_font_names_are_escaped() {
    let d = ass_with_styles(
        "Style: top,Times New Roman,72,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,0,0,0,1\n\
         Style: 1 x,My \"Font\",72,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,0,2,0,0,0,1\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,top,,0,0,0,,a\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,1 x,,0,0,0,,b\n",
    );
    let out = exported(&d, ExportFormat::Ttml, &ExportOptions::default());
    let styles = elements(&out, "style");
    assert_eq!(styles.len(), 2);
    assert_eq!(attribute_of(styles[0], "xml:id"), "top_2");
    assert_eq!(
        attribute_of(styles[0], "tts:fontFamily"),
        "&quot;Times New Roman&quot;,proportionalSansSerif"
    );
    assert_eq!(attribute_of(styles[1], "xml:id"), "s1_x");
    assert_eq!(
        attribute_of(styles[1], "tts:fontFamily"),
        "&quot;My \\&quot;Font\\&quot;&quot;,proportionalSansSerif"
    );
}

// parity: Export.Srv3OfTheFixturesIsWhatYtSubConverterWrites
#[test]
fn srv3_of_the_fixtures_is_what_yt_sub_converter_writes() {
    for name in ["plain", "karaoke", "typesetting"] {
        let actual = exported(
            &read_fixture(name),
            ExportFormat::Srv3,
            &ExportOptions::default(),
        );
        let expected =
            fs::read_to_string(fixtures_dir().join(format!("srv3/golden/hikari-{name}.ytt")))
                .expect("golden");
        assert_eq!(actual, expected, "mismatch on {name}");
    }
}

// parity: Export.Srv3HasOnlyTheChosenLines
#[test]
fn srv3_has_only_the_chosen_lines() {
    let d = ass("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,first\n\
         Comment: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,note\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,second\n");
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    let o = ExportOptions {
        lines: Some(BTreeSet::from([ids[1], ids[2]])),
        ..ExportOptions::default()
    };
    let r = export_document(&d, ExportFormat::Srv3, &o);
    let out = String::from_utf8(r.bytes).unwrap();
    assert!(!out.contains("first"));
    assert!(out.contains("second"));
    assert_eq!(r.lines_written, 1);
    assert_eq!(r.comments_skipped, 1);
}

// parity: Export.Srv3LeavesOutAttachedFontsAndGraphics
#[test]
fn srv3_leaves_out_attached_fonts_and_graphics() {
    let events = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,hello\n";
    let plain = ass(events);
    let attached = ass(&format!(
        "{events}\n[Fonts]\nfontname: a.ttf\n!!!!!!!!\n[Graphics]\nfilename: b.png\n[)!!\n"
    ));
    let r = export_document(&attached, ExportFormat::Srv3, &ExportOptions::default());
    assert!(r.refusal.is_empty());
    assert_eq!(
        String::from_utf8(r.bytes).unwrap(),
        exported(&plain, ExportFormat::Srv3, &ExportOptions::default())
    );
}

// parity: Export.Srv3ReportsTheTagsYtSubConverterIgnores
#[test]
fn srv3_reports_the_tags_yt_sub_converter_ignores() {
    let d = ass(
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\frz30\\clip(0,0,9,9)\\bord2\\p0\\s0}a\n\
         Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\kf20}b{\\fscx120\\s1}c\n\
         Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,Banner;10,{\\p1}m 0 0 l 9 9{\\p0}\n\
         Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\pos(9,9)\\fad(9,9)\\b1\\k20}kept\n",
    );
    let r = export_document(&d, ExportFormat::Srv3, &ExportOptions::default());
    let ids: Vec<LineId> = d.lines().map(|l| l.id).collect();
    assert_eq!(
        losses_of(&r, ids[0]),
        ExportLoss::Rotation.bit() | ExportLoss::Clip.bit() | ExportLoss::Outline.bit()
    );
    assert_eq!(
        losses_of(&r, ids[1]),
        ExportLoss::Karaoke.bit() | ExportLoss::Font.bit() | ExportLoss::Formatting.bit()
    );
    assert_eq!(
        losses_of(&r, ids[2]),
        ExportLoss::Drawing.bit() | ExportLoss::Effect.bit()
    );
    assert_eq!(losses_of(&r, ids[3]), 0);
}

// parity: Export.Srv3RefusalIsYtSubConvertersReason
#[test]
fn srv3_refusal_is_yt_sub_converters_reason() {
    let d = SubtitleDocument::new(
        load_ass(
            b"[Script Info]\nPlayResX: 640\n\n[Events]\n\
              Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
              Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
        )
        .document,
    );
    let r = export_document(&d, ExportFormat::Srv3, &ExportOptions::default());
    assert!(!r.refusal.is_empty());
    assert!(r.bytes.is_empty());
    assert_eq!(r.lines_written, 0);
}

// parity: Export.Srv3UsesTheStyleOptionsSavedInTheFile
#[test]
fn srv3_uses_the_style_options_saved_in_the_file() {
    let mut d = ass_with_styles(
        "Style: YTGlow,Roboto,38,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,2,2,10,10,10,1\n",
        "Dialogue: 0,0:00:01.00,0:00:03.00,YTGlow,,0,0,0,,Hello\n",
    );
    assert!(exported(&d, ExportFormat::Srv3, &ExportOptions::default()).contains("et=\"3\""));
    assert!(set_srv3_style_options(
        &mut d,
        &[Srv3StyleOptions {
            style: b"YTGlow".to_vec(),
            shadows: SRV3_SOFT_SHADOW,
            ..Srv3StyleOptions::default()
        }]
    ));
    let out = exported(&d, ExportFormat::Srv3, &ExportOptions::default());
    assert!(!out.contains("et=\"3\""));
    assert!(out.contains("et=\"4\""));
}

// parity: Export.SrtReadsBackWithTheSameTimesAndText
#[test]
fn srt_reads_back_with_the_same_times_and_text() {
    let document = read_fixture("plain");
    let srt = export_document(&document, ExportFormat::Srt, &ExportOptions::default()).bytes;
    let back = load_subtitle(&srt, "srt").expect("srt read back");
    let lines: Vec<_> = back.document.lines().collect();
    assert_eq!(lines.len(), 6);
    assert_eq!(lines[0].start.value.microseconds(), 1_000_000);
    assert_eq!(lines[0].end.value.microseconds(), 3_500_000);
    assert_eq!(
        lines[1].text,
        b"You're late <i>again</i>.\\NWe start at eight."
    );
    assert_eq!(lines[5].end.value.microseconds(), 17_250_000);
}

// parity: Export.FrameAndLineFormatsReadBack
#[test]
fn frame_and_line_formats_read_back() {
    let document = read_fixture("plain");
    let options = ExportOptions {
        fps: 25.0,
        ..ExportOptions::default()
    };
    for (format, expected_format) in [
        (ExportFormat::MicroDvd, SubtitleFormat::MicroDvd),
        (ExportFormat::Mpl2, SubtitleFormat::Mpl2),
        (ExportFormat::TMPlayer, SubtitleFormat::TmPlayer),
    ] {
        let bytes = export_document(&document, format, &options).bytes;
        let back = load_subtitle(&bytes, "txt").expect("line format read back");
        let lines: Vec<_> = back.document.lines().collect();
        assert!(!lines.is_empty(), "{format:?}");
        assert_eq!(back.document.format, expected_format, "{format:?}");
        assert!(
            String::from_utf8_lossy(&lines[0].text).contains("Good morning."),
            "{format:?}: {}",
            String::from_utf8_lossy(&lines[0].text)
        );
    }
}
