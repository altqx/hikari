#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::{extradata_value, load_ass};
use hikari_document::{Command, DocumentSession, Selection};
use hikari_motion_data::{
    DeriveProblem, ExtendAt, ExtendProblem, FitConfidence, FrameTimes, MotionFollow, MotionOptions,
    PolynomialFit, Track, apply_motion, check_extend, check_motion, derive_motion, extend_track,
    extend_tracked_lines, extend_values, extrapolate_move, extrapolate_moves, fit_polynomial,
    parse, revert_motion, worst_confidence, write,
};
use hikari_subtitle::{Line, LineId, SharedLine};
use serde_json::{Map, Value, json};

fn corpus_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .join("tests/fixtures/motion-data")
}

fn read_file(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn canonical_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if !rest.starts_with('{') {
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }
        let Some(rel_close) = rest.find('}') else {
            out.push_str(rest);
            break;
        };
        let close = i + rel_close;
        let block = &text[i + 1..close];
        let mut tags: Vec<String> = Vec::new();
        let mut depth = 0i32;
        for c in block.chars() {
            if c == '\\' && depth == 0 {
                tags.push(String::new());
            }
            if tags.is_empty() {
                tags.push(String::new());
            }
            if let Some(last) = tags.last_mut() {
                last.push(c);
            }
            if c == '(' {
                depth += 1;
            } else if c == ')' && depth > 0 {
                depth -= 1;
            }
        }
        tags.sort();
        out.push('{');
        for t in tags {
            out.push_str(&t);
        }
        out.push('}');
        i = close + 1;
    }
    out
}

fn sorted_json(value: &Value) -> Value {
    match value {
        Value::Array(arr) => Value::Array(arr.iter().map(sorted_json).collect()),
        Value::Object(obj) => {
            let mut keys: Vec<&String> = obj.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), sorted_json(&obj[k]));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn corpus_times() -> FrameTimes {
    let starts: Vec<i64> = (0..2398).map(|i| i * 1001 / 24).collect();
    FrameTimes::from_frame_starts(starts).expect("valid frame times")
}

fn corpus_session() -> DocumentSession {
    let data = fs::read(corpus_dir().join("motion.ass")).expect("read motion.ass");
    DocumentSession::from_loaded(load_ass(&data))
}

fn extra_json(line: &Line) -> Value {
    let mut entries: Vec<(String, Value)> = Vec::new();
    for e in &line.extra {
        let key = String::from_utf8_lossy(&e.key).into_owned();
        let raw = String::from_utf8_lossy(&e.value).into_owned();
        let mut val = Value::String(raw.clone());
        if key == "a-mo"
            && let Ok(Value::Object(mut obj)) = serde_json::from_str::<Value>(&raw)
        {
            if obj.contains_key("uuid") {
                obj.insert("uuid".to_owned(), Value::String("<uuid>".to_owned()));
            }
            val = Value::Object(obj);
        }
        entries.push((key, val));
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    let mut map = Map::new();
    for (k, v) in entries {
        map.insert(k, v);
    }
    Value::Object(map)
}

fn events_of(session: &DocumentSession) -> Value {
    let mut out = Vec::new();
    for l in session.document().lines() {
        let mut map = Map::new();
        map.insert("end".to_owned(), json!(l.end.value.microseconds() / 1000));
        map.insert("layer".to_owned(), json!(l.layer.value));
        map.insert(
            "start".to_owned(),
            json!(l.start.value.microseconds() / 1000),
        );
        map.insert(
            "style".to_owned(),
            Value::String(String::from_utf8_lossy(&l.style).into_owned()),
        );
        map.insert(
            "text".to_owned(),
            Value::String(canonical_tags(&String::from_utf8_lossy(&l.text))),
        );
        if l.comment {
            map.insert("comment".to_owned(), Value::Bool(true));
        }
        if !l.extra.is_empty() {
            map.insert("extra".to_owned(), extra_json(l));
        }
        out.push(sorted_json(&Value::Object(map)));
    }
    Value::Array(out)
}

fn changes(before: &Value, after: &Value) -> Value {
    let before_arr = before.as_array().expect("before array");
    let after_arr = after.as_array().expect("after array");
    let mut changed = Vec::new();
    let mut kept = 0i64;
    for e in after_arr {
        if before_arr.contains(e) {
            kept += 1;
        } else {
            changed.push(e.clone());
        }
    }
    json!({
        "events": changed,
        "outcome": "ok",
        "unchanged": kept,
    })
}

struct Dialog<'a> {
    values: Option<&'a Value>,
}

impl Dialog<'_> {
    fn flag(&self, name: &str, fallback: bool) -> bool {
        self.values
            .and_then(|v| v.get(name))
            .and_then(Value::as_bool)
            .unwrap_or(fallback)
    }

    fn num(&self, name: &str, fallback: f64) -> f64 {
        self.values
            .and_then(|v| v.get(name))
            .and_then(Value::as_f64)
            .unwrap_or(fallback)
    }

    fn text(&self, name: &str) -> String {
        let Some(s) = self
            .values
            .and_then(|v| v.get(name))
            .and_then(Value::as_str)
        else {
            return String::new();
        };
        if let Some(rel) = s.strip_prefix('@') {
            read_file(&corpus_dir().join(rel))
        } else {
            s.to_owned()
        }
    }
}

fn relative_frame(d: &Dialog<'_>, frames: i32, first_frame: i64) -> i32 {
    let value = d.num("startFrame", 5.0) as i32;
    if !d.flag("relative", true) {
        return value - first_frame as i32 + 1;
    }
    if value == 0 {
        1
    } else if value < 0 {
        frames + value + 1
    } else {
        value
    }
}

fn follow_of(d: &Dialog<'_>, frames: i32, first_frame: i64) -> MotionFollow {
    MotionFollow {
        relative_frame: relative_frame(d, frames, first_frame),
        x: d.flag("xPosition", true),
        y: d.flag("yPosition", true),
        scale: d.flag("xScale", true),
        rotation: d.flag("zRotation", false),
        rect_clips: d.flag("rectClip", true),
        vector_clips: d.flag("vectClip", true),
        rect_to_vector: d.flag("rcToVc", false),
    }
}

fn select_rows(session: &mut DocumentSession, rows: &Value) {
    let target_rows: Vec<i64> = rows
        .as_array()
        .expect("rows array")
        .iter()
        .map(|v| v.as_i64().expect("row int"))
        .collect();
    let mut selection = Selection::default();
    for (idx, line) in session.document().lines().enumerate() {
        let row = (idx + 1) as i64;
        if target_rows.contains(&row) {
            selection.selected.insert(line.id);
        }
    }
    selection.active = selection.selected.iter().next().copied();
    session.set_selection(selection);
}

fn session_with(events: &str) -> DocumentSession {
    let mut data = read_file(&corpus_dir().join("motion.ass"));
    let format = data.find("Format: Layer").expect("Format: Layer");
    let nl = data[format..].find('\n').expect("newline") + format;
    data.truncate(nl + 1);
    data.push_str(events);
    DocumentSession::from_loaded(load_ass(data.as_bytes()))
}

fn select_all(session: &mut DocumentSession) {
    let mut selection = Selection::default();
    for line in session.document().lines() {
        selection.selected.insert(line.id);
    }
    selection.active = selection.selected.iter().next().copied();
    session.set_selection(selection);
}

fn texts_of(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

fn last_step(session: &DocumentSession) -> String {
    let bytes = session
        .step_name(session.history_cursor())
        .expect("current step name");
    String::from_utf8_lossy(bytes).into_owned()
}

const SIGN: &str =
    "Dialogue: 0,0:00:04.17,0:00:04.30,Flat,,0,0,0,,{\\pos(100,50)\\fscx50\\fscy50}A\n";

fn track_of(frames: i32, dx: f64, scale_step: f64, turn_step: f64) -> Track {
    let mut track = Track {
        fps: 23.976,
        width: 1280,
        height: 720,
        ..Track::default()
    };
    for i in 0..frames {
        let f = f64::from(i);
        track.x.push(100.0 + dx * f);
        track.y.push(50.0 + 5.0 * f);
        track.scale_x.push(100.0 + scale_step * f);
        track.scale_y.push(100.0 + scale_step * f);
        track.rotation.push(-turn_step * f);
    }
    track
}

fn follow_all() -> MotionOptions {
    let mut options = MotionOptions::default();
    options.main.rotation = true;
    options
}

fn sign_frames(times: &FrameTimes) -> i32 {
    let mut session = session_with(SIGN);
    select_all(&mut session);
    check_motion(&session, times, 0, None).frames
}

fn tracked_sign(times: &FrameTimes, track: &Track) -> DocumentSession {
    let mut session = session_with(SIGN);
    select_all(&mut session);
    apply_motion(&mut session, times, track, &follow_all(), None).expect("apply motion");
    session
}

fn run_native(spec: &Value, session: &mut DocumentSession, times: &FrameTimes) -> Value {
    select_rows(session, &spec["selection"]);
    let dialogs = spec["dialogs"].as_array().expect("dialogs array");
    let main = Dialog {
        values: dialogs[0].get("values"),
    };
    let clip = dialogs.get(1).map(|d| Dialog {
        values: d.get("values"),
    });
    let Some(track) = parse(main.text("data").as_bytes()) else {
        return json!({ "outcome": "stopped" });
    };
    let check = check_motion(session, times, track.frames(), None);
    if check.problem.is_some() {
        return json!({ "outcome": "stopped" });
    }
    let mut options = MotionOptions {
        main: follow_of(&main, check.frames, check.first_frame),
        absolute: main.flag("absPos", false),
        origin: main.flag("origin", false),
        border: main.flag("border", true),
        shadow: main.flag("shadow", true),
        blur: main.flag("blur", true),
        blur_scale: main.num("blurScale", 1.0),
        clips_only: main.flag("clipOnly", false),
        bake_transforms: main.flag("killTrans", true),
        linear: main.flag("linear", false),
        clip_track: None,
        clip: MotionFollow::default(),
    };
    if let Some(clip_dlg) = clip {
        options.clip_track = parse(clip_dlg.text("data").as_bytes());
        options.clip = follow_of(&clip_dlg, check.frames, check.first_frame);
    }
    let before = events_of(session);
    let steps = session.history_size();
    if apply_motion(session, times, &track, &options, None).is_err() {
        return json!({ "outcome": "stopped" });
    }
    let mut record = changes(&before, &events_of(session));
    record["undo_steps"] = json!((session.history_size() - steps) as i64);
    if spec.get("then").is_some() {
        let mut tracked = Selection::default();
        for line in session.document().lines() {
            if extradata_value(&line.extra, b"a-mo").is_some() {
                tracked.selected.insert(line.id);
            }
        }
        tracked.active = tracked.selected.iter().next().copied();
        session.set_selection(tracked);
        let mid = events_of(session);
        let revert_steps = session.history_size();
        revert_motion(session, None).expect("revert motion");
        let mut reverted = changes(&mid, &events_of(session));
        reverted["undo_steps"] = json!((session.history_size() - revert_steps) as i64);
        return json!({ "apply": record, "then": reverted });
    }
    json!({ "apply": record })
}

fn comparable(record: &Value) -> Value {
    let Some(obj) = record.as_object() else {
        return record.clone();
    };
    let mut out = Map::new();
    for (k, v) in obj {
        if k == "apply" || k == "then" {
            out.insert(k.clone(), comparable(v));
            continue;
        }
        if matches!(
            k.as_str(),
            "events" | "outcome" | "unchanged" | "undo_steps"
        ) {
            out.insert(k.clone(), v.clone());
        }
    }
    sorted_json(&Value::Object(out))
}

fn normalised(native: &Value) -> Value {
    if native.get("apply").is_some() {
        comparable(native)
    } else {
        comparable(&json!({ "apply": native }))
    }
}

fn assert_near(actual: f64, expected: f64, eps: f64) {
    assert!(
        (actual - expected).abs() <= eps,
        "expected {expected} ± {eps}, got {actual}"
    );
}

// parity: MotionData.NativeMatchesAegisubMotionOrItsLedger
#[test]
fn native_matches_aegisub_motion_or_its_ledger() {
    let corpus: Value =
        serde_json::from_str(&read_file(&corpus_dir().join("cases.json"))).expect("cases.json");
    let times = corpus_times();
    for spec in corpus["cases"].as_array().expect("cases array") {
        let name = spec["name"].as_str().expect("case name");
        let mut session = corpus_session();
        let native = normalised(&run_native(spec, &mut session, &times));
        let amo: Value = serde_json::from_str(&read_file(
            &corpus_dir().join("amo").join(format!("{name}.json")),
        ))
        .unwrap_or_else(|e| panic!("amo/{name}.json: {e}"));
        let departure = spec.get("departure").and_then(Value::as_str);
        if let Some(variants) = amo.get("variants").and_then(Value::as_array)
            && departure.is_none()
        {
            let matched = variants.iter().any(|v| comparable(v) == native);
            assert!(
                matched,
                "{name}: native output is none of a-mo's variants\n{}",
                serde_json::to_string_pretty(&native).unwrap()
            );
        }
        if departure.is_none() && amo.get("variants").is_none() {
            assert_eq!(
                serde_json::to_string_pretty(&comparable(&amo)).unwrap(),
                serde_json::to_string_pretty(&native).unwrap(),
                "{name}"
            );
            continue;
        }
        let path = corpus_dir().join("native").join(format!("{name}.json"));
        let mut pinned = native.clone();
        if let Some(dep) = departure {
            pinned["departure"] = Value::String(dep.to_owned());
        }
        let pinned = sorted_json(&pinned);
        let expected: Value = serde_json::from_str(&read_file(&path))
            .unwrap_or_else(|e| panic!("native/{name}.json: {e}"));
        assert_eq!(
            serde_json::to_string_pretty(&sorted_json(&expected)).unwrap(),
            serde_json::to_string_pretty(&pinned).unwrap(),
            "{name}"
        );
    }
}

// parity: MotionData.WrittenDataParsesBackFrameForFrame
#[test]
fn written_data_parses_back_frame_for_frame() {
    let track = track_of(3, 12.5, 25.0, 7.25);
    let text = write(&track);
    let text_str = String::from_utf8(text.clone()).expect("utf8");
    assert!(text_str.starts_with("Adobe After Effects 6.0 Keyframe Data"));
    assert!(text_str.ends_with("End of Keyframe Data\n"));
    let parsed = parse(&text).expect("parse written motion data");
    assert_eq!(parsed.x, track.x);
    assert_eq!(parsed.y, track.y);
    assert_eq!(parsed.scale_x, track.scale_x);
    assert_eq!(parsed.scale_y, track.scale_y);
    assert_eq!(parsed.rotation, track.rotation);
    assert_near(parsed.fps, 23.976, 1e-12);
    assert_eq!(parsed.width, 1280);
    assert_eq!(parsed.height, 720);
}

// parity: MotionData.ParseRefusesDataWithoutEveryEqualSection
#[test]
fn parse_refuses_data_without_every_equal_section() {
    let text = String::from_utf8(write(&track_of(3, 1.0, 0.0, 0.0))).expect("utf8");
    assert!(parse(text.as_bytes()).is_some());
    let nl = text.find('\n').unwrap();
    assert!(parse(&text.as_bytes()[nl..]).is_none());
    let rot = text.find("Rotation").unwrap();
    let no_rot = format!("{}End of Keyframe Data\n", &text[..rot]);
    assert!(parse(no_rot.as_bytes()).is_none());
    let mut uneven = text.clone();
    let row = uneven.find("\n\t2\t").unwrap();
    let row_end = uneven[row + 1..].find('\n').unwrap() + row + 1;
    uneven.replace_range(row..row_end, "");
    assert!(parse(uneven.as_bytes()).is_none());
    assert!(parse(b"").is_none());
    assert!(parse(read_file(&corpus_dir().join("static.txt")).as_bytes()).is_some());
}

// parity: MotionData.DerivedDataAppliedAgainGivesTheSameLines
#[test]
fn derived_data_applied_again_gives_the_same_lines() {
    let times = corpus_times();
    let frames = sign_frames(&times);
    assert!(frames > 2);
    let track = track_of(frames, 10.0, 100.0, 10.0);
    let mut tracked = tracked_sign(&times, &track);
    assert_eq!(tracked.document().lines().count(), frames as usize);
    select_all(&mut tracked);
    let derived = derive_motion(&tracked, &times, None).expect("derive motion");
    assert_eq!(derived.x, track.x);
    assert_eq!(derived.y, track.y);
    assert_eq!(derived.rotation, track.rotation);
    assert_eq!(derived.scale_x[0], 50.0);
    assert_eq!(*derived.scale_x.last().unwrap(), 50.0 * f64::from(frames));
    assert_eq!(derived.width, 1280);
    assert_eq!(derived.height, 720);
    assert_near(derived.fps, times.fps(), 1e-12);

    let again = tracked_sign(&times, &derived);
    assert_eq!(texts_of(&again), texts_of(&tracked));
}

// parity: MotionData.DeriveRefusesLinesThatAreNotOneSignFrameByFrame
#[test]
fn derive_refuses_lines_that_are_not_one_sign_frame_by_frame() {
    let times = corpus_times();
    let mut one = session_with(SIGN);
    select_all(&mut one);
    assert_eq!(
        derive_motion(&one, &times, None).unwrap_err().problem,
        DeriveProblem::TooFewLines
    );

    let mut tracked = tracked_sign(&times, &track_of(sign_frames(&times), 10.0, 0.0, 0.0));
    select_all(&mut tracked);
    let second_id: LineId = tracked.document().lines().nth(1).unwrap().id;
    let rev = tracked.revision();
    let mut touched = BTreeSet::new();
    touched.insert(second_id);
    tracked
        .run(Command::new(b"Edit".to_vec(), rev, touched, false, |doc| {
            let mut l = (**doc.line(second_id).unwrap()).clone();
            l.text.push(b'!');
            doc.replace_line(SharedLine::new(l))
        }))
        .expect("edit second line");
    select_all(&mut tracked);
    let changed = derive_motion(&tracked, &times, None).unwrap_err();
    assert_eq!(changed.problem, DeriveProblem::NotFrameByFrame);
    assert_eq!(changed.row, 2);

    let mut unplaced = session_with(
        "Dialogue: 0,0:00:04.17,0:00:04.21,Flat,,0,0,0,,A\n\
         Dialogue: 0,0:00:04.21,0:00:04.25,Flat,,0,0,0,,A\n",
    );
    select_all(&mut unplaced);
    let no_pos = derive_motion(&unplaced, &times, None).unwrap_err();
    assert_eq!(no_pos.problem, DeriveProblem::NoPosition);
    assert_eq!(no_pos.row, 1);
}

// parity: MotionData.RevertFromOneTrackedLineRestoresTheOriginalOverAllOfThemInOneStep
#[test]
fn revert_from_one_tracked_line_restores_the_original_over_all_of_them_in_one_step() {
    let times = corpus_times();
    let original = session_with(SIGN);
    let source = (**original.document().lines().next().unwrap()).clone();
    let mut session = tracked_sign(&times, &track_of(sign_frames(&times), 10.0, 0.0, 0.0));
    assert_eq!(last_step(&session), "Apply motion data");
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let middle = lines[1].id;
    let first_start = lines[0].start.value;
    let last_end = lines.last().unwrap().end.value;
    let mut one = Selection::default();
    one.selected.insert(middle);
    one.active = Some(middle);
    session.set_selection(one);
    let steps = session.history_size();
    revert_motion(&mut session, None).expect("revert motion");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(last_step(&session), "Revert motion data");
    assert_eq!(session.document().lines().count(), 1);
    let back = session.document().lines().next().unwrap();
    assert_eq!(back.text, source.text);
    assert_eq!(back.start.value, first_start);
    assert_eq!(back.end.value, last_end);
    assert!(back.extra.is_empty());
    assert_eq!(session.selection().active, Some(back.id));
}

// parity: MotionData.ExtrapolateMoveCarriesItsSpeedToTheWholeLine
#[test]
fn extrapolate_move_carries_its_speed_to_the_whole_line() {
    assert_eq!(
        extrapolate_move("{\\move(100,200,300,400,100,300)}A", 500).as_deref(),
        Some("{\\move(0.00,100.00,500.00,600.00)}A")
    );
    assert_eq!(
        extrapolate_move("{\\move(0,0,10,0,0,30)\\blur1}A", 45).as_deref(),
        Some("{\\move(0.00,0.00,15.00,0.00)\\blur1}A")
    );
    assert!(extrapolate_move("{\\move(100,200,300,400)}A", 500).is_none());
    assert!(extrapolate_move("{\\move(100,200,300,400,50,50)}A", 500).is_none());
    assert!(extrapolate_move("{\\pos(100,200)}A", 500).is_none());

    let mut session = session_with(
        "Dialogue: 0,0:00:01.00,0:00:01.50,Flat,,0,0,0,,{\\move(100,200,300,400,100,300)}A\n\
         Dialogue: 0,0:00:01.00,0:00:01.50,Flat,,0,0,0,,{\\pos(1,2)}B\n",
    );
    select_all(&mut session);
    let steps = session.history_size();
    assert_eq!(extrapolate_moves(&mut session, None).unwrap(), 1);
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(last_step(&session), "Extrapolate \\move");
    assert_eq!(
        texts_of(&session),
        vec![
            "{\\move(0.00,100.00,500.00,600.00)}A".to_owned(),
            "{\\pos(1,2)}B".to_owned(),
        ]
    );

    let mut still = session_with("Dialogue: 0,0:00:01.00,0:00:01.50,Flat,,0,0,0,,{\\pos(1,2)}B\n");
    select_all(&mut still);
    assert!(extrapolate_moves(&mut still, None).is_err());
}

// parity: MotionFit.ChoosesTheLowestDegreeThatFits
#[test]
fn chooses_the_lowest_degree_that_fits() {
    let mut line = Vec::new();
    let mut square = Vec::new();
    let mut cube = Vec::new();
    for x in 1..=12 {
        let xf = f64::from(x);
        line.push(2.0 * xf + 1.0);
        square.push(xf * xf - 3.0 * xf);
        cube.push(0.5 * xf * xf * xf - xf);
    }
    let a = fit_polynomial(&line);
    assert_eq!(a.degree(), 1);
    assert_near(a.at(13.0), 27.0, 1e-9);
    assert_eq!(fit_polynomial(&square).degree(), 2);
    let c = fit_polynomial(&cube);
    assert_eq!(c.degree(), 3);
    assert_near(c.at(13.0), 0.5 * 13.0 * 13.0 * 13.0 - 13.0, 1e-6);
    assert!(c.rmse < 0.01);
    assert_eq!(a.confidence(), FitConfidence::Good);
}

// parity: MotionFit.ConfidenceFallsPastTheRmseThresholds
#[test]
fn confidence_falls_past_the_rmse_thresholds() {
    assert_eq!(
        PolynomialFit {
            coefficients: vec![0.0],
            rmse: 0.2
        }
        .confidence(),
        FitConfidence::Good
    );
    assert_eq!(
        PolynomialFit {
            coefficients: vec![0.0],
            rmse: 0.21
        }
        .confidence(),
        FitConfidence::Low
    );
    assert_eq!(
        PolynomialFit {
            coefficients: vec![0.0],
            rmse: 5.0
        }
        .confidence(),
        FitConfidence::Low
    );
    assert_eq!(
        PolynomialFit {
            coefficients: vec![0.0],
            rmse: 5.01
        }
        .confidence(),
        FitConfidence::VeryLow
    );
}

// parity: MotionFit.ExtendsFromTheGivenEnd
#[test]
fn extends_from_the_given_end() {
    let values: Vec<f64> = (1..=10).map(f64::from).collect();
    let start = extend_values(&values, 3, ExtendAt::Start);
    assert_eq!(start.values.len(), 4);
    for (i, &val) in start.values.iter().enumerate().take(4) {
        assert_near(val, i as f64 - 2.0, 1e-9);
    }
    let end = extend_values(&values, 3, ExtendAt::End);
    assert_eq!(end.values.len(), 4);
    for (i, &val) in end.values.iter().enumerate().take(4) {
        assert_near(val, 10.0 + i as f64, 1e-9);
    }
}

// parity: MotionFit.HalvesTowardsTheExtendedEndUntilItFits
#[test]
fn halves_towards_the_extended_end_until_it_fits() {
    let mut values: Vec<f64> = (1..=16)
        .map(|x| {
            if x <= 8 {
                if x % 2 == 1 { 50.0 } else { -50.0 }
            } else {
                f64::from(x)
            }
        })
        .collect();
    let end = extend_values(&values, 2, ExtendAt::End);
    assert!(end.fit.rmse < 0.003);
    assert_eq!(end.values.len(), 3);
    assert_near(end.values[1], 17.0, 1e-9);
    assert_near(end.values[2], 18.0, 1e-9);

    values.reverse();
    let start = extend_values(&values, 1, ExtendAt::Start);
    assert!(start.fit.rmse < 0.003);
    assert_eq!(start.values.len(), 2);
    assert_near(start.values[0], 17.0, 1e-9);
    assert_near(start.values[1], 16.0, 1e-9);
}

// parity: MotionData.ExtendTrackFitsEverySeriesOnBothEnds
#[test]
fn extend_track_fits_every_series_on_both_ends() {
    let out = extend_track(&track_of(10, 10.0, 0.0, 2.0), 2, 3);
    assert_eq!(out.track.frames(), 15);
    assert_eq!(out.track.rotation.len(), 15);
    assert_near(out.track.x[0], 80.0, 1e-9);
    assert_near(out.track.x[2], 100.0, 1e-9);
    assert_near(*out.track.x.last().unwrap(), 220.0, 1e-9);
    assert_near(*out.track.y.last().unwrap(), 110.0, 1e-9);
    assert_near(*out.track.scale_x.last().unwrap(), 100.0, 1e-9);
    assert_near(out.track.rotation[0], 4.0, 1e-9);
    assert_eq!(out.confidence(), FitConfidence::Good);
    let before = out.before.as_ref().expect("before fits");
    assert!(out.after.is_some());
    assert_eq!(before[0].degree(), 1);
}

// parity: MotionData.ExtendTrackedLinesGrowsTheEndLineAndTracksIt
#[test]
fn extend_tracked_lines_grows_the_end_line_and_tracks_it() {
    let times = corpus_times();
    let frames = sign_frames(&times);
    for at in [ExtendAt::End, ExtendAt::Start] {
        let mut session = tracked_sign(&times, &track_of(frames, 10.0, 0.0, 0.0));
        select_all(&mut session);
        let steps = session.history_size();
        let checked = check_extend(&session, &times, 2, at, None).expect("check extend");
        assert_eq!(worst_confidence(&checked), FitConfidence::Good);
        assert_eq!(session.history_size(), steps);

        let fits =
            extend_tracked_lines(&mut session, &times, 2, at, false, None).expect("extend lines");
        assert_eq!(worst_confidence(&fits), FitConfidence::Good);
        assert_eq!(fits[0].degree(), 1);
        assert_eq!(session.history_size(), steps + 1);
        assert_eq!(last_step(&session), "Extend tracked lines");
        let texts = texts_of(&session);
        assert_eq!(texts.len(), (frames + 2) as usize);
        if at == ExtendAt::End {
            assert!(texts[frames as usize].contains(&format!("\\pos({},", 100 + 10 * frames)));
            assert!(
                texts
                    .last()
                    .unwrap()
                    .contains(&format!("\\pos({},", 110 + 10 * frames))
            );
        } else {
            assert!(texts[0].contains("\\pos(80,40)"));
            assert!(texts[1].contains("\\pos(90,45)"));
            assert!(texts[2].contains("\\pos(100,50)"));
        }
        select_all(&mut session);
        assert!(derive_motion(&session, &times, None).is_ok());
    }
}

// parity: MotionData.ExtendTrackedLinesRefusesWhatItCannotFit
#[test]
fn extend_tracked_lines_refuses_what_it_cannot_fit() {
    let times = corpus_times();
    let mut one = session_with(SIGN);
    select_all(&mut one);
    assert_eq!(
        extend_tracked_lines(&mut one, &times, 2, ExtendAt::End, false, None)
            .unwrap_err()
            .problem,
        ExtendProblem::TooFewLines
    );

    let mut early = session_with(
        "Dialogue: 0,0:00:00.04,0:00:00.08,Flat,,0,0,0,,{\\pos(1,2)}A\n\
         Dialogue: 0,0:00:00.08,0:00:00.12,Flat,,0,0,0,,{\\pos(2,2)}A\n",
    );
    select_all(&mut early);
    let before =
        extend_tracked_lines(&mut early, &times, 5, ExtendAt::Start, false, None).unwrap_err();
    assert_eq!(before.problem, ExtendProblem::BeforeVideo);

    let mut moving = tracked_sign(&times, &track_of(sign_frames(&times), 10.0, 0.0, 0.0));
    let first_id = moving.document().lines().next().unwrap().id;
    let rev = moving.revision();
    let mut touched = BTreeSet::new();
    touched.insert(first_id);
    moving
        .run(Command::new(b"Edit".to_vec(), rev, touched, false, |doc| {
            let mut l = (**doc.line(first_id).unwrap()).clone();
            l.text = b"{\\pos(1,2)\\t(\\blur3)}A".to_vec();
            doc.replace_line(SharedLine::new(l))
        }))
        .expect("edit first line");
    select_all(&mut moving);
    let animated =
        extend_tracked_lines(&mut moving, &times, 2, ExtendAt::End, false, None).unwrap_err();
    assert_eq!(animated.problem, ExtendProblem::Animated);
    assert_eq!(animated.row, 1);
}

#[test]
fn non_finite_and_singular_inputs_never_panic() {
    let nan_fit = fit_polynomial(&[1.0, f64::NAN, 3.0, f64::INFINITY]);
    assert_eq!(nan_fit.coefficients, vec![1.0]);
    let ext_nan = extend_values(&[f64::NAN, f64::INFINITY], 10, ExtendAt::End);
    assert_eq!(ext_nan.values.len(), 11);
    let ext_huge = extend_values(&[1.0, 2.0, 3.0], i32::MAX, ExtendAt::End);
    assert_eq!(ext_huge.values.len(), 100_001);
    assert!(extrapolate_move("{\\move(nan,0,1,2,0,10)}日本語", 100).is_none());
    assert!(extrapolate_move("{\\move(1e308,0,-1e308,0,0,1)}日本語", 100).is_none());
}

// parity: ShellTest::motionDataAppliesCopiesExtendsAndReverts
#[test]
fn motion_data_applies_copies_extends_and_reverts() {
    use hikari_motion_data::{
        ExtendTrackingDialogState, MotionDataDialogState, copy_motion_data, motion_action_state,
        selected_motion_frames, trigger_extrapolate_move, trigger_revert_motion,
    };

    let mut session = DocumentSession::from_loaded(load_ass(
        b"[Script Info]\nPlayResX: 640\nPlayResY: 360\n\n[V4+ Styles]\n\
          Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
          Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
          Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
          Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,0,\
          0,2,10,10,10,1\n\n[Events]\n\
          Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
          Dialogue: 0,0:00:01.00,0:00:01.20,Default,,0,0,0,,{\\pos(320,180)}Sign\n",
    ));
    let line_text = |s: &DocumentSession, row: usize| -> String {
        let l = s.document().lines().nth(row).expect("line at row");
        String::from_utf8_lossy(&l.text).into_owned()
    };

    select_all(&mut session);
    let before_video = motion_action_state(Some(&session), None);
    assert!(!before_video.apply_enabled);
    assert!(before_video.revert_enabled);

    let times = FrameTimes::from_frame_starts((0..=200).map(|i| i * 40).collect()).expect("25fps");
    let with_video = motion_action_state(Some(&session), Some(&times));
    assert!(with_video.apply_enabled);
    let frames = selected_motion_frames(&session, &times);
    assert!(frames > 2);

    let make_data = |count: i32| -> String {
        let mut out = String::from(
            "Adobe After Effects 6.0 Keyframe Data\n\n\tUnits Per Second\t25\n\
             \tSource Width\t640\n\tSource Height\t360\n\n\
             Position\n\tFrame\tX pixels\tY pixels\tZ pixels\n",
        );
        for i in 0..count {
            out.push_str(&format!("\t{i}\t{}\t180\t0\n", 320 + 4 * i));
        }
        out.push_str("\nScale\n\tFrame\tX percent\tY percent\tZ percent\n");
        for i in 0..count {
            out.push_str(&format!("\t{i}\t100\t100\t100\n"));
        }
        out.push_str("\nRotation\n\tFrame\tDegrees\n");
        for i in 0..count {
            out.push_str(&format!("\t{i}\t0\n"));
        }
        out.push_str("\nEnd of Keyframe Data\n");
        out
    };

    let clipboard = make_data(frames);
    let mut dialog = MotionDataDialogState::open(&clipboard, &session, &times);
    assert!(dialog.visible);
    assert_eq!(dialog.text, clipboard);
    assert!(dialog.apply_enabled);
    assert!(!dialog.extrapolate_enabled);

    dialog.set_text(make_data(frames - 1), &session, &times);
    assert!(!dialog.apply_enabled);
    assert!(dialog.status.contains("extrapolate"));
    assert!(dialog.extrapolate_enabled);

    dialog.set_extrapolate(true, &session, &times);
    assert!(dialog.apply_enabled);
    dialog.set_extrapolate(false, &session, &times);
    dialog.set_text(make_data(frames), &session, &times);
    assert!(dialog.apply_enabled);

    let before_steps = session.history_size();
    dialog.apply(&mut session, &times).expect("apply motion");
    assert!(!dialog.visible);
    assert_eq!(session.history_size(), before_steps + 1);
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(b"Apply motion data".as_slice())
    );
    assert_eq!(session.document().lines().count(), frames as usize);
    assert_eq!(session.selection().selected.len(), frames as usize);
    assert!(
        line_text(&session, 1).contains("\\pos(324,180)"),
        "{}",
        line_text(&session, 1)
    );

    select_all(&mut session);
    let copied = copy_motion_data(&session, &times).expect("copy motion data");
    let track = parse(copied.as_bytes()).expect("parse copied motion data");
    assert_eq!(track.frames(), frames);
    assert_eq!(
        track.x.last().copied(),
        Some(320.0 + 4.0 * f64::from(frames - 1))
    );

    let mut ext_dialog = ExtendTrackingDialogState::open(&session, &times);
    assert!(ext_dialog.visible);
    ext_dialog.set_frames(2, &session, &times);
    ext_dialog.set_at(ExtendAt::End, &session, &times);
    assert!(
        ext_dialog.status.contains("degree 1"),
        "{}",
        ext_dialog.status
    );
    let before_ext = session.history_size();
    ext_dialog
        .apply(&mut session, &times)
        .expect("extend tracked lines");
    assert!(!ext_dialog.visible);
    assert_eq!(session.history_size(), before_ext + 1);
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(b"Extend tracked lines".as_slice())
    );
    assert_eq!(session.document().lines().count(), (frames + 2) as usize);
    let expected_pos = format!("\\pos({},180)", 320 + 4 * (frames + 1));
    assert!(
        line_text(&session, (frames + 1) as usize).contains(&expected_pos),
        "{}",
        line_text(&session, (frames + 1) as usize)
    );

    select_all(&mut session);
    trigger_revert_motion(&mut session).expect("revert motion");
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(b"Revert motion data".as_slice())
    );
    assert_eq!(session.document().lines().count(), 1);
    assert_eq!(line_text(&session, 0), "{\\pos(320,180)}Sign");

    let only = session.document().lines().next().unwrap().id;
    let rev = session.revision();
    let mut touched = BTreeSet::new();
    touched.insert(only);
    session
        .run(Command::new(b"Edit".to_vec(), rev, touched, false, |doc| {
            let mut l = (**doc.line(only).unwrap()).clone();
            l.text = b"{\\move(100,100,200,100,100,200)}Sign".to_vec();
            doc.replace_line(SharedLine::new(l))
        }))
        .expect("edit move");
    select_all(&mut session);
    let line = session.document().lines().next().unwrap();
    let dur_ms = (line.end.value.microseconds() - line.start.value.microseconds()) / 1000;
    let expected = extrapolate_move(std::str::from_utf8(&line.text).unwrap(), dur_ms)
        .expect("extrapolate move");
    trigger_extrapolate_move(&mut session).expect("trigger extrapolate move");
    assert_eq!(
        session.history_steps().last().map(|s| s.name.as_slice()),
        Some(b"Extrapolate \\move".as_slice())
    );
    assert_eq!(line_text(&session, 0), expected);

    let after_unload = motion_action_state(Some(&session), None);
    assert!(!after_unload.apply_enabled);
    assert!(after_unload.extrapolate_move_enabled);
}
