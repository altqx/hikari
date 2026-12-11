use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_subtitle::{Colour, decode_styles};
use hikari_tools::perspective::{
    PointF, Quad, Reader, StyleCache, TextExtents, TextMeasure, TextMeasurePort, read_line,
    text_to_quad,
};
use hikari_tools::resample::{
    Edges, ResampleOptions, ResolutionChoice, change_resolution, fitting_edges, resize_subtitles,
    resolution_preview_script, same_shape, script_resolution,
};
use hikari_tools::script_resolution::{
    MacroInfoLine, Resolution, SCRIPT_RESOLUTION_STEP, lacks_script_resolution, layout_resolution,
    layout_resolution_info, legacy_script_resolution, set_script_resolution,
    set_staged_script_resolution, stamp_script_resolution, suggested_script_resolution,
    written_script_resolution, written_script_resolution_info,
};

const K_SCRIPT: &str = "\
[Script Info]\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
MarginR, MarginV, Encoding\n\
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,1.5,0,1,2,1,2,10,15,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(100,50)\\bord2\\fs20\\clip(m 0 0 l 10 0 10 10)}a{\\p1}m 0 0 l 4 4{\\p0}\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,10,0,7,,{\\fscx100\\xbord2\\yshad2\\move(10, 20,30,40,0,500)\\clip(1,2,3,4)}b\n\
Comment: 0,0:00:01.00,0:00:02.00,Default,,10,0,0,,{\\pos(100,50)}c\n";

const K_SIGNS: &str = "\
[Script Info]\nPlayResX: 1280\nPlayResY: 720\nWrapStyle: 0\n\n[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
MarginR, MarginV, Encoding\n\
Style: Sign,Arial,32,&H0000FFFF,&H000000FF,&H00000000,&H00000000,-1,0,0,0,100,100,0,0,1,2,1,8,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode_ass(doc.parts(), SaveOptions::default())).unwrap()
}

fn line_text(doc: &SubtitleDocument, row: usize) -> String {
    let l = doc.lines().nth(row).unwrap();
    String::from_utf8_lossy(&l.text).into_owned()
}

fn with_layout(script: &str, layout: &str) -> String {
    let mut s = script.to_owned();
    let pos = s.find("\n\n").unwrap();
    s.insert_str(pos, layout);
    s
}

fn signs(texts: &[&str]) -> String {
    let mut s = K_SIGNS.to_owned();
    for t in texts {
        s.push_str("Dialogue: 0,0:00:14.00,0:00:14.21,Sign,,0,0,0,,");
        s.push_str(t);
        s.push('\n');
    }
    s
}

struct FixedMeasure;

impl TextMeasurePort for FixedMeasure {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents> {
        let fs: f64 = style[2].parse().unwrap_or(0.0);
        Some(TextExtents {
            width: text.len() as f64 * fs * 0.55,
            height: fs * 1.2,
            descent: 0.0,
            extlead: 0.0,
        })
    }
}

fn measured<'a>(m: &'a mut FixedMeasure, stretch: bool) -> ResampleOptions<'a> {
    ResampleOptions {
        stretch,
        measure: TextMeasure {
            port: Some(m),
            leased: None,
            falls_back_to_leased: None,
        },
        ..ResampleOptions::default()
    }
}

fn parse_prefix_f64(s: &str) -> f64 {
    let bytes = s.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'-' || bytes[i] == b'+') {
        i += 1;
    }
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
        i += 1;
    }
    s[..i].parse::<f64>().unwrap_or(0.0)
}

fn tag_value(text: &str, name: &str, initial: f64) -> f64 {
    let head = match text.find('}') {
        Some(end) => &text[..end],
        None => text,
    };
    let mut pos = 0;
    while let Some(rel) = head[pos..].find('\\') {
        let at = pos + rel;
        let rest = &head[at + 1..];
        if let Some(after) = rest.strip_prefix(name)
            && let Some(first) = after.as_bytes().first()
            && (first.is_ascii_digit() || *first == b'-' || *first == b'(')
        {
            let slice = if *first == b'(' { &after[1..] } else { after };
            return parse_prefix_f64(slice);
        }
        pos = at + 1;
    }
    initial
}

fn second_arg(text: &str, name: &str) -> f64 {
    let needle = format!("\\{name}(");
    let Some(at) = text.find(&needle) else {
        return f64::NAN;
    };
    let comma = at + text[at..].find(',').unwrap();
    parse_prefix_f64(&text[comma + 1..])
}

fn assert_near(actual: f64, expected: f64, eps: f64, context: &str) {
    assert!(
        (actual - expected).abs() <= eps,
        "expected {expected} ± {eps}, got {actual} ({context})"
    );
}

fn quad_of(doc: &SubtitleDocument, r: Resolution, m: &mut FixedMeasure, z: f64) -> Quad {
    let styles = StyleCache::from_document(Some(doc));
    let mut measure = TextMeasure {
        port: Some(m),
        leased: None,
        falls_back_to_leased: None,
    };
    let mut reader = Reader {
        document: Some(doc),
        width: r.width,
        height: r.height,
        time_ms: None,
        measure: Some(&mut measure),
    };
    let line = doc.lines().next().unwrap();
    let state = read_line(&mut reader, line, &styles).expect("readable line");
    text_to_quad(&state.transform, state.bounds, z)
}

// parity: Resample.ScalesStylesTagsDrawingsAndMargins
#[test]
fn scales_styles_tags_drawings_and_margins() {
    let mut d = load(K_SCRIPT);
    resize_subtitles(&mut d, 2.0, 2.0, false, None, Edges::default());
    let style = &decode_styles(&d)[0];
    assert_eq!(style.fontsize, b"40");
    assert_eq!(style.outline_width, b"4");
    assert_eq!(style.shadow, b"2");
    assert_eq!(style.spacing, b"3");
    assert_eq!(style.margin_left, b"20");
    assert_eq!(style.margin_right, b"30");
    assert_eq!(style.margin_vertical, b"20");
    assert_eq!(style.scale_x, b"100");
    assert_eq!(
        line_text(&d, 0),
        "{\\pos(200,100)\\bord4\\fs40\\clip(m 0 0 l 20 0 20 20)}a{\\p1}m 0 0 l 8 8{\\p0}"
    );
    assert_eq!(
        line_text(&d, 1),
        "{\\fscx100\\xbord4\\yshad4\\move(20,40,60,80,0,500)\\clip(2,4,6,8)}b"
    );
    assert_eq!(d.lines().nth(1).unwrap().margin_left.value, 20);
    assert_eq!(d.lines().nth(1).unwrap().margin_vertical.value, 14);
    assert_eq!(line_text(&d, 2), "{\\pos(100,50)}c");
    assert_eq!(d.lines().nth(2).unwrap().margin_left.value, 10);
    let file = saved(&d);
    assert!(
        file.contains(
            "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,3,0,1,4,2,2,20,30,20,1\n"
        ),
        "{file}"
    );
}

// parity: Resample.StretchScalesWidthThroughFscxAndFontSizeByTheLargerFactor
#[test]
fn stretch_scales_width_through_fscx_and_font_size_by_the_larger_factor() {
    let mut d = load(K_SCRIPT);
    resize_subtitles(&mut d, 2.0, 1.0, true, None, Edges::default());
    let style = &decode_styles(&d)[0];
    assert_eq!(style.fontsize, b"20");
    assert_eq!(style.scale_x, b"200");
    assert_eq!(style.outline_width, b"2");
    assert_eq!(style.margin_left, b"20");
    assert_eq!(style.margin_vertical, b"10");
    assert_eq!(
        line_text(&d, 0),
        "{\\pos(200,50)\\bord2\\fs40\\clip(m 0 0 l 20 0 20 10)}a{\\p1}m 0 0 l 4 4{\\p0}"
    );
    assert_eq!(
        line_text(&d, 1),
        "{\\fscx200\\xbord4\\yshad2\\move(20,20,60,40,0,500)\\clip(2,2,6,4)}b"
    );

    let mut plain = load(K_SCRIPT);
    resize_subtitles(&mut plain, 2.0, 1.0, false, None, Edges::default());
    assert_eq!(decode_styles(&plain)[0].scale_x, b"100");
    assert!(line_text(&plain, 1).starts_with("{\\fscx100\\"));
}

// parity: Resample.StretchPutsTheExtraScaleOnTheAxisThatGrewMore
#[test]
fn stretch_puts_the_extra_scale_on_the_axis_that_grew_more() {
    let head = &K_SCRIPT[..K_SCRIPT.find("Dialogue:").unwrap()];
    let script = format!(
        "{head}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\fscx50\\fscy80}}a{{\\p1}}m 0 0 l 4 4{{\\p0}}\n"
    );

    let mut taller = DocumentSession::new(load(&script), false);
    change_resolution(
        &mut taller,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 960,
            height: 1080,
        },
        true,
        ResampleOptions {
            stretch: true,
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    let tall_style = &decode_styles(taller.document())[0];
    assert_eq!(tall_style.fontsize, b"30");
    assert_eq!(tall_style.scale_x, b"100");
    assert_eq!(tall_style.scale_y, b"200");
    assert_eq!(
        line_text(taller.document(), 0),
        "{\\fscx50\\fscy160}a{\\p1}m 0 0 l 6 6{\\p0}"
    );

    let mut wider = DocumentSession::new(load(&script), false);
    change_resolution(
        &mut wider,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1920,
            height: 720,
        },
        true,
        ResampleOptions {
            stretch: true,
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    let wide_style = &decode_styles(wider.document())[0];
    assert_eq!(wide_style.fontsize, b"40");
    assert_eq!(wide_style.scale_x, b"150");
    assert_eq!(wide_style.scale_y, b"100");
    assert_eq!(
        line_text(wider.document(), 0),
        "{\\fscx75\\fscy80}a{\\p1}m 0 0 l 8 8{\\p0}"
    );
}

// parity: Resample.UnscalableValuesAreKeptAndReported
#[test]
fn unscalable_values_are_kept_and_reported() {
    let head = &K_SCRIPT[..K_SCRIPT.find("Dialogue:").unwrap()];
    let mut d = load(&format!(
        "{head}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{{\\pos(a,5)\\clip(m 1 n 2 3)}}x\n"
    ));
    let mut warnings = Vec::new();
    let mut warn = |row: i32, value: &str, tag: &str| {
        warnings.push(format!("{row}:{value}:{tag}"));
    };
    resize_subtitles(&mut d, 2.0, 2.0, false, Some(&mut warn), Edges::default());
    assert_eq!(line_text(&d, 0), "{\\pos(a,10)\\clip(m 2 n 4 6)}x");
    assert_eq!(warnings, vec!["1:n:clip", "1:a:pos"]);
}

// parity: Resample.TheTranslationIsWhatChanges
#[test]
fn the_translation_is_what_changes() {
    let mut d = load(
        "[Script Info]\nTLMode: Yes\nTLMode Style: TLmode\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,TLmode,,0,0,0,,{\\pos(1,1)}o\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(1,1)}t\n",
    );
    resize_subtitles(&mut d, 2.0, 2.0, false, None, Edges::default());
    assert_eq!(line_text(&d, 0), "{\\pos(1,1)}o");
    assert_eq!(d.lines().next().unwrap().translation, b"{\\pos(2,2)}t");
}

// parity: Resample.AMissingResolutionIsWhatPlayersRender
#[test]
fn a_missing_resolution_is_what_players_render() {
    assert_eq!(
        script_resolution(&load("[Script Info]\nTitle: x\n")),
        Resolution {
            width: 384,
            height: 288
        }
    );
    assert_eq!(
        script_resolution(&load("[Script Info]\nPlayResY: 480\n")),
        Resolution {
            width: 640,
            height: 480
        }
    );
    assert_eq!(
        script_resolution(&load("[Script Info]\nPlayResX: 1920\n")),
        Resolution {
            width: 1920,
            height: 1440
        }
    );
    assert_eq!(
        script_resolution(&load("[Script Info]\nPlayResX: 1280\n")),
        Resolution {
            width: 1280,
            height: 1024
        }
    );
    assert_eq!(
        script_resolution(&load("[Script Info]\nPlayResY: 1024\n")),
        Resolution {
            width: 1280,
            height: 1024
        }
    );
    assert_eq!(
        script_resolution(&load("[Script Info]\nPlayResX: 640\nPlayResY: 360\n")),
        Resolution {
            width: 640,
            height: 360
        }
    );
}

#[test]
fn generated_lines_are_laid_out_where_no_existing_line_moves() {
    let events = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let shown = load(&format!(
        "[Script Info]\nTitle: x\n\n{events}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    ));
    let commented = load(&format!(
        "[Script Info]\nTitle: x\n\n{events}Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    ));
    let written = load(&format!(
        "[Script Info]\nPlayResX: 640\nPlayResY: 360\n\n{events}Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    ));
    let video = Resolution {
        width: 1920,
        height: 1080,
    };
    assert_eq!(
        layout_resolution(&shown, Some(video)),
        Resolution {
            width: 384,
            height: 288
        }
    );
    assert_eq!(layout_resolution(&commented, Some(video)), video);
    assert_eq!(
        layout_resolution(&commented, None),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        layout_resolution(&written, Some(video)),
        Resolution {
            width: 640,
            height: 360
        }
    );
    let half = vec![MacroInfoLine {
        key: String::from("PlayResY"),
        value: String::from("480"),
    }];
    assert_eq!(
        layout_resolution_info(&half, true, Some(video)),
        Resolution {
            width: 640,
            height: 480
        }
    );
    assert_eq!(
        layout_resolution_info(&half, false, None),
        Resolution {
            width: 853,
            height: 480
        }
    );
}

#[test]
fn a_stamp_writes_only_missing_keys() {
    let mut bare = load("[Script Info]\nTitle: x\n");
    assert!(stamp_script_resolution(
        &mut bare,
        Resolution {
            width: 384,
            height: 288
        }
    ));
    assert_eq!(
        written_script_resolution(&bare),
        Resolution {
            width: 384,
            height: 288
        }
    );
    assert!(!stamp_script_resolution(
        &mut bare,
        Resolution {
            width: 1920,
            height: 1080
        }
    ));
    assert_eq!(
        written_script_resolution(&bare),
        Resolution {
            width: 384,
            height: 288
        }
    );
    let mut half = load("[Script Info]\nPlayResY: 480\n");
    let res = script_resolution(&half);
    assert!(stamp_script_resolution(&mut half, res));
    assert_eq!(
        written_script_resolution(&half),
        Resolution {
            width: 640,
            height: 480
        }
    );
}

#[test]
fn missing_values_are_found_without_writing() {
    let bare = load("[Script Info]\nTitle: x\n");
    assert_eq!(
        written_script_resolution(&bare),
        Resolution {
            width: 0,
            height: 0
        }
    );
    assert!(lacks_script_resolution(written_script_resolution(&bare)));
    assert!(lacks_script_resolution(written_script_resolution(&load(
        "[Script Info]\nPlayResX: 1920\n"
    ))));
    assert!(lacks_script_resolution(written_script_resolution(&load(
        "[Script Info]\nPlayResX: 0\nPlayResY: 720\n"
    ))));
    assert!(!lacks_script_resolution(written_script_resolution(&load(
        "[Script Info]\nPlayResX: 640\nPlayResY: 360\n"
    ))));
    assert_eq!(
        written_script_resolution(&load(
            "[Script Info]\nPlayResX: 1\nPlayResX: 640\nPlayResY: 720p\n"
        )),
        Resolution {
            width: 640,
            height: 720
        }
    );
    assert_eq!(
        legacy_script_resolution(Resolution {
            width: 0,
            height: 0
        }),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        legacy_script_resolution(Resolution {
            width: 0,
            height: 480
        }),
        Resolution {
            width: 853,
            height: 480
        }
    );
    assert_eq!(
        legacy_script_resolution(Resolution {
            width: 1920,
            height: -1
        }),
        Resolution {
            width: 1920,
            height: 1080
        }
    );
    assert!(bare.script_info(b"PlayResX").is_none());
    let staged = vec![
        MacroInfoLine {
            key: String::from("Title"),
            value: String::from("x"),
        },
        MacroInfoLine {
            key: String::from("PlayResY"),
            value: String::from("480"),
        },
    ];
    assert_eq!(
        written_script_resolution_info(&staged),
        Resolution {
            width: 0,
            height: 480
        }
    );
}

#[test]
fn the_suggestion_is_the_videos_else_legacys() {
    let bare = written_script_resolution(&load("[Script Info]\nTitle: x\n"));
    assert_eq!(
        suggested_script_resolution(
            bare,
            Some(Resolution {
                width: 1920,
                height: 1080
            })
        ),
        Resolution {
            width: 1920,
            height: 1080
        }
    );
    assert_eq!(
        suggested_script_resolution(bare, None),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        suggested_script_resolution(
            bare,
            Some(Resolution {
                width: 0,
                height: 0
            })
        ),
        Resolution {
            width: 1280,
            height: 720
        }
    );
    assert_eq!(
        suggested_script_resolution(
            written_script_resolution(&load("[Script Info]\nPlayResY: 480\n")),
            None
        ),
        Resolution {
            width: 853,
            height: 480
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: 0,
                height: 480
            },
            Some(Resolution {
                width: 320,
                height: 240
            })
        ),
        Resolution {
            width: 320,
            height: 240
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: 1920,
                height: 0
            },
            Some(Resolution {
                width: 320,
                height: 240
            })
        ),
        Resolution {
            width: 320,
            height: 240
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: -1,
                height: 1080
            },
            Some(Resolution {
                width: 720,
                height: 576
            })
        ),
        Resolution {
            width: 720,
            height: 576
        }
    );
    assert_eq!(
        suggested_script_resolution(
            Resolution {
                width: 1920,
                height: 0
            },
            Some(Resolution {
                width: 0,
                height: 240
            })
        ),
        Resolution {
            width: 1920,
            height: 1080
        }
    );
}

#[test]
fn setting_it_is_one_undoable_step() {
    let mut session = DocumentSession::new(
        load(
            "[Script Info]\nTitle: x\nPlayResY: 480\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n",
        ),
        false,
    );
    let before = saved(session.document());
    let steps = session.history_size();
    set_script_resolution(
        &mut session,
        Resolution {
            width: 1920,
            height: 1080,
        },
    )
    .unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        SCRIPT_RESOLUTION_STEP.as_bytes()
    );
    let after = saved(session.document());
    assert!(
        after.starts_with(
            "[Script Info]\nTitle: x\nPlayResY: 1080\nScriptType: v4.00+\nPlayResX: 1920\n\n[Events]"
        ),
        "{after}"
    );
    set_script_resolution(
        &mut session,
        Resolution {
            width: 1920,
            height: 1080,
        },
    )
    .unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(saved(session.document()), before);
    assert!(
        set_script_resolution(
            &mut session,
            Resolution {
                width: 0,
                height: 720
            }
        )
        .is_err()
    );
    session.set_read_only(true);
    assert!(
        set_script_resolution(
            &mut session,
            Resolution {
                width: 1280,
                height: 720
            }
        )
        .is_err()
    );
    assert_eq!(saved(session.document()), before);
}

#[test]
fn staged_script_info_follows_the_document() {
    let mut info = vec![
        MacroInfoLine {
            key: String::from("Title"),
            value: String::from("x"),
        },
        MacroInfoLine {
            key: String::from("PlayResX"),
            value: String::from("1"),
        },
        MacroInfoLine {
            key: String::from("PlayResX"),
            value: String::from("2"),
        },
        MacroInfoLine {
            key: String::from("WrapStyle"),
            value: String::from("0"),
        },
    ];
    set_staged_script_resolution(
        &mut info,
        Resolution {
            width: 640,
            height: 360,
        },
    );
    assert_eq!(
        info,
        vec![
            MacroInfoLine {
                key: String::from("Title"),
                value: String::from("x")
            },
            MacroInfoLine {
                key: String::from("PlayResX"),
                value: String::from("1")
            },
            MacroInfoLine {
                key: String::from("PlayResX"),
                value: String::from("640")
            },
            MacroInfoLine {
                key: String::from("WrapStyle"),
                value: String::from("0")
            },
            MacroInfoLine {
                key: String::from("PlayResY"),
                value: String::from("360")
            },
        ]
    );
}

// parity: Resample.ChangeResolutionIsOneStep
#[test]
fn change_resolution_is_one_step() {
    let mut session = DocumentSession::new(load(K_SCRIPT), false);
    change_resolution(
        &mut session,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1280,
            height: 720,
        },
        true,
        ResampleOptions::default(),
    )
    .unwrap();
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Changing subtitles resolution"
    );
    let d = session.document();
    assert_eq!(d.script_info(b"PlayResX"), Some(&b"1280"[..]));
    assert_eq!(d.script_info(b"PlayResY"), Some(&b"720"[..]));
    assert!(d.script_info(b"LayoutResX").is_none());
    assert!(line_text(d, 0).starts_with("{\\pos(200,100)\\"));

    let mut only = DocumentSession::new(load(K_SCRIPT), false);
    change_resolution(
        &mut only,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        false,
        ResampleOptions::default(),
    )
    .unwrap();
    assert_eq!(only.document().script_info(b"PlayResX"), Some(&b"1920"[..]));
    assert!(only.document().script_info(b"LayoutResX").is_none());
    assert!(line_text(only.document(), 0).starts_with("{\\pos(100,50)\\"));
}

// parity: Resample.LayoutResYStaysAndLayoutResXFollowsTheAspectRatio
#[test]
fn layout_res_y_stays_and_layout_res_x_follows_the_aspect_ratio() {
    let mut same = DocumentSession::new(
        load(&with_layout(K_SCRIPT, "\nLayoutResX: 640\nLayoutResY: 360")),
        false,
    );
    change_resolution(
        &mut same,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1280,
            height: 720,
        },
        true,
        ResampleOptions::default(),
    )
    .unwrap();
    assert_eq!(
        same.document().script_info(b"LayoutResX"),
        Some(&b"640"[..])
    );
    assert_eq!(
        same.document().script_info(b"LayoutResY"),
        Some(&b"360"[..])
    );

    let mut wider = DocumentSession::new(
        load(&with_layout(K_SCRIPT, "\nLayoutResX: 640\nLayoutResY: 480")),
        false,
    );
    change_resolution(
        &mut wider,
        Resolution {
            width: 640,
            height: 480,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        ResampleOptions {
            stretch: true,
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        wider.document().script_info(b"LayoutResX"),
        Some(&b"853"[..])
    );
    assert_eq!(
        wider.document().script_info(b"LayoutResY"),
        Some(&b"480"[..])
    );

    let mut only_x = DocumentSession::new(load(&with_layout(K_SCRIPT, "\nLayoutResX: 640")), false);
    change_resolution(
        &mut only_x,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1280,
            height: 720,
        },
        true,
        ResampleOptions::default(),
    )
    .unwrap();
    assert_eq!(
        only_x.document().script_info(b"LayoutResX"),
        Some(&b"640"[..])
    );
    assert!(only_x.document().script_info(b"LayoutResY").is_none());

    let mut unscaled = DocumentSession::new(
        load(&with_layout(K_SCRIPT, "\nLayoutResX: 640\nLayoutResY: 360")),
        false,
    );
    change_resolution(
        &mut unscaled,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        false,
        ResampleOptions::default(),
    )
    .unwrap();
    assert_eq!(
        unscaled.document().script_info(b"LayoutResX"),
        Some(&b"640"[..])
    );
    assert_eq!(
        unscaled.document().script_info(b"LayoutResY"),
        Some(&b"360"[..])
    );
}

// parity: Resample.ThreeDRotationsComeOutAsResamplePerspectiveWritesThem
#[test]
fn three_d_rotations_come_out_as_resample_perspective_writes_them() {
    let mut m = FixedMeasure;
    let mut session = DocumentSession::new(
        load(&signs(&[
            "{\\fad(80,0)\\pos(533.333333,266.666667)\\frx10\\fry-5}fbf",
        ])),
        false,
    );
    change_resolution(
        &mut session,
        Resolution {
            width: 1280,
            height: 720,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        measured(&mut m, false),
    )
    .unwrap();
    let out = line_text(session.document(), 0);
    assert_near(tag_value(&out, "pos", 0.0), 800.0, 0.01, &out);
    assert_near(second_arg(&out, "pos"), 400.0, 0.01, &out);
    assert_near(tag_value(&out, "org", 0.0), 800.0, 0.01, &out);
    assert_near(second_arg(&out, "org"), 400.0, 0.01, &out);
    assert_near(tag_value(&out, "fscx", 100.0), 99.789, 0.006, &out);
    assert_near(tag_value(&out, "fscy", 100.0), 99.162, 0.006, &out);
    assert_near(tag_value(&out, "fry", 0.0), -3.338, 0.0006, &out);
    assert_near(tag_value(&out, "frx", 0.0), 6.718, 0.0006, &out);
    assert_near(tag_value(&out, "fax", 0.0), -0.008, 0.0006, &out);
    assert_near(tag_value(&out, "frz", 0.0), 0.0, 0.0006, &out);
    assert_near(tag_value(&out, "xbord", 3.0), 2.99, 0.006, &out);
    assert_near(tag_value(&out, "ybord", 3.0), 2.97, 0.006, &out);
    assert!(out.contains("\\fad(80,0)"), "{out}");
    assert!(out.ends_with("}fbf"), "{out}");
}

// parity: Resample.StretchedThreeDRotationsComeOutAsResamplePerspectiveWritesThem
#[test]
fn stretched_three_d_rotations_come_out_as_resample_perspective_writes_them() {
    let mut m = FixedMeasure;
    let mut session = DocumentSession::new(
        load(&signs(&[
            "{\\fad(80,0)\\pos(600,400)\\fscx75\\frx10\\fry-5}fbf",
        ])),
        false,
    );
    change_resolution(
        &mut session,
        Resolution {
            width: 1440,
            height: 1080,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        measured(&mut m, true),
    )
    .unwrap();
    let out = line_text(session.document(), 0);
    assert_near(tag_value(&out, "pos", 0.0), 800.0, 0.01, &out);
    assert_near(second_arg(&out, "pos"), 400.0, 0.01, &out);
    assert_near(tag_value(&out, "org", 0.0), 800.0, 0.01, &out);
    assert_near(tag_value(&out, "fscx", 100.0), 99.834, 0.006, &out);
    assert_near(tag_value(&out, "fscy", 100.0), 100.005, 0.006, &out);
    assert_near(tag_value(&out, "fry", 0.0), -3.754, 0.0006, &out);
    assert_near(tag_value(&out, "frx", 0.0), 10.016, 0.002, &out);
    assert_near(tag_value(&out, "fax", 0.0), -0.009, 0.0006, &out);
    assert_near(tag_value(&out, "frz", 0.0), 0.0, 0.0006, &out);
    assert_near(tag_value(&out, "xbord", 2.0), 2.0 * 1.33, 0.012, &out);
    assert_near(tag_value(&out, "ybord", 2.0), 2.0, 0.006, &out);
}

// parity: Resample.StretchingKeepsTheQuadOnTheStretchedFrame
#[test]
fn stretching_keeps_the_quad_on_the_stretched_frame() {
    let mut m = FixedMeasure;
    for line in [
        "{\\pos(600,300)\\org(420,500)\\frx25\\fry-30\\frz12\\fscx80}Sign",
        "{\\an7\\pos(100,80)\\frz30\\fax0.2}Sign",
        "{\\pos(700,500)\\fry40\\bord3}Sign",
    ] {
        let source = load(&signs(&[line]));
        let before = quad_of(
            &source,
            Resolution {
                width: 1280,
                height: 720,
            },
            &mut m,
            312.5,
        );
        let mut session = DocumentSession::new(source, false);
        change_resolution(
            &mut session,
            Resolution {
                width: 1280,
                height: 720,
            },
            Resolution {
                width: 1920,
                height: 1440,
            },
            true,
            measured(&mut m, true),
        )
        .unwrap();
        let after = quad_of(
            session.document(),
            Resolution {
                width: 1920,
                height: 1440,
            },
            &mut m,
            312.5,
        );
        let txt = line_text(session.document(), 0);
        for i in 0..4 {
            assert_near(after[i].x as f64, before[i].x as f64 * 1.5, 0.05, &txt);
            assert_near(after[i].y as f64, before[i].y as f64 * 2.0, 0.05, &txt);
        }
    }
}

// parity: Resample.KeepingTheAspectRatioKeepsTheShapeWhereItsPositionGoes
#[test]
fn keeping_the_aspect_ratio_keeps_the_shape_where_its_position_goes() {
    let mut m = FixedMeasure;
    let source = load(&signs(&[
        "{\\pos(600,300)\\org(420,500)\\frx25\\fry-30\\frz12}Sign",
    ]));
    let before = quad_of(
        &source,
        Resolution {
            width: 1280,
            height: 720,
        },
        &mut m,
        312.5,
    );
    let mut session = DocumentSession::new(source, false);
    change_resolution(
        &mut session,
        Resolution {
            width: 1280,
            height: 720,
        },
        Resolution {
            width: 1920,
            height: 1440,
        },
        true,
        measured(&mut m, false),
    )
    .unwrap();
    let after = quad_of(
        session.document(),
        Resolution {
            width: 1920,
            height: 1440,
        },
        &mut m,
        312.5,
    );
    let edge = |q: &Quad, a: usize, b: usize| PointF {
        x: q[b].x - q[a].x,
        y: q[b].y - q[a].y,
    };
    let txt = line_text(session.document(), 0);
    for (a, b) in [(0, 1), (1, 2), (2, 3), (3, 0)] {
        assert_near(
            edge(&after, a, b).x as f64,
            1.5 * edge(&before, a, b).x as f64,
            0.05,
            &txt,
        );
        assert_near(
            edge(&after, a, b).y as f64,
            1.5 * edge(&before, a, b).y as f64,
            0.05,
            &txt,
        );
    }
}

// parity: Resample.LinesTheResizeKeepsAreLeftAlone
#[test]
fn lines_the_resize_keeps_are_left_alone() {
    let mut m = FixedMeasure;
    let lines = [
        "{\\pos(600,300)\\frz30}Turned about its position",
        "{\\pos(600,300)\\org(100,100)\\fax0.3}Sheared",
        "Plain",
    ];
    let mut uniform = DocumentSession::new(
        load(&with_layout(
            &signs(&["{\\pos(600,300)\\frx20}Tilted"]),
            "\nLayoutResX: 1280\nLayoutResY: 720",
        )),
        false,
    );
    change_resolution(
        &mut uniform,
        Resolution {
            width: 1280,
            height: 720,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        measured(&mut m, false),
    )
    .unwrap();
    assert_eq!(
        line_text(uniform.document(), 0),
        "{\\pos(900,450)\\frx20}Tilted"
    );

    let mut keep = DocumentSession::new(load(&signs(&lines)), false);
    change_resolution(
        &mut keep,
        Resolution {
            width: 1280,
            height: 720,
        },
        Resolution {
            width: 1920,
            height: 1440,
        },
        true,
        measured(&mut m, false),
    )
    .unwrap();
    assert_eq!(
        line_text(keep.document(), 0),
        "{\\pos(900,600)\\frz30}Turned about its position"
    );
    assert_eq!(
        line_text(keep.document(), 1),
        "{\\pos(900,600)\\org(150,200)\\fax0.3}Sheared"
    );
    assert_eq!(line_text(keep.document(), 2), "Plain");

    let mut off = DocumentSession::new(load(&signs(&["{\\pos(600,300)\\frx20}Tilted"])), false);
    let mut o = measured(&mut m, false);
    o.adjust_rotations = false;
    change_resolution(
        &mut off,
        Resolution {
            width: 1280,
            height: 720,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        o,
    )
    .unwrap();
    assert_eq!(
        line_text(off.document(), 0),
        "{\\pos(900,450)\\frx20}Tilted"
    );
}

// parity: Resample.LinesThatCannotKeepTheirShapeAreOnlyScaledAndReported
#[test]
fn lines_that_cannot_keep_their_shape_are_only_scaled_and_reported() {
    let mut m = FixedMeasure;
    let mut session = DocumentSession::new(
        load(&signs(&[
            "{\\move(100,100,200,200)\\frx20}Moving",
            "{\\frx20\\t(\\fscx50)}Animated",
            "{\\pos(10,10)\\frx20}Fine",
        ])),
        false,
    );
    let mut rows = Vec::new();
    {
        let mut unadj = |row: i32| rows.push(row);
        let mut o = measured(&mut m, false);
        o.unadjusted = Some(&mut unadj);
        change_resolution(
            &mut session,
            Resolution {
                width: 1280,
                height: 720,
            },
            Resolution {
                width: 1920,
                height: 1080,
            },
            true,
            o,
        )
        .unwrap();
    }
    assert_eq!(rows, vec![1, 2]);
    assert_eq!(
        line_text(session.document(), 0),
        "{\\move(150,150,300,300)\\frx20}Moving"
    );
    assert!(line_text(session.document(), 2).contains("\\org(15,15)"));

    rows.clear();
    let mut unmeasured = DocumentSession::new(load(&signs(&["{\\pos(10,10)\\frx20}Fine"])), false);
    {
        let mut unadj = |row: i32| rows.push(row);
        let o = ResampleOptions {
            unadjusted: Some(&mut unadj),
            ..ResampleOptions::default()
        };
        change_resolution(
            &mut unmeasured,
            Resolution {
                width: 1280,
                height: 720,
            },
            Resolution {
                width: 1920,
                height: 1080,
            },
            true,
            o,
        )
        .unwrap();
    }
    assert_eq!(rows, vec![1]);
    assert_eq!(
        line_text(unmeasured.document(), 0),
        "{\\pos(15,15)\\frx20}Fine"
    );
}

// parity: Resample.AdjustedRotationsAreOneUndoStep
#[test]
fn adjusted_rotations_are_one_undo_step() {
    let mut m = FixedMeasure;
    let mut session = DocumentSession::new(load(&signs(&["{\\pos(600,300)\\frx20}Tilted"])), false);
    let before = saved(session.document());
    let steps = session.history_size();
    change_resolution(
        &mut session,
        Resolution {
            width: 1280,
            height: 720,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        measured(&mut m, false),
    )
    .unwrap();
    assert!(line_text(session.document(), 0).contains("\\org("));
    assert_eq!(session.history_size(), steps + 1);
    assert!(session.undo());
    assert_eq!(saved(session.document()), before);
}

// parity: Resample.FittingEdgesAreAegisubsAddAndRemoveBorders
#[test]
fn fitting_edges_are_aegisubs_add_and_remove_borders() {
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1440,
                height: 1080
            },
            Resolution {
                width: 1920,
                height: 1080
            },
            false
        ),
        Edges {
            left: 240,
            right: 240,
            top: 0,
            bottom: 0
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1440,
                height: 1080
            },
            Resolution {
                width: 1920,
                height: 1080
            },
            true
        ),
        Edges {
            left: 0,
            right: 0,
            top: -135,
            bottom: -135
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1920,
                height: 1080
            },
            Resolution {
                width: 1920,
                height: 800
            },
            false
        ),
        Edges {
            left: 336,
            right: 336,
            top: 0,
            bottom: 0
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1920,
                height: 1080
            },
            Resolution {
                width: 1920,
                height: 800
            },
            true
        ),
        Edges {
            left: 0,
            right: 0,
            top: -140,
            bottom: -140
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1920,
                height: 1080
            },
            Resolution {
                width: 1440,
                height: 1080
            },
            false
        ),
        Edges {
            left: 0,
            right: 0,
            top: 180,
            bottom: 180
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1920,
                height: 1080
            },
            Resolution {
                width: 1440,
                height: 1080
            },
            true
        ),
        Edges {
            left: -240,
            right: -240,
            top: 0,
            bottom: 0
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 640,
                height: 480
            },
            Resolution {
                width: 1280,
                height: 720
            },
            false
        ),
        Edges {
            left: 106,
            right: 106,
            top: 0,
            bottom: 0
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 720,
                height: 480
            },
            Resolution {
                width: 1920,
                height: 1080
            },
            true
        ),
        Edges {
            left: 0,
            right: 0,
            top: -37,
            bottom: -37
        }
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 1920,
                height: 1080
            },
            Resolution {
                width: 1920,
                height: 1088
            },
            false
        ),
        Edges::default()
    );
    assert_eq!(
        fitting_edges(
            Resolution {
                width: 0,
                height: 1080
            },
            Resolution {
                width: 1920,
                height: 1080
            },
            false
        ),
        Edges::default()
    );
}

// parity: Resample.EdgesMovePositionsClipsAndMarginsButNotDrawings
#[test]
fn edges_move_positions_clips_and_margins_but_not_drawings() {
    let mut boxed = DocumentSession::new(load(K_SCRIPT), false);
    change_resolution(
        &mut boxed,
        Resolution {
            width: 1440,
            height: 1080,
        },
        Resolution {
            width: 1920,
            height: 1080,
        },
        true,
        ResampleOptions {
            edges: fitting_edges(
                Resolution {
                    width: 1440,
                    height: 1080,
                },
                Resolution {
                    width: 1920,
                    height: 1080,
                },
                false,
            ),
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    let d = boxed.document();
    let style = &decode_styles(d)[0];
    assert_eq!(style.margin_left, b"250");
    assert_eq!(style.margin_right, b"255");
    assert_eq!(style.margin_vertical, b"10");
    assert_eq!(style.fontsize, b"20");
    assert_eq!(
        line_text(d, 0),
        "{\\pos(340,50)\\bord2\\fs20\\clip(m 240 0 l 250 0 250 10)}a{\\p1}m 0 0 l 4 4{\\p0}"
    );
    assert_eq!(
        line_text(d, 1),
        "{\\fscx100\\xbord2\\yshad2\\move(250,20,270,40,0,500)\\clip(241,2,243,4)}b"
    );
    assert_eq!(d.lines().nth(1).unwrap().margin_left.value, 250);
    assert_eq!(d.lines().nth(1).unwrap().margin_right.value, 0);
    assert_eq!(d.lines().nth(1).unwrap().margin_vertical.value, 7);

    let mut cropped = DocumentSession::new(load(K_SCRIPT), false);
    change_resolution(
        &mut cropped,
        Resolution {
            width: 1920,
            height: 1080,
        },
        Resolution {
            width: 1440,
            height: 1080,
        },
        true,
        ResampleOptions {
            edges: fitting_edges(
                Resolution {
                    width: 1920,
                    height: 1080,
                },
                Resolution {
                    width: 1440,
                    height: 1080,
                },
                true,
            ),
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        line_text(cropped.document(), 1),
        "{\\fscx100\\xbord2\\yshad2\\move(-230,20,-210,40,0,500)\\clip(-239,2,-237,4)}b"
    );
}

// parity: Resample.TopAndBottomEdgesGrowLayoutResYAsAegisub351Does
#[test]
fn top_and_bottom_edges_grow_layout_res_y_as_aegisub_351_does() {
    let mut taller = DocumentSession::new(
        load(&with_layout(
            K_SCRIPT,
            "\nLayoutResX: 1920\nLayoutResY: 1080",
        )),
        false,
    );
    change_resolution(
        &mut taller,
        Resolution {
            width: 1920,
            height: 1080,
        },
        Resolution {
            width: 1920,
            height: 1440,
        },
        true,
        ResampleOptions {
            edges: fitting_edges(
                Resolution {
                    width: 1920,
                    height: 1080,
                },
                Resolution {
                    width: 1920,
                    height: 1440,
                },
                false,
            ),
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        taller.document().script_info(b"LayoutResX"),
        Some(&b"1920"[..])
    );
    assert_eq!(
        taller.document().script_info(b"LayoutResY"),
        Some(&b"1440"[..])
    );
    assert!(line_text(taller.document(), 0).starts_with("{\\pos(100,230)\\"));

    let mut custom = DocumentSession::new(
        load(&with_layout(K_SCRIPT, "\nLayoutResX: 640\nLayoutResY: 360")),
        false,
    );
    change_resolution(
        &mut custom,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1280,
            height: 720,
        },
        true,
        ResampleOptions {
            edges: Edges {
                left: 0,
                right: 0,
                top: 20,
                bottom: 0,
            },
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    assert_eq!(
        custom.document().script_info(b"LayoutResY"),
        Some(&b"380"[..])
    );
    assert_eq!(
        custom.document().script_info(b"LayoutResX"),
        Some(&b"676"[..])
    );
}

// parity: Resample.TheMatrixConvertsInTheSameStep
#[test]
fn the_matrix_converts_in_the_same_step() {
    let mut session = DocumentSession::new(
        load(&with_layout(K_SCRIPT, "\nYCbCr Matrix: TV.601")),
        false,
    );
    let steps = session.history_size();
    change_resolution(
        &mut session,
        Resolution {
            width: 640,
            height: 360,
        },
        Resolution {
            width: 1280,
            height: 720,
        },
        true,
        ResampleOptions {
            matrix: String::from("TV.709"),
            ..ResampleOptions::default()
        },
    )
    .unwrap();
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(&b"TV.709"[..])
    );
    assert_eq!(
        decode_styles(session.document())[0].secondary,
        Colour {
            r: 255,
            g: 25,
            b: 0,
            a: 0
        }
    );
    assert!(session.undo());
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(&b"TV.601"[..])
    );
    assert_eq!(
        session.document().script_info(b"PlayResX"),
        Some(&b"640"[..])
    );

    let mut unset = DocumentSession::new(load(K_SCRIPT), false);
    assert!(
        change_resolution(
            &mut unset,
            Resolution {
                width: 640,
                height: 360
            },
            Resolution {
                width: 1280,
                height: 720
            },
            true,
            ResampleOptions {
                matrix: String::from("TV.709"),
                ..ResampleOptions::default()
            },
        )
        .is_err()
    );
    assert_eq!(unset.document().script_info(b"PlayResX"), Some(&b"640"[..]));
}

// parity: Resample.ShapesWithinOnePercentAreTheSame
#[test]
fn shapes_within_one_percent_are_the_same() {
    assert!(same_shape(
        Resolution {
            width: 1920,
            height: 1080
        },
        Resolution {
            width: 1280,
            height: 720
        }
    ));
    assert!(same_shape(
        Resolution {
            width: 1920,
            height: 1080
        },
        Resolution {
            width: 1920,
            height: 1088
        }
    ));
    assert!(same_shape(
        Resolution {
            width: 1920,
            height: 804
        },
        Resolution {
            width: 2048,
            height: 858
        }
    ));
    assert!(!same_shape(
        Resolution {
            width: 1920,
            height: 1080
        },
        Resolution {
            width: 1920,
            height: 1104
        }
    ));
    assert!(!same_shape(
        Resolution {
            width: 1280,
            height: 720
        },
        Resolution {
            width: 1440,
            height: 1080
        }
    ));
}

// parity: Resample.TheLayoutResolutionIsSetInTheSameStep
#[test]
fn the_layout_resolution_is_set_in_the_same_step() {
    for resample in [true, false] {
        let mut session = DocumentSession::new(load(K_SCRIPT), false);
        let steps = session.history_size();
        change_resolution(
            &mut session,
            Resolution {
                width: 640,
                height: 360,
            },
            Resolution {
                width: 1280,
                height: 720,
            },
            resample,
            ResampleOptions {
                layout: Some(Resolution {
                    width: 1280,
                    height: 720,
                }),
                ..ResampleOptions::default()
            },
        )
        .unwrap();
        assert_eq!(session.history_size(), steps + 1);
        assert_eq!(
            session.document().script_info(b"LayoutResX"),
            Some(&b"1280"[..])
        );
        assert_eq!(
            session.document().script_info(b"LayoutResY"),
            Some(&b"720"[..])
        );
        assert!(session.undo());
        assert!(session.document().script_info(b"LayoutResX").is_none());
        assert_eq!(
            session.document().script_info(b"PlayResX"),
            Some(&b"640"[..])
        );
    }
}

// parity: Resample.ThePreviewShowsWhatEachChoiceDoes
#[test]
fn the_preview_shows_what_each_choice_does() {
    let preview = |choice: ResolutionChoice| {
        let bytes = resolution_preview_script(
            Resolution {
                width: 640,
                height: 360,
            },
            Resolution {
                width: 1280,
                height: 720,
            },
            choice,
            b"Hello {there}",
            b"Sign",
        );
        load(std::str::from_utf8(&bytes).unwrap())
    };
    let kept = preview(ResolutionChoice::Keep);
    assert_eq!(kept.script_info(b"PlayResX"), Some(&b"640"[..]));
    assert!(line_text(&kept, 0).starts_with("{\\an7\\pos(384,50)"));
    assert_eq!(line_text(&kept, 2), "Hello there");
    assert_eq!(saved(&preview(ResolutionChoice::AsMade)), saved(&kept));

    let resampled = preview(ResolutionChoice::Resample);
    assert_eq!(resampled.script_info(b"PlayResX"), Some(&b"1280"[..]));
    assert_eq!(resampled.script_info(b"PlayResY"), Some(&b"720"[..]));
    assert!(line_text(&resampled, 0).starts_with("{\\an7\\pos(768,100)"));
    assert_eq!(resampled.lines().count(), 3);

    let sized = preview(ResolutionChoice::SizeOnly);
    assert_eq!(sized.script_info(b"PlayResX"), Some(&b"1280"[..]));
    assert!(line_text(&sized, 0).starts_with("{\\an7\\pos(384,50)"));
    assert_eq!(sized.lines().count(), 4);
    assert!(line_text(&sized, 3).contains("\\p1}m 768 100 l "));

    assert!(
        resolution_preview_script(
            Resolution {
                width: 0,
                height: 360
            },
            Resolution {
                width: 1280,
                height: 720
            },
            ResolutionChoice::Resample,
            b"a",
            b"b",
        )
        .is_empty()
    );
}

// parity: Resample.EditLinesPreservesPlainLinesTransformsTrailingGarbageAndUnchangedVersions
#[test]
fn edit_lines_preserves_plain_lines_transforms_trailing_garbage_and_unchanged_versions() {
    let mut d = load(
        "[Script Info]\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, \
         Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, \
         MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,1,2,10,15,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Plain line without overrides\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,10,0,0,,Plain line with margin\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\t(0,500,\\fs20)\\fs15abc\\fscy100}hello\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\fscy100}unchanged tag\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(10,bad)}warn\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\p1}m 0 0 l 4 6c{\\p0}\n",
    );
    let v0_before = d.lines().next().unwrap().change_version;
    let v3_before = d.lines().nth(3).unwrap().change_version;
    let mut warnings = Vec::new();
    let mut warn = |row: i32, val: &str, tag: &str| {
        warnings.push((row, val.to_owned(), tag.to_owned()));
    };
    resize_subtitles(&mut d, 2.0, 2.0, false, Some(&mut warn), Edges::default());
    assert_eq!(d.lines().next().unwrap().change_version, v0_before);
    assert!(!d.lines().next().unwrap().edited);
    assert_eq!(line_text(&d, 0), "Plain line without overrides");
    assert_eq!(d.lines().nth(1).unwrap().margin_left.value, 20);
    assert!(d.lines().nth(1).unwrap().edited);
    assert_eq!(
        line_text(&d, 2),
        "{\\t(0,500,\\fs40)\\fs30abc\\fscy100}hello"
    );
    assert_eq!(d.lines().nth(3).unwrap().change_version, v3_before);
    assert!(!d.lines().nth(3).unwrap().edited);
    assert_eq!(line_text(&d, 4), "{\\pos(20,bad)}warn");
    assert_eq!(
        warnings,
        vec![(5, String::from("bad"), String::from("pos"))]
    );
    assert_eq!(line_text(&d, 5), "{\\p1}m 0 0 l 8 12c{\\p0}");
}
