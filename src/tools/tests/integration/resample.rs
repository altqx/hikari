use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_subtitle::decode_styles;
use hikari_tools::resample::{
    Edges, ResampleOptions, change_resolution, resize_subtitles, script_resolution,
};
use hikari_tools::script_resolution::{
    MacroInfoLine, Resolution, SCRIPT_RESOLUTION_STEP, lacks_script_resolution, layout_resolution,
    layout_resolution_info, legacy_script_resolution, set_script_resolution,
    set_staged_script_resolution, stamp_script_resolution, written_script_resolution,
    written_script_resolution_info,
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

fn resample_rotated(events: &[(u32, &str)]) -> (Vec<String>, Vec<i32>) {
    let head = K_SCRIPT[..K_SCRIPT.find("Dialogue:").unwrap()].replace(
        "Style: Default,",
        "Style: Sign,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,50,70,0,30,1,5,4,7,90,90,90,1\n\
         Style: Default,",
    );
    let lines: String = events
        .iter()
        .map(|(start, style)| {
            format!(
                "Dialogue: 0,0:00:0{start}.00,0:00:0{}.00,{style},,0,0,0,,{{\\frx20\\p1}}m 0 0 l 40 0 40 20 0 20\n",
                start + 1
            )
        })
        .collect();
    let mut session = DocumentSession::new(load(&format!("{head}{lines}")), false);
    let mut unadjusted = Vec::new();
    let mut note = |row| unadjusted.push(row);
    let from = Resolution {
        width: 640,
        height: 360,
    };
    let to = Resolution {
        width: 1280,
        height: 360,
    };
    let options = ResampleOptions {
        unadjusted: Some(&mut note),
        ..ResampleOptions::default()
    };
    change_resolution(&mut session, from, to, true, options).unwrap();
    let texts = (0..events.len())
        .map(|row| line_text(session.document(), row))
        .collect();
    (texts, unadjusted)
}

#[test]
fn rotated_lines_read_the_style_the_renderer_uses() {
    let styles = ["Default", "*Default", "default", "Missing"];
    let events: Vec<_> = (1..).zip(styles).collect();
    let (texts, unadjusted) = resample_rotated(&events);
    assert!(texts[0].contains("\\pos("), "{texts:?}");
    assert!(texts.iter().all(|text| *text == texts[0]), "{texts:?}");
    assert!(unadjusted.is_empty());
}

#[test]
fn rotated_lines_that_stack_are_reported_instead_of_pinned() {
    let (texts, unadjusted) = resample_rotated(&[(1, "Default"), (1, "Default"), (3, "Default")]);
    assert!(!texts[0].contains("\\pos("), "{texts:?}");
    assert!(!texts[1].contains("\\pos("), "{texts:?}");
    assert!(texts[2].contains("\\pos("), "{texts:?}");
    assert_eq!(unadjusted, [1, 2]);
}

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
    assert_eq!(d.lines().next().unwrap().translation(), b"{\\pos(2,2)}t");
}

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
