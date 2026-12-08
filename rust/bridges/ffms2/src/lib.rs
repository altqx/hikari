//! The media helper's bridge to FFMS2 (ADR 0039). `media_c.c` is the C seam; CMake builds it as `hikari_media_c`
//! and links it, so cargo never links this crate's own tests.

pub mod checks;
pub mod media;
mod sys;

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
