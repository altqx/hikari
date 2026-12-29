#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::Outcome;
use hikari_os_hooks::{
    CRASH_MONITOR_FLAG, CRASH_RECORD_FILE, CrashGuard, HangWatchdog, HangWatchdogConfig,
    SingleInstance, SingleInstanceLocation, SingleInstanceRequest, SingleInstanceRole,
    WindowRequest, c_abort_for_test, disable_core_dumps, fault_for_test, hold_setup_mutex_for_test,
    install_panic_record_hook, run_crash_monitor_server,
};
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

const VERSION: &str = "0.1.0-test.1";
const NEVER_LISTENING_SOCKET: &str = "never-listening.sock";

struct NoisyHandler;

impl Handler for NoisyHandler {
    fn request(&mut self, request: &Request<'_>, responder: &mut Responder<'_>) {
        let command = String::from_utf8_lossy(request.payload);
        if let Some(rest) = command.strip_prefix("echo:") {
            responder.reply(rest.as_bytes());
            responder.finish(Outcome::Ok, &[]);
        } else if command == "noisy" {
            println!("HKRI junk on stdout");
            let _ = io::stdout().flush();
            eprintln!("junk on stderr");
            let _ = io::stderr().flush();
            responder.finish(Outcome::Ok, &[]);
        } else {
            responder.finish(Outcome::Unsupported, &[]);
        }
    }
}

fn role_exit_code(role: SingleInstanceRole) -> i32 {
    match role {
        SingleInstanceRole::Primary => 10,
        SingleInstanceRole::Forwarded => 11,
        SingleInstanceRole::Alone => 12,
    }
}

fn catch_a_panic() {
    let caught: thread::Result<()> = std::panic::catch_unwind(|| panic!("intentional panic"));
    assert!(caught.is_err());
}

struct AbortsWhenDropped;

impl Drop for AbortsWhenDropped {
    fn drop(&mut self) {
        c_abort_for_test()
    }
}

/// Runs as an app with a crash monitor and a child of its own, then ends the way `how` says.
fn run_monitored(how: &str, dir: &Path) -> ! {
    disable_core_dumps();
    let exe = std::env::current_exe().expect("own path");
    let dumps = dir.join("dumps");
    let panic_record = install_panic_record_hook(dumps.join(CRASH_RECORD_FILE), VERSION.to_owned());
    let socket = dir.join(match how {
        "quit-while-connecting" => NEVER_LISTENING_SOCKET,
        "monitor-ends-early" => "a-file/crash.sock",
        _ => "crash.sock",
    });
    std::fs::write(dir.join("a-file"), "").expect("write a file");
    let guard = if how == "fault-after-monitor-ended" {
        let (app_input, app) = io::pipe().expect("app pipe");
        let (server_socket, stop) = (socket.clone(), Arc::new(AtomicBool::new(false)));
        let server = thread::spawn(move || {
            run_crash_monitor_server(&server_socket, &dumps, VERSION, &stop, app_input)
        });
        let guard = loop {
            match CrashGuard::attach_to_server(&socket) {
                Ok(guard) => break guard,
                Err(_) => thread::sleep(Duration::from_millis(15)),
            }
        };
        drop(app);
        let _ = server.join();
        guard
    } else {
        let (settled, connected) = mpsc::channel();
        let guard = CrashGuard::start(&socket, &dumps, move |outcome| {
            let _ = settled.send(outcome.is_ok());
        });
        if how == "quit-while-connecting" {
            drop(guard);
            process::exit(i32::from(connected.recv().is_ok()));
        }
        let connected = connected.recv().expect("hear about the monitor");
        if how == "monitor-ends-early" {
            process::exit(i32::from(connected));
        }
        assert!(connected, "start monitor");
        guard.expect("crash guard")
    };
    let child = process::Command::new(&exe)
        .args(["sandbox-probe", "sleep", "30", "write"])
        .arg(dir.join("child-ended.txt"))
        .stdin(process::Stdio::null())
        .stdout(process::Stdio::null())
        .stderr(process::Stdio::null())
        .spawn()
        .expect("start a child");
    std::mem::forget((guard, child));
    match how {
        "exit" => process::exit(0),
        "abort" => c_abort_for_test(),
        "panic" => panic!("intentional panic"),
        "abort-while-panicking" => {
            let _aborts = AbortsWhenDropped;
            panic!("intentional panic")
        }
        "fault-after-a-caught-panic" => {
            catch_a_panic();
            fault_for_test()
        }
        "exit-after-a-caught-panic" => {
            catch_a_panic();
            drop(panic_record);
            process::exit(0)
        }
        _ => fault_for_test(),
    }
}

fn run_single_instance_child(mode: &str, files: Vec<String>) -> ! {
    disable_core_dumps();
    let server = std::env::var("HIKARI_SINGLE_INSTANCE_SERVER").unwrap_or_default();
    let lock = std::env::var("HIKARI_SINGLE_INSTANCE_LOCK").unwrap_or_default();
    let token = std::env::var("HIKARI_SINGLE_INSTANCE_TOKEN").unwrap_or_default();
    let window = std::env::var("HIKARI_SINGLE_INSTANCE_WINDOW")
        .ok()
        .and_then(|s| s.parse::<i32>().ok())
        .and_then(WindowRequest::from_i32)
        .unwrap_or(WindowRequest::Default);
    let pick_folder = std::env::var("HIKARI_SINGLE_INSTANCE_PICK_FOLDER")
        .ok()
        .is_some_and(|s| s != "0" && !s.is_empty());

    let instance = SingleInstance::new(SingleInstanceLocation { server, lock });
    if mode == "hang" {
        instance.set_reads_paused(true);
    }
    let request = SingleInstanceRequest {
        files,
        activation_token: token,
        window,
        pick_folder,
    };
    let role = instance.claim(&request, true, Duration::from_millis(3_000));
    if mode == "send" || role != SingleInstanceRole::Primary {
        process::exit(role_exit_code(role));
    }
    println!("holding");
    let _ = io::stdout().flush();
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

fn run_hang_kill_probe(record_path: &Path, version: &str) -> ! {
    disable_core_dumps();
    let cfg = HangWatchdogConfig {
        record_path: record_path.to_path_buf(),
        version: version.to_owned(),
        threshold_ms: 250,
        tick_ms: 50,
        start_limit_ms: 120_000,
    };
    let watchdog = HangWatchdog::start(cfg, Arc::new(|_| {}));
    watchdog.first_frame_shown();
    loop {
        thread::sleep(Duration::from_secs(1));
    }
}

fn main() {
    if let Ok(mode) = std::env::var("HIKARI_SINGLE_INSTANCE_CHILD")
        && !mode.is_empty()
    {
        let files: Vec<String> = std::env::args().skip(1).collect();
        run_single_instance_child(&mode, files);
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(cmd) = args.first().map(String::as_str) {
        match cmd {
            "single-instance-send" if args.len() >= 4 => {
                disable_core_dumps();
                let instance = SingleInstance::new(SingleInstanceLocation {
                    server: args[1].clone(),
                    lock: args[2].clone(),
                });
                let request = SingleInstanceRequest {
                    files: args[3..].to_vec(),
                    ..SingleInstanceRequest::default()
                };
                let role = instance.claim(&request, true, Duration::from_millis(3_000));
                process::exit(role_exit_code(role));
            }
            CRASH_MONITOR_FLAG if args.len() >= 3 && args[1].ends_with(NEVER_LISTENING_SOCKET) => {
                thread::sleep(Duration::from_secs(30));
                let _ = std::fs::write(
                    Path::new(&args[1]).with_file_name("monitor-outlived-app.txt"),
                    "",
                );
            }
            CRASH_MONITOR_FLAG if args.len() >= 3 => {
                let stop = Arc::new(AtomicBool::new(false));
                let ran = run_crash_monitor_server(
                    Path::new(&args[1]),
                    Path::new(&args[2]),
                    VERSION,
                    &stop,
                    io::stdin(),
                );
                let _ = std::fs::write(Path::new(&args[1]).with_file_name("monitor-ended.txt"), "");
                process::exit(i32::from(ran.is_err()));
            }
            "monitored" if args.len() >= 3 => run_monitored(&args[1], Path::new(&args[2])),
            "hang-kill" if args.len() >= 3 => {
                run_hang_kill_probe(Path::new(&args[1]), &args[2]);
            }
            "setup-mutex" if args.len() >= 3 => {
                let hold_ms = args[2].parse::<u64>().unwrap_or(500);
                let ok = hold_setup_mutex_for_test(&args[1], hold_ms);
                process::exit(if ok { 0 } else { 1 });
            }
            "sandbox-probe" => {
                process::exit(hikari_os_hooks::sandbox::probe::run(&args[1..]));
            }
            _ => {}
        }
    }

    let protocol =
        hikari_os_hooks::protect_protocol_channel().expect("protect HKRI protocol channel");
    let mut handler = NoisyHandler;
    let exit = run(
        b"os-hooks-test-helper",
        1,
        io::stdin(),
        protocol,
        &mut handler,
    );
    process::exit(exit.code().unwrap_or(1));
}
