#![forbid(unsafe_code)]

use std::fs;
use std::io::Write;
use std::process;

use hikari_launch::{DesktopHandoff, RecordingDesktopGuard};

fn main() {
    let mut args = std::env::args().skip(1);
    let url = args.next().unwrap_or_default();
    let log_path = args.next();

    let mut handoff = DesktopHandoff::new(RecordingDesktopGuard::new());
    let opened = handoff.open_url(&url);
    assert!(!opened, "unrecorded scheme must be refused");

    let mut report = String::new();
    for line in handoff.routes().diagnostics() {
        report.push_str(line);
        report.push('\n');
    }
    report.push_str("PASS   : DesktopHandoffTests::refuseInTheChild()\n");
    if let Some(path) = log_path
        && let Ok(mut file) = fs::File::create(path)
    {
        let _ = file.write_all(report.as_bytes());
    }
    for url in handoff.routes().ever_refused() {
        eprintln!(
            "FAIL: desktop guard: the test tried to open {url}, a scheme no test handler records"
        );
    }
    process::exit(handoff.routes().exit_code());
}
