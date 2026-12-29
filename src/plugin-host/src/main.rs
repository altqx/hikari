#![forbid(unsafe_code)]

use hikari_plugin_host::harness::{HarnessArgs, run_plugin_tests};
use hikari_plugin_host::ipc;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!(
            "usage: hikari-plugin-host --serve | --test-plugin <folder> <tests.jsonl> [--document <fixture.ass>] [--wasm <file>] [--timeout <ms>] [--json]"
        );
        return ExitCode::from(2);
    }

    match args[0].as_str() {
        "--serve" => match ipc::run_stdio_server() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("hikari-plugin-host: {e}");
                ExitCode::FAILURE
            }
        },
        "--test-plugin" => {
            let mut stdout = std::io::stdout();
            ExitCode::from(run_plugin_tests(
                &HarnessArgs::parse(&args[1..]),
                &mut stdout,
            ))
        }
        other => {
            eprintln!("hikari-plugin-host: unknown mode {other}");
            ExitCode::from(2)
        }
    }
}
