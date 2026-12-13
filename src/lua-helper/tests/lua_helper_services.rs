mod common;

use common::{
    FakeServices, Harness, MACRO_SCRIPT, dialogue_texts, fixture, include_dir, kill_pid, line_id,
    macro_session, open_session, select_lines, wait_until,
};
use hikari_automation::{
    DialogReply, RunOutcome, ScriptHostState, ServiceReply, apply_macro_result, snapshot_for_macro,
};
use hikari_document::CommandRefusal;
use hikari_lua_protocol::{
    DialogRequest, HostService, HostServiceReply, HostServiceRequest, MacroInfoLine, MacroSnapshot,
    initial_dialog_result,
};
use hikari_subtitle::{LineId, Record, SectionKind};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// parity: LuaHelper.ScriptDialogsAnswerAsInAegisub
#[test]
fn script_dialogs_answer_as_in_aegisub() {
    let h = Harness::load(fixture("script-dialogs.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let pressed = Arc::new(Mutex::new(0i32));
    let asked: Arc<Mutex<Option<DialogRequest>>> = Arc::new(Mutex::new(None));
    let pressed_cb = Arc::clone(&pressed);
    let asked_cb = Arc::clone(&asked);
    h.host.set_dialog_handler(Some(Arc::new(
        move |req: DialogRequest, reply: DialogReply| {
            *asked_cb.lock().unwrap() = Some(req.clone());
            let mut res = initial_dialog_result(&req);
            res.pressed = *pressed_cb.lock().unwrap();
            reply(res);
        },
    )));
    let semi = " al=number:50 bg=string:#000000 c1=boolean:false c2=boolean:false c3=boolean:false \
                c4=boolean:false tg=string:#000000";
    let config = " logging.traceLevel=string:3 paths.logDir=string:?user/log \
                  updates.updateInterval=number:302400 updates.updaterEnabled=boolean:true";
    let cases = [
        (
            "GitSigns Configure",
            0,
            "saved button=string:Save git_path=string:git",
            "",
        ),
        (
            "GitSigns Configure",
            1,
            "not saved button=boolean:false git_path=string:git",
            "",
        ),
        (
            "GitSigns Configure",
            -1,
            "not saved button=boolean:false git_path=string:git",
            "",
        ),
        ("SemiColorCalc", 0, "calculated button=string:Go", semi),
        ("SemiColorCalc", 1, "calculated button=boolean:false", semi),
        (
            "Toolbox install",
            0,
            "install button=string: macro=string: module=string:",
            "",
        ),
        (
            "Toolbox install",
            1,
            "nothing button=boolean:false macro=string: module=string:",
            "",
        ),
        ("Toolbox confirm", 0, "confirmed button=string:Yes", ""),
        ("Toolbox confirm", 1, "declined button=boolean:false", ""),
        ("Toolbox feed trust", 0, "feed button=string:Trust", ""),
        ("Toolbox feed trust", 1, "feed button=string:Fetch once", ""),
        ("Toolbox feed trust", 3, "feed button=boolean:false", ""),
        ("Toolbox config", 0, "applied button=string:Save", config),
        (
            "Toolbox config",
            1,
            "applied button=string:Restore defaults",
            config,
        ),
        ("Toolbox config", 2, "closed button=boolean:false", config),
        ("Ok only", 0, "ok-only button=string:Go", ""),
        ("Ok only", -1, "ok-only button=boolean:false", ""),
        ("Unknown id", 0, "unknown button=string:A", ""),
        ("Unknown id", 1, "unknown button=boolean:false", ""),
        ("Affirmative ids", 1, "affirmative button=string:&Yes", ""),
        ("Affirmative ids", 3, "affirmative button=string:Close", ""),
    ];
    for (macro_name, btn, log, rest) in cases {
        *pressed.lock().unwrap() = btn;
        assert!(h.run_to_end(macro_name), "{macro_name}");
        assert_eq!(
            h.outcome(),
            Some(RunOutcome::Ok),
            "{macro_name}: {}",
            h.message()
        );
        let want = format!("{log}{rest}");
        assert_eq!(
            h.logs().first().map(String::as_str).unwrap_or(""),
            want,
            "{macro_name} pressed {btn}"
        );
    }

    assert!(h.run_to_end("GitSigns Configure"));
    assert_eq!(
        asked.lock().unwrap().as_ref().unwrap().button_ids,
        vec!["ok", "cancel"]
    );
    assert!(h.run_to_end("Toolbox install"));
    assert!(asked.lock().unwrap().as_ref().unwrap().buttons.is_empty());
    assert!(
        asked
            .lock()
            .unwrap()
            .as_ref()
            .unwrap()
            .button_ids
            .is_empty()
    );
    assert!(h.run_to_end("Unknown id"));
    assert_eq!(
        asked.lock().unwrap().as_ref().unwrap().button_ids,
        vec!["", "cancel"]
    );
    assert!(h.run_to_end("Affirmative ids"));
    assert_eq!(
        asked.lock().unwrap().as_ref().unwrap().button_ids,
        vec!["", "yes", "save", "close"]
    );
    assert!(h.run_to_end("SemiColorCalc"));
    let semi_req = asked.lock().unwrap().clone().unwrap();
    assert_eq!(semi_req.controls.len(), 11);
    for c in &semi_req.controls {
        if c.kind == "floatedit" {
            assert_eq!(c.step, 1.0);
        }
    }

    *asked.lock().unwrap() = None;
    assert!(h.run_to_end("Invalid id"));
    assert!(asked.lock().unwrap().is_none());
    assert_eq!(
        h.logs().first().map(String::as_str).unwrap_or(""),
        "invalid false Invalid button for id ok"
    );
}

// parity: LuaHelper.LoadFailuresAreReportedWithTheirReasons
#[test]
fn load_failures_are_reported_with_their_reasons() {
    let syntax = Harness::load(fixture("syntax-error.lua"));
    assert_eq!(syntax.host.state(), ScriptHostState::LoadFailed);
    let err = syntax.host.last_error();
    assert!(err.starts_with("[string \""), "{err}");
    assert!(err.contains("]:2: '=' expected near 'is'"), "{err}");

    let debug = Harness::load(fixture("load-time-debug.lua"));
    assert_eq!(debug.host.state(), ScriptHostState::LoadFailed);
    assert!(
        debug
            .host
            .last_error()
            .contains("Error initializing Lua script"),
        "{}",
        debug.host.last_error()
    );

    let twice = Harness::load(fixture("duplicate-macro.lua"));
    assert_eq!(twice.host.state(), ScriptHostState::LoadFailed);
    assert!(
        twice
            .host
            .last_error()
            .contains("Macro named 'Twice' is already defined in the script 'duplicate-macro.lua'"),
        "{}",
        twice.host.last_error()
    );

    let missing = Harness::load(fixture("no-such-script.lua"));
    assert_eq!(missing.host.state(), ScriptHostState::LoadFailed);
}

// parity: LuaHelper.StagedSubtitlesFollowTheLegacyObject
#[test]
fn staged_subtitles_follow_the_legacy_object() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("subs-api.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot("Edit", &snapshot, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let result = h.host.last_result().expect("result");
    assert_eq!(result.dialogues.len(), 4);
    assert_eq!(result.dialogues[0].id, 0);
    assert_eq!(result.dialogues[1].id, l1.0);
    assert_eq!(result.selected, Some(vec![4]));
    assert_eq!(result.active, Some(4));
    apply_macro_result(&mut session, &snapshot, &result, "Edit", "").expect("apply");
    assert_eq!(
        dialogue_texts(&session),
        vec!["negative", "one!", "three", "appended"]
    );
    assert_eq!(session.selection().active, Some(line_id(&session, 0)));
}

// parity: LuaHelper.BorderStylesRoundTripAsIntegers
#[test]
fn border_styles_round_trip_as_integers() {
    let ass = "\
[Script Info]
ScriptType: v4.00+

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Outline,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: Box,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,3,2,2,2,10,10,10,1
Style: Lines,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,4,2,2,2,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:02.00,Outline,,0,0,0,,one
";
    let mut session = open_session(ass);
    let h = Harness::load(fixture("border-style.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot("Rewrite styles", &snapshot, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    apply_macro_result(
        &mut session,
        &snapshot,
        &h.host.last_result().unwrap(),
        "Rewrite styles",
        "",
    )
    .expect("apply");
    let styles: Vec<_> = session
        .document()
        .parts()
        .sections
        .iter()
        .filter(|s| s.kind == SectionKind::Styles)
        .flat_map(|s| s.records.iter())
        .filter_map(|r| match r {
            Record::Style(st) => Some(st),
            _ => None,
        })
        .collect();
    assert_eq!(styles.len(), 3);
    assert_eq!(styles[0].fields[15].as_slice(), b"1");
    assert_eq!(styles[1].fields[15].as_slice(), b"3");
    assert_eq!(styles[2].fields[15].as_slice(), b"4");
}

// parity: LuaHelper.GeneratedLineMarksAndTheReportRoundTrip
#[test]
fn generated_line_marks_and_the_report_round_trip() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    let h = Harness::load(fixture("hikari-api.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot("Mark", &snapshot, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let result = h.host.last_result().expect("result");
    assert_eq!(result.dialogues.len(), 5);
    assert_eq!(result.dialogues[0].generated_from, 0);
    assert_eq!(result.dialogues[3].generated_from, l1.0);
    assert_eq!(result.dialogues[4].generated_from, l1.0);
    assert_eq!(result.report, "marked");
    apply_macro_result(&mut session, &snapshot, &result, "Mark", "").expect("apply");
    {
        let lines: Vec<_> = session.document().lines().collect();
        assert_eq!(lines.len(), 5);
        assert_eq!(lines[3].generated_from, lines[0].id);
        assert_eq!(lines[4].generated_from, lines[0].id);
        assert_eq!(lines[0].generated_from, LineId(0));
    }

    let snapshot2 = snapshot_for_macro(&mut session).expect("snapshot2");
    assert!(h.run_snapshot("Sources", &snapshot2, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.host.last_result().unwrap().report, "8=5,9=5");

    assert!(session.undo());
    for l in session.document().lines() {
        assert_eq!(l.generated_from, LineId(0));
    }
}

// parity: LuaHelper.ValidationDecidesWhetherTheMacroRuns
#[test]
fn validation_decides_whether_the_macro_runs() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    let l2 = line_id(&session, 1);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("validation.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.host.info().macros[0].has_validate);

    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("One line", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs().first().map(String::as_str),
        Some("validated 6 1 4")
    );
    let res = h.host.last_result().unwrap();
    assert!(res.valid);
    assert_eq!(res.dialogues[0].text, "ran:one");

    session.set_selection(select_lines(l1, &[l1, l2]));
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("One line", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::NotValid));
    assert!(h.message().is_empty());
    let res = h.host.last_result().unwrap();
    assert!(!res.valid);
    assert!(res.dialogues.is_empty());

    assert!(h.run_snapshot("Never", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::NotValid));
    assert!(h.host.last_result().unwrap().dialogues.is_empty());

    assert!(h.run_snapshot("Broken", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::NotValid));
    assert!(
        h.message()
            .starts_with("Runtime error in Lua macro validation function:\n"),
        "{}",
        h.message()
    );
    assert!(h.message().contains("validation broke"), "{}", h.message());

    assert!(h.run_snapshot("Unvalidated", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok));

    assert!(h.run_snapshot("Never", &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok));
    assert_eq!(
        h.host.last_result().unwrap().dialogues[0].text,
        "should not run"
    );
}

// parity: LuaHelper.ValidationEditsReachTheMacroAsOneStep
#[test]
fn validation_edits_reach_the_macro_as_one_step() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("validation.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert_eq!(snap.selected, vec![4]);
    assert!(h.run_snapshot("Edits while validating", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let steps = session.history_size();
    apply_macro_result(
        &mut session,
        &snap,
        &h.host.last_result().unwrap(),
        "Edits while validating",
        "",
    )
    .expect("apply");
    assert_eq!(session.history_size(), steps + 1);
    assert_eq!(dialogue_texts(&session)[0], "one|5|5|Validated");
    assert_eq!(
        session.document().script_info(b"Validated"),
        Some(b"yes".as_slice())
    );
    assert!(session.undo());
    assert_eq!(dialogue_texts(&session)[0], "one");
    assert_eq!(session.document().script_info(b"Validated"), None);
}

// parity: LuaHelper.ValidationEditsAreDroppedWhenItAnswersFalse
#[test]
fn validation_edits_are_dropped_when_it_answers_false() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("validation.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    let steps = session.history_size();
    let dirty = session.is_dirty();
    let before = dialogue_texts(&session);
    for name in ["Edits then false", "Edits then error"] {
        let snap = snapshot_for_macro(&mut session).unwrap();
        assert!(h.run_snapshot(name, &snap, true));
        assert_eq!(h.outcome(), Some(RunOutcome::NotValid), "{name}");
        let res = h.host.last_result().unwrap();
        assert!(!res.valid);
        assert!(res.info.is_empty());
        assert!(res.styles.is_empty());
        assert!(res.dialogues.is_empty());
        let err = apply_macro_result(&mut session, &snap, &res, name, "").unwrap_err();
        assert_eq!(err.refusal, Some(CommandRefusal::Invalid));
        assert_eq!(dialogue_texts(&session), before);
        assert_eq!(session.document().script_info(b"Validated"), None);
        assert_eq!(session.history_size(), steps);
        assert_eq!(session.is_dirty(), dirty);
    }
}

// parity: LuaHelper.ValidateCallsOnlyTheValidationFunction
#[test]
fn validate_calls_only_the_validation_function() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    let l2 = line_id(&session, 1);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("validation.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.validate_snapshot("One line", &snap));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs().first().map(String::as_str),
        Some("validated 6 1 4")
    );
    let res = h.host.last_result().unwrap();
    assert!(res.valid);
    assert!(res.dialogues.is_empty());
    assert!(res.info.is_empty());

    assert!(h.validate_snapshot("Edits while validating", &snap));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok));
    assert!(h.host.last_result().unwrap().info.is_empty());

    session.set_selection(select_lines(l1, &[l1, l2]));
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.validate_snapshot("One line", &snap));
    assert_eq!(h.outcome(), Some(RunOutcome::NotValid));
    assert!(h.message().is_empty());

    assert!(h.validate_snapshot("Broken", &snap));
    assert_eq!(h.outcome(), Some(RunOutcome::NotValid));
    assert!(
        h.message()
            .starts_with("Runtime error in Lua macro validation function:\n"),
        "{}",
        h.message()
    );

    assert!(h.validate_snapshot("Unvalidated", &snap));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok));
    assert!(h.host.last_result().unwrap().dialogues.is_empty());
    assert_eq!(h.host.state(), ScriptHostState::Ready);
}

// parity: LuaHelper.LoadListsTheFilesTheTopLevelLoaded
#[test]
fn load_lists_the_files_the_top_level_loaded() {
    let h = Harness::load(fixture("dependencies/main.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let dir = std::path::PathBuf::from(fixture("dependencies"));
    let canonical = |name: &str| {
        std::fs::canonicalize(dir.join(name))
            .unwrap()
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(
        h.host.info().loaded_files,
        vec![
            canonical("dep.lua"),
            canonical("nested.lua"),
            canonical("included.lua"),
        ]
    );
    assert!(h.run_to_end("Main"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.host.info().loaded_files.len(), 3);
}

// parity: LuaHelper.StagedSubtitlesRaiseTheLegacyErrors
#[test]
fn staged_subtitles_raise_the_legacy_errors() {
    let mut session = macro_session();
    let h = Harness::load(fixture("subs-api.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    let mut snap = snapshot_for_macro(&mut session).unwrap();
    let fail = |name: &str, s: &MacroSnapshot| -> String {
        assert!(h.run_snapshot(name, s, false), "{name}");
        assert_eq!(h.outcome(), Some(RunOutcome::Failed), "{name}");
        assert!(h.host.last_result().is_none(), "{name}");
        h.message()
    };
    assert!(fail("Out of range", &snap).contains("Line index is out of range"));
    assert!(
        fail("Wrong class", &snap)
            .contains("Cannot add a line of class dialogs to a field of class info")
    );
    assert!(
        fail("Bad field", &snap)
            .contains("Invalid number 'layer' field in 'dialogue' class subtitle line")
    );
    snap.can_modify = false;
    assert!(fail("Write", &snap).contains("You cannot modify read-only subtitles"));
}

// parity: LuaHelper.MediaServicesAnswerInTheLegacyShapes
#[test]
fn media_services_answer_in_the_legacy_shapes() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_to_end("Media"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "25,980",
            "640,360,2,true",
            "3,24",
            "1000,2000",
            "12,v.mkv,a.wav,k.txt,t.txt,1.5,,",
            "ep1.ass,/home/u/x",
            "2,1,48,&H102030&,nil",
        ]
    );
    let s = services.state.lock().unwrap();
    let first_run = s.requests[0].run;
    assert_ne!(first_run, 0);
    for r in &s.requests {
        assert_eq!(r.script, fixture("services.lua"));
        assert_eq!(r.run, first_run);
    }
    assert_eq!(s.requests.last().unwrap().service, HostService::FramePixel);
    assert_eq!(s.requests.last().unwrap().integers, vec![3, 1, 1, 0]);
    assert_eq!(s.count(HostService::FrameSize), 1);
    assert_eq!(s.count(HostService::Frame), 0);
}

// parity: LuaHelper.FrameTimesCrossOnceARunAndAnswerFromTheSameTable
#[test]
fn frame_times_cross_once_a_run_and_answer_from_the_same_table() {
    let services = FakeServices::new();
    services.state.lock().unwrap().frame_starts =
        vec![0, 33, 67, 100, 142, 183, 225, 300, 301, 400];
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert!(h.run_to_end("Frame times"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());

    let times = services.state.lock().unwrap().frame_times();
    let mut expected = Vec::new();
    let mut ms = -100;
    while ms <= 700 {
        expected.push(times.frame_from_ms(ms).to_string());
        ms += 7;
    }
    for frame in -3..=20 {
        expected.push(times.ms_from_frame(frame).to_string());
    }
    assert_eq!(h.logs(), vec![expected.join(",")]);
    {
        let s = services.state.lock().unwrap();
        assert_eq!(s.count(HostService::FrameTimes), 1);
        assert_eq!(
            s.count(HostService::FrameFromMs) + s.count(HostService::MsFromFrame),
            0
        );
    }

    assert!(h.run_to_end("Frame times"));
    assert_eq!(
        services
            .state
            .lock()
            .unwrap()
            .count(HostService::FrameTimes),
        2
    );

    services.state.lock().unwrap().available = false;
    assert!(h.run_to_end("Frame times"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs()[0].matches("nil").count(), expected.len());
    assert_eq!(
        services
            .state
            .lock()
            .unwrap()
            .count(HostService::FrameTimes),
        3
    );
}

// parity: LuaHelper.PixelReadsCrossOneAtATimeUntilTheFrameIsCopied
#[test]
fn pixel_reads_cross_one_at_a_time_until_the_frame_is_copied() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert!(h.run_to_end("Pixel loop"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["100,48,32,16,&H102030&,userdata,8"]);
    let s = services.state.lock().unwrap();
    assert_eq!(s.count(HostService::FrameSize), 1);
    assert_eq!(s.count(HostService::FramePixel), 64);
    assert_eq!(s.count(HostService::Frame), 1);
}

// parity: LuaHelper.VersionAndFrameDataMatchTheFork
#[test]
fn version_and_frame_data_match_the_fork() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert!(h.run_to_end("Fork API"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "3.5.1,3,5,1,9914",
            "48,32,16",
            "userdata,8,false,16,32,48,64",
        ]
    );
}

// parity: LuaHelper.ScriptResolutionAsksTheHostWhileItIsMissing
#[test]
fn script_resolution_asks_the_host_while_it_is_missing() {
    let with_info = |extra: &str| {
        let mut text = MACRO_SCRIPT.to_owned();
        let pos = text.find("ScriptType").unwrap();
        text.insert_str(pos, extra);
        open_session(&text)
    };
    let asked = |services: &FakeServices| -> Vec<Vec<i64>> {
        services
            .state
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|r| r.service == HostService::ScriptResolution)
            .map(|r| r.integers.clone())
            .collect()
    };
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("script-resolution.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let mut session = macro_session();
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Read resolution", &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs()[0],
        "1920 x 1080, 1920 x 1080, PlayResX=1920;PlayResY=1080"
    );
    assert_eq!(asked(&services), vec![vec![0, 0]]);
    let mut expected_info = snap.info.clone();
    expected_info.push(MacroInfoLine {
        key: "PlayResX".to_owned(),
        value: "1920".to_owned(),
    });
    expected_info.push(MacroInfoLine {
        key: "PlayResY".to_owned(),
        value: "1080".to_owned(),
    });
    assert_eq!(h.host.last_result().unwrap().info, expected_info);

    services.state.lock().unwrap().requests.clear();
    let mut half = with_info("PlayResY: 480\n");
    let snap_half = snapshot_for_macro(&mut half).unwrap();
    assert!(h.run_snapshot("Read resolution", &snap_half, false));
    assert_eq!(
        h.logs()[0],
        "1920 x 1080, 1920 x 1080, PlayResY=1080;PlayResX=1920"
    );
    assert_eq!(asked(&services), vec![vec![0, 480]]);

    services.state.lock().unwrap().requests.clear();
    assert!(h.run_snapshot("Karaskel head", &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs()[0], "1920 x 1080");
    assert_eq!(asked(&services).len(), 1);

    services.state.lock().unwrap().requests.clear();
    let mut set = with_info("PlayResX: 640\nPlayResY: 360\n");
    let snap_set = snapshot_for_macro(&mut set).unwrap();
    assert!(h.run_snapshot("Read resolution", &snap_set, false));
    assert_eq!(
        h.logs()[0],
        "640 x 360, 640 x 360, PlayResX=640;PlayResY=360"
    );
    assert!(asked(&services).is_empty());

    services.state.lock().unwrap().requests.clear();
    services.state.lock().unwrap().resolution.clear();
    assert!(h.run_snapshot("Read resolution", &snap_half, false));
    assert_eq!(
        h.logs()[0],
        "640 x 480, 640 x 480, PlayResY=480;PlayResX=640"
    );
    assert_eq!(asked(&services).len(), 1);
    let mut players = snap_half.info.clone();
    players.push(MacroInfoLine {
        key: "PlayResX".to_owned(),
        value: "640".to_owned(),
    });
    assert_eq!(h.host.last_result().unwrap().info, players);

    assert!(h.run_snapshot("Read resolution", &snap, false));
    assert_eq!(
        h.logs()[0],
        "384 x 288, 384 x 288, PlayResX=384;PlayResY=288"
    );

    let bare = Harness::load(fixture("script-resolution.lua"));
    assert!(bare.run_snapshot("Read resolution", &snap, false));
    assert_eq!(
        bare.logs()[0],
        "384 x 288, 384 x 288, PlayResX=384;PlayResY=288"
    );
}

// parity: LuaHelper.UnavailableServicesReturnNil
#[test]
fn unavailable_services_return_nil() {
    let services = FakeServices::new();
    services.state.lock().unwrap().available = false;
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert!(h.run_to_end("Unavailable"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["nil,nil,nil,nil,nil,nil,nil,nil,nil"]);

    let bare = Harness::load(fixture("services.lua"));
    assert!(bare.run_to_end("Unavailable"));
    assert_eq!(bare.logs(), vec!["nil,nil,nil,nil,nil,nil,nil,nil,nil"]);
}

// parity: LuaHelper.GettextAsksTheHostWithTheLegacyArguments
#[test]
fn gettext_asks_the_host_with_the_legacy_arguments() {
    let entries = Arc::new(Mutex::new(BTreeMap::from([(
        "Search bar".to_owned(),
        "Pasek szukania".to_owned(),
    )])));
    let requests: Arc<Mutex<Vec<HostServiceRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let entries_cb = Arc::clone(&entries);
    let requests_cb = Arc::clone(&requests);
    let handler: hikari_automation::ServiceHandler = Arc::new(move |r, reply| {
        if r.service != HostService::Gettext {
            reply(HostServiceReply::unavailable());
            return;
        }
        requests_cb.lock().unwrap().push(r.clone());
        let source = &r.strings[0];
        let map = entries_cb.lock().unwrap();
        let translated = if let Some(v) = map.get(source) {
            v.clone()
        } else if source.starts_with('\u{FFFD}') {
            String::new()
        } else {
            source.clone()
        };
        let mut out = HostServiceReply::ok();
        out.strings = vec![translated];
        reply(out);
    });

    let h = Harness::load_with(
        fixture("gettext.lua"),
        Some(handler),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert_eq!(h.host.info().name, "Pasek szukania");
    {
        let reqs = requests.lock().unwrap();
        assert!(!reqs.is_empty());
        assert_eq!(reqs[0].run, 0);
        assert_eq!(reqs[0].strings, vec!["Search bar"]);
    }
    assert!(h.run_to_end("Pasek szukania"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let logs = h.logs();
    assert_eq!(logs.len(), 7, "{logs:?}");
    assert_eq!(
        logs[0],
        "Pasek szukania|Pasek szukania|no such key|%d element|12|"
    );
    assert_eq!(logs[1], "3 element");
    assert_eq!(logs[2], "1|string");
    assert!(logs[3].starts_with("false|"), "{}", logs[3]);
    assert!(
        logs[3].contains("string expected, got no value"),
        "{}",
        logs[3]
    );
    assert!(
        logs[4].contains("string expected, got table"),
        "{}",
        logs[4]
    );
    assert_eq!(logs[5], "6|Search");
    assert_eq!(logs[6], "0");
    {
        let reqs = requests.lock().unwrap();
        let nul = reqs
            .iter()
            .find(|r| r.strings[0].contains('\0'))
            .expect("nul request");
        assert_eq!(nul.strings[0], "Search\0bar");
    }

    entries
        .lock()
        .unwrap()
        .insert("Search bar".to_owned(), "Barre de recherche".to_owned());
    assert!(h.run_to_end("Pasek szukania"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs()[0],
        "Pasek szukania|Barre de recherche|no such key|%d element|12|"
    );
    assert_eq!(h.host.info().name, "Pasek szukania");
}

// parity: LuaHelper.GettextWithoutAnAnswerIsTheSource
#[test]
fn gettext_without_an_answer_is_the_source() {
    let h = Harness::load(fixture("gettext.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert_eq!(h.host.info().name, "Search bar");
    assert!(h.run_to_end("Search bar"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let logs = h.logs();
    assert_eq!(logs[0], "Search bar|Search bar|no such key|%d element|12|");
    assert_eq!(logs[6], "4");
}

// parity: LuaHelper.TextExtentsFollowTheLegacyChecks
#[test]
fn text_extents_follow_the_legacy_checks() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    let mut session = macro_session();
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Text", &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "10.5,20,4,1",
            "0,0,0,0",
            "0",
            "First argument of text_extents must be a table",
            "Second argument of text_extents must be a string but is of type table",
        ]
    );
    let s = services.state.lock().unwrap();
    assert_eq!(s.requests.len(), 1);
    assert_eq!(s.requests[0].strings, vec!["Hello"]);
    assert_eq!(s.requests[0].style[0], "Default");
    assert_eq!(s.requests[0].style[2], "20");
}

// parity: LuaHelper.TextIsMeasuredOnceARunAndBatchesTogether
#[test]
fn text_is_measured_once_a_run_and_batches_together() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    let mut session = macro_session();
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Measure many", &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "10.5,10.5,10.5",
            "24,10.5,11.5,20,0,12.5,10.5",
            "0",
            "First argument of text_extents must be a table",
            "Second argument of text_extents must be a string but is of type nil",
        ]
    );
    {
        let s = services.state.lock().unwrap();
        assert_eq!(s.requests.len(), 3);
        assert_eq!(s.requests[0].service, HostService::TextExtents);
        assert_eq!(s.requests[1].service, HostService::TextExtents);
        assert_eq!(s.requests[1].strings, vec!["World"]);
        assert_eq!(s.requests[2].service, HostService::TextExtentsMany);
        assert_eq!(s.requests[2].strings, vec!["a", "b", "c"]);
    }

    assert!(h.run_snapshot("Measure many", &snap, false));
    assert_eq!(services.state.lock().unwrap().requests.len(), 6);
}

// parity: LuaHelper.ClipboardRoundTripsThroughTheFfiTable
#[test]
fn clipboard_round_trips_through_the_ffi_table() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert!(h.run_to_end("Clipboard"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["true", "copied"]);
    assert_eq!(services.state.lock().unwrap().clipboard, "copied");
}

// parity: LuaHelper.FilePickersKeepTheLegacyArguments
#[test]
fn file_pickers_keep_the_legacy_arguments() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert!(h.run_to_end("Pickers"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec!["2,/d/a.txt,/d/b.txt", "/d/a.txt", "/d/out.txt"]
    );
    let s = services.state.lock().unwrap();
    assert_eq!(s.requests.len(), 3);
    assert_eq!(
        s.requests[0].strings,
        vec!["Open", "/d", "f.txt", "Text|*.txt"]
    );
    assert_eq!(s.requests[0].integers, vec![1, 0]);
    assert_eq!(s.requests[1].integers, vec![0, 0]);
    assert_eq!(s.requests[2].integers, vec![0]);
}

// parity: LuaHelper.EditorServicesUseOneBasedPositions
#[test]
fn editor_services_use_one_based_positions() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert!(h.run_to_end("Gui"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["8", "4,8", "true", "0"]);
    let s = services.state.lock().unwrap();
    let writes: Vec<_> = s
        .requests
        .iter()
        .filter(|r| {
            matches!(
                r.service,
                HostService::SetEditorCursor | HostService::SetEditorSelection
            )
        })
        .map(|r| (r.service, r.integers.clone()))
        .collect();
    assert_eq!(writes.len(), 2);
    assert_eq!(writes[0].1, vec![4]);
    assert_eq!(writes[1].1, vec![1, 3]);
    assert_eq!(s.requests.last().unwrap().strings, vec!["busy"]);
}

// parity: LuaHelper.KaraokeAndPeaksExistFromTheFirstRun
#[test]
fn karaoke_and_peaks_exist_from_the_first_run() {
    let h = Harness::load(fixture("karaoke.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_to_end("Presence"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["nil,nil,function,function"]);
}

// parity: LuaHelper.ParseKaraokeDataFollowsTheLegacyParser
#[test]
fn parse_karaoke_data_follows_the_legacy_parser() {
    let h = Harness::load(fixture("karaoke.lua"));
    assert!(h.run_to_end("Karaoke"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "0:0,0,0,,| 1:100,0,100,k,a|a 2:200,100,300,k,b|b 3:300,300,600,kf,c|c",
            "0:0,0,0,,| 1:100,0,100,k,{\\b1}ab{\\i1}c|abc 2:50,100,150,k,d|d",
            "0:0,0,0,,| 1:2500,0,2500,k,Hello {\\b1}world|Hello world",
            "0:0,0,0,,| 1:50,0,50,k,x|x",
            "true,dialogue,a",
            "You try to parse karaoke from non dialogue line",
            "You try to parse karaoke from non dialogue line",
            "Cannot convert non table value",
        ]
    );
}

// parity: LuaHelper.AnUntaggedLinesSyllableRunsFromZeroToTheDuration
#[test]
fn an_untagged_lines_syllable_runs_from_zero_to_the_duration() {
    let h = Harness::load(fixture("karaoke.lua"));
    assert!(h.run_to_end("Untagged"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["0,2500,2500"]);
}

// parity: LuaHelper.TheAudioBoxKaraokeTextParses
#[test]
fn the_audio_box_karaoke_text_parses() {
    let h = Harness::load(fixture("karaoke.lua"));
    assert!(h.run_to_end("Karaoke text"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "0:0,0,0,,| 1:200,0,200,kf,ka|ka 2:300,200,500,ko,ra|ra 3:500,500,1000,K,o|o 4:400,1000,1400,k,ke|ke",
            "0:0,0,0,,| 1:200,0,200,k,{\\fs20}ka|ka 2:300,200,500,k,{\\fs30}ra|ra 3:100,500,600,k,{\\i1}o|o 4:400,600,1000,k,ke{\\i0}|ke",
            "0:0,0,0,,| 1:330,0,330,k,ka\\N|ka\\N 2:330,330,660,k,ra\\h|ra\\h 3:340,660,1000,k,oke|oke",
        ]
    );
}

// parity: LuaHelper.GetFrequencyPeaksKeepsTheLegacyChecks
#[test]
fn get_frequency_peaks_keeps_the_legacy_checks() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("karaoke.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert!(h.run_to_end("Peaks"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs(),
        vec![
            "n=2,t=10;20,i=5;6",
            "n=1,t=10;20,i=",
            "n=2,t=10;20,i=5;6",
            "n=2,t=10;20,i=5;6",
            "n=1,t=,i=",
            "get_frequency_peaks start or end time less than zero",
            "Non number argument of function get_frequency_peaks",
            "Non number argument of function get_frequency_peaks",
        ]
    );
    let asked: Vec<_> = services
        .state
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter(|r| r.service == HostService::FrequencyPeaks)
        .map(|r| r.integers.clone())
        .collect();
    assert_eq!(
        asked,
        vec![
            vec![0, 1000, 0, 100, 0],
            vec![0, 1000, 0, 100, 1000],
            vec![0, 1000, 0, 100, 0],
            vec![1, 2000, 3, 4, 0],
            vec![500, 500, 0, 0, 0],
            vec![-1, 10, 0, 0, 0],
        ]
    );

    services.state.lock().unwrap().peaks_status = 1;
    assert!(h.run_to_end("Peaks"));
    assert_eq!(h.logs()[0], "get_frequency_peaks cannot get audio provider");
    assert_eq!(h.logs()[5], "get_frequency_peaks cannot get audio provider");

    services.state.lock().unwrap().audio = false;
    assert!(h.run_to_end("Peaks"));
    assert_eq!(
        h.logs()[0],
        "get_frequency_peaks needs loaded audio by FFMS2"
    );
    assert_eq!(
        h.logs()[5],
        "get_frequency_peaks needs loaded audio by FFMS2"
    );
    assert_eq!(
        h.logs()[6],
        "Non number argument of function get_frequency_peaks"
    );
}

// parity: LuaHelper.ServicesAnswerWhileTheTopLevelLoads
#[test]
fn services_answer_while_the_top_level_loads() {
    let services = FakeServices::new();
    let h = Harness::load_with(
        fixture("services-load.lua"),
        Some(services.handler()),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert_eq!(h.host.info().name, "/home/u/name");
    let s = services.state.lock().unwrap();
    assert_eq!(s.requests.len(), 1);
    assert_eq!(s.requests[0].run, 0);
}

// parity: LuaHelper.TheGuiKeepsRunningWhileAScriptAwaitsAService
#[test]
fn the_gui_keeps_running_while_a_script_awaits_a_service() {
    let pending: Arc<Mutex<Option<ServiceReply>>> = Arc::new(Mutex::new(None));
    let pending_cb = Arc::clone(&pending);
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(Arc::new(move |_, reply| {
            *pending_cb.lock().unwrap() = Some(reply);
        })),
        include_dir(),
        String::new(),
    );
    h.reset_record();
    assert!(
        h.host
            .run(h.macro_idx("Wait"), &MacroSnapshot::default(), false)
    );
    assert!(wait_until(Duration::from_secs(5), || {
        pending.lock().unwrap().is_some()
    }));
    let mut ticks = 0;
    for _ in 0..12 {
        std::thread::sleep(Duration::from_millis(10));
        ticks += 1;
    }
    assert!(ticks >= 10);
    assert_eq!(h.host.pending_services(), 1);
    let reply_fn = pending.lock().unwrap().take().unwrap();
    let mut out = HostServiceReply::ok();
    out.integers = vec![42];
    reply_fn(out);
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Ok));
    assert_eq!(h.logs(), vec!["42"]);
}

// parity: LuaHelper.CancelWhileAServiceWaitsWithdrawsItAndDropsTheLateAnswer
#[test]
fn cancel_while_a_service_waits_withdraws_it_and_drops_the_late_answer() {
    let pending: Arc<Mutex<Option<ServiceReply>>> = Arc::new(Mutex::new(None));
    let pending_cb = Arc::clone(&pending);
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(Arc::new(move |_, reply| {
            *pending_cb.lock().unwrap() = Some(reply);
        })),
        include_dir(),
        String::new(),
    );
    h.reset_record();
    assert!(
        h.host
            .run(h.macro_idx("Wait"), &MacroSnapshot::default(), false)
    );
    assert!(wait_until(Duration::from_secs(5), || {
        pending.lock().unwrap().is_some()
    }));
    h.host.cancel();
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled));
    assert_eq!(h.rec.lock().unwrap().services_withdrawn, 1);
    assert_eq!(h.host.pending_services(), 0);
    let reply_fn = pending.lock().unwrap().take().unwrap();
    reply_fn(HostServiceReply::ok());
    assert_eq!(h.host.state(), ScriptHostState::Ready);

    let services = FakeServices::new();
    h.host.set_service_handler(Some(services.handler()));
    assert!(h.run_to_end("Wait"));
    assert_eq!(h.logs(), vec!["0"]);
}

// parity: LuaHelper.HelperLossWhileAServiceWaitsEndsTheRunAndDropsTheAnswer
#[test]
fn helper_loss_while_a_service_waits_ends_the_run_and_drops_the_answer() {
    let pending: Arc<Mutex<Option<ServiceReply>>> = Arc::new(Mutex::new(None));
    let pending_cb = Arc::clone(&pending);
    let h = Harness::load_with(
        fixture("services.lua"),
        Some(Arc::new(move |_, reply| {
            *pending_cb.lock().unwrap() = Some(reply);
        })),
        include_dir(),
        String::new(),
    );
    h.reset_record();
    assert!(
        h.host
            .run(h.macro_idx("Wait"), &MacroSnapshot::default(), false)
    );
    assert!(wait_until(Duration::from_secs(5), || {
        pending.lock().unwrap().is_some()
    }));
    let pid = h.host.process_id();
    assert!(pid > 0);
    kill_pid(pid);
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::HelperLost));
    assert_eq!(h.rec.lock().unwrap().services_withdrawn, 1);
    let reply_fn = pending.lock().unwrap().take().unwrap();
    reply_fn(HostServiceReply::ok());
    assert_eq!(h.host.state(), ScriptHostState::Unavailable);
}
