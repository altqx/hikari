mod common;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::TempDir;
use hikari_plugin_protocol::manifest::{Confinement, Manifest, Program, ProgramRun};
use hikari_plugin_runtime::package::this_platform;
use hikari_plugin_runtime::program_plugin::{
    PreparedProgram, ProgramLoadConfig, ProgramPluginLimits, ProgramPluginLink, ProgramPluginState,
    ServiceHandler, ServiceKind, ServiceRequest, prepare_main_program,
};
use serde_json::{Value, json};

fn helper_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_hikari-plugin-program-test-helper"))
}

struct TestFixture {
    _root: TempDir,
    pkg_dir: PathBuf,
    data_dir: PathBuf,
    helper_name: String,
    served: Arc<Mutex<Vec<ServiceRequest>>>,
}

impl TestFixture {
    fn new() -> Self {
        let root = TempDir::new("prog_rpc");
        let pkg_dir = root.path.join("package");
        let bin_dir = pkg_dir.join("bin");
        let data_dir = root.path.join("data");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&data_dir).expect("data dir");

        let src = helper_binary();
        let helper_name = src.file_name().unwrap().to_string_lossy().into_owned();
        let dst = bin_dir.join(&helper_name);
        fs::copy(&src, &dst).expect("copy helper");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&dst).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&dst, perms).unwrap();
        }

        Self {
            _root: root,
            pkg_dir,
            data_dir,
            helper_name,
            served: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn manifest(&self, variant: Option<&str>, entry_rel: Option<&str>) -> Manifest {
        let mut args = vec!["rpc".to_owned()];
        if let Some(v) = variant {
            args.push(v.to_owned());
        }
        let path = entry_rel
            .map(str::to_owned)
            .unwrap_or_else(|| format!("bin/{}", self.helper_name));
        let mut platforms = BTreeMap::new();
        platforms.insert(
            this_platform().to_owned(),
            ProgramRun {
                path,
                download: None,
                args,
                env: Vec::new(),
            },
        );
        let mut m = Manifest {
            id: "tester".to_owned(),
            main_program: "main".to_owned(),
            ..Default::default()
        };
        m.permissions.programs = Some("Tests".to_owned());
        m.programs.push(Program {
            id: "main".to_owned(),
            title: "Tester".to_owned(),
            confinement: Confinement::default(),
            api: true,
            network: false,
            platforms,
        });
        m
    }

    fn prepare(&self, manifest: &Manifest) -> Result<PreparedProgram, String> {
        prepare_main_program(manifest, &self.pkg_dir, &self.data_dir).map_err(|e| e.message)
    }

    fn load_config(background: bool) -> ProgramLoadConfig {
        ProgramLoadConfig {
            id: "tester".to_owned(),
            version: "1.0.0".to_owned(),
            locale: "pl".to_owned(),
            settings: json!({ "name": "Ann" }),
            commands: vec![
                "hello".to_owned(),
                "fail".to_owned(),
                "subscribe".to_owned(),
                "edit".to_owned(),
                "bad".to_owned(),
                "count".to_owned(),
            ],
            background,
        }
    }

    fn handler<F>(&self, f: F) -> ServiceHandler
    where
        F: Fn(&ServiceRequest) -> String + Send + Sync + 'static,
    {
        let served = Arc::clone(&self.served);
        Arc::new(move |req: &ServiceRequest| {
            served.lock().unwrap().push(req.clone());
            f(req)
        })
    }
}

// parity: ProgramPluginTests::itInitializesThenRunsCommandsThatCallHikariSub
#[test]
fn it_initializes_then_runs_commands_that_call_hikarisub() {
    let fx = TestFixture::new();
    let manifest = fx.manifest(None, None);
    let prepared = fx.prepare(&manifest).expect("prepare");
    let handler = fx.handler(|_| r#"{"result":{"lines":[]}}"#.to_owned());
    let link = ProgramPluginLink::start(
        &prepared,
        &TestFixture::load_config(false),
        handler,
        ProgramPluginLimits::default(),
    )
    .expect("start");
    assert_eq!(link.state(), ProgramPluginState::Loaded);

    let init_log = link
        .wait_for_log_prefix("init ", Duration::from_secs(5))
        .expect("init logged");
    let init_json: Value = serde_json::from_str(&init_log).expect("init json");
    assert_eq!(init_json["id"], "tester");
    assert_eq!(init_json["locale"], "pl");
    assert_eq!(init_json["settings"]["name"], "Ann");

    let res = link
        .run_command(
            "hello",
            json!({ "args": { "n": 2 }, "context": { "via": "palette" } }),
        )
        .expect("run hello");
    assert_eq!(res["hello"]["args"]["n"], 2);
    let served = fx.served.lock().unwrap();
    assert_eq!(served.len(), 1);
    assert_eq!(served[0].service, ServiceKind::Call);
    assert_eq!(served[0].name, "lines.list");
}

// parity: ProgramPluginTests::formatCallsExportAndImportOverJsonRpc
#[test]
fn format_calls_export_and_import_over_json_rpc() {
    let fx = TestFixture::new();
    let manifest = fx.manifest(None, None);
    let prepared = fx.prepare(&manifest).expect("prepare");
    let link = ProgramPluginLink::start(
        &prepared,
        &TestFixture::load_config(false),
        fx.handler(|_| String::new()),
        ProgramPluginLimits::default(),
    )
    .expect("start");

    let exported = link
        .export_format(
            "demo",
            json!({ "lines": [{ "text": "a" }, { "text": "b" }] }),
        )
        .expect("export");
    assert_eq!(exported["bytes"], "exported:2");

    let imported = link
        .import_format("demo", "aGVsbG8=", "clip.demo")
        .expect("import");
    assert_eq!(imported["lines"][0]["text"], "clip.demo:aGVsbG8=");
}

// parity: ProgramPluginTests::errorsComeBackAsJsonRpcErrors
#[test]
fn errors_come_back_as_json_rpc_errors() {
    let fx = TestFixture::new();
    let manifest = fx.manifest(None, None);
    let prepared = fx.prepare(&manifest).expect("prepare");
    let handler = fx.handler(|_| {
        r#"{"error":{"code":"unknown_operation","message":"there is no operation"}}"#.to_owned()
    });
    let link = ProgramPluginLink::start(
        &prepared,
        &TestFixture::load_config(false),
        handler,
        ProgramPluginLimits::default(),
    )
    .expect("start");

    link.run_command("hello", json!({ "args": { "n": 2 } }))
        .expect("hello runs");
    let call_log = link
        .wait_for_log_prefix("call ", Duration::from_secs(5))
        .expect("call logged");
    assert!(call_log.contains("-32601"), "call_log={call_log}");

    let err = link
        .run_command("fail", json!({}))
        .expect_err("fail errors");
    assert_eq!(err.message, "it broke");
}

// parity: ProgramPluginTests::callsOutsideARequestNeedTheBackgroundPermission
#[test]
fn calls_outside_a_request_need_the_background_permission() {
    let fx = TestFixture::new();
    let manifest = fx.manifest(Some("early"), None);
    let prepared = fx.prepare(&manifest).expect("prepare");

    let quiet = ProgramPluginLink::start(
        &prepared,
        &TestFixture::load_config(false),
        fx.handler(|_| String::new()),
        ProgramPluginLimits::default(),
    )
    .expect("start quiet");
    let refused = quiet
        .wait_for_log_prefix("early ", Duration::from_secs(5))
        .expect("early refused");
    assert!(refused.contains("not_background"), "refused={refused}");
    assert!(fx.served.lock().unwrap().is_empty());
    quiet.end();

    let bg = ProgramPluginLink::start(
        &prepared,
        &TestFixture::load_config(true),
        fx.handler(|_| String::new()),
        ProgramPluginLimits::default(),
    )
    .expect("start background");
    let ok = bg
        .wait_for_log_prefix("early ", Duration::from_secs(5))
        .expect("early allowed");
    assert!(ok.contains("\"result\":null"), "ok={ok}");
    let served = fx.served.lock().unwrap();
    assert_eq!(served[0].service, ServiceKind::Notify);
    assert_eq!(served[0].text, "too soon");
}

// parity: ProgramPluginTests::aProgramThatNeverInitializesDidntStart
#[test]
fn a_program_that_never_initializes_didnt_start() {
    let fx = TestFixture::new();
    let manifest = fx.manifest(Some("silent"), None);
    let prepared = fx.prepare(&manifest).expect("prepare");
    let res = ProgramPluginLink::start(
        &prepared,
        &TestFixture::load_config(false),
        fx.handler(|_| String::new()),
        ProgramPluginLimits {
            initialize_timeout: Duration::from_millis(250),
            call_timeout: Duration::from_secs(2),
        },
    );
    assert!(res.is_err());
}

// parity: ProgramPluginTests::aMissingProgramFailsTheLoad
#[test]
fn a_missing_program_fails_the_load() {
    let fx = TestFixture::new();
    let manifest = fx.manifest(None, Some("bin/nothing"));
    let err = fx.prepare(&manifest).expect_err("missing binary must fail");
    assert!(
        err.to_ascii_lowercase().contains("missing")
            || err.to_ascii_lowercase().contains("not found")
            || err.to_ascii_lowercase().contains("exist"),
        "err={err}"
    );
}
