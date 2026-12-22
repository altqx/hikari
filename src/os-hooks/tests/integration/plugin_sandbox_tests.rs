use std::collections::BTreeMap;
use std::fs;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_os_hooks::{Network, OsSandbox, system_coverage};
use hikari_plugin_protocol::manifest::{Confinement, Manifest, Program, ProgramRun};
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::installer::{Installer, PluginFolders};
use hikari_plugin_runtime::package::this_platform;
use hikari_plugin_runtime::programs::{
    HandedFile, PluginProgramContext, PluginPrograms, ProgramCaller, ProgramRunRequest,
};
use serde_json::Map;

const PLUGIN: &str = "org.example.probe";

struct Fixture {
    root: PathBuf,
    context: PluginProgramContext,
    compiled: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hikari-plugin-sandbox-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let installer = Installer::new(
            PluginFolders {
                plugins: root.join("plugins"),
                data: root.join("plugin-data"),
                cache: root.join("cache").join("plugins"),
                compiled: root.join("cache").join("plugin-code"),
                registry: root.join("plugins.json"),
            },
            1,
        );
        let package = installer.code_folder(PLUGIN);
        let compiled = installer.compiled_folder(PLUGIN);
        for folder in [&package.join("bin"), &compiled, &root.join("documents")] {
            fs::create_dir_all(folder).unwrap();
        }
        let probe = Path::new(env!("CARGO_BIN_EXE_hikari-os-hooks-test-helper"));
        let name = probe.file_name().unwrap().to_string_lossy().into_owned();
        fs::copy(probe, package.join("bin").join(&name)).unwrap();
        fs::write(compiled.join("plugin.cwasm"), "compiled").unwrap();
        for file in ["secret.txt", "read.txt", "write.txt"] {
            fs::write(root.join("documents").join(file), "text").unwrap();
        }

        let program = |id: &str, network| Program {
            id: id.to_owned(),
            title: id.to_owned(),
            platforms: BTreeMap::from([(
                this_platform().to_owned(),
                ProgramRun {
                    path: format!("bin/{name}"),
                    download: None,
                    args: vec!["sandbox-probe".to_owned()],
                    env: Vec::new(),
                },
            )]),
            network,
            api: false,
            confinement: Confinement::Container,
        };
        let context = PluginProgramContext {
            manifest: Manifest {
                id: PLUGIN.to_owned(),
                programs: vec![program("offline", false), program("online", true)],
                ..Manifest::default()
            },
            package_dir: package,
            data_dir: installer.data_folder(PLUGIN),
            cache_dir: installer.cache_folder(PLUGIN),
            settings: Map::new(),
        };
        Self {
            root,
            context,
            compiled,
        }
    }

    fn probe(&self, program: &str, network_allowed: bool, actions: &[&str]) -> Vec<bool> {
        let context = self.context.clone();
        let programs = PluginPrograms::new(
            move |id| (id == PLUGIN).then(|| context.clone()),
            |_, _| None,
            ProgramConfinement {
                launcher: Arc::new(OsSandbox),
                network_allowed: Arc::new(move || network_allowed),
                low_rights_helper: None,
                refused: Arc::new(|_, _| {}),
            },
            |_, _| {},
            |_| {},
        );
        let handed = |name: &str, writable| HandedFile {
            path: self.root.join("documents").join(name),
            writable,
        };
        let ran = programs
            .run(
                &ProgramCaller {
                    id: format!("plugin:{PLUGIN}"),
                    programs: true,
                },
                &ProgramRunRequest {
                    program: program.to_owned(),
                    args: actions.iter().map(|a| (*a).to_owned()).collect(),
                    files: vec![handed("read.txt", false), handed("write.txt", true)],
                    ..ProgramRunRequest::default()
                },
            )
            .expect("the probe runs");
        ran.stdout
            .lines()
            .map(|line| line.ends_with(": ok"))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn sandboxed_here() -> bool {
    let coverage = system_coverage(Network::None);
    if !coverage.complete() {
        eprintln!(
            "SKIPPED: this machine can't enforce the sandbox: {}",
            coverage.missing
        );
    }
    coverage.complete()
}

#[test]
fn a_plugins_program_reaches_only_what_it_was_given() {
    if !sandboxed_here() {
        return;
    }
    let f = Fixture::new();
    let text = |path: PathBuf| path.to_string_lossy().into_owned();
    let document = |name: &str| text(f.root.join("documents").join(name));
    let cases = [
        ("write", text(f.context.data_dir.join("a.txt")), true),
        ("write", text(f.context.cache_dir.join("a.txt")), true),
        ("read", document("read.txt"), true),
        ("write", document("read.txt"), false),
        ("write", document("write.txt"), true),
        ("read", document("secret.txt"), false),
        ("write", document("new.txt"), false),
        ("write", text(f.root.join("plugins.json")), false),
        (
            "write",
            text(f.context.package_dir.join("bin/added")),
            false,
        ),
        ("read", text(f.compiled.join("plugin.cwasm")), false),
        ("write", text(f.compiled.join("plugin.cwasm")), false),
        ("write", text(f.compiled.join("plugin.cwasm.meta")), false),
    ];
    let actions: Vec<&str> = cases
        .iter()
        .flat_map(|(action, path, _)| [*action, path.as_str()])
        .collect();
    let allowed = f.probe("offline", true, &actions);
    assert_eq!(allowed.len(), cases.len());
    for ((action, path, expected), got) in cases.iter().zip(allowed) {
        assert_eq!(got, *expected, "{action} {path}");
    }
    assert_eq!(
        fs::read_to_string(f.compiled.join("plugin.cwasm")).unwrap(),
        "compiled"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_plugins_program_connects_only_when_it_declares_it_and_the_user_allows_it() {
    if !sandboxed_here() {
        return;
    }
    let f = Fixture::new();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port().to_string();
    let connect = ["tcp", "127.0.0.1", port.as_str()];
    assert_eq!(f.probe("offline", true, &connect), [false]);
    assert_eq!(f.probe("online", false, &connect), [false]);
    assert_eq!(f.probe("online", true, &connect), [true]);
}
