use std::cell::OnceCell;
use std::fs;
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::path::Path;

use hikari_hss::{
    BlockKey, HssBlock, HssConflict, HssId, HssMerge, HssResolutionError, Resolution, merge_hss,
    parse_hss,
};

use crate::ass_diff::AssLineSnapshot;
use crate::ass_merge::{AssMergeResult, ConflictResolution, HeaderResolution, merge_ass_three_way};
use crate::drivers::{EMPTY_HSS, HSS_START};
use crate::engine::{GitEngine, TimeLimit, check_output, in_repo, svec};
use crate::error::{VcsFailure, VcsProblem};
use crate::file_change::FileVersion;
use crate::guards::{ToTrash, move_to_trash};
use crate::history::{hss_lines, line_of_block};
use crate::types::{IndexStages, RepoOperation};

/// Yours is the version of the current branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MergeAnswer {
    Yours,
    Theirs,
    /// Yours, then theirs.
    Both,
    /// Written by hand, in the form of [`MergeSide::text`].
    Custom(String),
}

/// One version of what is in conflict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeSide {
    pub text: String,
    pub line: Option<AssLineSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergeConflict {
    /// The section and key, or the block's first line. `None` for a Line.
    pub name: Option<String>,
    /// The Line whose generated Line both changed, counted from 0 among your Lines, or theirs where you don't have it.
    pub source_line: Option<usize>,
    /// `None` where that version doesn't have it.
    pub base: Option<MergeSide>,
    pub yours: Option<MergeSide>,
    pub theirs: Option<MergeSide>,
    pub allows_both: bool,
}

/// The answer to this conflict, counted from 0, can't be written to the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadAnswer(pub usize);

#[derive(Debug, Clone)]
enum Merge {
    Ass(AssMergeResult),
    Hss(HssMerge),
}

/// A file in conflict, merged as far as its Lines and blocks merge on their own.
#[derive(Debug, Clone)]
pub struct FileMerge {
    pub path: String,
    pub conflicts: Vec<MergeConflict>,
    pub merged_alone: usize,
    merge: Merge,
    stages: IndexStages,
    /// Git's "ours" is the other branch while the current one is rebased onto it.
    is_rebase: bool,
    on_disk: FileVersion,
}

impl Merge {
    fn new([base, yours, theirs]: [&[u8]; 3]) -> Option<Self> {
        if [yours, theirs].iter().all(|it| it.starts_with(HSS_START)) {
            let base = if base.is_empty() { EMPTY_HSS } else { base };
            return merge_hss(base, yours, theirs).ok().map(Self::Hss);
        }
        merge_ass_three_way(base, yours, theirs).map(Self::Ass)
    }

    fn conflicts(&self) -> Vec<MergeConflict> {
        match self {
            Self::Ass(merge) => {
                let side = |line: &Option<AssLineSnapshot>| {
                    line.clone().map(|line| MergeSide {
                        text: line.raw.trim_end_matches(['\r', '\n']).to_owned(),
                        line: Some(line),
                    })
                };
                let lines = merge.line_conflicts.iter().map(|it| MergeConflict {
                    name: None,
                    source_line: None,
                    base: side(&it.base),
                    yours: side(&it.ours),
                    theirs: side(&it.theirs),
                    allows_both: it.ours.is_some() && it.theirs.is_some(),
                });
                let side = |text: &Option<String>| {
                    let text = text.clone()?;
                    Some(MergeSide { text, line: None })
                };
                let headers = merge.header_conflicts.iter().map(|it| MergeConflict {
                    name: Some(format!("{} {}", it.section, it.key).trim().to_owned()),
                    source_line: None,
                    base: side(&it.base),
                    yours: side(&it.ours),
                    theirs: side(&it.theirs),
                    allows_both: false,
                });
                lines.chain(headers).collect()
            }
            Self::Hss(merge) => merge.conflicts.iter().map(hss_conflict).collect(),
        }
    }

    fn merged_alone(&self) -> usize {
        match self {
            Self::Ass(merge) => merge.auto_merged_lines + merge.auto_merged_headers,
            Self::Hss(merge) => merge.merged_alone,
        }
    }
}

fn hss_conflict(conflict: &HssConflict) -> MergeConflict {
    let side = |text: &Option<String>| {
        let text = text.clone()?;
        let line = hss_lines(&format!("HikariSub Source 1\n\n{text}")).pop();
        Some(MergeSide { text, line })
    };
    let (yours, theirs) = (side(&conflict.ours), side(&conflict.theirs));
    let shown = yours.as_ref().or(theirs.as_ref());
    let is_line = shown.is_some_and(|side| side.line.is_some());
    let head = shown.and_then(|side| side.text.lines().find(|line| !line.starts_with('#')));
    let name = match &conflict.key {
        BlockKey::Header(key) => Some(key.clone()),
        _ => head.map(str::to_owned),
    };
    MergeConflict {
        name: name.filter(|_| !is_line),
        source_line: None,
        base: side(&conflict.base),
        yours,
        theirs,
        allows_both: conflict.allows_both,
    }
}

fn find_source_lines(conflicts: &mut [MergeConflict], versions: [&[u8]; 2]) {
    let source_of = |side: &MergeSide| -> Option<HssId> {
        let alone = format!("HikariSub Source 1\n\n{}", side.text);
        match parse_hss(alone.as_bytes()).document.blocks.pop()? {
            HssBlock::Change(change) => Some(change.source),
            _ => None,
        }
    };
    let ids = OnceCell::new();
    for conflict in conflicts {
        let shown = conflict.yours.as_ref().or(conflict.theirs.as_ref());
        let shown = shown.filter(|_| conflict.name.is_some());
        let Some(source) = shown.and_then(source_of) else {
            continue;
        };
        let ids: &[Vec<HssId>; 2] = ids.get_or_init(|| {
            versions.map(|version| {
                let blocks = parse_hss(version).document.blocks;
                let lines = blocks.iter().filter_map(line_of_block);
                lines.map(|(id, _)| id).collect()
            })
        });
        let mut rows = ids
            .iter()
            .map(|ids| ids.iter().position(|id| *id == source));
        conflict.source_line = rows.find_map(|row| row);
    }
}

fn is_events(text: &str) -> bool {
    const COMMAS_BEFORE_TEXT: usize = 9;
    let is_event = |row: &str| {
        let fields = row
            .strip_prefix("Dialogue:")
            .or(row.strip_prefix("Comment:"));
        fields.is_some_and(|fields| fields.matches(',').count() >= COMMAS_BEFORE_TEXT)
    };
    !text.is_empty() && text.lines().all(is_event)
}

impl FileMerge {
    fn new(path: &str, stages: IndexStages, is_rebase: bool, on_disk: FileVersion) -> Option<Self> {
        let (ours, theirs) = (stages.ours.as_deref()?, stages.theirs.as_deref()?);
        let (yours, theirs) = if is_rebase {
            (theirs, ours)
        } else {
            (ours, theirs)
        };
        let base = stages.base.as_deref().unwrap_or_default();
        let merge = Merge::new([base, yours, theirs])?;
        let mut conflicts = merge.conflicts();
        if matches!(merge, Merge::Hss(_)) {
            find_source_lines(&mut conflicts, [yours, theirs]);
        }
        Some(Self {
            path: path.to_owned(),
            conflicts,
            merged_alone: merge.merged_alone(),
            merge,
            stages,
            is_rebase,
            on_disk,
        })
    }

    /// The file as the current branch has it.
    pub fn yours(&self) -> &[u8] {
        let side = if self.is_rebase {
            &self.stages.theirs
        } else {
            &self.stages.ours
        };
        side.as_deref().unwrap_or_default()
    }

    pub fn is_same_conflict_as(&self, other: &Self) -> bool {
        (&self.stages, self.is_rebase) == (&other.stages, other.is_rebase)
    }

    /// Whether the file on disk isn't the one that `earlier` was opened with.
    pub fn is_other_file_than(&self, earlier: &Self) -> bool {
        self.on_disk != earlier.on_disk
    }

    /// The whole file with one answer to each of [`Self::conflicts`].
    pub fn result(&self, answers: &[MergeAnswer]) -> Result<Vec<u8>, BadAnswer> {
        if answers.len() < self.conflicts.len() {
            return Err(BadAnswer(answers.len()));
        }
        let sides = [&self.stages.ours, &self.stages.theirs];
        let takes_all_text = sides.into_iter().flatten().all(|side| is_unicode(side));
        let is_foreign = |answer: &MergeAnswer| match answer {
            MergeAnswer::Custom(text) => !takes_all_text && !text.is_ascii(),
            _ => false,
        };
        if let Some(index) = answers.iter().position(is_foreign) {
            return Err(BadAnswer(index));
        }
        match &self.merge {
            Merge::Hss(merge) => {
                let answers: Vec<Resolution> = answers.iter().map(for_hss).collect();
                let written = merge.render_resolved(&answers).map_err(|error| {
                    BadAnswer(match error {
                        HssResolutionError::Unanswered(index)
                        | HssResolutionError::BothNotAllowed(index)
                        | HssResolutionError::InvalidText(index) => index,
                    })
                });
                written.map(String::into_bytes)
            }
            Merge::Ass(merge) => {
                let (lines, headers) = answers.split_at(merge.line_conflicts.len());
                let first_header = lines.len();
                let lines = lines
                    .iter()
                    .enumerate()
                    .map(|(index, answer)| match answer {
                        MergeAnswer::Yours => Ok(ConflictResolution::TakeOurs),
                        MergeAnswer::Theirs => Ok(ConflictResolution::TakeTheirs),
                        MergeAnswer::Both if self.conflicts[index].allows_both => {
                            Ok(ConflictResolution::TakeBoth)
                        }
                        MergeAnswer::Custom(text) if is_events(text.trim_end()) => {
                            Ok(ConflictResolution::Custom(text.trim_end().to_owned()))
                        }
                        _ => Err(BadAnswer(index)),
                    });
                let headers =
                    headers
                        .iter()
                        .zip(first_header..)
                        .map(|(answer, index)| match answer {
                            MergeAnswer::Yours => Ok(HeaderResolution::TakeOurs),
                            MergeAnswer::Theirs => Ok(HeaderResolution::TakeTheirs),
                            MergeAnswer::Custom(text)
                                if !text.contains(['\n', '\r'])
                                    && !text.trim_start().starts_with('[') =>
                            {
                                Ok(HeaderResolution::Custom(text.clone()))
                            }
                            _ => Err(BadAnswer(index)),
                        });
                let lines: Vec<_> = lines.collect::<Result<_, _>>()?;
                let headers: Vec<_> = headers.collect::<Result<_, _>>()?;
                merge
                    .render_resolved(&lines, &headers)
                    .map_err(|_| BadAnswer(answers.len()))
            }
        }
    }
}

fn for_hss(answer: &MergeAnswer) -> Resolution {
    match answer {
        MergeAnswer::Yours => Resolution::Ours,
        MergeAnswer::Theirs => Resolution::Theirs,
        MergeAnswer::Both => Resolution::Both,
        MergeAnswer::Custom(text) => Resolution::Custom(text.clone()),
    }
}

impl FileMerge {
    /// Tells this conflict, with the file as it is on disk, from any other.
    pub fn fingerprint(&self) -> String {
        let mut hasher = DefaultHasher::new();
        (&self.stages, &self.on_disk).hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    }

    /// Whether the file on disk holds something that neither side has.
    pub fn is_only_on_disk(&self) -> bool {
        let sides = [&self.stages.ours, &self.stages.theirs];
        match &self.on_disk {
            FileVersion::Missing => false,
            FileVersion::Text(text) => !sides.iter().any(|side| side.as_ref() == Some(text)),
            FileVersion::Binary { .. } | FileVersion::TooLarge { .. } => true,
        }
    }

    pub(crate) fn is_utf8(&self) -> bool {
        let is_utf8 = |side: &Option<Vec<u8>>| {
            { side.as_deref() }.is_none_or(|side| std::str::from_utf8(side).is_ok())
        };
        is_utf8(&self.stages.ours) && is_utf8(&self.stages.theirs)
    }
}

impl GitEngine {
    /// Opens a file in conflict. `None` when one side deleted it, or when its versions can only be
    /// merged as text.
    pub fn open_merge(&self, repo: &Path, path: &str) -> Result<Option<FileMerge>, VcsFailure> {
        let stages = self.index_stages(repo, path)?;
        let is_rebase = self.open_operation(repo)? == Some(RepoOperation::Rebase);
        let on_disk = self.on_disk(repo, path)?;
        Ok(FileMerge::new(path, stages, is_rebase, on_disk))
    }

    /// Writes the merged file, on disk and staged. It refuses with
    /// [`VcsProblem::ChangedMeanwhile`] when the conflict or the file isn't as it was opened.
    pub fn finish_merge(
        &self,
        repo: &Path,
        merge: &FileMerge,
        result: &[u8],
    ) -> Result<(), VcsFailure> {
        self.finish_merge_keeping(repo, merge, result, None)
    }

    pub(crate) fn finish_merge_keeping(
        &self,
        repo: &Path,
        merge: &FileMerge,
        result: &[u8],
        trash: Option<ToTrash<'_>>,
    ) -> Result<(), VcsFailure> {
        self.require_trust()?;
        let path = &merge.path;
        let is_same = self.index_stages(repo, path)? == merge.stages
            && self.on_disk(repo, path)? == merge.on_disk;
        if !is_same {
            let message = format!("{path} changed in the meantime.");
            return Err(VcsFailure::new(VcsProblem::ChangedMeanwhile, message));
        }
        let mode = self.staged_mode(repo, path)?;
        let id = self.store(repo, &["--no-filters"], result)?;
        let conflict = self.conflict_entries(repo, path)?;
        let git = self.not_cancelled();
        git.set_staged(repo, path, &mode, &id)?;
        let kept = match trash.filter(|_| merge.is_only_on_disk()) {
            Some(trash) => move_to_trash(&in_repo(repo, path), trash),
            None => Ok(()),
        };
        let written =
            kept.and_then(|()| git.write(repo, &svec(&["checkout-index", "-f", "--", path])));
        if written.is_err() {
            git.put_back(repo, merge)?;
            let entries = [format!("0 {}\t{path}\0", "0".repeat(id.len())), conflict].concat();
            let args = svec(&["update-index", "-z", "--index-info"]);
            let back = git.run_trusted(repo, &args, entries.as_bytes(), TimeLimit::Write)?;
            check_output(&back, repo)?;
        }
        written
    }

    fn put_back(&self, repo: &Path, merge: &FileMerge) -> Result<(), VcsFailure> {
        let is_there = matches!(self.on_disk(repo, &merge.path), Ok(now) if now == merge.on_disk);
        let FileVersion::Text(text) = &merge.on_disk else {
            return Ok(());
        };
        if is_there {
            return Ok(());
        }
        fs::write(in_repo(repo, &merge.path), text).map_err(|e| {
            let message = format!("{} couldn't be put back: {e}", merge.path);
            VcsFailure::new(VcsProblem::Failed, message)
        })
    }

    fn conflict_entries(&self, repo: &Path, path: &str) -> Result<String, VcsFailure> {
        let args = svec(&["--literal-pathspecs", "ls-files", "-u", "-z", "--", path]);
        let out = self.run_untrusted(repo, &args, self.list_bytes(), b"")?;
        check_output(&out, repo)?;
        String::from_utf8(out.stdout).map_err(|_| {
            VcsFailure::new(VcsProblem::Failed, format!("{path} can't be merged here."))
        })
    }

    /// Whether the file in conflict lacks what the other side did: it still has Git's marks, or
    /// it is exactly one side's version.
    pub fn looks_unmerged(&self, repo: &Path, path: &str) -> bool {
        let is_one_side = || -> Result<bool, VcsFailure> {
            let on_disk = self.on_disk(repo, path)?;
            let stages = self.index_stages(repo, path)?;
            let mut sides = [&stages.ours, &stages.theirs].into_iter().flatten();
            let text = match on_disk {
                FileVersion::Text(text) => text,
                FileVersion::Missing | FileVersion::TooLarge { .. } => return Ok(false),
                _ => {
                    let file = fs::read(repo.join(path)).unwrap_or_default();
                    return Ok(sides.any(|side| *side == file));
                }
            };
            let as_lf = |text: &[u8]| String::from_utf8_lossy(text).replace("\r\n", "\n");
            Ok({ sides }.any(|side| as_lf(side) == as_lf(&text)))
        };
        self.has_conflict_marks(repo, path) || is_one_side().unwrap_or(false)
    }
}

fn is_unicode(file: &[u8]) -> bool {
    let is_utf16 = file.starts_with(&[0xFF, 0xFE]) || file.starts_with(&[0xFE, 0xFF]);
    is_utf16 || std::str::from_utf8(file).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const HEAD: &str = "[Script Info]\r\nTitle: One\r\n\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n";

    fn episode(title: &str, texts: &[&str]) -> Vec<u8> {
        let mut file = HEAD.replace("One", title);
        for (second, text) in texts.iter().enumerate() {
            let line =
                format!("Dialogue: 0,0:00:0{second}.00,0:00:0{second}.50,A,,0,0,0,,{text}\r\n");
            file.push_str(&line);
        }
        file.into_bytes()
    }

    fn open([base, ours, theirs]: [Vec<u8>; 3], is_rebase: bool) -> FileMerge {
        let stages = IndexStages {
            base: Some(base),
            ours: Some(ours),
            theirs: Some(theirs),
        };
        FileMerge::new("ep01.ass", stages, is_rebase, FileVersion::Missing).unwrap()
    }

    #[test]
    fn answers_are_written_and_a_hand_written_one_must_fit_its_place() {
        let versions = [
            episode("One", &["a", "b", "c"]),
            episode("Two", &["a1", "b", "c"]),
            episode("Three", &["a2", "b", "c2"]),
        ];
        let merge = open(versions.clone(), false);
        assert_eq!((merge.conflicts.len(), merge.merged_alone), (2, 1));
        assert_eq!(merge.conflicts[0].name, None);
        let title = merge.conflicts[1].name.as_deref();
        assert_eq!(title, Some("[Script Info] Title"));

        let result = merge.result(&[MergeAnswer::Theirs, MergeAnswer::Yours]);
        assert_eq!(result.unwrap(), episode("Two", &["a2", "b", "c2"]));
        let custom = |text: &str| MergeAnswer::Custom(text.to_owned());
        let line = merge.conflicts[0].yours.as_ref().unwrap();
        let written = [
            custom(&line.text.replace("a1", "a, both")),
            custom("Title: New"),
        ];
        let result = merge.result(&written).unwrap();
        assert_eq!(result, episode("New", &["a, both", "b", "c2"]));

        let refused = |answers: &[MergeAnswer]| merge.result(answers).unwrap_err().0;
        assert_eq!(refused(&[MergeAnswer::Yours]), 1);
        assert_eq!(refused(&[custom("[Fonts]"), MergeAnswer::Yours]), 0);
        assert_eq!(refused(&[MergeAnswer::Both, MergeAnswer::Both]), 1);
        assert_eq!(refused(&[MergeAnswer::Both, custom("[Fonts]")]), 1);

        let rebase = open(versions, true);
        let result = rebase.result(&[MergeAnswer::Yours, MergeAnswer::Theirs]);
        assert_eq!(result.unwrap(), episode("Two", &["a2", "b", "c2"]));
    }

    #[test]
    fn a_conflict_over_a_generated_line_says_the_line_it_is_made_from() {
        let file = |first: &str, text: &str| {
            let line = |id: &str| format!("@{id} 1 2\nstyle: Default\n> One\n\n");
            let change = format!("source: bbbbbbbb\nby: tttttttt\nwas-text: One\n> {text}\n");
            let lines = format!("{first}{}", line("bbbbbbbb"));
            format!("HikariSub Source 1\n\n{lines}[change cccccccc]\n{change}").into_bytes()
        };
        let added = "@aaaaaaaa 0 1\nstyle: Default\n> Zero\n\n";
        let merge = open([file("", "A"), file(added, "B"), file("", "C")], false);
        let conflict = &merge.conflicts[0];
        assert_eq!(conflict.name.as_deref(), Some("[change cccccccc]"));
        assert_eq!((merge.conflicts.len(), conflict.source_line), (1, Some(1)));
        let theirs = merge.result(&[MergeAnswer::Theirs]).unwrap();
        assert_eq!(theirs, file(added, "C"));
    }
}
