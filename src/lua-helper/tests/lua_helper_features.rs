mod common;

use common::{
    Harness, MACRO_SCRIPT, TempDir, autoload_dir, dialogue_texts, fixture, include_dir, line_id,
    macro_session, open_session, select_lines,
};
use hikari_ass::load_ass;
use hikari_automation::{
    DialogReply, LuaScriptHost, RunOutcome, ScriptHostState, apply_macro_result, macro_snapshot_of,
    snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_helper_framing::MAX_PAYLOAD;
use hikari_helper_messages::Reader;
use hikari_lua_protocol::{
    DialogRequest, HostService, HostServiceReply, MacroCheck, MacroCheckVerdict, ScriptFilter,
    decode_snapshot, encode_snapshot, initial_dialog_result,
};
use hikari_subtitle::{Document, LineVisibility};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn big_document(lines: usize, text_size: usize) -> SubtitleDocument {
    let mut text = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    let body = "x".repeat(text_size);
    for i in 0..lines {
        text.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{i}{body}\n"
        ));
    }
    Document::new(load_ass(text.as_bytes()).document)
}

fn cache_entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn find_last_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).rposition(|w| w == needle)
}

fn find_first_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn check_of<'a>(
    host: &LuaScriptHost,
    checks: &'a [MacroCheck],
    name: &str,
) -> Option<&'a MacroCheck> {
    let info = host.info();
    checks
        .iter()
        .find(|c| info.macros[c.index as usize].name == name)
}

// parity: LuaHelper.MoonScriptMacrosLoadAndMapErrorLines
#[test]
fn moon_script_macros_load_and_map_error_lines() {
    let h = Harness::load(fixture("moon-macro.moon"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert_eq!(h.host.info().name, "Moon");
    assert!(h.run_to_end("Moon"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["moon ran 2,4,6"]);

    assert!(h.run_to_end("Moon error"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(h.message().contains("moon failure"), "{}", h.message());
    let want = format!("File \"{}\", line 7", fixture("moon-macro.moon"));
    assert!(h.message().contains(&want), "{}", h.message());
}

// parity: LuaHelper.MoonScriptLoadsFromTheCompileCacheAndKeepsItsErrorLines
#[test]
fn moon_script_loads_from_the_compile_cache_and_keeps_its_error_lines() {
    let cache = TempDir::new("moon-cache");
    let cache_str = cache.path().to_string_lossy().into_owned();
    {
        let h = Harness::load_with(
            fixture("moon-macro.moon"),
            None,
            include_dir(),
            cache_str.clone(),
        );
        assert_eq!(
            h.host.state(),
            ScriptHostState::Ready,
            "{}",
            h.host.last_error()
        );
    }
    let entries = cache_entries(cache.path());
    assert_eq!(entries.len(), 1, "{entries:?}");
    let entry_path = cache.join(&entries[0]);
    let mut bytes = std::fs::read(&entry_path).unwrap();
    let needle = b"moon ran ";
    let first = find_first_subslice(&bytes, needle).expect("first");
    let last = find_last_subslice(&bytes, needle).expect("last");
    assert!(last > first, "expected source then compiled Lua");
    bytes[last..last + needle.len()].copy_from_slice(b"from hit ");
    std::fs::write(&entry_path, &bytes).unwrap();

    let h = Harness::load_with(fixture("moon-macro.moon"), None, include_dir(), cache_str);
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_to_end("Moon"));
    assert_eq!(h.logs(), vec!["from hit 2,4,6"]);
    assert!(h.run_to_end("Moon error"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    let want = format!("File \"{}\", line 7", fixture("moon-macro.moon"));
    assert!(h.message().contains(&want), "{}", h.message());
}

// parity: LuaHelper.AChangedSourceOrCompilerMissesTheCompileCache
#[test]
fn a_changed_source_or_compiler_misses_the_compile_cache() {
    let cache = TempDir::new("moon-miss-cache");
    let work = TempDir::new("moon-miss-work");
    let compiler = TempDir::new("moon-miss-compiler");
    let cache_str = cache.path().to_string_lossy().into_owned();
    let script = work.join("moon-macro.moon");
    let source = std::fs::read(fixture("moon-macro.moon")).unwrap();
    std::fs::write(&script, &source).unwrap();

    let ran_after_tampering = |include: &str| -> Vec<String> {
        for name in cache_entries(cache.path()) {
            let p = cache.join(&name);
            let mut bytes = std::fs::read(&p).unwrap();
            let needle = b"moon ran ";
            if let (Some(first), Some(last)) = (
                find_first_subslice(&bytes, needle),
                find_last_subslice(&bytes, needle),
            ) && last > first
            {
                bytes[last..last + needle.len()].copy_from_slice(b"from hit ");
                std::fs::write(&p, &bytes).unwrap();
            }
        }
        let h = Harness::load_with(
            script.to_string_lossy().into_owned(),
            None,
            include.to_owned(),
            cache_str.clone(),
        );
        assert_eq!(
            h.host.state(),
            ScriptHostState::Ready,
            "{}",
            h.host.last_error()
        );
        assert!(h.run_to_end("Moon"));
        h.logs()
    };

    let include = include_dir();
    assert_eq!(ran_after_tampering(&include), vec!["moon ran 2,4,6"]);
    assert_eq!(ran_after_tampering(&include), vec!["from hit 2,4,6"]);

    let mut changed = source.clone();
    changed.extend_from_slice(b"\n-- changed\n");
    std::fs::write(&script, &changed).unwrap();
    assert_eq!(ran_after_tampering(&include), vec!["moon ran 2,4,6"]);
    assert_eq!(cache_entries(cache.path()).len(), 1);

    let mut comp_bytes = std::fs::read(format!("{include}/moonscript.lua")).unwrap();
    comp_bytes.extend_from_slice(b"\n-- another compiler\n");
    std::fs::write(compiler.join("moonscript.lua"), &comp_bytes).unwrap();
    assert_eq!(
        ran_after_tampering(&compiler.path().to_string_lossy()),
        vec!["moon ran 2,4,6"]
    );
    assert_eq!(cache_entries(cache.path()).len(), 2);
}

// parity: LuaHelper.LuaJitBuildMatchesTheLegacyPlatform
#[test]
fn lua_jit_build_matches_the_legacy_platform() {
    let h = Harness::load(fixture("luajit-build.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_to_end("Show"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["function,true,true,false,true"]);
}

// parity: LuaHelper.SharedIncludesAreSearchedInOrder
#[test]
fn shared_includes_are_searched_in_order() {
    let user = TempDir::new("inc-user");
    let scripts = TempDir::new("inc-scripts");
    let upper = user.join("automation/Include");
    let lower = user.join("automation/include");
    std::fs::create_dir_all(&upper).unwrap();
    std::fs::create_dir_all(&lower).unwrap();
    std::fs::write(upper.join("json.lua"), "return { who = 'user' }\n").unwrap();
    std::fs::write(
        lower.join("depctrl_module.lua"),
        "return { who = 'depctrl' }\n",
    )
    .unwrap();
    std::fs::write(
        upper.join("user-include.lua"),
        "INCLUDED = 'user include'\n",
    )
    .unwrap();
    let script = scripts.join("includes.lua");
    std::fs::write(
        &script,
        "include('user-include.lua')\n\
         script_name = require('json').who .. ',' .. require('depctrl_module').who\n\
         script_description = INCLUDED .. ',' .. type(require('moonscript'))\n",
    )
    .unwrap();
    let shared = format!(
        "{}\n{}\n{}",
        upper.to_string_lossy(),
        lower.to_string_lossy(),
        include_dir()
    );
    let h = Harness::load_with(
        script.to_string_lossy().into_owned(),
        None,
        shared,
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert_eq!(h.host.info().name, "user,depctrl");
    assert_eq!(h.host.info().description, "user include,table");
}

// parity: LuaHelper.IncludeAndRequireFailuresNameTheFile
#[test]
fn include_and_require_failures_name_the_file() {
    let scripts = TempDir::new("inc-fail-scripts");
    let inc = TempDir::new("inc-fail-inc");
    std::fs::write(scripts.join("broken.lua"), "local = 1\n").unwrap();
    std::fs::write(scripts.join("raises.lua"), "error('boom')\n").unwrap();
    std::fs::write(scripts.join("cancels.lua"), "aegisub.cancel()\n").unwrap();
    std::fs::write(inc.join("brokenmod.lua"), "local = 1\n").unwrap();
    let script = scripts.join("includes.lua");
    std::fs::write(
        &script,
        "script_name = 'Includes'\n\
         aegisub.register_macro('Broken include', '', function() include('broken.lua') end)\n\
         aegisub.register_macro('Raising include', '', function() include('raises.lua') end)\n\
         aegisub.register_macro('Cancelling include', '', function() include('cancels.lua') end)\n\
         aegisub.register_macro('Broken module', '', function() require('brokenmod') end)\n",
    )
    .unwrap();
    let shared = format!("{}\n{}", inc.path().to_string_lossy(), include_dir());
    let h = Harness::load_with(
        script.to_string_lossy().into_owned(),
        None,
        shared,
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    assert!(h.run_to_end("Broken include"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message()
            .contains("Error loading Lua include \"broken.lua\":\n"),
        "{}",
        h.message()
    );
    assert!(
        h.message().contains("'<name>' expected near '='"),
        "{}",
        h.message()
    );

    assert!(h.run_to_end("Raising include"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message()
            .contains("Error running Lua include \"raises.lua\":\n"),
        "{}",
        h.message()
    );
    assert!(h.message().contains("boom"), "{}", h.message());

    assert!(h.run_to_end("Cancelling include"));
    assert_eq!(h.outcome(), Some(RunOutcome::Cancelled), "{}", h.message());

    assert!(h.run_to_end("Broken module"));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message().contains("Error loading Lua module \""),
        "{}",
        h.message()
    );
    assert!(
        h.message().contains("brokenmod.lua\":\n"),
        "{}",
        h.message()
    );
}

// parity: LuaHelper.StockModulesLoadFromTheShippedInclude
#[test]
fn stock_modules_load_from_the_shipped_include() {
    let user = TempDir::new("stock-user");
    let scripts = TempDir::new("stock-scripts");
    let inc = user.join("automation/Include");
    std::fs::create_dir_all(inc.join("aegisub")).unwrap();
    std::fs::create_dir_all(inc.join("a-mo")).unwrap();
    std::fs::write(
        inc.join("karaskel.lua"),
        "PLANTED = (PLANTED or '') .. 'karaskel'\n",
    )
    .unwrap();
    std::fs::write(
        inc.join("aegisub/util.moon"),
        "export PLANTED = (PLANTED or '') .. 'util'\n{}\n",
    )
    .unwrap();
    std::fs::write(inc.join("Yutils.lua"), "return { who = 'user Yutils' }\n").unwrap();
    std::fs::write(inc.join("a-mo/Line.lua"), "return { who = 'user a-mo' }\n").unwrap();
    std::fs::write(inc.join("brand_new.lua"), "return { who = 'new module' }\n").unwrap();
    std::fs::write(
        scripts.join("moonscript.lua"),
        "PLANTED = (PLANTED or '') .. 'moonscript'\nreturn { loadstring = function() return nil, 'planted' end }\n",
    )
    .unwrap();
    let script = scripts.join("stock.lua");
    std::fs::write(
        &script,
        "include('karaskel.lua')\n\
         local util = require('aegisub.util')\n\
         script_name = tostring(PLANTED) .. ',' .. type(karaskel.collect_head) .. ',' .. type(util.copy)\n\
         script_description = require('Yutils').who .. ',' .. require('a-mo.Line').who .. ',' ..\n\
             require('brand_new').who\n",
    )
    .unwrap();
    let shared = format!("{}\n{}", inc.to_string_lossy(), include_dir());
    let h = Harness::load_with(
        script.to_string_lossy().into_owned(),
        None,
        shared,
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert_eq!(h.host.info().name, "nil,function,function");
    assert_eq!(
        h.host.info().description,
        "user Yutils,user a-mo,new module"
    );
}

// parity: LuaHelper.ScriptsSeeEachLinesRawTextUnchanged
#[test]
fn scripts_see_each_lines_raw_text_unchanged() {
    let mut doc = big_document(4, 3);
    {
        let mut l1 = (**doc.lines().nth(1).unwrap()).clone();
        l1.bookmark = true;
        l1.actor = b"Bob".to_vec();
        assert!(doc.replace_line(Arc::new(l1).into()));

        let mut l2 = (**doc.lines().nth(2).unwrap()).clone();
        l2.translation = b"translated".to_vec();
        assert!(doc.replace_line(Arc::new(l2).into()));

        let mut l3 = (**doc.lines().nth(3).unwrap()).clone();
        l3.comment = true;
        l3.visibility = LineVisibility::Hidden;
        assert!(doc.replace_line(Arc::new(l3).into()));
    }
    let snapshot = macro_snapshot_of(&doc, &Selection::default());
    let bytes = encode_snapshot(&snapshot);
    let mut reader = Reader::new(&bytes);
    let decoded = decode_snapshot(&mut reader, bytes.len()).expect("decoded");
    assert_eq!(decoded.dialogues.len(), snapshot.dialogues.len());
    for (i, (got, want)) in decoded
        .dialogues
        .iter()
        .zip(&snapshot.dialogues)
        .enumerate()
    {
        assert_eq!(got.raw, want.raw, "line {i}");
    }
    assert!(snapshot.dialogues[1].raw.contains("[bookmark]Bob"));

    let h = Harness::load(fixture("big-file.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert!(h.run_snapshot("Raw", &snapshot, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let expected: String = snapshot
        .dialogues
        .iter()
        .map(|d| format!("{}\n", d.raw))
        .collect();
    assert_eq!(h.logs().concat(), expected);
}

// parity: LuaHelper.EachLineCrossesOnce
#[test]
fn each_line_crosses_once() {
    let snapshot = macro_snapshot_of(&big_document(1000, 300), &Selection::default());
    let text_bytes: usize = snapshot.dialogues.iter().map(|d| d.text.len()).sum();
    assert!(encode_snapshot(&snapshot).len() < text_bytes * 3 / 2);
}

// parity: LuaHelper.AMacroRunsOnADocumentPastTheOldSixteenMegabyteLimit
#[test]
fn a_macro_runs_on_a_document_past_the_old_sixteen_megabyte_limit() {
    let mut session = DocumentSession::new(big_document(36_000, 300), false);
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    let mut with_raw = encode_snapshot(&snapshot).len();
    for d in &snapshot.dialogues {
        with_raw += 4 + d.raw.len();
    }
    assert!(with_raw > (25usize << 20), "with_raw={with_raw}");

    let h = Harness::load(fixture("big-file.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert!(h.run_snapshot_timeout("Edit last", &snapshot, false, Duration::from_secs(120)));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    apply_macro_result(
        &mut session,
        &snapshot,
        &h.host.last_result().unwrap(),
        "Edit last",
        "",
    )
    .expect("apply");
    assert_eq!(
        session.document().lines().last().unwrap().text.as_slice(),
        b"edited 36000"
    );
}

// parity: LuaHelper.ADocumentOverTheFrameLimitIsRefusedWithItsSize
#[test]
fn a_document_over_the_frame_limit_is_refused_with_its_size() {
    let big = macro_snapshot_of(&big_document(70_000, 1000), &Selection::default());
    let h = Harness::load(fixture("big-file.lua"));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert!(!h.host.run(h.macro_idx("Edit last"), &big, false));
    assert!(h.host.refused_size().unwrap() > MAX_PAYLOAD);
    assert_eq!(h.host.state(), ScriptHostState::Ready);

    let small = macro_snapshot_of(&big_document(2, 3), &Selection::default());
    assert!(h.run_snapshot("Edit last", &small, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert!(h.host.refused_size().is_none());
}

// parity: LuaHelper.UndoPointsSplitTheRunIntoNamedSteps
#[test]
fn undo_points_split_the_run_into_named_steps() {
    let mut session = macro_session();
    let h = Harness::load(fixture("undo_points.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let steps = session.history_size();

    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Two steps", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let res = h.host.last_result().unwrap();
    assert_eq!(res.undo_steps.len(), 1);
    apply_macro_result(&mut session, &snap, &res, "Two steps", "").expect("apply");
    assert_eq!(
        dialogue_texts(&session),
        vec!["first", "second", "three", "added"]
    );
    assert_eq!(session.history_size(), steps + 2);
    let hist = session.history_steps();
    assert_eq!(hist[steps].name.as_slice(), b"Automation: First step");
    assert_eq!(hist[steps + 1].name.as_slice(), b"Automation: Two steps");
    assert!(session.undo());
    assert_eq!(
        dialogue_texts(&session),
        vec!["first", "two", "three", "added"]
    );
    assert!(session.undo());
    assert_eq!(dialogue_texts(&session), vec!["one", "two", "three"]);

    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Named last", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let res = h.host.last_result().unwrap();
    assert!(res.undo_steps.is_empty());
    apply_macro_result(&mut session, &snap, &res, "Named last", "").expect("apply");
    assert_eq!(
        session.history_steps().last().unwrap().name.as_slice(),
        b"Automation: Named step"
    );
    assert!(session.undo());

    let before = session.history_size();
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Only an undo point", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    apply_macro_result(
        &mut session,
        &snap,
        &h.host.last_result().unwrap(),
        "Only an undo point",
        "",
    )
    .expect("apply");
    assert_eq!(session.history_size(), before);
}

// parity: LuaHelper.UndoPointsAreDroppedWithAFailedRunAndRefusedInValidation
#[test]
fn undo_points_are_dropped_with_a_failed_run_and_refused_in_validation() {
    let mut session = macro_session();
    let h = Harness::load(fixture("undo_points.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let snap = snapshot_for_macro(&mut session).unwrap();

    assert!(h.run_snapshot("Step then error", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message().contains("broke after a step"),
        "{}",
        h.message()
    );

    assert!(h.run_snapshot("Undo point while validating", &snap, true));
    assert_eq!(h.outcome(), Some(RunOutcome::NotValid));
    assert!(
        h.message().contains(
            "Attempt to set an undo point in a context where it makes no sense to do so."
        ),
        "{}",
        h.message()
    );
}

// parity: LuaHelper.RegisteredFiltersAreListedWithTheirPriorities
#[test]
fn registered_filters_are_listed_with_their_priorities() {
    let h = Harness::load(fixture("export_filters.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.host.info().macros.is_empty());
    assert_eq!(
        h.host.info().filters,
        vec![
            ScriptFilter {
                name: "Shout".to_owned(),
                description: "Upper-cases every line".to_owned(),
                priority: 1500,
                has_config: true,
            },
            ScriptFilter {
                name: "Drop the first line".to_owned(),
                description: String::new(),
                priority: -10,
                has_config: false,
            },
            ScriptFilter {
                name: "Undo point".to_owned(),
                description: String::new(),
                priority: 0,
                has_config: false,
            },
            ScriptFilter {
                name: "Broken config".to_owned(),
                description: String::new(),
                priority: 0,
                has_config: true,
            },
            ScriptFilter {
                name: "Edits while configuring".to_owned(),
                description: String::new(),
                priority: 0,
                has_config: true,
            },
        ]
    );
}

// parity: LuaHelper.AFilterGetsItsSettingsAndChangesTheCopy
#[test]
fn a_filter_gets_its_settings_and_changes_the_copy() {
    let mut session = macro_session();
    let h = Harness::load(fixture("export_filters.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let snap = snapshot_for_macro(&mut session).unwrap();

    h.reset_record();
    assert!(h.host.filter_config(0, &snap));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let mut settings = h.host.last_dialog().expect("dialog");
    assert_eq!(settings.controls.len(), 3);
    let total = snap.info.len() + snap.styles.len() + snap.dialogues.len();
    assert_eq!(
        settings.controls[0].label,
        format!("Prefix ({total} lines, 0 options)")
    );
    assert_eq!(settings.controls[1].text, "> ");
    assert!(settings.controls[2].checked);

    settings.controls[1].text = "* ".to_owned();
    h.reset_record();
    assert!(h.host.run_filter(0, &snap, &settings));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let res = h.host.last_result().unwrap();
    let filtered: Vec<_> = res.dialogues.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(filtered, vec!["* ONE!", "* TWO!", "* THREE!"]);
    assert!(res.selected.is_none());

    h.reset_record();
    assert!(h.host.run_filter(1, &snap, &DialogRequest::default()));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let res2 = h.host.last_result().unwrap();
    assert_eq!(res2.dialogues.len(), 2);
    assert_eq!(res2.dialogues[0].text, "two");
    assert_eq!(dialogue_texts(&session), vec!["one", "two", "three"]);
}

// parity: LuaHelper.FilterConfigWithoutAFunctionIsEmptyAndErrorsAreReported
#[test]
fn filter_config_without_a_function_is_empty_and_errors_are_reported() {
    let mut session = macro_session();
    let h = Harness::load(fixture("export_filters.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let snap = snapshot_for_macro(&mut session).unwrap();

    h.reset_record();
    assert!(h.host.filter_config(1, &snap));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert!(h.host.last_dialog().unwrap().controls.is_empty());

    h.reset_record();
    assert!(h.host.filter_config(3, &snap));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message()
            .starts_with("Runtime error in Lua config dialog function:\n"),
        "{}",
        h.message()
    );
    assert!(h.message().contains("no dialog today"), "{}", h.message());

    h.reset_record();
    assert!(h.host.filter_config(4, &snap));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));

    h.reset_record();
    assert!(h.host.run_filter(2, &snap, &DialogRequest::default()));
    assert!(h.host.wait_finished(Duration::from_secs(10)).is_some());
    assert_eq!(h.outcome(), Some(RunOutcome::Failed));
    assert!(
        h.message().contains(
            "Attempt to set an undo point in a context where it makes no sense to do so."
        ),
        "{}",
        h.message()
    );

    assert!(!h.host.run_filter(5, &snap, &DialogRequest::default()));
    assert!(!h.host.filter_config(-1, &snap));
}

// parity: LuaHelper.ACheckAnswersEachMacrosValidationAndIsActiveWithinItsBudget
#[test]
fn a_check_answers_each_macros_validation_and_is_active_within_its_budget() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    let l2 = line_id(&session, 1);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("checks.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.host.info().macros[h.macro_idx("Toggle") as usize].has_is_active);
    let before = dialogue_texts(&session);

    let run_check = |s: &DocumentSession| -> Vec<MacroCheck> {
        let snap = macro_snapshot_of(s.document(), s.selection());
        assert!(h.host.check(&snap, Duration::from_millis(300)));
        h.host
            .wait_checked(Duration::from_secs(10))
            .expect("checks")
    };

    let t0 = Instant::now();
    let checks = run_check(&session);
    assert!(t0.elapsed() < Duration::from_secs(5));
    assert_eq!(h.host.state(), ScriptHostState::Ready);
    assert_eq!(checks.len(), 6);
    assert!(check_of(&h.host, &checks, "Plain").is_none());

    let one_line = check_of(&h.host, &checks, "One line").unwrap();
    assert_eq!(one_line.verdict, MacroCheckVerdict::Valid);
    assert_eq!(one_line.help, "Select one line");
    assert_eq!(one_line.active, None);

    let toggle = check_of(&h.host, &checks, "Toggle").unwrap();
    assert_eq!(toggle.verdict, MacroCheckVerdict::Valid);
    assert_eq!(toggle.active, Some(true));

    assert_eq!(
        check_of(&h.host, &checks, "Forever").unwrap().verdict,
        MacroCheckVerdict::TooSlow
    );

    let raises = check_of(&h.host, &checks, "Raises").unwrap();
    assert_eq!(raises.verdict, MacroCheckVerdict::Failed);
    assert!(raises.help.contains("validation broke"), "{}", raises.help);
    assert_eq!(raises.active, None);

    let dialog = check_of(&h.host, &checks, "Shows a dialog").unwrap();
    assert_eq!(dialog.verdict, MacroCheckVerdict::Failed);
    assert!(
        dialog.help.contains("can't be shown while the menu checks"),
        "{}",
        dialog.help
    );

    assert_eq!(
        check_of(&h.host, &checks, "Edits").unwrap().verdict,
        MacroCheckVerdict::Valid
    );
    assert_eq!(dialogue_texts(&session), before);

    session.set_selection(select_lines(l1, &[l1, l2]));
    let checks2 = run_check(&session);
    let one_line2 = check_of(&h.host, &checks2, "One line").unwrap();
    assert_eq!(one_line2.verdict, MacroCheckVerdict::Invalid);
    assert_eq!(one_line2.help, "Select one line");

    session.set_selection(select_lines(l1, &[l2]));
    let checks3 = run_check(&session);
    assert_eq!(
        check_of(&h.host, &checks3, "Toggle").unwrap().active,
        Some(false)
    );

    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.run_snapshot("Plain", &snap, false));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.host.last_result().unwrap().dialogues[1].text, "plain ran");
}

// parity: LuaHelper.ARunSentDuringACheckStopsTheCheckAndRuns
#[test]
fn a_run_sent_during_a_check_stops_the_check_and_runs() {
    let mut session = macro_session();
    let l1 = line_id(&session, 0);
    session.set_selection(select_lines(l1, &[l1]));
    let h = Harness::load(fixture("checks.lua"));
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(h.host.check(&snap, Duration::from_secs(60)));
    assert!(h.host.checking());
    assert!(!h.host.check(&snap, Duration::from_secs(60)));

    let t0 = Instant::now();
    assert!(h.run_snapshot_timeout("Plain", &snap, false, Duration::from_secs(20)));
    assert!(t0.elapsed() < Duration::from_secs(10));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.rec.lock().unwrap().checks_finished, 1);
    assert!(!h.host.checking());
    assert!(h.host.last_checks().is_none());
}

// parity: LuaHelper.ProgressTaskThrottleAndSkewGradient
#[test]
fn progress_task_throttle_and_skew_gradient() {
    let dir = TempDir::new("task-flood");
    let script_path = dir.join("task-flood.lua");
    std::fs::write(
        &script_path,
        "script_name = 'Task flood'\n\
         aegisub.register_macro('Flood', '', function()\n\
           for i = 1, 5000 do aegisub.progress.task('step ' .. i) end\n\
         end)\n\
         aegisub.register_macro('Dialog', '', function()\n\
           aegisub.progress.task('first')\n\
           aegisub.progress.task('before dialog')\n\
           aegisub.dialog.display({ { class = 'label', label = 'ok', x = 0, y = 0 } })\n\
           aegisub.progress.task('after dialog')\n\
         end)\n",
    )
    .unwrap();

    let h = Harness::load(script_path.to_string_lossy().into_owned());
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_to_end("Flood"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let tasks = h.tasks();
    assert!(tasks.len() <= 20, "tasks.len()={}", tasks.len());
    assert!(!tasks.is_empty());
    assert_eq!(tasks.first().unwrap(), "step 1");
    assert_eq!(tasks.last().unwrap(), "step 5000");

    let task_at_dialog = Arc::new(Mutex::new(String::new()));
    let task_cb = Arc::clone(&task_at_dialog);
    let rec_cb = Arc::clone(&h.rec);
    h.host.set_dialog_handler(Some(Arc::new(
        move |req: DialogRequest, reply: DialogReply| {
            let last = rec_cb
                .lock()
                .unwrap()
                .tasks
                .last()
                .cloned()
                .unwrap_or_default();
            *task_cb.lock().unwrap() = last;
            let mut res = initial_dialog_result(&req);
            res.pressed = 0;
            reply(res);
        },
    )));
    assert!(h.run_to_end("Dialog"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(task_at_dialog.lock().unwrap().as_str(), "before dialog");
    assert_eq!(h.tasks().last().unwrap(), "after dialog");

    let mut ass = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,\
         2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..5000 {
        if i == 2500 {
            ass.push_str(
                "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 854 284 l 860 284 1168 447 1160 \
                 447)\\1c&H130EE2&}Skew {\\1c&H20FFFF&}gradient {\\1c&HDAFDFF&}test\n",
            );
        } else {
            ass.push_str("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Plain line\n");
        }
    }
    let mut session = DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false);
    assert_eq!(session.document().lines().count(), 5000);
    let selected_id = line_id(&session, 2500);
    session.set_selection(select_lines(selected_id, &[selected_id]));

    let user_dir = dir.path().to_string_lossy().into_owned();
    let skew_path = autoload_dir()
        .join("skew gradient.lua")
        .to_string_lossy()
        .into_owned();
    let skew = Harness::load_with(
        skew_path,
        Some(Arc::new(move |r, reply| match r.service {
            HostService::DecodePath => {
                let mut out = HostServiceReply::ok();
                out.strings = vec![user_dir.clone()];
                reply(out);
            }
            HostService::TextExtents => {
                let mut out = HostServiceReply::ok();
                out.numbers = vec![r.strings[0].len() as f64 * 24.0, 48.0, 10.0, 0.0];
                reply(out);
            }
            _ => reply(HostServiceReply::unavailable()),
        })),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        skew.host.state(),
        ScriptHostState::Ready,
        "{}",
        skew.host.last_error()
    );
    skew.host
        .set_dialog_handler(Some(Arc::new(|req: DialogRequest, reply: DialogReply| {
            let mut res = initial_dialog_result(&req);
            res.pressed = 0;
            reply(res);
        })));
    let snap = snapshot_for_macro(&mut session).unwrap();
    assert!(skew.run_snapshot_timeout("Skew gradient", &snap, false, Duration::from_secs(30)));
    assert_eq!(skew.outcome(), Some(RunOutcome::Ok), "{}", skew.message());
    assert_eq!(skew.tasks().len(), 1);
    assert!(skew.host.last_result().unwrap().dialogues.len() > 5000);
}

// parity: LuaHelper.SelectOverlapsFindsWhatTheOverlappingLinesFieldFinds
#[test]
fn select_overlaps_finds_what_the_overlapping_lines_field_finds() {
    let h = Harness::load(
        autoload_dir()
            .join("select-overlaps.moon")
            .to_string_lossy()
            .into_owned(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let header = &MACRO_SCRIPT[..MACRO_SCRIPT.find("Dialogue:").unwrap()];
    let mut state = 841u64;
    let mut next_u64 = || -> u64 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state >> 16
    };
    let fmt_time = |cs: u64| format!("0:{:02}:{:02}.{:02}", cs / 6000, cs / 100 % 60, cs % 100);

    for _file in 0..40 {
        let mut script = header.to_owned();
        for i in 0..30 {
            let start = (next_u64() % 40) * 50;
            let length = 50 + (next_u64() % 8) * 50;
            let prefix = if next_u64().is_multiple_of(5) {
                "Comment: "
            } else {
                "Dialogue: "
            };
            script.push_str(&format!(
                "{prefix}0,{},{},Default,,0,0,0,,l{i}\n",
                fmt_time(start),
                fmt_time(start + length)
            ));
        }
        let mut by_script = open_session(&script);
        let first = line_id(&by_script, 0);
        by_script.set_selection(select_lines(first, &[first]));
        let snapshot = snapshot_for_macro(&mut by_script).expect("snapshot");
        assert!(h.run_snapshot("Select overlaps", &snapshot, false));
        assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
        apply_macro_result(
            &mut by_script,
            &snapshot,
            &h.host.last_result().unwrap(),
            "Select overlaps",
            "",
        )
        .expect("apply");

        let mut dialogue: Vec<(usize, hikari_subtitle::LineId, i64, i64)> = by_script
            .document()
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.comment)
            .map(|(i, l)| {
                (
                    i,
                    l.id,
                    l.start.value.microseconds() / 1000,
                    l.end.value.microseconds() / 1000,
                )
            })
            .collect();
        dialogue.sort_by_key(|&(i, _, start, _)| (start, i));
        let mut end_time = 0i64;
        let mut expected = std::collections::BTreeSet::new();
        for &(_, id, start, end) in &dialogue {
            if start >= end_time {
                end_time = end;
            } else {
                expected.insert(id);
            }
        }
        assert!(!expected.is_empty(), "{script}");
        assert_eq!(by_script.selection().selected, expected, "{script}");
    }
}

// parity: LuaHelper.NativePreloadsMatchTheLegacyModules
#[test]
fn native_preloads_match_the_legacy_modules() {
    let temp = TempDir::new("natives");
    let temp_path = temp.path().to_string_lossy().into_owned();
    let h = Harness::load_with(
        fixture("natives.lua"),
        Some(Arc::new(move |r, reply| {
            let mut out = HostServiceReply::ok();
            if r.service == HostService::DecodePath {
                out.strings = vec![temp_path.clone()];
            }
            reply(out);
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
    let log_of = |name: &str| -> Vec<String> {
        assert!(h.run_to_end(name), "{name}");
        assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{name}: {}", h.message());
        h.logs()
    };
    assert_eq!(
        log_of("Regex"),
        vec![
            "Hello World,Hello,World,1,5",
            "a#b#c#",
            "a#b#c333",
            "true",
            "4",
            "false,true",
        ]
    );
    assert_eq!(log_of("RegexTraced"), vec!["0"]);
    assert_eq!(log_of("Unicode"), vec!["STRASSE,àéî,strasse", "3,26085"]);
    assert_eq!(
        log_of("Graphemes"),
        vec!["กิ|น|น้ำ,e\u{0301}|a,", "👨‍👩‍👧|!,🇹🇭|🇯🇵|🇹", "1 2 1,1 1,3 2", "1",]
    );
    assert_eq!(
        log_of("GraphemesFallback"),
        vec!["true,กิ|น|น้ำ,e\u{0301}|a", "👨‍👩‍👧|!,3 2"]
    );
    assert_eq!(log_of("Lpeg"), vec!["4,0.10"]);
    assert_eq!(log_of("Luabins"), vec!["true,1,two,3"]);
    assert_eq!(
        log_of("Lfs"),
        vec![
            "true",
            "directory,nil",
            "true",
            "file,0,nil",
            "a.txt",
            "nil,nil",
            "2,nil,string",
            "true,function",
            "true",
        ]
    );
    assert_eq!(log_of("Util"), vec!["true,true,true,true,1"]);
}

// parity: LuaHelper.ReWrapperCachesCompiledPatterns
#[test]
fn re_wrapper_caches_compiled_patterns() {
    let work = TempDir::new("re-cache");
    let script_path = work.join("re-cache.lua");
    std::fs::write(
        &script_path,
        r#"
script_name = "re cache test"
aegisub.register_macro("Test", "", function()
    local re = require("aegisub.re")
    local impl = require("aegisub.__re_impl")
    local compiles = 0
    local origCompile = impl.compile
    impl.compile = function(...)
        compiles = compiles + 1
        return origCompile(...)
    end

    local ok, err = pcall(function()
        local pat = "\\\\fs(\\d+)"
        local compiled = re.compile(pat)
        local sample = "{\\fs20}hi{\\fs35}bye"
        assert(re.sub(sample, pat, "") == compiled:sub(sample, ""))
        assert(re.sub(sample, pat, function(m) return "[" .. m .. "]" end) ==
               compiled:sub(sample, function(m) return "[" .. m .. "]" end))
        assert(#re.find(sample, pat) == #compiled:find(sample))
        assert(re.match("abc123", "([a-z]+)(\\d+)")[2].str == "abc")
        assert(#re.split("a,b,,c", ",", true) == 3)

        compiles = 0
        for i = 1, 200 do
            local out = re.sub("{\\fs20}line " .. i, "\\\\fs\\d+", "")
            assert(out == "{}line " .. i)
        end
        local repeatCompiles = compiles

        compiles = 0
        for _ = 1, 10 do
            assert(re.find("ABC", "abc") == nil)
            assert(re.find("ABC", "abc", re.ICASE) ~= nil)
        end
        local flagCompiles = compiles

        compiles = 0
        for i = 1, 64 do
            assert(re.sub("x" .. i, "x" .. i, "y") == "y")
        end
        assert(compiles == 64, "expected 64 fills, got " .. compiles)
        assert(re.sub("x1", "x1", "y") == "y")
        assert(compiles == 64, "p1 should hit")
        assert(re.sub("x65", "x65", "y") == "y")
        assert(compiles == 65, "p65 should miss and evict p2")
        assert(re.sub("x1", "x1", "y") == "y")
        assert(compiles == 65, "p1 should still be cached after eviction")
        assert(re.sub("x2", "x2", "y") == "y")
        assert(compiles == 66, "p2 should have been evicted")

        local okEmpty, errEmpty = pcall(re.sub, "a", "", "b")
        assert(not okEmpty and tostring(errEmpty):find("must not be empty", 1, true))
        local okBad1 = pcall(re.sub, "a", "(unclosed", "b")
        local okBad2 = pcall(re.sub, "a", "(unclosed", "b")
        assert(not okBad1 and not okBad2)

        local seen = {}
        for m in re.gfind("a1 a2 a3", "a\\d") do
            seen[#seen + 1] = m
            for j = 100, 170 do
                re.sub("z" .. j, "z" .. j, "q")
            end
        end
        assert(table.concat(seen, ",") == "a1,a2,a3")
        local nested = re.sub("a1 b2", "([a-z]\\d)", function(s)
            return re.sub(s, "\\d", "X")
        end)
        assert(nested == "aX bX")

        aegisub.log("REPEAT=%d FLAGS=%d", repeatCompiles, flagCompiles)
    end)
    impl.compile = origCompile
    assert(ok, err)
end)
"#,
    )
    .unwrap();

    let h = Harness::load(script_path.to_string_lossy().into_owned());
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_snapshot_timeout(
        "Test",
        &hikari_lua_protocol::MacroSnapshot::default(),
        false,
        Duration::from_secs(30)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let summary = h.logs().join("");
    assert_eq!(summary, "REPEAT=1 FLAGS=2");
}
