use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_export::{
    SRV3_BEVEL, SRV3_GLOW, SRV3_HARD_SHADOW, SRV3_SOFT_SHADOW, Srv3StyleOptions,
    is_srv3_built_in_style, set_srv3_style_options, srv3_default_options, srv3_from_ass,
    srv3_style_options,
};

fn export_fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo")
        .join("tests/fixtures/export")
}

fn srv3_dir() -> PathBuf {
    export_fixtures_dir().join("srv3")
}

fn to_u16(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn script_u16(path: &Path) -> Vec<u16> {
    let text = fs::read_to_string(path).expect("read fixture");
    to_u16(&text)
}

fn converted(input: &Path, options: &[Srv3StyleOptions]) -> String {
    match srv3_from_ass(&script_u16(input), options) {
        Ok(bytes) => String::from_utf8(bytes).expect("utf8"),
        Err(reason) => format!("refused: {reason}"),
    }
}

fn element<'a>(block: &'a str, name: &str) -> &'a str {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    let Some(start) = block.find(&open) else {
        return "";
    };
    let rest = &block[start + open.len()..];
    let end = rest.find(&close).expect("close tag");
    &rest[..end]
}

fn colour(html: &str) -> Option<u32> {
    if html.is_empty() {
        return None;
    }
    Some(u32::from_str_radix(&html[1..], 16).expect("hex color"))
}

fn test_options() -> Vec<Srv3StyleOptions> {
    let xml = fs::read_to_string(srv3_dir().join("StyleOptions.xml")).expect("StyleOptions.xml");
    let mut out = Vec::new();
    let mut at = 0usize;
    while let Some(rel) = xml[at..].find("<Style>") {
        let start = at + rel;
        let end = xml[start..].find("</Style>").expect("</Style>") + start;
        let block = &xml[start..end];
        let shadows_str = element(block, "ShadowType");
        let mut shadows = 0u8;
        for (word, bit) in [
            ("Glow", SRV3_GLOW),
            ("HardShadow", SRV3_HARD_SHADOW),
            ("SoftShadow", SRV3_SOFT_SHADOW),
            ("Bevel", SRV3_BEVEL),
        ] {
            if shadows_str.contains(word) {
                shadows |= bit;
            }
        }
        out.push(Srv3StyleOptions {
            style: element(block, "Name").as_bytes().to_vec(),
            shadows,
            karaoke: element(block, "IsKaraoke") == "true",
            current_word_text: colour(element(block, "CurrentWordTextColor")),
            current_word_outline: colour(element(block, "CurrentWordOutlineColor")),
            current_word_shadow: colour(element(block, "CurrentWordShadowColor")),
        });
        at = end;
    }
    out
}

fn inputs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(srv3_dir().join("inputs"))
        .expect("inputs dir")
        .map(|e| e.expect("entry").path())
        .collect();
    out.sort();
    out
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).expect("utf8")
}

fn loaded(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

// parity: Srv3.YtSubConverterSamplesAndTestsMatchItsOutputByteForByte
#[test]
fn yt_sub_converter_samples_and_tests_match_its_output_byte_for_byte() {
    let list = inputs();
    assert_eq!(list.len(), 21);
    for input in list {
        let stem = input.file_stem().unwrap().to_str().unwrap();
        let golden = fs::read_to_string(srv3_dir().join(format!("golden/{stem}.ytt"))).unwrap();
        assert_eq!(converted(&input, &[]), golden, "mismatch on {stem}");
    }
}

// parity: Srv3.StyleOptionsMatchYtSubConverterWithTheSameOptions
#[test]
fn style_options_match_yt_sub_converter_with_the_same_options() {
    let options = test_options();
    assert_eq!(options.len(), 38);
    let mut with_options = 0usize;
    for input in inputs() {
        let stem = input.file_stem().unwrap().to_str().unwrap();
        let opt_golden = srv3_dir().join(format!("golden/{stem}.options.ytt"));
        let plain_golden = srv3_dir().join(format!("golden/{stem}.ytt"));
        let golden_path = if opt_golden.exists() {
            with_options += 1;
            opt_golden
        } else {
            plain_golden
        };
        let golden = fs::read_to_string(&golden_path).unwrap();
        assert_eq!(converted(&input, &options), golden, "mismatch on {stem}");
    }
    assert_eq!(with_options, 5);
}

// parity: Srv3.HikariExportFixturesMatchYtSubConverter
#[test]
fn hikari_export_fixtures_match_yt_sub_converter() {
    for name in ["plain", "karaoke", "typesetting"] {
        let input = export_fixtures_dir().join(format!("{name}.ass"));
        let golden =
            fs::read_to_string(srv3_dir().join(format!("golden/hikari-{name}.ytt"))).unwrap();
        assert_eq!(converted(&input, &[]), golden, "mismatch on {name}");
    }
}

// parity: Srv3.OptionsForABuiltInStyleNameReplaceTheBuiltInOnes
#[test]
fn options_for_a_built_in_style_name_replace_the_built_in_ones() {
    let ass = concat!(
        "[Script Info]\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
        "MarginR, MarginV, Encoding\n",
        "Style: YTGlow,Roboto,38,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:03.00,YTGlow,,0,0,0,,Hello\n",
    );
    let built_in = String::from_utf8(srv3_from_ass(&to_u16(ass), &[]).expect("ok")).unwrap();
    assert!(built_in.contains("et=\"3\""));

    let soft = String::from_utf8(
        srv3_from_ass(
            &to_u16(ass),
            &[Srv3StyleOptions {
                style: b"YTGlow".to_vec(),
                shadows: SRV3_SOFT_SHADOW,
                ..Srv3StyleOptions::default()
            }],
        )
        .expect("ok"),
    )
    .unwrap();
    assert!(!soft.contains("et=\"3\""));
    assert!(soft.contains("et=\"4\""));
}

// parity: Srv3.ScriptsYtSubConverterRefusesAreRefusedWithItsReason
#[test]
fn scripts_yt_sub_converter_refuses_are_refused_with_its_reason() {
    assert_eq!(
        srv3_from_ass(&to_u16("[Script Info]\nPlayResX: 640\n"), &[]).unwrap_err(),
        "The given key was not present in the dictionary."
    );
    assert_eq!(
        srv3_from_ass(&to_u16("[Script Info]\nnot an item\n"), &[]).unwrap_err(),
        "Unrecognized line in .ass"
    );
}

// parity: Srv3.StyleOptionsAreNumberedScriptInfoKeysWrittenAsOneBlock
#[test]
fn style_options_are_numbered_script_info_keys_written_as_one_block() {
    let mut d = loaded(concat!(
        "[Script Info]\nTitle: x\nHikari srv3 1: Old,glow,-,,,\nPlayResX: 1280\n",
        "Hikari srv3 2: Gone,none,-,,,\nPlayResY: 720\n\n[Events]\n"
    ));
    assert!(set_srv3_style_options(
        &mut d,
        &[
            Srv3StyleOptions {
                style: b"Karaoke-Romaji".to_vec(),
                shadows: SRV3_GLOW | SRV3_HARD_SHADOW,
                karaoke: true,
                current_word_text: Some(0xFFE45C),
                current_word_outline: Some(0x7A2BD8),
                current_word_shadow: None,
            },
            Srv3StyleOptions {
                style: b"Sign-Top".to_vec(),
                shadows: SRV3_SOFT_SHADOW,
                ..Srv3StyleOptions::default()
            },
        ]
    ));
    assert_eq!(
        saved(&d),
        concat!(
            "[Script Info]\nTitle: x\n",
            "Hikari srv3 1: Karaoke-Romaji,glow+hard,karaoke,#FFE45C,#7A2BD8,\n",
            "Hikari srv3 2: Sign-Top,soft,-,,,\n",
            "PlayResX: 1280\nPlayResY: 720\n\n[Events]\n"
        )
    );
    assert!(set_srv3_style_options(&mut d, &[]));
    assert_eq!(
        saved(&d),
        "[Script Info]\nTitle: x\nPlayResX: 1280\nPlayResY: 720\n\n[Events]\n"
    );
}

// parity: Srv3.StyleOptionsReadBackAndBadKeysAreLeftOut
#[test]
fn style_options_read_back_and_bad_keys_are_left_out() {
    let mut d = loaded("[Script Info]\nPlayResX: 1280\n\n[Events]\n");
    let options = vec![
        Srv3StyleOptions {
            style: "Sign Top \u{00e9}".as_bytes().to_vec(),
            shadows: 0,
            karaoke: true,
            current_word_text: None,
            current_word_outline: None,
            current_word_shadow: Some(0x000001),
        },
        Srv3StyleOptions {
            style: b"B".to_vec(),
            shadows: SRV3_BEVEL | SRV3_GLOW,
            ..Srv3StyleOptions::default()
        },
    ];
    assert!(set_srv3_style_options(&mut d, &options));
    assert_eq!(
        saved(&d),
        concat!(
            "[Script Info]\nPlayResX: 1280\n",
            "Hikari srv3 1: Sign Top \u{00e9},none,karaoke,,,#000001\n",
            "Hikari srv3 2: B,glow+bevel,-,,,\n\n[Events]\n"
        )
    );
    assert_eq!(srv3_style_options(&d), options);

    let bad = loaded(concat!(
        "[Script Info]\n",
        "Hikari srv3 1: A,glitter,-,,,\n",
        "Hikari srv3 2: B,soft,yes,,,\n",
        "Hikari srv3 3: C,soft,-,#12345,,\n",
        "Hikari srv3 x: D,soft,-,,,\n",
        "Hikari srv3 4: E,soft,-,,\n",
        "Hikari srv3 5: F,hard,-,#00FF00,,\n"
    ));
    let parsed = srv3_style_options(&bad);
    assert_eq!(parsed.len(), 1);
    assert_eq!(
        parsed[0],
        Srv3StyleOptions {
            style: b"F".to_vec(),
            shadows: SRV3_HARD_SHADOW,
            karaoke: false,
            current_word_text: Some(0x00FF00),
            current_word_outline: None,
            current_word_shadow: None,
        }
    );
}

// parity: Srv3.StyleOptionsGoInANewScriptInfoWhenThereIsNone
#[test]
fn style_options_go_in_a_new_script_info_when_there_is_none() {
    let mut d = loaded(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    assert!(set_srv3_style_options(
        &mut d,
        &[Srv3StyleOptions {
            style: b"A".to_vec(),
            ..Srv3StyleOptions::default()
        }]
    ));
    assert_eq!(
        srv3_style_options(&d),
        vec![Srv3StyleOptions {
            style: b"A".to_vec(),
            ..Srv3StyleOptions::default()
        }]
    );
}

// parity: Srv3.DefaultsAreTheBuiltInOptionsOrASoftShadow
#[test]
fn defaults_are_the_built_in_options_or_a_soft_shadow() {
    assert_eq!(srv3_default_options(b"YTGlowBox").shadows, SRV3_GLOW);
    assert_eq!(srv3_default_options(b"__ytbevel").shadows, SRV3_BEVEL);
    assert_eq!(srv3_default_options(b"YTPlain").shadows, 0);
    assert_eq!(srv3_default_options(b"ytglow").shadows, SRV3_SOFT_SHADOW);
    assert_eq!(
        srv3_default_options(b"Default"),
        Srv3StyleOptions {
            style: b"Default".to_vec(),
            shadows: SRV3_SOFT_SHADOW,
            ..Srv3StyleOptions::default()
        }
    );
    assert!(is_srv3_built_in_style(b"YTSoftShadow"));
    assert!(!is_srv3_built_in_style(b"ytsoftshadow"));
}

#[test]
fn excessive_animation_frames_are_refused_without_oom() {
    let script = "\
[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Default,Roboto,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,2:00:00.00,Default,,0,0,0,,{\\move(0,0,100,100)}Hi\n";
    let err = srv3_from_ass(&to_u16(script), &[]).unwrap_err();
    assert!(
        err.contains("maximum frame count"),
        "unexpected error: {err}"
    );
}
