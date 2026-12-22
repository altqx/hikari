use std::env;
use std::path::{Path, PathBuf};

use crate::mux::tool::ask;
use crate::mux::{
    MIN_MKVTOOLNIX_VERSION, MkvToolNixTools, MkvToolNixVersion, MuxError, parse_mkvmerge_version,
};

/// Finds an MKVToolNix that is new enough: the configured folder, then the system's, then the
/// bundled one. It is never linked (GPL-2.0 next to GPL-3.0, ADR 0037).
pub fn find_mkvtoolnix(
    configured: Option<&Path>,
    bundled: Option<&Path>,
) -> Result<MkvToolNixTools, MuxError> {
    let configured = configured.map(Path::to_path_buf);
    let path = env::var_os("PATH").unwrap_or_default();
    let system = env::split_paths(&path).chain(usual_folders());
    first_new_enough(
        configured
            .into_iter()
            .chain(system)
            .map(|folder| (folder, false))
            .chain(bundled.map(|folder| (folder.to_path_buf(), true))),
    )
}

/// Where MKVToolNix is without being on `PATH`.
fn usual_folders() -> Vec<PathBuf> {
    if cfg!(windows) {
        ["ProgramW6432", "ProgramFiles"]
            .iter()
            .filter_map(env::var_os)
            .map(|programs| Path::new(&programs).join("MKVToolNix"))
            .collect()
    } else if cfg!(target_os = "macos") {
        ["/opt/homebrew/bin", "/usr/local/bin"]
            .map(PathBuf::from)
            .to_vec()
    } else {
        Vec::new()
    }
}

fn first_new_enough(
    folders: impl Iterator<Item = (PathBuf, bool)>,
) -> Result<MkvToolNixTools, MuxError> {
    let mut newest_old: Option<MkvToolNixVersion> = None;
    for (folder, bundled) in folders.filter(|(folder, _)| folder.is_absolute()) {
        let (Some(mkvmerge), Some(mkvextract)) = (
            program_in(&folder, "mkvmerge"),
            program_in(&folder, "mkvextract"),
        ) else {
            continue;
        };
        match mkvmerge_version(&mkvmerge) {
            Ok(version) if version >= MIN_MKVTOOLNIX_VERSION => {
                return Ok(MkvToolNixTools {
                    mkvmerge,
                    mkvextract,
                    mkvpropedit: program_in(&folder, "mkvpropedit"),
                    version,
                    bundled,
                });
            }
            Ok(version) => newest_old = newest_old.max(Some(version)),
            Err(_) => {}
        }
    }
    Err(
        newest_old.map_or(MuxError::ToolMissing, |found| MuxError::ToolTooOld {
            found,
            needed: MIN_MKVTOOLNIX_VERSION,
        }),
    )
}

fn program_in(folder: &Path, name: &str) -> Option<PathBuf> {
    let endings: &[&str] = if cfg!(windows) {
        &[".exe", ".cmd"]
    } else {
        &[""]
    };
    endings
        .iter()
        .map(|ending| folder.join(format!("{name}{ending}")))
        .find(|program| program.is_file())
}

/// Asks `mkvmerge` for its version, whatever it is.
pub fn mkvmerge_version(mkvmerge: &Path) -> Result<MkvToolNixVersion, MuxError> {
    let answer = ask(mkvmerge, &["--version".to_owned()], None)?;
    let said = String::from_utf8_lossy(&answer.stdout);
    parse_mkvmerge_version(&said).ok_or_else(|| MuxError::ToolFailed {
        tool: "mkvmerge".to_owned(),
        said: said.trim().to_owned(),
    })
}

#[cfg(all(test, unix))]
mod tests {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    #[test]
    fn an_old_mkvtoolnix_does_not_hide_a_newer_one() {
        let root = env::temp_dir().join(format!("hikari-find-mkvtoolnix-{}", std::process::id()));
        let install = |name: &str, version: &str| {
            let folder = root.join(name);
            fs::create_dir_all(&folder).unwrap();
            for program in ["mkvmerge", "mkvextract"] {
                let file = folder.join(program);
                fs::write(
                    &file,
                    format!("#!/bin/sh\necho \"mkvmerge v{version} ('x') 64-bit\"\n"),
                )
                .unwrap();
                fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
            }
            folder
        };
        let old = install("old", "50.0.0");
        let bundled = install("bundled", "104.0");
        let find = |folders: Vec<(PathBuf, bool)>| first_new_enough(folders.into_iter());

        let found = find(vec![(old.clone(), false), (bundled.clone(), true)]);
        let only_old = find(vec![(old, false), (root.join("empty"), false)]);
        let none = find(vec![(root.join("empty"), false)]);
        fs::remove_dir_all(&root).unwrap();

        let found = found.unwrap();
        assert_eq!(found.mkvmerge, bundled.join("mkvmerge"));
        assert!(found.bundled);
        assert_eq!(
            only_old.unwrap_err(),
            MuxError::ToolTooOld {
                found: MkvToolNixVersion::new(50, 0),
                needed: MIN_MKVTOOLNIX_VERSION,
            }
        );
        assert_eq!(none.unwrap_err(), MuxError::ToolMissing);
    }
}
