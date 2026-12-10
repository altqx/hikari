//! The media helper's bridge to FFMS2 (ADR 0039). `media_c.c` is the C seam; CMake builds it as `hikari_media_c`
//! and links it, so cargo never links this crate's own tests.

mod backend;
pub mod checks;
pub mod media;
mod sys;

pub use backend::Ffms2;

use hikari_bridge_guard::{Panicked, guard};
use std::fmt;
use std::path::Path;

#[cxx::bridge(namespace = "hikari::rust::ffms2")]
mod ffi {
    extern "Rust" {
        /// The names of the bridge's checks on the test fixtures, in order.
        fn check_names() -> Vec<String>;

        /// Runs the named check on the generated fixtures and the webm fixtures; the error says what differed.
        fn run_check(name: &str, fixtures: &str, webm: &str) -> Result<()>;

        /// Runs the media helper: requests on stdin, frames on `protocol_fd`, which it takes over. Returns the exit
        /// code once stdin closes; aborts after a request panics.
        fn media_helper_main(protocol_fd: i32) -> Result<i32>;
    }
}

fn check_names() -> Vec<String> {
    checks::CHECKS
        .iter()
        .map(|(name, _)| (*name).to_owned())
        .collect()
}

#[derive(Debug)]
enum CheckFailed {
    Unknown,
    Differed(String),
    Panicked(Panicked),
}

impl fmt::Display for CheckFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CheckFailed::Unknown => f.write_str("no check of that name"),
            CheckFailed::Differed(text) => f.write_str(text),
            CheckFailed::Panicked(panicked) => write!(f, "{panicked}"),
        }
    }
}

fn run_check(name: &str, fixtures: &str, webm: &str) -> Result<(), CheckFailed> {
    let (_, check) = checks::CHECKS
        .iter()
        .find(|(known, _)| *known == name)
        .ok_or(CheckFailed::Unknown)?;
    let fixtures = checks::Fixtures {
        generated: Path::new(fixtures),
        webm: Path::new(webm),
    };
    guard(|| check(&fixtures))
        .map_err(CheckFailed::Panicked)?
        .map_err(CheckFailed::Differed)
}

fn media_helper_main(protocol_fd: i32) -> Result<i32, Panicked> {
    guard(|| {
        media::init();
        match protocol_output(protocol_fd) {
            Some(output) => hikari_media_helper::run(Ffms2, std::io::stdin(), output)
                .code()
                .unwrap_or_else(|| std::process::abort()),
            None => 1,
        }
    })
}

#[cfg(unix)]
fn protocol_output(protocol_fd: i32) -> Option<std::fs::File> {
    use std::os::fd::FromRawFd;
    // SAFETY: main.cpp dup'ed fd 1 for the protocol and passes it here alone, so nothing else owns or closes it.
    Some(unsafe { std::fs::File::from_raw_fd(protocol_fd) })
}

// MUST KILL: no protocol channel off Unix until the switch takes a Windows handle
#[cfg(not(unix))]
fn protocol_output(_protocol_fd: i32) -> Option<std::fs::File> {
    None
}
