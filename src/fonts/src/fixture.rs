use std::fs;
use std::io;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// Ownership outcome of placing a font fixture into a system or temporary font directory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FixturePlacement {
    Copied,
    Reused,
    Foreign,
    Failed,
}

/// Returns `true` when the caller owns `placement` and may remove it after the test.
pub const fn owns_placed_fixture(placement: FixturePlacement) -> bool {
    matches!(
        placement,
        FixturePlacement::Copied | FixturePlacement::Reused
    )
}

fn same_file_bytes(a: &Path, b: &Path) -> bool {
    match (fs::read(a), fs::read(b)) {
        (Ok(da), Ok(db)) => da == db,
        _ => false,
    }
}

/// Copies `source` to `target` without clobbering unrelated files already present at `target`.
pub fn place_fixture_file(source: &Path, target: &Path) -> (FixturePlacement, Option<io::Error>) {
    if target.exists() {
        let placement = if same_file_bytes(source, target) {
            FixturePlacement::Reused
        } else {
            FixturePlacement::Foreign
        };
        return (placement, None);
    }
    match fs::copy(source, target) {
        Ok(_) => (FixturePlacement::Copied, None),
        Err(err) => (FixturePlacement::Failed, Some(err)),
    }
}

/// Retries removing `path` until `patience` elapses (Windows font cache can hold files briefly).
pub fn remove_fixture_file(path: &Path, patience: Duration) -> Result<(), io::Error> {
    let start = Instant::now();
    loop {
        match fs::remove_file(path) {
            Ok(()) if !path.exists() => return Ok(()),
            Ok(()) => {
                let err = io::Error::other("file remained present after removal");
                if start.elapsed() >= patience {
                    return Err(err);
                }
            }
            Err(err) => {
                if start.elapsed() >= patience {
                    return Err(err);
                }
            }
        }
        thread::sleep(Duration::from_millis(50));
    }
}
