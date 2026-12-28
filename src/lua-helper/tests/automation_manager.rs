use hikari_automation::{
    AliasProblem, AutomationExportFilterRunner, AutomationManager, AutomationServiceRouter,
    LoadPermission, RunOutcome, ScriptHostState, content_sha256, export_scripts_info,
    measure_service_handler,
};
use hikari_i18n::I18n;
use hikari_lua_protocol::{MacroSnapshot, ScriptGuard, ScriptState, ScriptStatus};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_tools::export_steps::{
    ExportStepState, ExportStepsContext, KARAOKE_TEMPLATE_STEP, available_steps, new_step_list,
    run_export_steps,
};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const WAIT_FOR_CANCEL: i32 = 4;
const COUNT_MACRO: i32 = 2;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn helper_path() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-lua-helper"))
}

fn include_dir() -> String {
    repo_root()
        .join("Automation/automation/Include")
        .to_string_lossy()
        .into_owned()
}

fn fixture(name: &str) -> String {
    repo_root()
        .join("tests/backends/lua-fixtures")
        .join(name)
        .to_string_lossy()
        .into_owned()
}

fn edgeblur_script() -> String {
    repo_root()
        .join("Automation/automation/Autoload/macro-1-edgeblur.lua")
        .to_string_lossy()
        .into_owned()
}

#[derive(Default)]
struct FixedMeasure {
    calls: Arc<AtomicUsize>,
}

impl TextMeasurePort for FixedMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let scale = if style.font_size > 0.0 {
            style.font_size / 20.0
        } else {
            1.0
        };
        Some(TextExtents {
            width: (text.chars().count() as f64) * 10.0 * scale,
            height: 20.0 * scale,
            descent: 4.0 * scale,
            ext_lead: 0.0,
        })
    }
}

fn temp_dir(tag: &str) -> PathBuf {
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let id = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "hikari-b10-mgr-{}-{}-{id}",
        std::process::id(),
        tag
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn status_of(manager: &AutomationManager, path: &str) -> ScriptStatus {
    manager
        .scripts()
        .into_iter()
        .find(|s| s.path == path)
        .unwrap_or_default()
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn wait_settled(manager: &AutomationManager, path: &str) -> bool {
    wait_until(Duration::from_secs(10), || {
        status_of(manager, path).state != ScriptState::Loading
    })
}

#[test]
fn the_builtin_templater_loads_without_a_file() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let builtin = hikari_automation::BUILTIN_KARAOKE_TEMPLATER;
    manager.load(builtin);
    assert!(wait_settled(&manager, builtin));
    let s = status_of(&manager, builtin);
    assert_eq!(s.state, ScriptState::Ready, "{}", s.error);
    assert_eq!(s.info.name, "Karaoke Templater");
    assert_eq!(s.info.macros.len(), 2);
    assert_eq!(s.info.macros[0].name, "Apply karaoke template");
    assert_eq!(
        s.info.macros[1].name,
        "Apply karaoke template to selected lines"
    );
    assert!(s.info.macros[0].has_validate && s.info.macros[1].has_validate);
    assert!(!manager.modified_since_load(builtin));
    assert!(manager.reload(builtin));
    assert!(wait_settled(&manager, builtin));
    assert_eq!(status_of(&manager, builtin).state, ScriptState::Ready);
}

#[test]
fn an_export_applies_the_karaoke_templates_on_its_copy() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let measure = Arc::new(FixedMeasure::default());
    manager.set_service_handler(Some(measure_service_handler(Some(measure), None)));
    let builtin = hikari_automation::BUILTIN_KARAOKE_TEMPLATER;
    manager.load(builtin);
    assert!(wait_settled(&manager, builtin));

    let song = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
        BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
        BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,\
        1,2,2,2,10,10,10,1\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl noblank,{\\fad(100,100)}\n\
        Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k50}ki{\\k50}ra\n";
    let loaded = hikari_ass::load_ass(song.as_bytes());
    let document = hikari_document::DocumentSession::from_loaded(loaded)
        .document()
        .clone();
    let available = available_steps(&export_scripts_info(&manager));
    let mut recipe = new_step_list(&available);
    for step in &mut recipe.steps {
        step.on = step.id == KARAOKE_TEMPLATE_STEP;
    }
    let runner = AutomationExportFilterRunner::new(&manager);
    let context = ExportStepsContext {
        filters: Some(&runner),
        ..ExportStepsContext::default()
    };
    let never = AtomicBool::new(false);
    let ran = run_export_steps(document, &recipe, &available, context, &never);
    let step = &ran.steps[0];
    assert_eq!(
        (step.state, step.lines, step.error.as_str()),
        (ExportStepState::Done, 2, "")
    );
    assert_eq!(ran.document.lines().count(), 4);
}

#[test]
fn scripts_keep_load_order_and_macros_registration_order() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    let b = edgeblur_script();
    manager.load(&a);
    manager.load(&b);
    assert!(
        wait_settled(&manager, &a),
        "{}",
        status_of(&manager, &a).error
    );
    assert!(
        wait_settled(&manager, &b),
        "{}",
        status_of(&manager, &b).error
    );
    assert_eq!(
        status_of(&manager, &a).state,
        ScriptState::Ready,
        "{}",
        status_of(&manager, &a).error
    );
    assert_eq!(
        status_of(&manager, &b).state,
        ScriptState::Ready,
        "{}",
        status_of(&manager, &b).error
    );

    let scripts = manager.scripts();
    assert_eq!(scripts.len(), 2);
    assert_eq!(scripts[0].path, a);
    assert_eq!(scripts[1].path, b);

    let macros = manager.registry().macros();
    assert!(macros.len() >= 10);
    assert_eq!(macros[0].name, "Dialog");
    assert_eq!(macros[2].name, "Count");
    assert_eq!(macros[2].legacy_alias(), "host-fixture.lua:2");
    assert_eq!(
        macros.last().expect("last").legacy_alias(),
        "macro-1-edgeblur.lua:0"
    );

    let resolved = manager.registry().resolve("host-fixture.lua:2", None);
    let ident = resolved.identity.expect("resolved");
    assert_eq!(ident.name, "Count");
    assert!(!ident.script_sha256.is_empty());
}

#[test]
fn reload_is_visible_and_runs_the_top_level_again() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let logs = Arc::new(Mutex::new(Vec::<String>::new()));
    let logs_cb = Arc::clone(&logs);
    manager.set_log_hook(Arc::new(move |_, text, _| {
        logs_cb.lock().unwrap().push(text.to_owned());
    }));

    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);

    assert!(manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        !manager.busy() && !logs.lock().unwrap().is_empty()
    }));
    assert_eq!(
        logs.lock().unwrap().first().map(String::as_str),
        Some("runs=1")
    );

    assert!(manager.reload(&a));
    assert_eq!(status_of(&manager, &a).generation, 2);
    assert!(wait_settled(&manager, &a));
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);

    logs.lock().unwrap().clear();
    assert!(manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || {
        !manager.busy() && !logs.lock().unwrap().is_empty()
    }));
    assert_eq!(
        logs.lock().unwrap().first().map(String::as_str),
        Some("runs=1")
    );
}

#[test]
fn only_a_reload_refused_a_changed_include_keeps_the_version_that_worked() {
    let folder = std::fs::canonicalize(temp_dir("refused-include")).unwrap();
    let main = "aegisub.register_macro('Above', '', function() end)
include('part.lua')
aegisub.register_macro(name, '', function() end)
";
    let script = folder.join("main.lua").to_string_lossy().replace('\\', "/");
    std::fs::write(&script, main).unwrap();
    let approved = Arc::new(Mutex::new(BTreeSet::from([content_sha256(
        main.as_bytes(),
    )])));

    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let approvals = Arc::clone(&approved);
    manager.set_permission_for(Arc::new(move |_| {
        LoadPermission::Guarded(ScriptGuard {
            free_folders: vec![include_dir()],
            approved: approvals.lock().unwrap().iter().cloned().collect(),
        })
    }));
    let macros = |manager: &AutomationManager| -> Vec<String> {
        let status = status_of(manager, &script);
        status.info.macros.into_iter().map(|m| m.name).collect()
    };
    let approve = |part: &str| {
        approved
            .lock()
            .unwrap()
            .insert(content_sha256(part.as_bytes()))
    };
    let [first, second] = ["name = 'First'", "name = 'Second'"];

    std::fs::write(folder.join("part.lua"), first).unwrap();
    approve(first);
    manager.load(&script);
    assert!(wait_settled(&manager, &script));
    assert_eq!(macros(&manager), ["Above", "First"]);

    std::fs::write(folder.join("part.lua"), second).unwrap();
    assert!(manager.reload(&script));
    assert!(wait_settled(&manager, &script));
    assert_eq!(status_of(&manager, &script).state, ScriptState::LoadFailed);
    assert!(macros(&manager).is_empty());
    manager.reload_ended(&script, true);
    assert_eq!(status_of(&manager, &script).state, ScriptState::Ready);
    assert_eq!(macros(&manager), ["Above", "First"]);
    assert!(manager.run(&script, 1, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
    let ended = manager
        .host(&script)
        .and_then(|host| host.wait_finished(Duration::from_secs(10)));
    assert_eq!(ended.map(|(outcome, _)| outcome), Some(RunOutcome::Ok));

    approve(second);
    assert!(manager.reload(&script));
    assert!(wait_settled(&manager, &script));
    manager.reload_ended(&script, false);
    assert_eq!(macros(&manager), ["Above", "Second"]);

    let broken = "name = ";
    std::fs::write(folder.join("part.lua"), broken).unwrap();
    approve(broken);
    assert!(manager.reload(&script));
    assert!(wait_settled(&manager, &script));
    manager.reload_ended(&script, false);
    let status = status_of(&manager, &script);
    assert_eq!(status.state, ScriptState::LoadFailed);
    assert!(status.error.contains("part.lua"), "{}", status.error);
    assert!(status.info.macros.is_empty());
    let _ = std::fs::remove_dir_all(&folder);
}

#[test]
fn missing_scripts_are_listed_with_their_reason() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let missing = fixture("no-such-script.lua");
    manager.load(&missing);
    assert!(wait_settled(&manager, &missing));
    let st = status_of(&manager, &missing);
    assert_eq!(st.state, ScriptState::LoadFailed);
    assert!(!st.error.is_empty());
    assert_eq!(
        manager
            .registry()
            .resolve("no-such-script.lua:0", None)
            .problem,
        Some(AliasProblem::MissingScript)
    );
}

#[test]
fn one_macro_runs_application_wide() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    let b = edgeblur_script();
    manager.load(&a);
    manager.load(&b);
    assert!(wait_settled(&manager, &a));
    assert!(wait_settled(&manager, &b));

    assert!(manager.run(&a, WAIT_FOR_CANCEL, &MacroSnapshot::default(), false));
    assert!(manager.busy());
    assert!(!manager.run(&b, 0, &MacroSnapshot::default(), false));
    assert!(!manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));

    manager.cancel();
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
    assert!(manager.run(&a, COUNT_MACRO, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(10), || !manager.busy()));
}

#[test]
fn per_script_process_cost_is_measured() {
    let dir = temp_dir("cost");
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let mut paths = Vec::new();
    for i in 0..6 {
        let p = dir.join(format!("script{i}.lua"));
        std::fs::write(&p, "aegisub.register_macro('Macro', '', function() end)\n").unwrap();
        let s = p.to_string_lossy().into_owned();
        manager.load(&s);
        paths.push(s);
    }
    let mut pids = BTreeSet::new();
    for p in &paths {
        assert!(wait_settled(&manager, p));
        let host = manager.host(p).expect("host");
        assert_eq!(host.state(), ScriptHostState::Ready);
        let pid = host.process_id();
        assert!(pid > 0);
        assert!(host.load_ms() >= 0.0);
        pids.insert(pid);
    }
    assert_eq!(pids.len(), paths.len());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_cooperative_cancel_needs_no_force_stop() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    manager.set_grace_period(300);
    let outcome = Arc::new(Mutex::new(None::<RunOutcome>));
    let outcome_cb = Arc::clone(&outcome);
    manager.set_run_finished_hook(Arc::new(move |_, o, _| {
        *outcome_cb.lock().unwrap() = Some(o);
    }));

    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert!(manager.run(&a, WAIT_FOR_CANCEL, &MacroSnapshot::default(), false));
    manager.cancel();
    assert!(wait_until(Duration::from_secs(10), || {
        outcome.lock().unwrap().is_some()
    }));
    assert_eq!(*outcome.lock().unwrap(), Some(RunOutcome::Cancelled));
    assert!(!status_of(&manager, &a).force_stop_offered);
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);
}

#[test]
fn quit_with_cooperative_scripts_terminates_nothing() {
    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let a = fixture("host-fixture.lua");
    manager.load(&a);
    assert!(wait_settled(&manager, &a));
    assert!(manager.run(&a, WAIT_FOR_CANCEL, &MacroSnapshot::default(), false));
    assert!(manager.shutdown(2_000).is_empty());
    assert_eq!(status_of(&manager, &a).state, ScriptState::Ready);
}

#[test]
fn lua_gettext_follows_the_language() {
    let active_locale = Arc::new(Mutex::new("pl".to_owned()));

    let mut manager = AutomationManager::new(helper_path(), include_dir());
    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = Arc::clone(&logs);
    manager.set_log_hook(Arc::new(move |_path, text, _level| {
        logs_cb.lock().unwrap().push(text.to_owned());
    }));
    let locale_cb = Arc::clone(&active_locale);
    manager.set_service_handler(Some(Arc::new(move |req, reply| {
        thread_local! {
            static WORKER_I18N: std::cell::RefCell<I18n> = std::cell::RefCell::new(I18n::bundled());
        }
        let target = locale_cb.lock().unwrap().clone();
        let mut router = AutomationServiceRouter::new();
        router.set_translation(|source| {
            WORKER_I18N.with(|cell| {
                let mut i18n = cell.borrow_mut();
                if i18n.locale() != target {
                    let _ = i18n.set_language(&target);
                }
                i18n.gettext(source).into_owned()
            })
        });
        router.handle(&req, Box::new(reply));
    })));

    let script = fixture("gettext.lua");
    manager.load(&script);
    assert!(wait_settled(&manager, &script));
    let loaded_pl = status_of(&manager, &script);
    assert_eq!(loaded_pl.state, ScriptState::Ready);
    assert_eq!(loaded_pl.info.name, "Pasek szukania");
    assert_eq!(loaded_pl.info.macros[0].name, "Pasek szukania");

    logs.lock().unwrap().clear();
    assert!(manager.run(&script, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(15), || !manager.busy()));
    let pl_log = logs.lock().unwrap().join("");
    assert!(
        pl_log.contains("Pasek szukania|Pasek szukania|no such key|%d element|12|"),
        "{pl_log}"
    );
    assert!(pl_log.contains("3 element"), "{pl_log}");
    assert!(pl_log.ends_with("6|Search0"), "{pl_log}");

    *active_locale.lock().unwrap() = "en".to_owned();
    logs.lock().unwrap().clear();
    assert!(manager.run(&script, 0, &MacroSnapshot::default(), false));
    assert!(wait_until(Duration::from_secs(15), || !manager.busy()));
    let en_log = logs.lock().unwrap().join("");
    assert!(
        en_log.contains("Pasek szukania|Search bar|no such key|%d element|12|"),
        "{en_log}"
    );
    assert_eq!(status_of(&manager, &script).info.name, "Pasek szukania");

    assert!(manager.reload(&script));
    assert!(wait_settled(&manager, &script));
    let reloaded = status_of(&manager, &script);
    assert_eq!(reloaded.state, ScriptState::Ready);
    assert_eq!(reloaded.info.name, "Search bar");
    assert_eq!(reloaded.info.macros[0].name, "Search bar");

    *active_locale.lock().unwrap() = "th-TH".to_owned();
    let fsp = repo_root()
        .join("Automation/automation/Autoload/fsp-to-pos.lua")
        .to_string_lossy()
        .into_owned();
    manager.load(&fsp);
    assert!(wait_settled(&manager, &fsp));
    let loaded_th = status_of(&manager, &fsp);
    assert_eq!(loaded_th.state, ScriptState::Ready);
    let has_thai = |s: &str| s.chars().any(|c| ('\u{0E00}'..='\u{0E7F}').contains(&c));
    assert!(has_thai(&loaded_th.info.name), "{}", loaded_th.info.name);
    assert!(
        has_thai(&loaded_th.info.macros[0].name),
        "{}",
        loaded_th.info.macros[0].name
    );

    *active_locale.lock().unwrap() = "en".to_owned();
    assert!(manager.reload(&fsp));
    assert!(wait_settled(&manager, &fsp));
    let loaded_en = status_of(&manager, &fsp);
    assert_eq!(loaded_en.state, ScriptState::Ready);
    assert_eq!(loaded_en.info.name, "Letter spacing to positioned clusters");
    assert_eq!(
        loaded_en.info.macros[0].name,
        "Letter spacing to positioned clusters…"
    );
    assert!(!has_thai(&loaded_en.info.name));
    assert!(!has_thai(&loaded_en.info.macros[0].name));
}

#[test]
fn macro_executor_runs_macro_caches_host_evicts_on_edit_and_applies_karaoke_template() {
    use hikari_ass::load_ass;
    use hikari_automation::{AutomationMacroExecutor, MacroSelector};
    use hikari_document::{DocumentSession, SubtitleDocument};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let measure_calls = Arc::new(AtomicUsize::new(0));
    let executor = AutomationMacroExecutor::new(helper_path(), include_dir()).with_text_measure(
        Some(Arc::new(FixedMeasure {
            calls: Arc::clone(&measure_calls),
        })),
    );

    let dir = temp_dir("macro-executor");
    let macro_script = dir.join("touch_all.lua");
    std::fs::write(
        &macro_script,
        concat!(
            "script_name = 'Touch All'\n",
            "local function run(subs)\n",
            "  for i = 1, #subs do\n",
            "    local line = subs[i]\n",
            "    if line.class == 'dialogue' and not line.comment then\n",
            "      line.text = '[v1]' .. line.text\n",
            "      subs[i] = line\n",
            "    end\n",
            "  end\n",
            "end\n",
            "aegisub.register_macro('Touch All', '', run)\n",
        ),
    )
    .unwrap();

    let ass = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n",
        "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, ",
        "OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, ",
        "Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Line one\n",
        "Dialogue: 0,0:00:02.00,0:00:04.00,Default,,0,0,0,,Line two\n",
    );
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(ass.as_bytes()).document),
        false,
    );

    let first = executor
        .run_macro(
            &macro_script,
            MacroSelector::Name("Touch All"),
            &mut session,
        )
        .expect("first macro run");
    assert_eq!(first.macro_name, "Touch All");
    assert_eq!(first.lines_before, 2);
    assert_eq!(first.lines_after, 2);
    assert_eq!(executor.cached_host_count(), 1);
    let texts: Vec<String> = session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect();
    assert_eq!(texts, vec!["[v1]Line one", "[v1]Line two"]);
    assert!(session.undo());
    let undone: Vec<String> = session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect();
    assert_eq!(undone, vec!["Line one", "Line two"]);

    std::fs::write(
        &macro_script,
        concat!(
            "script_name = 'Touch All'\n",
            "local function run(subs)\n",
            "  for i = 1, #subs do\n",
            "    local line = subs[i]\n",
            "    if line.class == 'dialogue' and not line.comment then\n",
            "      line.text = '[v2-updated]' .. line.text\n",
            "      subs[i] = line\n",
            "    end\n",
            "  end\n",
            "end\n",
            "aegisub.register_macro('Touch All', '', run)\n",
        ),
    )
    .unwrap();
    let second = executor
        .run_macro(&macro_script, MacroSelector::First, &mut session)
        .expect("reloaded macro run after file length change");
    assert_eq!(second.lines_after, 2);
    assert_eq!(executor.cached_host_count(), 1);
    let updated: Vec<String> = session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect();
    assert_eq!(
        updated,
        vec!["[v2-updated]Line one", "[v2-updated]Line two"]
    );

    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let templater = repo_root.join("tests/backends/karaoke-corpus/kara-templater-hikari.lua");
    let ke4_bytes = std::fs::read(repo_root.join("tests/backends/karaoke-corpus/ke4.ass")).unwrap();
    let mut karaoke_session =
        DocumentSession::new(SubtitleDocument::new(load_ass(&ke4_bytes).document), false);

    let kara_summary = executor
        .apply_karaoke_template(&templater, &mut karaoke_session)
        .expect("kara-templater on ke4.ass");
    assert!(
        kara_summary.generated_fx_lines > 0,
        "expected generated fx lines from ke4.ass"
    );
    assert!(kara_summary.lines_after > kara_summary.lines_before);
    assert!(
        measure_calls.load(Ordering::Relaxed) > 0,
        "expected aegisub.text_extents calls via TextMeasurePort"
    );
    assert_eq!(executor.cached_host_count(), 2);

    let repeat = executor
        .apply_karaoke_template(&templater, &mut karaoke_session)
        .expect("second cached kara-templater run");
    assert_eq!(repeat.generated_fx_lines, kara_summary.generated_fx_lines);
    assert_eq!(executor.cached_host_count(), 2);

    executor.shutdown();
    assert_eq!(executor.cached_host_count(), 0);
}

#[test]
fn automation_workflow_runs_bundled_macro_dialog_cancel_and_helper_loss() {
    use hikari_ass::load_ass;
    use hikari_automation::{
        AegisubFrameTimes, MacroMediaPort, ProjectProperties, VideoFrame, VideoSize,
        apply_macro_result, snapshot_for_macro,
    };
    use hikari_document::{DocumentSession, Selection, SubtitleDocument};
    use hikari_lua_protocol::{DialogResult, DialogValue};
    use std::collections::BTreeSet;
    use std::sync::mpsc;

    struct WorkflowGuard(AutomationManager);
    impl Drop for WorkflowGuard {
        fn drop(&mut self) {
            let _ = self.0.shutdown(2_000);
        }
    }

    struct FixedVideoMedia {
        times: AegisubFrameTimes,
    }

    impl MacroMediaPort for FixedVideoMedia {
        fn frame_from_ms(&self, ms: i64) -> Option<i64> {
            Some(self.times.frame_from_ms(ms))
        }
        fn ms_from_frame(&self, frame: i64) -> Option<i64> {
            Some(self.times.ms_from_frame(frame))
        }
        fn frame_times(&self) -> Option<AegisubFrameTimes> {
            Some(self.times.clone())
        }
        fn video_size(&self) -> Option<VideoSize> {
            Some(VideoSize {
                width: 320,
                height: 240,
                ar_x: 4,
                ar_y: 3,
            })
        }
        fn keyframes(&self) -> Option<Vec<i64>> {
            Some(vec![0, 24])
        }
        fn frame(
            &mut self,
            _frame: i64,
            _with_subtitles: bool,
            reply: Box<dyn FnOnce(Option<VideoFrame>)>,
        ) {
            reply(Some(VideoFrame {
                width: 320,
                height: 240,
                bgra: vec![0u8; 320 * 240 * 4],
            }));
        }
        fn audio_selection(&self) -> Option<(i64, i64)> {
            None
        }
        fn project(&self) -> Option<ProjectProperties> {
            None
        }
        fn file_name(&self) -> Option<String> {
            Some("ep1.ass".to_owned())
        }
    }

    let ass = concat!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 320\nPlayResY: 240\n\n",
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Gate\n",
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Door\n",
    );
    let mut session = DocumentSession::new(
        SubtitleDocument::new(load_ass(ass.as_bytes()).document),
        false,
    );
    let first_id = session.document().lines().next().expect("first line").id;
    session.set_selection(Selection {
        active: Some(first_id),
        selected: BTreeSet::from([first_id]),
        anchor: Some(first_id),
        extent: None,
    });
    let initial_history = session.history_steps().len();

    let mut guard = WorkflowGuard(AutomationManager::new(helper_path(), include_dir()));
    let (done_tx, done_rx) = mpsc::channel::<(String, RunOutcome, String)>();
    guard
        .0
        .set_run_finished_hook(Arc::new(move |path, outcome, msg| {
            let _ = done_tx.send((path.to_owned(), outcome, msg.to_owned()));
        }));

    let (observer_tx, observer_rx) = mpsc::channel::<()>();
    guard.0.set_observer(Arc::new(move || {
        let _ = observer_tx.send(());
    }));

    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let logs_cb = Arc::clone(&logs);
    guard.0.set_log_hook(Arc::new(move |_path, text, _level| {
        logs_cb.lock().unwrap().push(text.to_owned());
    }));

    let (dialog_tx, dialog_rx) = mpsc::channel::<usize>();
    guard.0.set_dialog_handler(Some(Arc::new(move |req, reply| {
        let _ = dialog_tx.send(req.controls.len());
        let values: Vec<DialogValue> = req
            .controls
            .iter()
            .map(|c| match c.kind.as_str() {
                "edit" => DialogValue::Text(c.text.clone()),
                _ => DialogValue::None,
            })
            .collect();
        reply(DialogResult { pressed: 0, values });
    })));

    let times = AegisubFrameTimes::from_frame_starts((0..60).map(|f| (f * 1001) / 24).collect())
        .expect("24000/1001 fps frame times");
    assert_eq!(times.frame_from_ms(1001), 24);
    guard
        .0
        .set_service_handler(Some(Arc::new(move |req, reply| {
            let mut media = FixedVideoMedia {
                times: times.clone(),
            };
            let mut router = AutomationServiceRouter::new();
            router.set_media(Some(&mut media));
            router.handle(&req, Box::new(reply));
        })));

    let edgeblur = edgeblur_script();
    let shell_fixture = fixture("shell-fixture.lua");
    guard.0.load(&edgeblur);
    guard.0.load(&shell_fixture);
    assert!(wait_settled(&guard.0, &edgeblur));
    assert!(wait_settled(&guard.0, &shell_fixture));
    assert_eq!(status_of(&guard.0, &edgeblur).state, ScriptState::Ready);
    assert_eq!(
        status_of(&guard.0, &shell_fixture).state,
        ScriptState::Ready
    );

    let first_text = |s: &DocumentSession| {
        String::from_utf8_lossy(&s.document().lines().next().expect("line").text).into_owned()
    };

    let snap1 = snapshot_for_macro(&mut session).expect("snapshot 1");
    assert!(guard.0.run(&edgeblur, 0, &snap1, false));
    let (_, outcome1, _) = done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("edgeblur completion");
    assert_eq!(outcome1, RunOutcome::Ok);
    let res1 = guard
        .0
        .host(&edgeblur)
        .expect("edgeblur host")
        .last_result()
        .expect("edgeblur result");
    apply_macro_result(&mut session, &snap1, &res1, "Add edgeblur", "").expect("apply edgeblur");
    assert_eq!(first_text(&session), r"{\be1}Gate");
    assert_eq!(session.history_steps().len(), initial_history + 1);

    let snap2 = snapshot_for_macro(&mut session).expect("snapshot 2");
    assert!(guard.0.run(&shell_fixture, 0, &snap2, false));
    let dialog_controls = dialog_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("dialog request");
    assert_eq!(dialog_controls, 2);
    let (_, outcome2, _) = done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("dialog macro completion");
    assert_eq!(outcome2, RunOutcome::Ok);
    let res2 = guard
        .0
        .host(&shell_fixture)
        .expect("shell fixture host")
        .last_result()
        .expect("dialog macro result");
    apply_macro_result(&mut session, &snap2, &res2, "Prefix from dialog", "")
        .expect("apply dialog macro");
    assert_eq!(first_text(&session), r"P:{\be1}Gate");
    assert_eq!(session.history_steps().len(), initial_history + 2);
    let log_joined = logs.lock().unwrap().join("");
    assert!(
        log_joined.contains("frame 24, 320x240, video 320x240"),
        "expected video service log, got: {log_joined}"
    );

    let wait_for_progress = |mgr: &AutomationManager, rx: &mpsc::Receiver<()>| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if mgr
                .drain_events()
                .iter()
                .any(|(_, ev)| matches!(ev, hikari_automation::ScriptHostEvent::Progress(_)))
            {
                return;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for macro progress");
            let _ = rx.recv_timeout(remaining);
        }
    };

    let _ = guard.0.drain_events();
    while observer_rx.try_recv().is_ok() {}
    let snap3 = snapshot_for_macro(&mut session).expect("snapshot 3");
    assert!(guard.0.run(&shell_fixture, 1, &snap3, false));
    wait_for_progress(&guard.0, &observer_rx);
    guard.0.cancel();
    let (_, outcome3, _) = done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("cancel completion");
    assert_eq!(outcome3, RunOutcome::Cancelled);
    assert_eq!(first_text(&session), r"P:{\be1}Gate");
    assert_eq!(session.history_steps().len(), initial_history + 2);

    let _ = guard.0.drain_events();
    while observer_rx.try_recv().is_ok() {}
    let snap4 = snapshot_for_macro(&mut session).expect("snapshot 4");
    assert!(guard.0.run(&shell_fixture, 1, &snap4, false));
    wait_for_progress(&guard.0, &observer_rx);
    let pid = guard
        .0
        .host(&shell_fixture)
        .expect("shell fixture host")
        .process_id();
    assert!(pid > 0, "expected live helper pid");
    #[cfg(windows)]
    let kill_status = std::process::Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .status()
        .expect("spawn taskkill");
    #[cfg(not(windows))]
    let kill_status = std::process::Command::new("kill")
        .args(["-9", &pid.to_string()])
        .status()
        .expect("spawn kill");
    assert!(kill_status.success(), "kill helper pid {pid} failed");

    let (_, outcome4, _) = done_rx
        .recv_timeout(Duration::from_secs(15))
        .expect("helper loss completion");
    assert_eq!(outcome4, RunOutcome::HelperLost);
    assert_eq!(first_text(&session), r"P:{\be1}Gate");
    assert_eq!(session.history_steps().len(), initial_history + 2);
}
