mod common;

use common::{
    Harness, MACRO_SCRIPT, RunRecord, TempDir, autoload_dir, fixture, helper_path, include_dir,
    line_id, macro_session, open_session, repo_root, select_lines,
};
use hikari_automation::{
    AutomationPathContext, DialogReply, LuaScriptHost, RunOutcome, ScriptHostEvent,
    ScriptHostState, ServiceHandler, automation_folders, decode_automation_path,
    snapshot_for_macro,
};
use hikari_lua_protocol::{
    DialogRequest, HostService, HostServiceReply, MacroSnapshot, initial_dialog_result,
};
use serde_json::{Value as JsonValue, json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

fn disable_depctrl_updater(automation: &Path) {
    let config_dir = automation.join("config");
    std::fs::create_dir_all(&config_dir).expect("create config dir");
    std::fs::write(
        config_dir.join("l0.DependencyControl.json"),
        r#"{"config":{"updaterEnabled":false}}"#,
    )
    .expect("write depctrl config");
}

fn make_automation_dir(root: &Path) -> PathBuf {
    let automation = root.join("Automation");
    for sub in ["log", "autosave", "temp"] {
        std::fs::create_dir_all(automation.join(sub)).expect("create automation subdir");
    }
    disable_depctrl_updater(&automation);
    automation
}

fn load_with_env(
    script: impl Into<String>,
    services: Option<ServiceHandler>,
    include: String,
    compile_cache: String,
    extra_env: Vec<(String, String)>,
) -> Harness {
    let host = LuaScriptHost::new(helper_path(), script, include, 3);
    host.set_service_handler(services);
    host.set_compile_cache(compile_cache);
    host.set_extra_env(extra_env);
    let rec = Arc::new(Mutex::new(RunRecord::default()));
    let rec_cb = Arc::clone(&rec);
    host.set_listener(Arc::new(move |ev| {
        let mut r = rec_cb.lock().unwrap_or_else(|e| e.into_inner());
        match ev {
            ScriptHostEvent::Logged { text, .. } => r.log.push(text),
            ScriptHostEvent::Task(t) => r.tasks.push(t),
            ScriptHostEvent::Progress(p) => r.progress.push(p),
            ScriptHostEvent::DialogWithdrawn => r.withdrawn += 1,
            ScriptHostEvent::ServicesWithdrawn => r.services_withdrawn += 1,
            ScriptHostEvent::CheckFinished => r.checks_finished += 1,
            ScriptHostEvent::Unavailable(reason) => r.unavailable = Some(reason),
            ScriptHostEvent::Finished { outcome, message } => {
                r.outcome = Some(outcome);
                r.message = message;
            }
            _ => {}
        }
    }));
    host.load();
    let _ = host.wait_loaded(Duration::from_secs(30));
    Harness { host, rec }
}

fn decode_path_service(paths: AutomationPathContext) -> ServiceHandler {
    Arc::new(move |r, reply| {
        if r.service != HostService::DecodePath {
            reply(HostServiceReply::unavailable());
            return;
        }
        let mut out = HostServiceReply::ok();
        out.strings = vec![decode_automation_path(&r.strings[0], &paths)];
        reply(out);
    })
}

fn autoload_scripts() -> Vec<String> {
    let mut files: Vec<String> = std::fs::read_dir(autoload_dir())
        .expect("read autoload dir")
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_file()).unwrap_or(false))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| name.ends_with(".lua") || name.ends_with(".moon"))
        .collect();
    files.sort();
    files
}

fn clean_slashes(path: &str) -> String {
    let norm = path.replace('\\', "/");
    let mut parts: Vec<&str> = Vec::new();
    let leading_slash = norm.starts_with('/');
    for seg in norm.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            s => parts.push(s),
        }
    }
    let joined = parts.join("/");
    if leading_slash {
        format!("/{joined}")
    } else {
        joined
    }
}

fn sha1_hex(data: &[u8]) -> String {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.as_chunks::<64>().0 {
        let mut w = [0u32; 80];
        for (i, &word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }
    format!("{h0:08x}{h1:08x}{h2:08x}{h3:08x}{h4:08x}")
}

struct FeedServer {
    port: u16,
    files: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}

impl FeedServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind feed server");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("local_addr").port();
        let files: Arc<Mutex<BTreeMap<String, Vec<u8>>>> = Arc::new(Mutex::new(BTreeMap::new()));
        let stop = Arc::new(AtomicBool::new(false));

        let files_bg = Arc::clone(&files);
        let stop_bg = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
                        let mut req = Vec::new();
                        let mut buf = [0u8; 1024];
                        while req.len() < 16 * 1024 {
                            match stream.read(&mut buf) {
                                Ok(0) | Err(_) => break,
                                Ok(n) => {
                                    req.extend_from_slice(&buf[..n]);
                                    if req.windows(4).any(|w| w == b"\r\n\r\n") {
                                        break;
                                    }
                                }
                            }
                        }
                        let req_str = String::from_utf8_lossy(&req);
                        let path = req_str
                            .lines()
                            .next()
                            .and_then(|line| line.split_whitespace().nth(1))
                            .unwrap_or("");
                        let found = files_bg
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .get(path)
                            .cloned();
                        let (status, body) = match found {
                            Some(b) => ("200 OK", b),
                            None => ("404 Not Found", b"not found".to_vec()),
                        };
                        let header = format!(
                            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(&body);
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            port,
            files,
            stop,
            thread: Some(thread),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn set_file(&self, path: impl Into<String>, body: Vec<u8>) {
        self.files
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(path.into(), body);
    }

    fn remove_file(&self, path: &str) {
        self.files
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(path);
    }
}

impl Drop for FeedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn collect_ass_blocks(dir: &Path, out: &mut BTreeSet<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_ass_blocks(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("ass")
            && let Ok(bytes) = std::fs::read(&path)
        {
            let text = String::from_utf8_lossy(&bytes);
            let mut pos = 0usize;
            while let Some(rel) = text[pos..].find('{') {
                let start = pos + rel;
                let Some(end_rel) = text[start + 1..].find('}') else {
                    break;
                };
                let end = start + 1 + end_rel;
                if end > start + 1 && end - start < 512 {
                    out.insert(text[start + 1..end].to_owned());
                }
                pos = end + 1;
            }
        }
    }
}

// parity: LuaHelper.SubInspectorMeasuresARenderedLine
#[test]
fn sub_inspector_measures_a_rendered_line() {
    let mut session = macro_session();
    let first = line_id(&session, 0);
    session.set_selection(select_lines(first, &[first]));
    let h = Harness::load_with(
        fixture("subinspector.lua"),
        Some(Arc::new(|r, reply| {
            if r.service == HostService::DecodePath {
                let mut out = HostServiceReply::ok();
                out.strings = vec![r.strings[0].clone()];
                reply(out);
            } else {
                reply(HostServiceReply::unavailable());
            }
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
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot_timeout("Bounds", &snapshot, false, Duration::from_secs(30)));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["1,true,true"]);
}

// parity: LuaHelper.BundledScriptsLoadUnchanged
#[test]
fn bundled_scripts_load_unchanged() {
    let files = autoload_scripts();
    assert!(!files.is_empty());
    let app = TempDir::new("bundled-scripts");
    let automation = make_automation_dir(app.path());
    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        dictionary_dir: app.join("Dictionary").to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };

    let mut results: BTreeMap<String, (ScriptHostState, Vec<String>, String)> = BTreeMap::new();
    for file in &files {
        let h = Harness::load_with(
            autoload_dir().join(file).to_string_lossy().into_owned(),
            Some(decode_path_service(paths.clone())),
            include_dir(),
            String::new(),
        );
        let macros: Vec<String> = h
            .host
            .info()
            .macros
            .iter()
            .map(|m| m.name.clone())
            .collect();
        results.insert(file.clone(), (h.host.state(), macros, h.host.last_error()));
    }

    for first_party in [
        "macro-1-edgeblur.lua",
        "macro-2-mkfullwitdh.lua",
        "strip-tags.lua",
        "cleantags-autoload.lua",
        "karaoke-auto-leadin.lua",
        "select-overlaps.moon",
        "BezierToText.lua",
        "gradient-factory.lua",
        "skew gradient.lua",
        "fsp-to-pos.lua",
        "a-mo.Aegisub-Motion.moon",
        "l0.DependencyControl.Toolbox.moon",
    ] {
        let (state, macros, err) = results
            .get(first_party)
            .unwrap_or_else(|| panic!("missing bundled script {first_party}"));
        assert_eq!(*state, ScriptHostState::Ready, "{first_party}: {err}");
        assert!(!macros.is_empty(), "{first_party} registered no macros");
    }
}

// parity: LuaHelper.AssFoundationDefaultsBelongToTheirLineAndDocument
#[test]
fn ass_foundation_defaults_belong_to_their_line_and_document() {
    let work = TempDir::new("assf-defaults");
    let automation = make_automation_dir(work.path());
    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let h = Harness::load_with(
        fixture("assf-default-tags.lua"),
        Some(decode_path_service(paths)),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let styles = &MACRO_SCRIPT[MACRO_SCRIPT.find("[V4+ Styles]").unwrap()..];
    let styles_and_format = &styles[..styles.find("Dialogue:").unwrap()];

    let defaults = |res_x: i32, res_y: i32| -> Vec<String> {
        let script = format!(
            "[Script Info]\nScriptType: v4.00+\nPlayResX: {res_x}\nPlayResY: {res_y}\n\n\
             {styles_and_format}\
             Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
             Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,100,,two\n\
             Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{{\\an7}}three\n"
        );
        let mut session = open_session(&script);
        let l1 = line_id(&session, 0);
        let l2 = line_id(&session, 1);
        let l3 = line_id(&session, 2);
        session.set_selection(select_lines(l1, &[l1, l2, l3]));
        let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
        assert!(h.run_snapshot_timeout("Defaults", &snapshot, false, Duration::from_secs(30)));
        assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
        let mut by_line = h.logs();
        by_line.sort();
        by_line
    };

    assert_eq!(
        defaults(1280, 720),
        vec![
            "one 640,710 clip 1280,720",
            "three 10,10 clip 1280,720",
            "two 640,620 clip 1280,720",
        ]
    );
    assert_eq!(
        defaults(640, 360),
        vec![
            "one 320,350 clip 640,360",
            "three 10,10 clip 640,360",
            "two 320,260 clip 640,360",
        ]
    );
}

// parity: LuaHelper.DependencyControlLoadsWhileTheScriptLoads
#[test]
fn dependency_control_loads_while_the_script_loads() {
    let work = TempDir::new("depctrl-load");
    let automation = make_automation_dir(work.path());
    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let cache = TempDir::new("depctrl-cache");
    let cache_dir = cache.path().to_string_lossy().into_owned();

    let load_with_paths = |decoded_count: Option<Arc<AtomicUsize>>| {
        let p = paths.clone();
        let services: ServiceHandler = Arc::new(move |r, reply| {
            if r.service != HostService::DecodePath {
                reply(HostServiceReply::unavailable());
                return;
            }
            if let Some(counter) = &decoded_count {
                counter.fetch_add(1, Ordering::Relaxed);
            }
            let mut out = HostServiceReply::ok();
            out.strings = vec![decode_automation_path(&r.strings[0], &p)];
            reply(out);
        });
        Harness::load_with(
            fixture("depctrl-load.lua"),
            Some(services),
            include_dir(),
            cache_dir.clone(),
        )
    };

    let mut compiled_on_first_pass = 0;
    for pass in 0..2 {
        let decoded = Arc::new(AtomicUsize::new(0));
        let h = load_with_paths(Some(Arc::clone(&decoded)));
        assert_eq!(
            h.host.state(),
            ScriptHostState::Ready,
            "pass {pass}: {}",
            h.host.last_error()
        );
        assert!(decoded.load(Ordering::Relaxed) > 0, "pass {pass}");
        assert!(h.run_to_end("Show"), "pass {pass}");
        assert_eq!(h.logs(), vec!["true,table,"], "pass {pass}");
        if pass == 0 {
            compiled_on_first_pass = h.host.info().moon_compiled;
            assert!(compiled_on_first_pass > 0);
            assert_eq!(h.host.info().moon_cache_hits, 0);
        } else {
            assert_eq!(h.host.info().moon_compiled, 0);
            assert_eq!(h.host.info().moon_cache_hits, compiled_on_first_pass);
        }
    }

    let entries: Vec<PathBuf> = std::fs::read_dir(cache.path())
        .expect("read cache dir")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("compiled"))
        .collect();
    assert_eq!(entries.len() as i32, compiled_on_first_pass);
    std::fs::remove_file(&entries[0]).expect("remove cache entry");

    let reloaded = load_with_paths(None);
    assert_eq!(
        reloaded.host.state(),
        ScriptHostState::Ready,
        "{}",
        reloaded.host.last_error()
    );
    assert_eq!(reloaded.host.info().moon_compiled, 1);
    assert_eq!(
        reloaded.host.info().moon_cache_hits,
        compiled_on_first_pass - 1
    );
}

// parity: LuaHelper.DependencyControlConfigSuitsOldScriptsAndOtherWriters
#[test]
fn dependency_control_config_suits_old_scripts_and_other_writers() {
    let work = TempDir::new("depctrl-config");
    let automation = make_automation_dir(work.path());
    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let h = Harness::load_with(
        fixture("depctrl-config.lua"),
        Some(decode_path_service(paths)),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_to_end("Show"));
    assert_eq!(h.logs(), vec!["true,false"]);
    assert!(h.run_to_end("Writers"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["3,1"]);
    assert!(h.run_to_end("Migrate"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["true,1,test-2"]);
    assert!(h.run_to_end("Empty"));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs(), vec!["1,false"]);
}

// parity: LuaHelper.DependencyControlFindsTheShippedModules
#[test]
fn dependency_control_finds_the_shipped_modules() {
    let work = TempDir::new("depctrl-entry");
    let shipped = repo_root().join("Automation");
    let user = work.join("Automation");
    let paths = AutomationPathContext {
        automation_dir: shipped.to_string_lossy().into_owned(),
        user_automation_dir: user.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let folders = automation_folders(
        &paths.automation_dir,
        &paths.user_automation_dir,
        paths.windows,
    );
    for dir in &folders.made {
        std::fs::create_dir_all(dir).expect("create automation folder");
    }
    let include = folders.include.join("\n");
    disable_depctrl_updater(&user);

    let h = Harness::load_with(
        fixture("depctrl-entry.lua"),
        Some(decode_path_service(paths)),
        include,
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );

    let found = || -> (String, String) {
        assert!(h.run_to_end("Find"));
        let logs = h.logs();
        assert_eq!(logs.len(), 1);
        let (flag, rest) = logs[0].split_once(',').expect("comma in Find log");
        (flag.to_owned(), clean_slashes(rest))
    };

    let shipped_mod = shipped.join("automation/Include/l0/Functional.moon");
    assert_eq!(
        found(),
        (
            "false".to_owned(),
            clean_slashes(&shipped_mod.to_string_lossy())
        )
    );

    let user_copy = user.join("automation/include/l0/Functional.moon");
    std::fs::create_dir_all(user_copy.parent().unwrap()).expect("create user l0 dir");
    std::fs::copy(&shipped_mod, &user_copy).expect("copy Functional.moon");
    assert_eq!(
        found(),
        (
            "true".to_owned(),
            clean_slashes(&user_copy.to_string_lossy())
        )
    );
}

// parity: LuaHelper.DependencyControlInstallsAndUpdatesFromAFeed
#[test]
fn dependency_control_installs_and_updates_from_a_feed() {
    let server = FeedServer::start();
    let feed = server.url("/feed.json");
    let other = server.url("/other.json");

    let module_bytes = |version: &str| -> Vec<u8> {
        format!(
            "local DepCtrl = require(\"l0.DependencyControl\")\n\
             local version = DepCtrl{{name = \"Greeter\", version = \"{version}\", \
             moduleName = \"test.Greeter\", feed = \"{feed}\"}}\n\
             return version:register({{version = version, greet = function() \
             return \"hello {version}\" end}})\n"
        )
        .into_bytes()
    };

    let publish = |version: &str, feed_path: &str| {
        let mod_path = format!("/Greeter-{version}.lua");
        let bytes = module_bytes(version);
        let hash = sha1_hex(&bytes);
        server.set_file(&mod_path, bytes);
        let feed_json = json!({
            "dependencyControlFeedFormatVersion": "0.4.0",
            "name": "test feed",
            "modules": {
                "test.Greeter": {
                    "name": "Greeter",
                    "author": "test",
                    "channels": {
                        "stable": {
                            "version": version,
                            "released": "2026-10-27",
                            "default": true,
                            "files": [{
                                "name": ".lua",
                                "url": server.url(&mod_path),
                                "sha1": hash,
                            }]
                        }
                    }
                }
            }
        });
        server.set_file(feed_path, serde_json::to_vec(&feed_json).unwrap());
    };

    let work = TempDir::new("depctrl-feed");
    let shipped = repo_root().join("Automation");
    let user = work.join("Automation");
    let paths = AutomationPathContext {
        automation_dir: shipped.to_string_lossy().into_owned(),
        user_automation_dir: user.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let folders = automation_folders(
        &paths.automation_dir,
        &paths.user_automation_dir,
        paths.windows,
    );
    for dir in &folders.made {
        std::fs::create_dir_all(dir).expect("create automation folder");
    }
    let include = folders.include.join("\n");

    let config_dir = user.join("config");
    std::fs::create_dir_all(&config_dir).expect("create config dir");
    let config_json = json!({
        "config": {
            "updates": {
                "mode": "dependency-resolution",
                "blockPrivateHosts": false
            },
            "feeds": {
                "trustedFeeds": [feed, other],
                "cacheMaxAge": 0,
                "feedFetchTimeout": 5
            }
        }
    });
    std::fs::write(
        config_dir.join("l0.DependencyControl.json"),
        serde_json::to_vec(&config_json).unwrap(),
    )
    .expect("write depctrl config");

    let installed_path = user.join("automation/include/test/Greeter.lua");

    publish("1.0.0", "/other.json");
    let h = load_with_env(
        fixture("depctrl-feed.lua"),
        Some(decode_path_service(paths.clone())),
        include.clone(),
        String::new(),
        vec![
            ("HIKARI_TEST_FEED".to_owned(), server.url("/gone.json")),
            ("HIKARI_TEST_VERSION".to_owned(), "1.1.0".to_owned()),
            ("HIKARI_TEST_ADD_FEED".to_owned(), other.clone()),
        ],
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    let asked = Arc::new(Mutex::new(String::new()));
    let asked_cb = Arc::clone(&asked);
    h.host.set_dialog_handler(Some(Arc::new(
        move |req: DialogRequest, reply: DialogReply| {
            let label = req
                .controls
                .first()
                .map(|c| c.label.clone())
                .unwrap_or_default();
            *asked_cb.lock().unwrap() = label;
            let mut result = initial_dialog_result(&req);
            result.pressed = -1;
            reply(result);
        },
    )));
    assert!(h.run_snapshot_timeout(
        "Install",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(60)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let asked_text = asked.lock().unwrap().clone();
    assert!(asked_text.contains(&other), "asked={asked_text:?}");
    let logs = h.logs();
    assert!(!logs.is_empty());
    assert!(logs.last().unwrap().starts_with("-16,"), "{logs:?}");
    assert!(!installed_path.exists());
    server.remove_file("/other.json");

    publish("1.0.0", "/feed.json");
    let h = load_with_env(
        fixture("depctrl-feed.lua"),
        Some(decode_path_service(paths.clone())),
        include.clone(),
        String::new(),
        vec![
            ("HIKARI_TEST_FEED".to_owned(), feed.clone()),
            ("HIKARI_TEST_VERSION".to_owned(), "1.1.0".to_owned()),
        ],
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_snapshot_timeout(
        "Install",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(60)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs().last().map(String::as_str), Some("1,1.0.0"));
    assert_eq!(
        std::fs::read(&installed_path).expect("read Greeter 1.0.0"),
        module_bytes("1.0.0")
    );

    assert!(h.run_snapshot_timeout(
        "Direct",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(60)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(h.logs().last().map(String::as_str), Some("test feed"));

    publish("1.1.0", "/feed.json");
    assert!(h.run_snapshot_timeout(
        "Update",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(60)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    assert_eq!(
        h.logs().last().map(String::as_str),
        Some("1,1.1.0,hello 1.1.0")
    );
    assert_eq!(
        std::fs::read(&installed_path).expect("read Greeter 1.1.0"),
        module_bytes("1.1.0")
    );

    server.remove_file("/feed.json");
    publish("1.2.0", "/other.json");
    let h = load_with_env(
        fixture("depctrl-feed.lua"),
        Some(decode_path_service(paths)),
        include,
        String::new(),
        vec![
            ("HIKARI_TEST_FEED".to_owned(), feed.clone()),
            ("HIKARI_TEST_VERSION".to_owned(), "1.2.0".to_owned()),
            ("HIKARI_TEST_ADD_FEED".to_owned(), other),
        ],
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_snapshot_timeout(
        "Update",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(60)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let last = h.logs().last().cloned().unwrap_or_default();
    assert!(
        last.starts_with("-6,") && last.ends_with(",hello 1.1.0"),
        "{last:?}"
    );
    assert_eq!(
        std::fs::read(&installed_path).expect("read Greeter unchanged"),
        module_bytes("1.1.0")
    );
}

// parity: LuaHelper.CaptureProbeCorpusRunsInThisHost
#[test]
fn capture_probe_corpus_runs_in_this_host() {
    let files = autoload_scripts();
    assert!(!files.is_empty());
    let work = TempDir::new("capture-probe");
    let list_path = work.join("corpus.txt");
    let output_path = work.join("capture.jsonl");
    let mut list_content = String::new();
    for file in &files {
        list_content.push_str(&autoload_dir().join(file).to_string_lossy());
        list_content.push('\n');
    }
    std::fs::write(&list_path, list_content).expect("write corpus.txt");

    let automation = make_automation_dir(work.path());
    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        dictionary_dir: work.join("Dictionary").to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };

    let probe_path = repo_root().join("tests/fixtures/legacy-cases/automation/capture-probe.lua");
    let h = load_with_env(
        probe_path.to_string_lossy().into_owned(),
        Some(decode_path_service(paths)),
        include_dir(),
        String::new(),
        vec![
            (
                "HIKARI_CAPTURE_OUT".to_owned(),
                output_path.to_string_lossy().into_owned(),
            ),
            (
                "HIKARI_CAPTURE_CORPUS".to_owned(),
                list_path.to_string_lossy().into_owned(),
            ),
            ("HIKARI_CAPTURE_AT_LOAD".to_owned(), "1".to_owned()),
        ],
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_snapshot_timeout(
        "Capture 10 corpus",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(60)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());

    let raw = std::fs::read_to_string(&output_path).expect("read capture.jsonl");
    let mut lines = raw.lines();
    let at_load: JsonValue = serde_json::from_str(lines.next().expect("atLoad")).unwrap();
    let in_macro: JsonValue = serde_json::from_str(lines.next().expect("inMacro")).unwrap();
    for record in [&at_load, &in_macro] {
        assert_eq!(record["case"].as_str(), Some("corpus"));
        assert!(record.get("error").is_none(), "{record}");
    }
    let scripts = in_macro["scripts"].as_array().expect("scripts array");
    assert_eq!(scripts.len(), files.len());
    for script in scripts {
        let file = script["file"].as_str().unwrap_or("");
        assert_eq!(
            script["loaded"].as_bool(),
            Some(true),
            "{file}: {}",
            script["error"]
        );
        assert!(
            !script["registrations"]
                .as_array()
                .map(|a| a.is_empty())
                .unwrap_or(true),
            "{file} registered nothing"
        );
    }
    assert_eq!(
        at_load["modules"]["l0.DependencyControl"]["ok"].as_bool(),
        Some(true),
        "{at_load}"
    );
    for module in [
        "aegisub.re",
        "aegisub.unicode",
        "lfs",
        "lpeg",
        "luabins",
        "ffi",
    ] {
        assert_eq!(
            in_macro["modules"][module]["ok"].as_bool(),
            Some(true),
            "module {module}"
        );
    }
}

// parity: LuaHelper.AssFoundationTagLookupParityAndCost
#[test]
fn ass_foundation_tag_lookup_parity_and_cost() {
    let work = TempDir::new("assf-tag-lookup");
    let automation = make_automation_dir(work.path());

    let mut blocks = BTreeSet::new();
    collect_ass_blocks(&repo_root().join("tests/fixtures"), &mut blocks);
    assert!(blocks.len() > 20);
    let mut corpus_text = String::new();
    for b in &blocks {
        corpus_text.push_str(b);
        corpus_text.push('\n');
    }
    std::fs::write(work.join("corpus.txt"), corpus_text).expect("write corpus.txt");

    let script_path = work.join("assf-tag-lookup.lua");
    std::fs::write(
        &script_path,
        r#"
script_name = "ASSF tag lookup test"
aegisub.register_macro("Test", "", function()
    local ASS = require("l0.ASSFoundation")
    local re = require("aegisub.re")
    local tagMatch = re.compile("\\\\[^\\\\\\(]+(?:\\([^\\)]+\\)?[^\\\\]*)?")

    local function refLookup(raw)
        local s = raw:gsub("%(([^)]*)%)?", "(%1)")
        local matches = 0
        local hitTag, hitSig, hitStart, hitEnd, hitRaw
        for _, tag in pairs(ASS.tagMap) do
            for name, sig in pairs(tag.signatures) do
                if sig.pattern then
                    local res = {s:find(sig.pattern)}
                    if #res > 0 then
                        matches = matches + 1
                        local st, en = table.remove(res, 1), table.remove(res, 1)
                        hitTag, hitSig, hitStart, hitEnd, hitRaw = tag, name, st, en, res
                    end
                end
            end
        end
        assert(matches <= 1, "pattern overlap on: " .. raw)
        if hitTag then
            hitTag.props.signature = hitSig
            return hitTag.type({raw = hitRaw, tagProps = hitTag.props}), hitStart, hitEnd
        end
        local tagType = ASS.tagMap[s:sub(1, 1) == "\\" and "unknown" or "junk"]
        return ASS.Tag.Unknown({s, tagProps = tagType.props}), 1, #s
    end

    local cases = {
        "\\fscx120.5", "\\fscy80", "\\an5", "\\fr15", "\\frz-15.5", "\\fry-10", "\\frx10",
        "\\bord2.5", "\\xbord1", "\\ybord2", "\\shad3", "\\xshad-1", "\\yshad2",
        "\\r", "\\rAlt", "\\alpha&H80&", "\\alpha&H80", "\\1a&H80&", "\\2a&H80&", "\\3a&H80&", "\\4a&H80&",
        "\\1c&H112233&", "\\1c&H00112233", "\\c&H112233&", "\\2c&H112233&", "\\3c&H112233&", "\\4c&H112233&",
        "\\clip(m 0 0 l 10 0 10 10)", "\\clip(2,m 0 0 l 10 0 10 10)", "\\clip(0,0,10,10)",
        "\\iclip(m 0 0 l 10 0 10 10)", "\\iclip(2,m 0 0 l 10 0 10 10)", "\\iclip(0,0,10,10)",
        "\\p1", "\\be2", "\\blur1.5", "\\fax0.2", "\\fay-0.2", "\\b1", "\\b700",
        "\\i1", "\\i0", "\\u1", "\\s1", "\\fsp2.5", "\\fs36", "\\fnArial",
        "\\k50", "\\kf50", "\\K50", "\\ko50", "\\pos(100,200)", "\\pos(10,20",
        "\\move(1,2,3,4)", "\\move(1,2,3,4,5,6)", "\\org(100,200)", "\\q2",
        "\\fad(100,200)", "\\fade(0,128,255,0,100,200,300)",
        "\\t(\\fs20)", "\\t(1.5,\\fs20)", "\\t(0,500,\\fs20)", "\\t(0,500,1.5,\\fs20)",
        "\\fs20junk", "\\be", "\\fs", "\\fr", "\\clip(bad)", "\\t(bad)", "\\foo123", "\\zzz", "plain junk"
    }
    local seen = {}
    for _, c in ipairs(cases) do seen[c] = true end
    local fh = assert(io.open(aegisub.decode_path("?user") .. "/../corpus.txt", "r"))
    for block in fh:lines() do
        for token in tagMatch:gfind(block) do
            if not seen[token] then
                seen[token] = true
                cases[#cases + 1] = token
            end
        end
    end
    fh:close()

    for _, raw in ipairs(cases) do
        local rTag, rStart, rEnd = refLookup(raw)
        local gTag, gStart, gEnd = ASS:getTagFromString(raw)
        assert(gTag.class == rTag.class, "class mismatch on " .. raw)
        assert(gTag.__tag.name == rTag.__tag.name, "name mismatch on " .. raw)
        assert(gTag.__tag.signature == rTag.__tag.signature, "sig mismatch on " .. raw)
        assert(gStart == rStart and gEnd == rEnd, "span mismatch on " .. raw)
        assert(gTag:getTagString() == rTag:getTagString(), "string mismatch on " .. raw)
    end

    local findCalls = 0
    local origFind = string.find
    string.find = function(...)
        findCalls = findCalls + 1
        return origFind(...)
    end
    local ok, err = pcall(function()
        for _ = 1, 4 do
            for i = 1, 50 do
                ASS:getTagFromString(cases[i])
            end
        end
    end)
    string.find = origFind
    assert(ok, err)

    ASS.tagMap.custom_test_tag = {
        overrideName = "\\zcustom",
        type = ASS.Number,
        signatures = { default = { pattern = "^\\zcustom([%d%.]+)", format = "\\zcustom%.2N" } },
        props = { name = "custom_test_tag" }
    }
    local cTag, cStart, cEnd = ASS:getTagFromString("\\zcustom42")
    ASS.tagMap.custom_test_tag = nil
    local customOk = (cTag.__tag.name == "custom_test_tag" and cTag.value == 42 and cStart == 1 and cEnd == 10) and 1 or 0

    aegisub.log("CASES=%d FIND_CALLS=%d CUSTOM_OK=%d", #cases, findCalls, customOk)
end)
"#,
    )
    .expect("write assf-tag-lookup.lua");

    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let h = Harness::load_with(
        script_path.to_string_lossy().into_owned(),
        Some(decode_path_service(paths)),
        include_dir(),
        String::new(),
    );
    assert_eq!(
        h.host.state(),
        ScriptHostState::Ready,
        "{}",
        h.host.last_error()
    );
    assert!(h.run_snapshot_timeout(
        "Test",
        &MacroSnapshot::default(),
        false,
        Duration::from_secs(30)
    ));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let summary = h.logs().join("");
    let nums: Vec<i32> = summary
        .split_whitespace()
        .filter_map(|tok| tok.split_once('=').and_then(|(_, v)| v.parse().ok()))
        .collect();
    assert_eq!(nums.len(), 3, "{summary}");
    assert!(nums[0] > 100, "cases={}", nums[0]);
    assert!(nums[1] <= 600, "find_calls={}", nums[1]);
    assert_eq!(nums[2], 1, "custom_ok={}", nums[2]);
}

// parity: LuaHelper.AssFoundationEffectiveTagsMemo
#[test]
fn ass_foundation_effective_tags_memo() {
    let work = TempDir::new("assf-eff-tags");
    let automation = make_automation_dir(work.path());
    let script_path = work.join("assf-eff-tags.lua");
    std::fs::write(
        &script_path,
        r#"
script_name = "ASSF effective tags memo test"
aegisub.register_macro("Test", "", function(subs, sel)
    local LineCollection = require("a-mo.LineCollection")
    local Line = require("a-mo.Line")
    local ASS = require("l0.ASSFoundation")
    local lines = LineCollection(subs, sel)

    local function tagListKey(tl)
        local parts = {}
        for k, v in pairs(tl.tags) do
            parts[#parts + 1] = k .. "=" .. v:getTagString()
        end
        table.sort(parts)
        local tparts = {}
        for i = 1, #tl.transforms do
            tparts[i] = tl.transforms[i]:getTagString()
        end
        local mparts = {}
        for i = 1, #tl.multiTags do
            mparts[i] = tl.multiTags[i]:getTagString()
        end
        local r = tl.reset and tl.reset:getTagString() or ""
        return table.concat(parts, ";") .. "|T:" .. table.concat(tparts, ";") .. "|M:" .. table.concat(mparts, ";") .. "|R:" .. r
    end

    local function checkParity(data, label)
        local rawText = data:getString()
        local freshLine = Line(data.line, data.line.parentCollection, { text = rawText })
        for i = 1, #data.sections do
            for _, incDef in ipairs({false, true}) do
                for _, incPrev in ipairs({false, true}) do
                    for _, copyTags in ipairs({false, true}) do
                        local got = data:getEffectiveTags(i, incDef, incPrev, copyTags)
                        local refData = ASS:parse(freshLine)
                        local exp = refData:getEffectiveTags(i, incDef, incPrev, copyTags)
                        assert(tagListKey(got) == tagListKey(exp),
                            string.format("%s sec=%d def=%s prev=%s copy=%s\ngot: %s\nexp: %s",
                                label, i, tostring(incDef), tostring(incPrev), tostring(copyTags),
                                tagListKey(got), tagListKey(exp)))
                    end
                end
            end
        end
    end

    local mergeCalls = 0
    lines:runCallback(function(_, line)
        if line.actor == "parity" then
            local data = ASS:parse(line)
            checkParity(data, "initial")

            local tl = data:getEffectiveTags(-1, false, true, false)
            local beforeKey = tagListKey(tl)
            tl.tags.fontsize = nil
            tl:filterTags("bold")
            assert(tagListKey(data:getEffectiveTags(-1, false, true, false)) == beforeKey, "caller mutated memo")

            data.sections[1].tags[1] = ASS:createTag("fontsize", 77)
            checkParity(data, "direct-replace")
            table.insert(data.sections[1].tags, ASS:createTag("blur", 3.5))
            checkParity(data, "direct-insert")
            table.remove(data.sections[1].tags)
            checkParity(data, "direct-remove")

            local alphaTag = data.sections[3].tags[1]
            alphaTag.value = 0x80
            checkParity(data, "alpha-equal")
            alphaTag.value = 0x40
            checkParity(data, "alpha-diff")

            local tr = data.sections[5].tags[1]
            table.insert(tr.tags.tags, ASS:createTag("outline", 9))
            checkParity(data, "direct-transform")

            data:insertTags(ASS:createTag("italic", 1), 1)
            checkParity(data, "insertTags")
            data:removeTags("blur")
            checkParity(data, "removeTags")
        else
            local data = ASS:parse(line)
            local origMerge = ASS.TagList.merge
            ASS.TagList.merge = function(...)
                mergeCalls = mergeCalls + 1
                return origMerge(...)
            end
            local ok, err = pcall(function()
                data:getTextExtents()
                data:getDefaultTags()
                data:getEffectiveTags(-1, true, true, false)
            end)
            ASS.TagList.merge = origMerge
            assert(ok, err)
        end
    end)

    aegisub.log("MERGE_CALLS=%d", mergeCalls)
end)
"#,
    )
    .expect("write assf-eff-tags.lua");

    let mut ass = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,\
         2,10,10,10,1\n\
         Style: Alt,Arial,32,&H0000FFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,1,\
         8,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:05.00,Default,parity,0,0,0,,{\\fs30\\an7\\pos(100,200)\\clip(m 0 0 l 10 10)}a\
         {\\alpha&H40&\\1a&H80&\\k20}b\
         {\\t(0,500,\\fs60\\1c&H112233&)}c\
         {\\fs50\\rAlt\\bord3}d\n\
         Dialogue: 0,0:00:00.00,0:00:05.00,Default,perf,0,0,0,,",
    );
    for s in 0..20 {
        ass.push_str(&format!("{{\\fs{}\\bord{}}}w{s}", 20 + s, 1 + (s % 4)));
    }
    ass.push('\n');

    let mut session = open_session(&ass);
    let l1 = line_id(&session, 0);
    let l2 = line_id(&session, 1);
    session.set_selection(select_lines(l1, &[l1, l2]));

    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let h = Harness::load_with(
        script_path.to_string_lossy().into_owned(),
        Some(Arc::new(move |r, reply| match r.service {
            HostService::DecodePath => {
                let mut out = HostServiceReply::ok();
                out.strings = vec![decode_automation_path(&r.strings[0], &paths)];
                reply(out);
            }
            HostService::TextExtents => {
                let mut out = HostServiceReply::ok();
                out.numbers = vec![r.strings[0].len() as f64 * 20.0, 48.0, 10.0, 0.0];
                reply(out);
            }
            _ => reply(HostServiceReply::unavailable()),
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
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");
    assert!(h.run_snapshot_timeout("Test", &snapshot, false, Duration::from_secs(30)));
    assert_eq!(h.outcome(), Some(RunOutcome::Ok), "{}", h.message());
    let summary = h.logs().join("");
    let merge_calls: i32 = summary
        .strip_prefix("MERGE_CALLS=")
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or_else(|| panic!("unexpected summary: {summary}"));
    assert!(merge_calls <= 40, "merge_calls={merge_calls}");
}
