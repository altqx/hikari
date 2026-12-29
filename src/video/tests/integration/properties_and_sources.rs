use hikari_ass::load_ass;
use hikari_document::DocumentSession;
use hikari_video::properties::{
    LayoutQuestion, LayoutResMismatch, LegacyColourMatrix, MatrixConversion, MatrixInput,
    MatrixQuestion, Resolution, RgbaColour, VideoColour, aspect_ratio_changed,
    check_layout_resolution, check_matrix, colour_matrix_name, convert_colours, convert_matrix,
    ffms_colour, hdr_or_wide_gamut, names_convertible_matrix, recommended_matrix,
    set_layout_resolution, set_matrix, untagged_matrix,
};
use hikari_video::sources::{
    DUMMY_VIDEO_FRAME_LIMIT, parse_dummy_video, project_value, resolve_media_associations,
    saved_view,
};
use hikari_video::view_model::next_snapshot_path;

fn session_from_ass(script: &str) -> DocumentSession {
    DocumentSession::from_loaded(load_ass(script.as_bytes()))
}

#[test]
fn a_dummy_video_from_a_script_has_a_bounded_number_of_frames() {
    let video = parse_dummy_video("?dummy:24:2147483647:640:480:0:0:0:").expect("dummy");
    assert_eq!(video.frames, DUMMY_VIDEO_FRAME_LIMIT);
}

#[test]
fn snapshots_are_saved_beside_the_video() {
    let taken = ["clip_1_00;00;00,000.png".to_owned()];
    for (video, snapshot) in [
        ("/m/My.Show/clip.mkv", "/m/My.Show/clip_2_00;00;01,500.png"),
        ("/m/My.Show/clip", "/m/My.Show/clip_2_00;00;01,500.png"),
        ("/m/clip", "/m/clip_2_00;00;01,500.png"),
    ] {
        let path = next_snapshot_path(video, &taken, 1_500, |_| false);
        assert_eq!(path, snapshot);
    }
}

#[test]
fn video_matrix_names() {
    assert_eq!(
        colour_matrix_name(ffms_colour::BT709, ffms_colour::RANGE_MPEG),
        "TV.709"
    );
    assert_eq!(
        colour_matrix_name(ffms_colour::BT709, ffms_colour::RANGE_JPEG),
        "PC.709"
    );
    assert_eq!(
        colour_matrix_name(ffms_colour::BT470BG, ffms_colour::RANGE_MPEG),
        "TV.601"
    );
    assert_eq!(
        colour_matrix_name(ffms_colour::SMPTE170M, ffms_colour::RANGE_JPEG),
        "PC.601"
    );
    assert_eq!(
        colour_matrix_name(ffms_colour::FCC, ffms_colour::RANGE_MPEG),
        "TV.FCC"
    );
    assert_eq!(
        colour_matrix_name(ffms_colour::SMPTE240M, ffms_colour::RANGE_JPEG),
        "PC.240M"
    );
    assert_eq!(
        colour_matrix_name(ffms_colour::UNSPECIFIED, ffms_colour::RANGE_MPEG),
        "None"
    );
}

#[test]
fn video_matrix_open_applies_the_document_matrix() {
    let mut m = LegacyColourMatrix::default();
    let inp = m.open(
        ffms_colour::UNSPECIFIED,
        ffms_colour::RANGE_MPEG,
        1280,
        720,
        "TV.601",
    );
    assert!(!m.source_tagged());
    assert_eq!(m.source(), "TV.709");
    assert_eq!(m.applied(), "TV.601");
    assert_eq!(
        inp,
        Some(MatrixInput {
            color_space: ffms_colour::BT470BG,
            color_range: ffms_colour::RANGE_MPEG,
        })
    );
}

#[test]
fn video_matrix_changes_follow_legacy_state() {
    let mut m = LegacyColourMatrix::default();
    m.open(
        ffms_colour::BT709,
        ffms_colour::RANGE_MPEG,
        1920,
        1080,
        "TV.709",
    );
    assert!(m.source_tagged());
    assert_eq!(m.set("TV.709"), None);
    let ch = m.set("TV.601").expect("change to 601");
    assert_eq!(ch.input.color_space, ffms_colour::BT470BG);
    assert_eq!(m.applied(), "TV.601");
    m.revert(&ch);
    assert_eq!(m.applied(), "TV.709");
}

#[test]
fn matrix_conversion_needs_two_different_matrices() {
    assert!(names_convertible_matrix("TV.601"));
    assert!(names_convertible_matrix("PC.709"));
    assert!(!names_convertible_matrix("None"));
    assert!(MatrixConversion::between("TV.601", "TV.601").is_none());
    assert!(MatrixConversion::between("None", "TV.709").is_none());
    assert!(MatrixConversion::between("TV.601", "TV.709").is_some());
}

#[test]
fn matrix_conversion_keeps_the_look_under_the_new_matrix() {
    let fwd = MatrixConversion::between("TV.601", "TV.709").expect("fwd");
    let back = MatrixConversion::between("TV.709", "TV.601").expect("back");
    let orig = RgbaColour {
        r: 200,
        g: 80,
        b: 140,
        a: 0x33,
    };
    let converted = fwd.convert(orig);
    assert_eq!(converted.a, 0x33);
    assert_ne!(
        (converted.r, converted.g, converted.b),
        (orig.r, orig.g, orig.b)
    );
    let roundtrip = back.convert(converted);
    assert!((i32::from(roundtrip.r) - i32::from(orig.r)).abs() <= 1);
    assert!((i32::from(roundtrip.g) - i32::from(orig.g)).abs() <= 1);
    assert!((i32::from(roundtrip.b) - i32::from(orig.b)).abs() <= 1);
}

#[test]
fn matrix_conversion_converts_styles_and_tags_in_one_step() {
    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\nYCbCr Matrix: TV.601\n\n",
        "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,48,&H008040C0,&H00FFFFFF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\c&H8040C0&\\t(0,100,\\3c&H10A020&)}Hello\n",
        "Comment: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,template line,{\\c&H8040C0&}Keep\n",
    );
    let mut session = session_from_ass(script);
    let before_steps = session.history_size();
    convert_matrix(&mut session, "TV.709").expect("convert");
    assert_eq!(session.history_size(), before_steps + 1);
    assert_eq!(
        session.document().script_info(b"YCbCr Matrix"),
        Some(b"TV.709".as_slice())
    );
    let lines: Vec<_> = session.document().lines().collect();
    assert_ne!(
        lines[0].text,
        b"{\\c&H8040C0&\\t(0,100,\\3c&H10A020&)}Hello"
    );
    assert_eq!(lines[1].text, b"{\\c&H8040C0&}Keep");

    let mut doc = session.document().clone();
    let rev = MatrixConversion::between("TV.709", "TV.601").expect("rev");
    convert_colours(&mut doc, &rev);
}

#[test]
fn video_properties_checks_and_commands() {
    let untagged = VideoColour::default();
    assert!(untagged_matrix(untagged));
    assert_eq!(recommended_matrix(untagged, 1280, 720), "TV.709");
    assert_eq!(recommended_matrix(untagged, 640, 480), "TV.601");
    assert!(!hdr_or_wide_gamut(untagged));
    assert!(hdr_or_wide_gamut(VideoColour {
        transfer: ffms_colour::TRANSFER_PQ,
        ..untagged
    }));
    assert!(hdr_or_wide_gamut(VideoColour {
        primaries: ffms_colour::PRIMARIES_BT2020,
        ..untagged
    }));

    assert!(!aspect_ratio_changed(
        Resolution {
            width: 1280,
            height: 720
        },
        Resolution {
            width: 1920,
            height: 1080
        }
    ));
    assert!(aspect_ratio_changed(
        Resolution {
            width: 640,
            height: 480
        },
        Resolution {
            width: 1920,
            height: 1080
        }
    ));

    let mut session =
        session_from_ass("[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n");
    let mc = check_matrix(session.document(), "TV.709");
    assert_eq!(mc.question, MatrixQuestion::Missing);
    let steps = session.history_size();
    set_matrix(&mut session, "TV.601").expect("set matrix");
    assert_eq!(session.history_size(), steps + 1);
    let mc2 = check_matrix(session.document(), "TV.709");
    assert_eq!(mc2.question, MatrixQuestion::Mismatch);
    assert!(mc2.convertible);

    let lc = check_layout_resolution(
        session.document(),
        Resolution {
            width: 1920,
            height: 1080,
        },
        LayoutResMismatch::OnAspectChange,
    );
    assert_eq!(lc.question, LayoutQuestion::Missing);
    let steps2 = session.history_size();
    set_layout_resolution(
        &mut session,
        Resolution {
            width: 1280,
            height: 720,
        },
    )
    .expect("set layout");
    assert_eq!(session.history_size(), steps2 + 1);
    assert_eq!(
        check_layout_resolution(
            session.document(),
            Resolution {
                width: 1920,
                height: 1080
            },
            LayoutResMismatch::OnAspectChange,
        )
        .question,
        LayoutQuestion::None
    );
    assert_eq!(
        check_layout_resolution(
            session.document(),
            Resolution {
                width: 1920,
                height: 1080
            },
            LayoutResMismatch::Always,
        )
        .question,
        LayoutQuestion::Mismatch
    );
}

#[test]
fn media_associations_and_saved_view() {
    let script = concat!(
        "[Script Info]\nScriptType: v4.00+\nVideo File: old.mkv\nAudio File: audio.flac\n\n",
        "[Aegisub Project Garbage]\nVideo File: ep01.mkv\nActive Line: 4\nScroll Position: 12\nVideo Position: 99\nVideo AR Mode: 2\n",
    );
    let session = DocumentSession::from_loaded(load_ass(script.as_bytes()));
    let doc = session.document();
    assert_eq!(
        project_value(doc, b"Video File").as_deref(),
        Some("ep01.mkv")
    );
    assert_eq!(
        project_value(doc, b"Audio File").as_deref(),
        Some("audio.flac")
    );

    let view = saved_view(doc);
    assert_eq!(view.active_line, Some(4));
    assert_eq!(view.scroll, Some(12));
    assert_eq!(view.video_frame, Some(99));
    assert!((view.aspect.expect("aspect") - 16.0 / 9.0).abs() < 1e-9);

    let assoc =
        resolve_media_associations(doc, "/shows/ep01.ass", |p| p == "/shows/ep01.mkv", false);
    assert!(assoc.offers_anything());
    assert_eq!(
        assoc.video.as_ref().and_then(|v| v.resolved.as_deref()),
        Some("/shows/ep01.mkv")
    );
    assert_eq!(
        assoc.audio.as_ref().and_then(|a| a.resolved.as_deref()),
        None
    );

    let win_script = "[Aegisub Project Garbage]\nVideo File: D:\\Videos\\clip.mkv\n";
    let win_session = DocumentSession::from_loaded(load_ass(win_script.as_bytes()));
    let win_assoc = resolve_media_associations(
        win_session.document(),
        r"C:\Subs\a.ass",
        |p| p == r"D:\Videos\clip.mkv",
        true,
    );
    assert_eq!(
        win_assoc.video.as_ref().and_then(|v| v.resolved.as_deref()),
        Some(r"D:\Videos\clip.mkv")
    );
}
