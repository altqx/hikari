use std::collections::BTreeSet;

use hikari_vcs::{
    ChangeGroups, ChangedFile, LocalBranch, RepoSnapshot, StashEntry, TrustMode, VcsRef,
};

use super::service::Repository;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) enum Section {
    Conflicts,
    Staged,
    Changes,
    Branches,
    RemoteBranches,
    Tags,
    Stashes,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Self::Conflicts => "source-control-merge-conflicts",
            Self::Staged => "source-control-staged-changes",
            Self::Changes => "source-control-changes",
            Self::Branches => "source-control-branches",
            Self::RemoteBranches => "source-control-remote-branches",
            Self::Tags => "source-control-tags",
            Self::Stashes => "source-control-stashes",
        }
    }

    pub fn folded_at_first() -> BTreeSet<Self> {
        [
            Self::Branches,
            Self::RemoteBranches,
            Self::Tags,
            Self::Stashes,
        ]
        .into()
    }

    pub fn is_inside_branches(self) -> bool {
        matches!(self, Self::RemoteBranches | Self::Tags)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Row {
    Heading {
        section: Section,
        count: usize,
        is_folded: bool,
    },
    File {
        section: Section,
        file: ChangedFile,
    },
    Branch(LocalBranch),
    RemoteBranch(VcsRef),
    Tag(VcsRef),
    Stash(StashEntry),
}

/// What a row stands for, which stays the same when the list around it changes.
pub(super) type RowKey = (Section, Option<String>);

impl Row {
    pub fn key(&self) -> RowKey {
        match self {
            Self::Heading { section, .. } => (*section, None),
            Self::File { section, file } => (*section, Some(file.path.clone())),
            Self::Branch(branch) => (Section::Branches, Some(branch.name.clone())),
            Self::RemoteBranch(branch) => (Section::RemoteBranches, Some(branch.name.clone())),
            Self::Tag(tag) => (Section::Tags, Some(tag.name.clone())),
            Self::Stash(stash) => (Section::Stashes, Some(stash.commit.clone())),
        }
    }
}

struct Rows<'a> {
    folded: &'a BTreeSet<Section>,
    rows: Vec<Row>,
}

impl Rows<'_> {
    fn section<T>(&mut self, section: Section, items: &[T], row: impl Fn(&T) -> Row) -> bool {
        if items.is_empty() {
            return false;
        }
        let is_folded = self.folded.contains(&section);
        self.rows.push(Row::Heading {
            section,
            count: items.len(),
            is_folded,
        });
        if !is_folded {
            self.rows.extend(items.iter().map(row));
        }
        !is_folded
    }

    fn files(&mut self, section: Section, files: &[ChangedFile]) {
        self.section(section, files, |file| Row::File {
            section,
            file: file.clone(),
        });
    }
}

pub(super) fn rows(repo: &Repository, folded: &BTreeSet<Section>) -> Vec<Row> {
    let Some(snapshot) = &repo.snapshot else {
        return Vec::new();
    };
    all_rows(snapshot, &repo.groups, folded)
}

fn all_rows(
    snapshot: &RepoSnapshot,
    groups: &ChangeGroups,
    folded: &BTreeSet<Section>,
) -> Vec<Row> {
    let mut rows = Rows {
        folded,
        rows: Vec::new(),
    };
    rows.files(Section::Conflicts, &groups.conflicts);
    rows.files(Section::Staged, &groups.staged);
    rows.files(Section::Changes, &groups.changes);
    let branches = &snapshot.branches;
    let shows_branches = rows.section(Section::Branches, branches, |branch| {
        Row::Branch(branch.clone())
    });
    if shows_branches {
        rows.section(
            Section::RemoteBranches,
            &snapshot.remote_branches,
            |branch| Row::RemoteBranch(branch.clone()),
        );
        rows.section(Section::Tags, &snapshot.tags, |tag| Row::Tag(tag.clone()));
    }
    rows.section(Section::Stashes, &snapshot.stashes, |stash| {
        Row::Stash(stash.clone())
    });
    rows.rows
}

/// Whether the rows' own actions can change the repository now.
pub(super) fn can_change(repo: &Repository) -> bool {
    repo.trust == TrustMode::Trusted && !repo.is_busy
}
