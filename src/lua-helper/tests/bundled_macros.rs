mod common;

use common::{
    Harness, TempDir, autoload_dir, include_dir, line_id, open_session, repo_root, select_lines,
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_automation::{
    DialogReply, RunOutcome, ScriptHostState, apply_macro_result, snapshot_for_macro,
};
use hikari_lua_protocol::{
    DialogRequest, DialogValue, HostService, HostServiceReply, HostServiceRequest,
    initial_dialog_result,
};
use hikari_subtitle::LineId;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const BEZIER: &str = "Bezier";
const FSP: &str = "Letter spacing to positioned clusters…";
const FROM_LINE: i32 = 0;
const FROM_VALUE: i32 = 1;

fn corpus(name: &str) -> PathBuf {
    repo_root().join("tests/backends/macro-corpus").join(name)
}

fn bundled(name: &str) -> String {
    autoload_dir().join(name).to_string_lossy().into_owned()
}

fn read_text(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn is_mark(c: char) -> bool {
    matches!(
        c as u32,
        0x0300..=0x036F
            | 0x0E31
            | 0x0E34..=0x0E3A
            | 0x0E47..=0x0E4E
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x20D0..=0x20FF
            | 0xFE20..=0xFE2F
    )
}

fn text_extents(r: &HostServiceRequest) -> HostServiceReply {
    let number = |i: usize| -> f64 {
        r.style
            .get(i)
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0)
    };
    let size = number(2);
    let scale_x = number(11) / 100.0;
    let scale_y = number(12) / 100.0;
    let spacing = number(13);
    let mut ems = 0.0;
    let mut chars = 0usize;
    for c in r.strings[0].chars() {
        if !is_mark(c) {
            ems += 0.55;
        }
        chars += 1;
    }
    let mut out = HostServiceReply::ok();
    out.numbers = vec![
        ems * size * scale_x + spacing * chars as f64,
        size * scale_y,
        size * 0.21,
        0.0,
    ];
    out
}

fn strip_override_blocks(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = 0usize;
    for c in s.chars() {
        if c == '{' {
            depth += 1;
        } else if c == '}' && depth > 0 {
            depth -= 1;
        } else if depth == 0 {
            out.push(c);
        }
    }
    out
}

fn lines_starting_with_a_mark(document: &str) -> Vec<String> {
    let mut found = Vec::new();
    for line in document.split('\n') {
        if !line.starts_with("Dialogue:") {
            continue;
        }
        let Some(pos) = line.find("\\pos(") else {
            continue;
        };
        let Some(close_rel) = line[pos..].find('}') else {
            continue;
        };
        let stripped = strip_override_blocks(&line[pos + close_rel + 1..]);
        if stripped.chars().next().is_some_and(is_mark) {
            found.push(line.to_owned());
        }
    }
    found
}

fn applied(
    document: &str,
    script: String,
    macro_name: &str,
    button: i32,
    spacing: f64,
) -> (String, Vec<String>) {
    let mut session = open_session(document);
    let dialogue: Vec<LineId> = session
        .document()
        .lines()
        .filter(|l| !l.comment)
        .map(|l| l.id)
        .collect();
    assert!(!dialogue.is_empty());
    session.set_selection(select_lines(dialogue[0], &dialogue));

    let h = Harness::load_with(
        script,
        Some(Arc::new(|r, reply| {
            reply(if r.service == HostService::TextExtents {
                text_extents(&r)
            } else {
                HostServiceReply::unavailable()
            });
        })),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    h.host.set_dialog_handler(Some(Arc::new(
        move |req: DialogRequest, reply: DialogReply| {
            let mut res = initial_dialog_result(&req);
            res.pressed = button;
            for (i, c) in req.controls.iter().enumerate() {
                if c.kind == "floatedit" {
                    res.values[i] = DialogValue::Number(spacing);
                }
            }
            reply(res);
        },
    )));
    let snap = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot_timeout(macro_name, &snap, false, Duration::from_secs(60)));
    assert_eq!(
        h.outcome(),
        Some(RunOutcome::Ok),
        "{}\n{}",
        h.message(),
        h.logs().concat()
    );
    apply_macro_result(
        &mut session,
        &snap,
        &h.host.last_result().unwrap(),
        macro_name,
        "",
    )
    .expect("apply");
    let saved = String::from_utf8(encode_ass(
        session.document().parts(),
        SaveOptions::default(),
    ))
    .expect("utf8");
    (saved, h.logs())
}

// parity: BundledMacros.BezierLatinOutputMatchesVersionOne
#[test]
fn bezier_latin_output_matches_version_one() {
    let document = read_text(&corpus("bezier-latin.ass"));
    let (output, _) = applied(&document, bundled("BezierToText.lua"), BEZIER, -1, 0.0);
    let (v1, _) = applied(
        &document,
        corpus("BezierToText-1.0.lua")
            .to_string_lossy()
            .into_owned(),
        BEZIER,
        -1,
        0.0,
    );
    assert_eq!(output, v1);
    assert_eq!(output, read_text(&corpus("bezier-latin.out.ass")));
}

// parity: BundledMacros.BezierKeepsMarksOnTheirBaseCharacter
#[test]
fn bezier_keeps_marks_on_their_base_character() {
    let (output, _) = applied(
        &read_text(&corpus("bezier-thai.ass")),
        bundled("BezierToText.lua"),
        BEZIER,
        -1,
        0.0,
    );
    assert_eq!(output, read_text(&corpus("bezier-thai.out.ass")));
    assert!(output.contains("}กิ\n"));
    assert!(output.contains("}ข้\n"));
    assert!(output.contains("}น้ำ\n"));
    assert!(output.contains("}ก{\\c&H0000FF&}ิ\n"));
    assert!(output.contains("}e\u{0301}\n"));
    assert!(lines_starting_with_a_mark(&output).is_empty());
}

// parity: BundledMacros.FspFromTheLineKeepsClustersWhole
#[test]
fn fsp_from_the_line_keeps_clusters_whole() {
    let (output, log) = applied(
        &read_text(&corpus("fsp.ass")),
        bundled("fsp-to-pos.lua"),
        FSP,
        FROM_LINE,
        0.0,
    );
    assert_eq!(output, read_text(&corpus("fsp.out.ass")));
    assert!(output.contains("}กิ\n"));
    assert!(output.contains("}น้ำ\n"));
    assert!(output.contains("\\fsp0}กิ\n"));
    assert!(
        output.contains("Comment: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\fsp10}Hello world\n")
    );
    assert!(output.contains(
        "Dialogue: 0,0:00:30.00,0:00:35.00,Default,,0,0,0,,{\\move(0,0,100,100)\\fsp5}ไม่แตะ\n"
    ));
    assert_eq!(
        log,
        vec!["Lines with \\move or a drawing were left as they are.\n"]
    );
    assert!(lines_starting_with_a_mark(&output).is_empty());
}

// parity: BundledMacros.FspFromTheDialogSpacesEveryLineAlike
#[test]
fn fsp_from_the_dialog_spaces_every_line_alike() {
    let (output, _) = applied(
        &read_text(&corpus("fsp.ass")),
        bundled("fsp-to-pos.lua"),
        FSP,
        FROM_VALUE,
        12.5,
    );
    assert_eq!(output, read_text(&corpus("fsp-value.out.ass")));
}

// parity: BundledMacros.FspCancelLeavesTheDocument
#[test]
fn fsp_cancel_leaves_the_document() {
    let mut session = open_session(&read_text(&corpus("fsp.ass")));
    let first = line_id(&session, 0);
    session.set_selection(select_lines(first, &[first]));
    let h = Harness::load(bundled("fsp-to-pos.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    h.host
        .set_dialog_handler(Some(Arc::new(|req: DialogRequest, reply: DialogReply| {
            let mut res = initial_dialog_result(&req);
            res.pressed = 2;
            reply(res);
        })));
    let snap = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot(FSP, &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
}

// parity: BundledMacros.BezierSixtyCharParityAndSingleCurveBuild
#[test]
fn bezier_sixty_char_parity_and_single_curve_build() {
    let document = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,32,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 50 900 b 200 100 1700 100 1850 900)}The quick brown fox jumps over the lazy dog near the river!!
Dialogue: 0,0:00:05.00,0:00:10.00,Default,,0,0,0,,{\\c&H0000FF&\\bord3\\shad1}Second line sharing the curve
";
    let (output, _) = applied(document, bundled("BezierToText.lua"), BEZIER, -1, 0.0);
    let (v1, _) = applied(
        document,
        corpus("BezierToText-1.0.lua")
            .to_string_lossy()
            .into_owned(),
        BEZIER,
        -1,
        0.0,
    );
    assert_eq!(output, v1);

    let work = TempDir::new("bezier-probe");
    let probe_path = work.join("bezier-probe.lua");
    let bezier_script = bundled("BezierToText.lua");
    std::fs::write(
        &probe_path,
        format!(
            "local real_register = aegisub.register_macro\n\
             local captured_fn\n\
             aegisub.register_macro = function(name, desc, fn, ...)\n\
               captured_fn = fn\n\
             end\n\
             local fh = assert(io.open([=[{bezier_script}]=], 'r'))\n\
             local src = fh:read('*a')\n\
             fh:close()\n\
             assert(loadstring(src))()\n\
             aegisub.register_macro = real_register\n\
             aegisub.register_macro('Probe', '', function(subs, sel)\n\
               jit.off()\n\
               local ticks = 0\n\
               debug.sethook(function() ticks = ticks + 1 end, '', 1000)\n\
               local ok, err = pcall(captured_fn, subs, sel)\n\
               debug.sethook()\n\
               jit.on()\n\
               assert(ok, err)\n\
               aegisub.log('TICKS=%d', ticks)\n\
             end)\n"
        ),
    )
    .unwrap();

    let second_doc = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,32,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 100 700 b 400 200 1400 200 1750 700)}Different{\\c&H00FF00&} clip run
";
    let (expected_second, _) = applied(
        second_doc,
        corpus("BezierToText-1.0.lua")
            .to_string_lossy()
            .into_owned(),
        BEZIER,
        -1,
        0.0,
    );

    let h = Harness::load_with(
        probe_path.to_string_lossy().into_owned(),
        Some(Arc::new(|r, reply| {
            reply(if r.service == HostService::TextExtents {
                text_extents(&r)
            } else {
                HostServiceReply::unavailable()
            });
        })),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let run_on = |doc: &str| -> (String, Vec<String>) {
        let mut session = open_session(doc);
        let dialogue: Vec<LineId> = session
            .document()
            .lines()
            .filter(|l| !l.comment)
            .map(|l| l.id)
            .collect();
        session.set_selection(select_lines(dialogue[0], &dialogue));
        let snap = snapshot_for_macro(&mut session).unwrap();
        assert!(h.run_snapshot_timeout("Probe", &snap, false, Duration::from_secs(60)));
        assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
        apply_macro_result(
            &mut session,
            &snap,
            &h.host.last_result().unwrap(),
            "Probe",
            "",
        )
        .expect("apply");
        let saved = String::from_utf8(encode_ass(
            session.document().parts(),
            SaveOptions::default(),
        ))
        .expect("utf8");
        (saved, h.logs())
    };

    let (got1, log1) = run_on(document);
    assert_eq!(got1, output);
    let summary = log1.concat();
    let ticks: i32 = summary
        .strip_prefix("TICKS=")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(|| panic!("bad ticks summary: {summary:?}"));
    assert!(ticks <= 2500, "ticks={ticks}");

    let (got2, _) = run_on(second_doc);
    assert_eq!(got2, expected_second);
}
