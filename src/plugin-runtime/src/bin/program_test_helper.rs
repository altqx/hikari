#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(mode) = args.first().map(String::as_str) else {
        return ExitCode::from(1);
    };
    match mode {
        "echo" => {
            let mut buf = Vec::new();
            let _ = io::stdin().read_to_end(&mut buf);
            let _ = io::stdout().write_all(&buf);
            let _ = io::stdout().flush();
            let _ = io::stderr().write_all(b"a warning\n");
            let _ = io::stderr().flush();
            ExitCode::from(3)
        }
        "args" => {
            let mut out = io::stdout().lock();
            for arg in args.iter().skip(1) {
                let _ = writeln!(out, "{arg}");
            }
            let temp = env::var("TEMP").unwrap_or_else(|_| "unset".to_owned());
            let secret = env::var("HIKARI_TEST_SECRET").unwrap_or_else(|_| "unset".to_owned());
            let _ = writeln!(out, "TEMP={temp}");
            let _ = writeln!(out, "SECRET={secret}");
            let _ = out.flush();
            ExitCode::SUCCESS
        }
        "read" => {
            let Some(path) = args.get(1) else {
                return ExitCode::from(2);
            };
            if let Ok(allowed) = env::var("HIKARI_TEST_ALLOWED_READ") {
                let target = fs::canonicalize(Path::new(path)).ok();
                let permitted = env::split_paths(&allowed).any(|root| {
                    let canon_root = fs::canonicalize(&root).ok();
                    match (&target, &canon_root) {
                        (Some(t), Some(r)) => t.starts_with(r),
                        _ => false,
                    }
                });
                if !permitted {
                    return ExitCode::from(2);
                }
            }
            match fs::read(path) {
                Ok(bytes) => {
                    let _ = io::stdout().write_all(&bytes);
                    let _ = io::stdout().flush();
                    ExitCode::SUCCESS
                }
                Err(_) => ExitCode::from(2),
            }
        }
        "flood" => {
            let chunk = vec![b'x'; 64 * 1024];
            let mut out = io::stdout().lock();
            for _ in 0..32 {
                if out.write_all(&chunk).is_err() {
                    break;
                }
            }
            let _ = out.flush();
            ExitCode::SUCCESS
        }
        "noisy" => {
            let mut err = io::stderr().lock();
            for i in 0..50 {
                let _ = writeln!(err, "line {i}");
            }
            let _ = err.flush();
            ExitCode::SUCCESS
        }
        "sleep" => {
            for _ in 0..600 {
                thread::sleep(Duration::from_millis(50));
            }
            ExitCode::SUCCESS
        }
        "lines" => {
            let stdin = io::stdin();
            let mut out = io::stdout().lock();
            for line in stdin.lock().lines().map_while(Result::ok) {
                if writeln!(out, "got {line}").is_err() {
                    break;
                }
                let _ = out.flush();
            }
            ExitCode::SUCCESS
        }
        _ => ExitCode::from(1),
    }
}
