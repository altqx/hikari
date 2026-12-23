use std::ffi::OsString;
use std::fs;
use std::io::Write as _;
use std::path::Path;
use std::process::ExitCode;

use hikari_hss::{HssFieldChange, merge_hss};

use crate::ass_diff::{AssDiff, ChangeKind, LineDiffKind, diff_ass};
use crate::ass_merge::merge_ass_three_way;
use crate::attributes::LineEndsKept;
use crate::engine::{GitEngine, check_output};
use crate::error::{VcsFailure, VcsProblem};
use crate::file_change::BINARY_CHECK;
use crate::hss_changes::HssChanges;
use crate::snapshot::read_small_text;
use crate::text_diff::{TextHunk, diff_text, text_lines};

pub(crate) const ATTRIBUTES_FILE: &str = ".gitattributes";

const LONGEST_ATTRIBUTES: u64 = 1 << 20;
const MERGE_DRIVER: &str = "--git-merge-driver";
const DIFF_DRIVER: &str = "--git-diff-driver";
const MARKER_SIZE: usize = 7;
const IS_THERE: &str = "test -f ";

pub(crate) const HSS_START: &[u8] = b"HikariSub Source ";
pub(crate) const EMPTY_HSS: &[u8] = b"HikariSub Source 1\n";

/// Status of HikariSub's Git merge and diff drivers in a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DriverSetupStatus {
    NotConfigured,
    NeedsLocalConfig { current_driver: Option<String> },
    Configured,
}

/// Runs the windowless Git merge driver (`--git-merge-driver %O %A %B %L %X %Y`).
///
/// Writes the merged result in place to `ours_path` (`%A`). Returns `Ok(true)` for a clean
/// merge (exit status 0) and `Ok(false)` when conflict markers were written (exit status 1).
pub fn run_git_merge_driver(
    base_path: &Path,
    ours_path: &Path,
    theirs_path: &Path,
    marker_size: usize,
    ours_label: &str,
    theirs_label: &str,
) -> Result<bool, VcsFailure> {
    let base = read_driver_file(base_path)?;
    let ours = read_driver_file(ours_path)?;
    let theirs = read_driver_file(theirs_path)?;

    let merged = if [&ours, &theirs]
        .iter()
        .all(|side| side.starts_with(HSS_START))
    {
        merge_hss_by_block(
            [&base, &ours, &theirs],
            marker_size,
            ours_label,
            theirs_label,
        )
    } else {
        merge_ass_by_line(
            [&base, &ours, &theirs],
            marker_size,
            ours_label,
            theirs_label,
        )
    };
    let Some(Merged { output, is_clean }) = merged else {
        return merge_as_text(
            [ours_path, base_path, theirs_path],
            marker_size,
            [ours_label, "base", theirs_label],
        );
    };
    fs::write(ours_path, output).map_err(|e| {
        VcsFailure::new(
            VcsProblem::Failed,
            format!("Failed to write merged subtitle file: {e}"),
        )
    })?;
    Ok(is_clean)
}

struct Merged {
    output: Vec<u8>,
    is_clean: bool,
}

/// `None` when the files have to be merged as text.
fn merge_ass_by_line(
    [base, ours, theirs]: [&[u8]; 3],
    marker_size: usize,
    ours_label: &str,
    theirs_label: &str,
) -> Option<Merged> {
    let merged = merge_ass_three_way(base, ours, theirs)?;
    let is_clean = merged.is_clean();
    let output = if is_clean {
        merged.render_resolved(&[], &[]).ok()?
    } else {
        merged.render_with_conflict_markers(ours_label, theirs_label, marker_size)
    };
    Some(Merged { output, is_clean })
}

/// `None` when the files have to be merged as text.
fn merge_hss_by_block(
    [base, ours, theirs]: [&[u8]; 3],
    marker_size: usize,
    ours_label: &str,
    theirs_label: &str,
) -> Option<Merged> {
    // Git gives an empty base for a file that both sides added.
    let base = if base.is_empty() { EMPTY_HSS } else { base };
    let merged = merge_hss(base, ours, theirs).ok()?;
    let is_clean = merged.is_clean();
    let output = if is_clean {
        merged.render_resolved(&[]).ok()?
    } else {
        merged.render_with_conflict_markers(ours_label, theirs_label, marker_size)
    };
    let output = output.into_bytes();
    Some(Merged { output, is_clean })
}

/// Merges like Git does without a driver, into the first of `files`. A file that isn't text stays
/// as it is, in conflict.
fn merge_as_text(
    files: [&Path; 3],
    marker_size: usize,
    labels: [&str; 3],
) -> Result<bool, VcsFailure> {
    const MOST_CONFLICTS: i32 = 127;
    let is_binary = |file: &Path| {
        let bytes = read_driver_file(file)?;
        Ok(bytes[..bytes.len().min(BINARY_CHECK)].contains(&0))
    };
    for file in files {
        if is_binary(file)? {
            return Ok(false);
        }
    }
    let mut args = vec![
        "merge-file".to_owned(),
        "-q".to_owned(),
        format!("--marker-size={marker_size}"),
    ];
    for label in labels {
        args.extend(["-L".to_owned(), label.to_owned()]);
    }
    args.push("--".to_owned());
    args.extend(files.map(|file| file.to_string_lossy().into_owned()));
    let engine = GitEngine::new();
    let here = Path::new(".");
    let out = engine.run_untrusted(here, &args, engine.list_bytes(), b"")?;
    if (1..=MOST_CONFLICTS).contains(&out.exit_code) {
        return Ok(false);
    }
    check_output(&out, here)?;
    Ok(true)
}

/// Formats a per-Line human-readable terminal diff for `git diff` (`diff=hikarisub`).
pub fn format_ass_diff_for_terminal(old_bytes: &[u8], new_bytes: &[u8]) -> String {
    format_changes(&diff_ass(old_bytes, new_bytes), |_| Vec::new())
}

fn format_hss_diff(old: &[u8], new: &[u8]) -> Option<String> {
    let or_empty = |side: &[u8]| -> Option<Vec<u8>> {
        let side = if side.is_empty() { EMPTY_HSS } else { side };
        side.starts_with(HSS_START).then(|| side.to_vec())
    };
    let changes = HssChanges::new(&or_empty(old)?, &or_empty(new)?)?;
    Some(format_changes(&changes.shown, |line| {
        changes.other_fields(line).collect()
    }))
}

fn format_text_diff(old: &[u8], new: &[u8]) -> String {
    let (old_lines, new_lines) = (text_lines(old), text_lines(new));
    let mut out = String::new();
    for TextHunk { old, new } in diff_text(old, new) {
        out.push_str(&format!("@@ line {} @@\n", new.start + 1));
        for (sign, lines) in [('-', &old_lines[old]), ('+', &new_lines[new])] {
            for line in lines {
                let line = String::from_utf8_lossy(line);
                let line = line.trim_end_matches(['\r', '\n']);
                out.push_str(&format!("{sign} {line}\n"));
            }
        }
    }
    out
}

fn format_changes<'a>(
    diff: &'a AssDiff,
    other_fields: impl Fn(usize) -> Vec<&'a HssFieldChange>,
) -> String {
    let mut out = String::new();

    for prop in &diff.properties {
        match prop.kind {
            ChangeKind::Added => out.push_str(&format!(
                "+ [{}] {}: {}\n",
                prop.section,
                prop.key,
                prop.new_value.as_deref().unwrap_or("")
            )),
            ChangeKind::Removed => out.push_str(&format!(
                "- [{}] {}: {}\n",
                prop.section,
                prop.key,
                prop.old_value.as_deref().unwrap_or("")
            )),
            ChangeKind::Changed => out.push_str(&format!(
                "~ [{}] {}: {} -> {}\n",
                prop.section,
                prop.key,
                prop.old_value.as_deref().unwrap_or(""),
                prop.new_value.as_deref().unwrap_or("")
            )),
        }
    }

    for st in &diff.styles {
        match st.kind {
            ChangeKind::Added => out.push_str(&format!("+ Style {}\n", st.name)),
            ChangeKind::Removed => out.push_str(&format!("- Style {}\n", st.name)),
            ChangeKind::Changed => {
                let parts: Vec<String> = st
                    .changed_fields
                    .iter()
                    .map(|f| format!("{}: {} -> {}", f.field, f.old_value, f.new_value))
                    .collect();
                out.push_str(&format!("~ Style {} ({})\n", st.name, parts.join(", ")));
            }
        }
    }

    for (index, row) in diff.lines.iter().enumerate() {
        match row.kind {
            LineDiffKind::Unchanged => {}
            LineDiffKind::Added => {
                if let Some(new) = &row.new_line {
                    let n = row.new_index.map(|i| i + 1).unwrap_or(0);
                    out.push_str(&format!("+ #{n} [{}] {}\n", new.style, new.text));
                }
            }
            LineDiffKind::Removed => {
                if let Some(old) = &row.old_line {
                    let o = row.old_index.map(|i| i + 1).unwrap_or(0);
                    out.push_str(&format!("- #{o} [{}] {}\n", old.style, old.text));
                }
            }
            LineDiffKind::Changed => {
                if let (Some(old), Some(new)) = (&row.old_line, &row.new_line) {
                    let o = row.old_index.map(|i| i + 1).unwrap_or(0);
                    let n = row.new_index.map(|i| i + 1).unwrap_or(0);
                    let fields: Vec<String> = row
                        .changed_fields
                        .iter()
                        .map(|f| format!("{f:?}"))
                        .collect();
                    out.push_str(&format!(
                        "~ #{o}->#{n} ({}):\n  - [{}] {}\n  + [{}] {}\n",
                        fields.join(", "),
                        old.style,
                        old.text,
                        new.style,
                        new.text
                    ));
                    for HssFieldChange { name, old, new } in other_fields(index) {
                        let side = |side: &Option<String>| side.clone().unwrap_or_default();
                        out.push_str(&format!("  {name}: {} -> {}\n", side(old), side(new)));
                    }
                }
            }
        }
    }

    out
}

/// What `git diff` shows for the file `name`, by Line where both versions have Lines.
pub fn run_git_diff_driver(
    name: &str,
    old_path: &Path,
    new_path: &Path,
) -> Result<String, VcsFailure> {
    let old = read_diffed_file(old_path)?;
    let new = read_diffed_file(new_path)?;
    let by_line =
        format_hss_diff(&old, &new).unwrap_or_else(|| format_ass_diff_for_terminal(&old, &new));
    let changes = if by_line.is_empty() {
        format_text_diff(&old, &new)
    } else {
        by_line
    };
    Ok(format!("--- a/{name}\n+++ b/{name}\n{changes}"))
}

/// Git names no file for the version before a file was added and after it was deleted.
fn read_diffed_file(path: &Path) -> Result<Vec<u8>, VcsFailure> {
    let is_none = ["/dev/null", "nul", "NUL"]
        .iter()
        .any(|none| path == Path::new(none));
    if is_none {
        Ok(Vec::new())
    } else {
        read_driver_file(path)
    }
}

/// Merges or compares a file when Git started this process as one of the drivers that
/// [`install_local_drivers`] defines. `None` in any other process.
///
/// `before_printing` runs once there is something for the terminal.
pub(crate) fn run_as_driver(args: &[OsString], before_printing: fn()) -> Option<ExitCode> {
    const COULD_NOT_MERGE: u8 = 129;
    let (driver, args) = args.split_first()?;
    let text = |arg: &OsString| arg.to_string_lossy().into_owned();
    let failed = |failure: VcsFailure, code: ExitCode| {
        before_printing();
        eprintln!("HikariSub: {}", failure.message);
        code
    };
    match (driver.to_str()?, args) {
        (MERGE_DRIVER, [base, ours, theirs, marker_size, names @ ..]) => {
            let marker_size = text(marker_size).parse().unwrap_or(MARKER_SIZE);
            // Git before 2.44 doesn't fill in the names.
            let known = |name: &&OsString| !["%X", "%Y"].iter().any(|it| name == it);
            let name = |index: usize, other: &str| {
                let name = names.get(index).filter(known);
                name.map_or(other.to_owned(), text)
            };
            let merged = run_git_merge_driver(
                Path::new(base),
                Path::new(ours),
                Path::new(theirs),
                marker_size,
                &name(0, "ours"),
                &name(1, "theirs"),
            );
            Some(match merged {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(failure) => failed(failure, ExitCode::from(COULD_NOT_MERGE)),
            })
        }
        (DIFF_DRIVER, [name, old, _, _, new, ..]) => {
            let shown = run_git_diff_driver(&text(name), Path::new(old), Path::new(new));
            Some(match shown {
                Ok(shown) => {
                    before_printing();
                    let _ = std::io::stdout().write_all(shown.as_bytes());
                    ExitCode::SUCCESS
                }
                Err(failure) => failed(failure, ExitCode::FAILURE),
            })
        }
        (DIFF_DRIVER, [name]) => {
            before_printing();
            println!("* Unmerged path {}", text(name));
            Some(ExitCode::SUCCESS)
        }
        _ => None,
    }
}

/// The text of `.gitattributes`, when it is a plain file of a sensible size.
pub(crate) fn attributes_text(repo: &Path) -> Option<String> {
    read_small_text(&repo.join(ATTRIBUTES_FILE), LONGEST_ATTRIBUTES)
}

/// Inspects `.gitattributes` and `.git/config` in `repo` to decide whether the driver banner shows.
pub fn check_driver_setup(
    engine: &GitEngine,
    repo: &Path,
) -> Result<DriverSetupStatus, VcsFailure> {
    let has_attrs = attributes_text(repo).is_some_and(|text| text.contains("merge=hikarisub"));
    if !has_attrs {
        return Ok(DriverSetupStatus::NotConfigured);
    }

    let merge_driver = engine.config_get_local(repo, "merge.hikarisub.driver")?;
    let diff_cmd = engine.config_get_local(repo, "diff.hikarisub.command")?;

    let merge_ok = merge_driver.as_deref().is_some_and(|command| {
        driver_executable(command).is_some_and(|exe| Path::new(&exe.replace("%%", "%")).is_file())
    });
    let diff_ok = diff_cmd.as_deref().is_some_and(|command| {
        driver_executable(command).is_some_and(|exe| Path::new(&exe).is_file())
    });

    if merge_ok && diff_ok {
        Ok(DriverSetupStatus::Configured)
    } else {
        Ok(DriverSetupStatus::NeedsLocalConfig {
            current_driver: merge_driver,
        })
    }
}

/// Writes `.git/config` merge and diff driver definitions pointing at `executable`. When that
/// isn't there any more, Git merges and compares as it does without them.
pub fn install_local_drivers(
    engine: &GitEngine,
    repo: &Path,
    executable: &Path,
) -> Result<(), VcsFailure> {
    let exe = quote_driver_path(executable)?;
    let diff_cmd = format!(
        "hikarisub() {{ if {IS_THERE}{exe}; then {exe} {DIFF_DRIVER} \"$@\"; \
         elif test $# -gt 4; then printf '%s\\n' \"--- a/$1\" \"+++ b/$1\"; \
         git --no-pager diff --no-index --no-ext-diff -- \"$2\" \"$5\" || :; fi; }}; hikarisub"
    );
    let exe = exe.replace('%', "%%");
    let merge_cmd = format!(
        "if {IS_THERE}{exe}; then {exe} {MERGE_DRIVER} %O %A %B %L %X %Y; \
         else git merge-file --marker-size=%L -L ours -L base -L theirs %A %O %B || exit 1; fi"
    );
    engine.config_set_local(repo, "merge.hikarisub.name", "HikariSub subtitle merge")?;
    engine.config_set_local(repo, "merge.hikarisub.driver", &merge_cmd)?;
    engine.config_set_local(repo, "diff.hikarisub.command", &diff_cmd)?;
    Ok(())
}

/// What became of the new `.gitattributes` lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributesCommit {
    NotNeeded,
    Done,
    /// The file already had changes of the user's own, so it isn't committed.
    LeftWithOtherChanges,
    Failed(VcsFailure),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriversInstalled {
    pub line_ends: LineEndsKept,
    pub commit: AttributesCommit,
}

/// Names the drivers in `.gitattributes`, defines them in this clone's `.git/config`, stops Git
/// from converting subtitle files' line endings, and commits `.gitattributes` alone.
///
/// `has_unsaved_edits` is asked right before a file is checked out again.
pub fn install_gitattributes_and_drivers(
    engine: &GitEngine,
    repo: &Path,
    executable: &Path,
    has_unsaved_edits: &dyn Fn(&Path) -> bool,
) -> Result<DriversInstalled, VcsFailure> {
    if engine.open_operation(repo)?.is_some() {
        return Err(VcsFailure::new(
            VcsProblem::Conflict,
            "A merge or rebase is open. Finish or abort it first.",
        ));
    }
    let changed = engine.changed_files(repo)?;
    install_local_drivers(engine, repo, executable)?;
    let line_ends = engine.keep_line_ends(repo, true, &changed, has_unsaved_edits)?;
    let commit = if line_ends.added_rules.is_empty() {
        AttributesCommit::NotNeeded
    } else if changed.contains(ATTRIBUTES_FILE) {
        AttributesCommit::LeftWithOtherChanges
    } else {
        engine
            .commit_only(repo, "Merge subtitle files with HikariSub", ATTRIBUTES_FILE)
            .map_or_else(AttributesCommit::Failed, |()| AttributesCommit::Done)
    };
    Ok(DriversInstalled { line_ends, commit })
}

fn read_driver_file(path: &Path) -> Result<Vec<u8>, VcsFailure> {
    fs::read(path).map_err(|e| {
        VcsFailure::new(
            VcsProblem::NoFile,
            format!("Could not read {}: {e}", path.display()),
        )
    })
}

fn quote_driver_path(path: &Path) -> Result<String, VcsFailure> {
    let raw = if cfg!(windows) {
        path.to_string_lossy().replace('\\', "/")
    } else {
        path.to_string_lossy().into_owned()
    };
    if raw.chars().any(|c| matches!(c, '\0' | '\r' | '\n')) {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Driver executable path contains a control character.",
        ));
    }
    let mut escaped = String::with_capacity(raw.len() + 2);
    escaped.push('"');
    for ch in raw.chars() {
        if matches!(ch, '\\' | '"' | '$' | '`') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped.push('"');
    Ok(escaped)
}

/// The program that a command of [`install_local_drivers`] looks for.
fn driver_executable(command: &str) -> Option<String> {
    let (_, quoted) = command.split_once(&format!("{IS_THERE}\""))?;
    let mut path = String::new();
    let mut chars = quoted.chars();
    loop {
        match chars.next()? {
            '\\' => path.push(chars.next()?),
            '"' => return Some(path),
            ch => path.push(ch),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quote_driver_path_escapes_shell_metacharacters_and_rejects_control_chars() {
        let quoted = quote_driver_path(Path::new("/opt/sub$1/`bin`/\"hk\"")).unwrap();
        assert_eq!(quoted, "\"/opt/sub\\$1/\\`bin\\`/\\\"hk\\\"\"");

        assert!(quote_driver_path(Path::new("/tmp/bad\npath")).is_err());
        assert!(quote_driver_path(Path::new("/tmp/bad\rpath")).is_err());
        assert!(quote_driver_path(Path::new("/tmp/bad\0path")).is_err());

        #[cfg(not(windows))]
        {
            let backslash = quote_driver_path(Path::new("/tmp/dir\\name/hk")).unwrap();
            assert_eq!(backslash, "\"/tmp/dir\\\\name/hk\"");
        }
    }
}
