use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::engine::{GitEngine, TimeLimit, check_output, svec};
use crate::error::{VcsFailure, VcsProblem};
use crate::guards::append_lines;

const FILE: &str = ".gitattributes";
const REWRITTEN_FILES: &str = "hikari-line-endings";
const LINE_END_ATTRIBUTES: &[&str] = &["text", "eol", "crlf", "binary"];
const DRIVER_ATTRIBUTES: &[&str] = &["merge", "diff", "binary"];
const DRIVERS: &[&str] = &["merge=hikarisub", "diff=hikarisub"];

struct SubtitleKind {
    pattern: &'static str,
    extension: &'static str,
    line_ends: &'static [&'static str],
    same_line_ends: &'static [&'static str],
    language: Option<&'static str>,
}

const SUBTITLE_KINDS: &[SubtitleKind] = &[
    SubtitleKind {
        pattern: "*.ass",
        extension: ".ass",
        line_ends: &["-text"],
        same_line_ends: &["-text", "-crlf", "binary"],
        language: None,
    },
    SubtitleKind {
        pattern: "*.hss",
        extension: ".hss",
        line_ends: &["text", "eol=lf"],
        same_line_ends: &["text", "eol=lf"],
        language: Some("linguist-language=HikariSub-Source"),
    },
];

/// Why a subtitle file still has the line endings Git gave it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftBecause {
    HasChanges,
    HasUnsavedEdits,
    CheckOutFailed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeftFile {
    pub path: String,
    pub because: LeftBecause,
}

/// What [`GitEngine::keep_line_ends`] did to the files Git had converted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LineEndsKept {
    pub added_rules: Vec<String>,
    /// The user's own `.gitattributes` lines that say otherwise, and stay.
    pub kept_rules: Vec<String>,
    pub checked_out: Vec<String>,
    pub left: Vec<LeftFile>,
    /// What went wrong after the rules were written.
    pub problem: Option<VcsFailure>,
}

#[derive(Default)]
struct AttributeLines {
    missing: Vec<String>,
    kept_rules: Vec<String>,
    kinds_with_new_line_ends: Vec<&'static SubtitleKind>,
}

/// Decides which lines `.gitattributes` still needs. A rule the user wrote for these files wins.
fn plan_lines(existing: &str, with_drivers: bool) -> AttributeLines {
    let rules: Vec<(&str, String, Vec<&str>)> = existing.lines().filter_map(rule).collect();
    let mut plan = AttributeLines::default();
    for kind in SUBTITLE_KINDS {
        let own: Vec<_> = rules
            .iter()
            .filter(|(_, pattern, _)| pattern.to_ascii_lowercase().contains(kind.extension))
            .collect();
        let mut wanted = Vec::new();
        let mut want = |group: &[&str], same: &[&str], needed: &[&'static str]| {
            let differing: Vec<&str> = own
                .iter()
                .filter(|(_, _, attributes)| {
                    attributes
                        .iter()
                        .any(|a| group.contains(&attribute_name(a)) && !same.contains(a))
                })
                .map(|(line, ..)| *line)
                .collect();
            let is_set = |attribute| {
                own.iter().any(|(_, pattern, attributes)| {
                    pattern == kind.pattern && attributes.contains(attribute)
                })
            };
            if differing.is_empty() {
                wanted.extend(needed.iter().filter(|a| !is_set(a)));
            }
            for line in differing {
                if !plan.kept_rules.iter().any(|kept| kept == line) {
                    plan.kept_rules.push(line.to_owned());
                }
            }
        };
        want(LINE_END_ATTRIBUTES, kind.same_line_ends, kind.line_ends);
        if with_drivers {
            want(DRIVER_ATTRIBUTES, DRIVERS, DRIVERS);
        }
        if kind.line_ends.iter().any(|a| wanted.contains(a)) {
            plan.kinds_with_new_line_ends.push(kind);
        }
        if own.is_empty() {
            wanted.extend(kind.language);
        }
        if !wanted.is_empty() {
            plan.missing
                .push(format!("{} {}", kind.pattern, wanted.join(" ")));
        }
    }
    plan
}

fn rule(line: &str) -> Option<(&str, String, Vec<&str>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("[attr]") {
        return None;
    }
    let (pattern, attributes) = match line.strip_prefix('"') {
        Some(quoted) => quoted.rsplit_once('"')?,
        None => line.split_once(char::is_whitespace)?,
    };
    Some((
        line,
        pattern.to_owned(),
        attributes.split_whitespace().collect(),
    ))
}

fn attribute_name(attribute: &str) -> &str {
    let name = attribute.trim_start_matches(['-', '!']);
    name.split_once('=').map_or(name, |(name, _)| name)
}

/// The files that differ from the last commit or the index, worked out before anything changes.
pub(crate) struct ChangedFiles(HashSet<String>);

impl ChangedFiles {
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.0.contains(path)
    }
}

impl GitEngine {
    /// The lines that [`crate::install_gitattributes_and_drivers`] would add to `.gitattributes`.
    pub fn attribute_lines_to_add(&self, repo: &Path) -> Result<Vec<String>, VcsFailure> {
        let existing = read_lines(&repo.join(FILE))?;
        Ok(plan_lines(&String::from_utf8_lossy(&existing), true).missing)
    }

    pub(crate) fn changed_files(&self, repo: &Path) -> Result<ChangedFiles, VcsFailure> {
        let entries = self.status(repo)?.entries;
        Ok(ChangedFiles(entries.into_iter().map(|e| e.path).collect()))
    }

    /// Stops Git from converting subtitle files' line endings, and checks out again the unchanged
    /// ones it had converted.
    ///
    /// `has_unsaved_edits` is asked right before a file is replaced.
    pub(crate) fn keep_line_ends(
        &self,
        repo: &Path,
        with_drivers: bool,
        changed: &ChangedFiles,
        has_unsaved_edits: &dyn Fn(&Path) -> bool,
    ) -> Result<LineEndsKept, VcsFailure> {
        self.require_trust()?;
        let plan = write_lines(repo, with_drivers)?;
        let mut kept = LineEndsKept {
            added_rules: plan.missing,
            kept_rules: plan.kept_rules,
            ..LineEndsKept::default()
        };
        if !plan.kinds_with_new_line_ends.is_empty() {
            kept.problem = self
                .refresh(
                    repo,
                    &plan.kinds_with_new_line_ends,
                    changed,
                    has_unsaved_edits,
                    &mut kept,
                )
                .err();
        }
        Ok(kept)
    }

    fn refresh(
        &self,
        repo: &Path,
        kinds: &[&SubtitleKind],
        changed: &ChangedFiles,
        has_unsaved_edits: &dyn Fn(&Path) -> bool,
        kept: &mut LineEndsKept,
    ) -> Result<(), VcsFailure> {
        let mut unchanged = Vec::new();
        for path in self.converted_subtitles(repo, kinds)? {
            if changed.contains(&path) {
                kept.left.push(LeftFile {
                    path,
                    because: LeftBecause::HasChanges,
                });
            } else {
                unchanged.push(path);
            }
        }
        if unchanged.is_empty() {
            return Ok(());
        }
        let fresh = self.check_out_beside(repo, &unchanged);
        for path in unchanged {
            let target = repo.join(&path);
            let outcome = if has_unsaved_edits(&target) {
                Err(LeftBecause::HasUnsavedEdits)
            } else {
                match &fresh {
                    Ok(folder) => replace_if_only_line_ends_differ(&folder.join(&path), &target),
                    Err(_) => Err(LeftBecause::CheckOutFailed),
                }
            };
            match outcome {
                Ok(()) => kept.checked_out.push(path),
                Err(because) => kept.left.push(LeftFile { path, because }),
            }
        }
        if let Ok(folder) = fresh {
            let _ = fs::remove_dir_all(folder);
        }
        let paths: Vec<&str> = kept.checked_out.iter().map(String::as_str).collect();
        self.stage_files(repo, &paths)
    }

    fn converted_subtitles(
        &self,
        repo: &Path,
        kinds: &[&SubtitleKind],
    ) -> Result<Vec<String>, VcsFailure> {
        let args = svec(&["ls-files", "--eol", "-z"]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        check_output(&out, repo)?;
        Ok(String::from_utf8_lossy(&out.stdout)
            .split('\0')
            .filter_map(|record| converted_subtitle(record, kinds))
            .map(str::to_owned)
            .collect())
    }

    /// Writes the index's version of `paths` into a folder inside the Git folder.
    fn check_out_beside(&self, repo: &Path, paths: &[String]) -> Result<PathBuf, VcsFailure> {
        let args = svec(&["rev-parse", "--git-path", REWRITTEN_FILES]);
        let out = self.run_trusted(repo, &args, b"", TimeLimit::Read)?;
        check_output(&out, repo)?;
        let folder = String::from_utf8_lossy(&out.stdout).trim_end().to_owned();
        let full = repo.join(&folder);
        let _ = fs::remove_dir_all(&full);
        let args = svec(&[
            "checkout-index",
            "-q",
            "-z",
            "--stdin",
            &format!("--prefix={folder}/"),
        ]);
        let out = self.run_trusted(repo, &args, paths.join("\0").as_bytes(), TimeLimit::Write)?;
        if !out.started {
            check_output(&out, repo)?;
        }
        Ok(full)
    }
}

pub(crate) fn write_line_end_rules(repo: &Path) -> Result<(), VcsFailure> {
    write_lines(repo, false).map(|_| ())
}

fn read_lines(path: &Path) -> Result<Vec<u8>, VcsFailure> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(VcsFailure::new(
            VcsProblem::Failed,
            format!("{FILE} couldn't be read: {e}"),
        )),
    }
}

fn write_lines(repo: &Path, with_drivers: bool) -> Result<AttributeLines, VcsFailure> {
    let path = repo.join(FILE);
    let existing = read_lines(&path)?;
    let plan = plan_lines(&String::from_utf8_lossy(&existing), with_drivers);
    if !plan.missing.is_empty() {
        append_lines(&path, &plan.missing).map_err(|e| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!("{FILE} couldn't be written: {e}"),
            )
        })?;
    }
    Ok(plan)
}

/// Reads one `i/<ends> w/<ends> attr/<attributes>\t<path>` record.
fn converted_subtitle<'a>(record: &'a str, kinds: &[&SubtitleKind]) -> Option<&'a str> {
    let (info, path) = record.split_once('\t')?;
    let (ends, attributes) = info.split_once("attr/")?;
    let mut ends = ends.split_whitespace();
    let stored = ends.next()?.strip_prefix("i/")?;
    let on_disk = ends.next()?.strip_prefix("w/")?;
    let attributes = attributes.trim_end();
    let lower = path.to_ascii_lowercase();
    let is_ours = kinds
        .iter()
        .any(|kind| lower.ends_with(kind.extension) && attributes == kind.line_ends.join(" "));
    (is_ours && !on_disk.is_empty() && stored != on_disk).then_some(path)
}

fn replace_if_only_line_ends_differ(fresh: &Path, target: &Path) -> Result<(), LeftBecause> {
    let failed = |_| LeftBecause::CheckOutFailed;
    let is_file = fs::symlink_metadata(target).map_err(failed)?.is_file();
    let new = fs::read(fresh).map_err(failed)?;
    let old = fs::read(target).map_err(failed)?;
    if !is_file || with_lf(&new) != with_lf(&old) {
        return Err(LeftBecause::HasChanges);
    }
    fs::rename(fresh, target).map_err(failed)
}

fn with_lf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for (at, &byte) in bytes.iter().enumerate() {
        if byte != b'\r' || bytes.get(at + 1) != Some(&b'\n') {
            out.push(byte);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_added_only_where_the_user_has_no_rule_of_their_own() {
        let ass = "*.ass -text merge=hikarisub diff=hikarisub";
        let hss = "*.hss text eol=lf merge=hikarisub diff=hikarisub \
                   linguist-language=HikariSub-Source";
        for (existing, missing, kept) in [
            ("", vec![ass, hss], vec![]),
            ("* text=auto\n*.png binary\n", vec![ass, hss], vec![]),
            (
                "*.ass merge=hikarisub diff=hikarisub\r\n",
                vec!["*.ass -text", hss],
                vec![],
            ),
            (
                "*.ass text eol=crlf\n",
                vec!["*.ass merge=hikarisub diff=hikarisub", hss],
                vec!["*.ass text eol=crlf"],
            ),
            (
                "*.ass filter=lfs diff=lfs merge=lfs -text\n",
                vec![hss],
                vec!["*.ass filter=lfs diff=lfs merge=lfs -text"],
            ),
            (
                "\"old subs/*.ASS\" eol=crlf\n#*.hss binary\n",
                vec!["*.ass merge=hikarisub diff=hikarisub", hss],
                vec!["\"old subs/*.ASS\" eol=crlf"],
            ),
            (&format!("{ass}\n{hss}\n"), vec![], vec![]),
        ] {
            let plan = plan_lines(existing, true);
            assert_eq!(plan.missing, missing, "{existing}");
            assert_eq!(plan.kept_rules, kept, "{existing}");
        }
    }
}
