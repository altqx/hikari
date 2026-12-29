mod common;

use common::{
    Harness, TempDir, autoload_dir, dialogue_texts, fixture, include_dir, line_id, macro_session,
    select_lines,
};
use hikari_ass::load_ass;
use hikari_automation::{
    DialogReply, RunOutcome, ScriptHostState, apply_macro_result, macro_snapshot_of,
    snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_helper_messages::Reader;
use hikari_lua_protocol::{
    DialogRequest, HostService, HostServiceReply, ScriptFilter, decode_snapshot, encode_snapshot,
    initial_dialog_result,
};
use hikari_subtitle::{Document, LineVisibility};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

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

#[test]
fn scripts_see_each_lines_raw_text_unchanged() {
    let mut doc = big_document(4, 3);
    {
        let mut l1 = (**doc.lines().nth(1).unwrap()).clone();
        l1.bookmark = true;
        l1.actor = b"Bob".to_vec();
        assert!(doc.replace_line(Arc::new(l1).into()));

        let mut l2 = (**doc.lines().nth(2).unwrap()).clone();
        l2.set_translation(b"translated".to_vec());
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

const SCRIPT_VALUES: &str = r#"
script_name = "Script values"

aegisub.register_macro("Numbers", "", function(subs)
    for i = 1, #subs do
        local line = subs[i]
        if line.class == "style" then
            line.scale_x = 100 * 1.1
            subs[i] = line
        end
    end
    local plain = subs[#subs - 1]
    plain.text = 1e15
    subs[#subs - 1] = plain
    local with_extra = subs[#subs]
    with_extra.text = 0.1 + 0.2
    with_extra.effect = 1e15
    with_extra.extra = { third = 1 / 3 }
    subs[#subs] = with_extra
    aegisub.log(3, 0.1 + 0.2)
end)

aegisub.register_macro("Cut text", "", function()
    local cut = ("ก"):sub(1, 2)
    aegisub.progress.task(cut)
    aegisub.log("%s|", cut)
end)

aegisub.register_macro("Lazy copies", "", function(subs)
    local last = #subs
    local function lazy()
        return setmetatable({ class = "dialogue" }, {
            __index = function(_, key) return subs[last][key] end,
        })
    end
    subs.append(lazy())
    subs.insert(last, lazy(), lazy())
    subs[last - 1] = lazy()
end)

aegisub.register_macro("NaN limits", "", function()
    aegisub.dialog.display({
        { class = "floatedit", name = "low", value = 1, min = 0 / 0, max = 2 },
        { class = "floatedit", name = "high", value = 1, min = 0, max = "nan" },
        { class = "edit", name = "text", text = 0.1 + 0.2 },
    })
end)
"#;

#[test]
fn script_values_reach_the_host_as_aegisub_reads_them() {
    let dir = TempDir::new("script-values");
    let script = dir.join("script-values.lua");
    std::fs::write(&script, SCRIPT_VALUES).unwrap();
    let h = Harness::load(script.to_string_lossy().into_owned());
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let shown = Arc::new(Mutex::new(None));
    let shown_cb = Arc::clone(&shown);
    h.host.set_dialog_handler(Some(Arc::new(
        move |req: DialogRequest, reply: DialogReply| {
            let result = initial_dialog_result(&req);
            *shown_cb.lock().unwrap() = Some(req);
            reply(result);
        },
    )));
    let mut session = macro_session();
    let snapshot = snapshot_for_macro(&mut session).unwrap();
    let run = |name: &str| {
        assert!(h.run_snapshot(name, &snapshot, false));
        assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{name}: {}", h.message());
    };

    run("Numbers");
    let result = h.host.last_result().unwrap();
    assert_eq!(result.styles[0].fields[11], "110");
    assert_eq!(result.dialogues[1].text, "1e+15");
    let with_extra = &result.dialogues[2];
    assert_eq!(with_extra.text, "0.3");
    assert_eq!(with_extra.effect, "1e+15");
    assert_eq!(
        with_extra.extra,
        [("third".to_owned(), "0.33333333333333".to_owned())]
    );
    assert_eq!(h.logs().concat(), "0.3");

    run("Cut text");
    assert_eq!(h.tasks(), ["\u{FFFD}"]);
    assert_eq!(h.logs().concat(), "\u{FFFD}|");

    run("Lazy copies");
    let result = h.host.last_result().unwrap();
    let texts: Vec<_> = result.dialogues.iter().map(|d| d.text.as_str()).collect();
    assert_eq!(texts, ["one", "three", "three", "three", "three", "three"]);

    run("NaN limits");
    let dialog = shown.lock().unwrap().take().expect("dialog");
    for control in &dialog.controls[..2] {
        assert_eq!(control.number, 1.0);
        assert!(control.number_min < control.number_max);
    }
    assert_eq!(dialog.controls[2].text, "0.3");
}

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
