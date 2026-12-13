#![forbid(unsafe_code)]

use hikari_helper_endpoint::{Handler, Request, Responder, run};
use hikari_helper_framing::Outcome;
use hikari_os_hooks::{
    HangWatchdog, HangWatchdogConfig, SingleInstance, SingleInstanceLocation,
    SingleInstanceRequest, SingleInstanceRole, WindowRequest, disable_core_dumps,
    hold_setup_mutex_for_test, trigger_crash_for_test,
};
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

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
            "crash-probe" if args.len() >= 4 => {
                trigger_crash_for_test(&args[3], Path::new(&args[1]), &args[2]);
            }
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
