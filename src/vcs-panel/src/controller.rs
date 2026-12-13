use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui::SharedString;
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::RowMarksStore;

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
}

fn with_bundled_i18n<R>(f: impl FnOnce(&I18n) -> R) -> R {
    BUNDLED_I18N.with(f)
}
use hikari_shell::{StatusAlignment, StatusSegment};
use hikari_subtitle::LineId;
use hikari_vcs::ass_diff::{
    AssDiff, LineDiffKind, LineDiffRow, build_patched_ass, diff_ass, publish_vcs_row_marks,
};
use hikari_vcs::ass_merge::{
    AssMergeResult, ConflictResolution, HeaderResolution, merge_ass_three_way,
};
use hikari_vcs::hosts::{CheckStatus, HostAccount, HostInstance, HostKind, PullRequest};
use hikari_vcs::{
    DriverSetupStatus, FileStatus, FileStatusKind, GitVersion, RepoLocation, RepoStatus,
    StashEntry, TrustMode, VcsRef,
};

/// Priority banner displayed above the Source control commit box (at most one shown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceControlBanner {
    GitMissingOrOld { installed: Option<GitVersion> },
    UntrustedFolder,
    MergeInProgress { conflicts: usize, branch: String },
    DriverSetup { status: DriverSetupStatus },
}

/// Folding group inside the Source control sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SourceControlGroup {
    MergeConflicts,
    StagedChanges,
    Changes,
    Branches,
    Stashes,
}

/// Effective Commit button state derived from staged/unstaged changes, message text, and trust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitActionState {
    pub label: String,
    pub enabled: bool,
    pub commit_all: bool,
    pub disabled_reason: Option<String>,
}

/// Status-bar segments produced for the current Repository.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VcsStatusSegments {
    pub segments: Vec<StatusSegment>,
}

/// Pure controller driving the Source control sidebar, status-bar segments, and Grid row marks.
#[derive(Debug, Clone)]
pub struct SourceControlController {
    pub repositories: Vec<RepoLocation>,
    pub active_repo_index: usize,
    pub status: RepoStatus,
    pub local_branches: Vec<VcsRef>,
    pub remote_branches: Vec<VcsRef>,
    pub tags: Vec<VcsRef>,
    pub stashes: Vec<StashEntry>,
    pub trust: TrustMode,
    pub git_version: Option<GitVersion>,
    pub git_available: bool,
    pub driver_status: DriverSetupStatus,
    pub commit_message: String,
    pub amend: bool,
    pub syncing: bool,
    pub compare_ref: String,
    pub selected_path: Option<String>,
    pub active_branch_pr: Option<(u64, Option<CheckStatus>)>,
    collapsed: BTreeSet<SourceControlGroup>,
}

impl Default for SourceControlController {
    fn default() -> Self {
        let mut collapsed = BTreeSet::new();
        collapsed.insert(SourceControlGroup::Branches);
        collapsed.insert(SourceControlGroup::Stashes);
        Self {
            repositories: Vec::new(),
            active_repo_index: 0,
            status: RepoStatus::default(),
            local_branches: Vec::new(),
            remote_branches: Vec::new(),
            tags: Vec::new(),
            stashes: Vec::new(),
            trust: TrustMode::Untrusted,
            git_version: Some(hikari_vcs::MIN_GIT_VERSION),
            git_available: true,
            driver_status: DriverSetupStatus::Configured,
            commit_message: String::new(),
            amend: false,
            syncing: false,
            compare_ref: "HEAD".to_owned(),
            selected_path: None,
            active_branch_pr: None,
            collapsed,
        }
    }
}

impl SourceControlController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn active_repository(&self) -> Option<&RepoLocation> {
        self.repositories.get(self.active_repo_index)
    }

    pub fn select_repository(&mut self, index: usize) -> bool {
        if index < self.repositories.len() {
            self.active_repo_index = index;
            true
        } else {
            false
        }
    }

    pub fn is_group_collapsed(&self, group: SourceControlGroup) -> bool {
        self.collapsed.contains(&group)
    }

    pub fn toggle_group(&mut self, group: SourceControlGroup) {
        if !self.collapsed.remove(&group) {
            self.collapsed.insert(group);
        }
    }

    pub fn merge_conflicts(&self) -> Vec<&FileStatus> {
        self.status
            .entries
            .iter()
            .filter(|e| e.kind == FileStatusKind::Unmerged)
            .collect()
    }

    pub fn staged_changes(&self) -> Vec<&FileStatus> {
        self.status
            .entries
            .iter()
            .filter(|e| {
                e.kind != FileStatusKind::Unmerged
                    && e.kind != FileStatusKind::Untracked
                    && e.kind != FileStatusKind::Ignored
                    && e.index_status != '.'
                    && e.index_status != ' '
            })
            .collect()
    }

    pub fn working_changes(&self) -> Vec<&FileStatus> {
        self.status
            .entries
            .iter()
            .filter(|e| {
                e.kind == FileStatusKind::Untracked
                    || (e.kind != FileStatusKind::Unmerged
                        && e.kind != FileStatusKind::Ignored
                        && e.worktree_status != '.'
                        && e.worktree_status != ' ')
            })
            .collect()
    }

    /// Count displayed in the Source control sidebar strip icon badge (hidden when 0).
    pub fn badge_count(&self) -> usize {
        self.status
            .entries
            .iter()
            .filter(|e| e.kind != FileStatusKind::Ignored)
            .count()
    }

    /// Highest-priority notice banner shown above the commit box (`docs/ux/source-control.md`).
    pub fn active_banner(&self) -> Option<SourceControlBanner> {
        if !self.git_available
            || self
                .git_version
                .is_some_and(|v| v < hikari_vcs::MIN_GIT_VERSION)
        {
            return Some(SourceControlBanner::GitMissingOrOld {
                installed: self.git_version,
            });
        }
        self.active_repository()?;
        if self.trust == TrustMode::Untrusted {
            return Some(SourceControlBanner::UntrustedFolder);
        }
        let conflicts = self.merge_conflicts().len();
        if conflicts > 0 {
            return Some(SourceControlBanner::MergeInProgress {
                conflicts,
                branch: self.branch_display_label(),
            });
        }
        if self.driver_status != DriverSetupStatus::Configured {
            return Some(SourceControlBanner::DriverSetup {
                status: self.driver_status.clone(),
            });
        }
        None
    }

    pub fn branch_display_label(&self) -> String {
        if let Some(head) = &self.status.branch.head
            && head != "(detached)"
        {
            return head.clone();
        }
        if let Some(oid) = &self.status.branch.oid {
            return oid.chars().take(7).collect();
        }
        "HEAD".to_owned()
    }

    pub fn commit_action(&self) -> CommitActionState {
        with_bundled_i18n(|i18n| self.commit_action_i18n(i18n))
    }

    pub fn commit_action_i18n(&self, i18n: &I18n) -> CommitActionState {
        let staged = self.staged_changes().len();
        let unstaged = self.working_changes().len();
        let commit_all = staged == 0 && unstaged > 0 && !self.amend;
        let label = i18n
            .get(if self.amend {
                "source-control-amend"
            } else if commit_all {
                "source-control-commit-all"
            } else {
                "source-control-commit"
            })
            .into_owned();

        if self.active_repository().is_none() {
            return CommitActionState {
                label,
                enabled: false,
                commit_all,
                disabled_reason: Some(
                    i18n.get("source-control-commit-disabled-no-repo")
                        .into_owned(),
                ),
            };
        }
        if self.trust == TrustMode::Untrusted {
            return CommitActionState {
                label,
                enabled: false,
                commit_all,
                disabled_reason: Some(i18n.get("source-control-untrusted-banner").into_owned()),
            };
        }
        if !self.merge_conflicts().is_empty() {
            return CommitActionState {
                label,
                enabled: false,
                commit_all,
                disabled_reason: Some(
                    i18n.get("source-control-commit-disabled-conflicts")
                        .into_owned(),
                ),
            };
        }
        if self.commit_message.trim().is_empty() && !self.amend {
            return CommitActionState {
                label,
                enabled: false,
                commit_all,
                disabled_reason: Some(
                    i18n.get("source-control-commit-disabled-no-message")
                        .into_owned(),
                ),
            };
        }
        if staged == 0 && unstaged == 0 && !self.amend {
            return CommitActionState {
                label,
                enabled: false,
                commit_all,
                disabled_reason: Some(
                    i18n.get("source-control-commit-disabled-no-changes")
                        .into_owned(),
                ),
            };
        }
        CommitActionState {
            label,
            enabled: true,
            commit_all,
            disabled_reason: None,
        }
    }

    /// Builds leading status-bar segments for branch, trust, ahead/behind, and active PR.
    pub fn status_segments(&self) -> VcsStatusSegments {
        with_bundled_i18n(|i18n| self.status_segments_i18n(i18n))
    }

    pub fn status_segments_i18n(&self, i18n: &I18n) -> VcsStatusSegments {
        if self.active_repository().is_none() {
            return VcsStatusSegments::default();
        }
        let mut segments = Vec::new();
        let branch = self.branch_display_label();
        let branch_text = if self.trust == TrustMode::Untrusted {
            format!("⚠ {branch}")
        } else {
            branch.clone()
        };
        let branch_tooltip = if self.trust == TrustMode::Untrusted {
            i18n.get("source-control-untrusted-banner").into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("branch", branch.as_str());
            i18n.format("source-control-switch-branch-tooltip", &args)
        };
        segments.push(StatusSegment {
            id: "vcs.branch".to_owned(),
            text: SharedString::from(branch_text),
            tooltip: Some(SharedString::from(branch_tooltip)),
            alignment: StatusAlignment::Left,
            warning: false,
        });

        let has_sync_counts = self.status.branch.upstream.is_some()
            && (self.status.branch.ahead > 0 || self.status.branch.behind > 0);
        if self.syncing || has_sync_counts {
            let text = if self.syncing {
                "↻".to_owned()
            } else {
                format!(
                    "↓{} ↑{}",
                    self.status.branch.behind, self.status.branch.ahead
                )
            };
            segments.push(StatusSegment {
                id: "vcs.sync".to_owned(),
                text: SharedString::from(text),
                tooltip: Some(SharedString::from(
                    i18n.get("source-control-sync-tooltip").into_owned(),
                )),
                alignment: StatusAlignment::Left,
                warning: false,
            });
        }

        if let Some((number, check_status)) = self.active_branch_pr {
            let suffix = match check_status {
                Some(CheckStatus::Passed) => " ✓",
                Some(CheckStatus::Failed) => " ✕",
                Some(CheckStatus::Running) => " •",
                Some(CheckStatus::Neutral) | None => "",
            };
            let pr_prefix = i18n.get("source-control-open-pr-prefix").into_owned();
            segments.push(StatusSegment {
                id: "vcs.pr".to_owned(),
                text: SharedString::from(format!("#{number}{suffix}")),
                tooltip: Some(SharedString::from(format!("{pr_prefix} #{number}"))),
                alignment: StatusAlignment::Left,
                warning: false,
            });
        }

        VcsStatusSegments { segments }
    }

    /// Publishes per-Line Git diff marks into `store` against [`Self::compare_ref`].
    pub fn publish_row_marks(
        &self,
        store: &mut RowMarksStore,
        base_ass: &str,
        current_ass: &str,
        current_line_ids: &[u64],
    ) {
        let diff = diff_ass(base_ass.as_bytes(), current_ass.as_bytes());
        let ids: Vec<LineId> = current_line_ids.iter().copied().map(LineId).collect();
        let _ = publish_vcs_row_marks(store, &diff, &ids);
    }

    /// Returns the single status badge letter (`M`, `A`, `U`, `D`, `R`, `C`) for a row.
    pub fn status_letter(entry: &FileStatus, staged: bool) -> char {
        match entry.kind {
            FileStatusKind::Unmerged => 'C',
            FileStatusKind::Untracked => 'U',
            FileStatusKind::Renamed => 'R',
            FileStatusKind::Copied => 'A',
            FileStatusKind::Ignored => '!',
            FileStatusKind::Ordinary => {
                let c = if staged {
                    entry.index_status
                } else {
                    entry.worktree_status
                };
                if c == '?' { 'U' } else { c }
            }
        }
    }
}

/// Folding section inside the Pull requests sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PullRequestSection {
    ThisBranch,
    WaitingForReview,
    Yours,
    AllOpen,
}

/// Pure controller driving the Pull requests sidebar (panel 21).
#[derive(Debug, Clone, Default)]
pub struct PullRequestsController {
    pub host_instance: Option<HostInstance>,
    pub account: Option<HostAccount>,
    pub current_branch: Option<String>,
    pub has_upstream: bool,
    pub filter_query: String,
    pub pull_requests: Vec<PullRequest>,
    pub checks_by_pr: std::collections::BTreeMap<u64, CheckStatus>,
    pub selected_pr: Option<u64>,
    collapsed: BTreeSet<PullRequestSection>,
}

impl PullRequestsController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_gitlab(&self) -> bool {
        self.host_instance
            .as_ref()
            .is_some_and(|h| h.kind == HostKind::GitLab)
    }

    pub fn request_noun(&self) -> String {
        with_bundled_i18n(|i18n| self.request_noun_i18n(i18n))
    }

    pub fn request_noun_i18n(&self, i18n: &I18n) -> String {
        i18n.get(if self.is_gitlab() {
            "source-control-mr-noun"
        } else {
            "source-control-pr-noun"
        })
        .into_owned()
    }

    pub fn create_action_label(&self) -> String {
        with_bundled_i18n(|i18n| self.create_action_label_i18n(i18n))
    }

    pub fn create_action_label_i18n(&self, i18n: &I18n) -> String {
        let key = match (self.is_gitlab(), self.has_upstream) {
            (true, true) => "source-control-mr-create",
            (true, false) => "source-control-mr-publish-and-create",
            (false, true) => "source-control-pr-create",
            (false, false) => "source-control-pr-publish-and-create",
        };
        i18n.get(key).into_owned()
    }

    pub fn is_section_collapsed(&self, section: PullRequestSection) -> bool {
        self.collapsed.contains(&section)
    }

    pub fn toggle_section(&mut self, section: PullRequestSection) {
        if !self.collapsed.remove(&section) {
            self.collapsed.insert(section);
        }
    }

    fn matches_filter(&self, pr: &PullRequest) -> bool {
        let q = self.filter_query.trim().to_ascii_lowercase();
        if q.is_empty() {
            return true;
        }
        let num_str = format!("#{}", pr.number);
        pr.title.to_ascii_lowercase().contains(&q)
            || pr.author.to_ascii_lowercase().contains(&q)
            || num_str.contains(&q)
            || pr.number.to_string().contains(&q)
    }

    pub fn this_branch_pr(&self) -> Option<&PullRequest> {
        let branch = self.current_branch.as_deref()?;
        self.pull_requests
            .iter()
            .find(|pr| pr.head_branch == branch && self.matches_filter(pr))
    }

    pub fn waiting_for_review(&self) -> Vec<&PullRequest> {
        self.pull_requests
            .iter()
            .filter(|pr| pr.review_requested && self.matches_filter(pr))
            .collect()
    }

    pub fn yours(&self) -> Vec<&PullRequest> {
        let Some(acct) = &self.account else {
            return Vec::new();
        };
        self.pull_requests
            .iter()
            .filter(|pr| pr.author.eq_ignore_ascii_case(&acct.username) && self.matches_filter(pr))
            .collect()
    }

    pub fn all_open(&self) -> Vec<&PullRequest> {
        self.pull_requests
            .iter()
            .filter(|pr| self.matches_filter(pr))
            .take(50)
            .collect()
    }

    /// Count shown in the Pull requests sidebar strip badge (reviews waiting on the user).
    pub fn review_badge_count(&self) -> usize {
        self.pull_requests
            .iter()
            .filter(|pr| pr.review_requested)
            .count()
    }
}

/// Subtitle vs plain-text display mode in the Changes tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangesViewMode {
    Lines,
    RawText,
}

/// Raw-text diff layout toggle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawDiffLayout {
    SideBySide,
    Inline,
}

/// State model for the per-Line Changes tab (`ep01.ass · Changes`).
#[derive(Debug, Clone)]
pub struct ChangesTabState {
    pub path: PathBuf,
    pub comparison_label: String,
    pub mode: ChangesViewMode,
    pub raw_layout: RawDiffLayout,
    pub is_subtitle: bool,
    pub binary_summary: Option<String>,
    pub left_text: String,
    pub right_text: String,
    pub diff: AssDiff,
    pub expanded_unchanged_groups: BTreeSet<usize>,
    pub active_change_index: usize,
}

impl ChangesTabState {
    pub fn from_ass(
        path: PathBuf,
        comparison_label: impl Into<String>,
        left_ass: impl Into<String>,
        right_ass: impl Into<String>,
    ) -> Self {
        let left_text = left_ass.into();
        let right_text = right_ass.into();
        let diff = diff_ass(left_text.as_bytes(), right_text.as_bytes());
        Self {
            path,
            comparison_label: comparison_label.into(),
            mode: ChangesViewMode::Lines,
            raw_layout: RawDiffLayout::SideBySide,
            is_subtitle: true,
            binary_summary: None,
            left_text,
            right_text,
            diff,
            expanded_unchanged_groups: BTreeSet::new(),
            active_change_index: 0,
        }
    }

    pub fn binary(path: PathBuf, comparison_label: impl Into<String>, summary: String) -> Self {
        Self {
            path,
            comparison_label: comparison_label.into(),
            mode: ChangesViewMode::RawText,
            raw_layout: RawDiffLayout::Inline,
            is_subtitle: false,
            binary_summary: Some(summary),
            left_text: String::new(),
            right_text: String::new(),
            diff: AssDiff::default(),
            expanded_unchanged_groups: BTreeSet::new(),
            active_change_index: 0,
        }
    }

    pub fn tab_title(&self) -> String {
        with_bundled_i18n(|i18n| self.tab_title_i18n(i18n))
    }

    pub fn tab_title_i18n(&self, i18n: &I18n) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string());
        let mut args = FluentArgs::new();
        args.set("file", name.as_str());
        i18n.format("source-control-changes-tab-title", &args)
    }

    pub fn changed_row_indices(&self) -> Vec<usize> {
        self.diff
            .lines
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| (row.kind != LineDiffKind::Unchanged).then_some(idx))
            .collect()
    }

    pub fn next_change(&mut self) -> Option<usize> {
        let changed = self.changed_row_indices();
        if changed.is_empty() {
            return None;
        }
        self.active_change_index = (self.active_change_index + 1) % changed.len();
        Some(changed[self.active_change_index])
    }

    pub fn prev_change(&mut self) -> Option<usize> {
        let changed = self.changed_row_indices();
        if changed.is_empty() {
            return None;
        }
        self.active_change_index = if self.active_change_index == 0 {
            changed.len() - 1
        } else {
            self.active_change_index - 1
        };
        Some(changed[self.active_change_index])
    }

    /// Builds a patched index ASS file that stages only the specified diff row index.
    pub fn stage_single_line_text(&self, row_index: usize) -> Option<String> {
        let row = self.diff.lines.get(row_index)?;
        if row.kind == LineDiffKind::Unchanged {
            return None;
        }
        let bytes = build_patched_ass(
            self.left_text.as_bytes(),
            self.right_text.as_bytes(),
            &[row_index],
        );
        String::from_utf8(bytes).ok()
    }

    pub fn row_at(&self, index: usize) -> Option<&LineDiffRow> {
        self.diff.lines.get(index)
    }
}

/// Filter toggle in the Merge tab toolbar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MergeViewFilter {
    ConflictsOnly,
    AllChanges,
}

/// State model for the per-Line 3-way Merge tab (`ep01.ass · Merge`).
#[derive(Debug, Clone)]
pub struct MergeTabState {
    pub path: PathBuf,
    pub yours_label: String,
    pub theirs_label: String,
    pub filter: MergeViewFilter,
    pub result: AssMergeResult,
    pub line_resolutions: Vec<Option<ConflictResolution>>,
    pub header_resolutions: Vec<Option<HeaderResolution>>,
    pub active_conflict_index: usize,
}

impl MergeTabState {
    pub fn from_stages(
        path: PathBuf,
        yours_label: impl Into<String>,
        theirs_label: impl Into<String>,
        base: &str,
        ours: &str,
        theirs: &str,
    ) -> Self {
        let result = merge_ass_three_way(base.as_bytes(), ours.as_bytes(), theirs.as_bytes());
        let line_resolutions = vec![None; result.line_conflicts.len()];
        let header_resolutions = vec![None; result.header_conflicts.len()];
        Self {
            path,
            yours_label: yours_label.into(),
            theirs_label: theirs_label.into(),
            filter: MergeViewFilter::ConflictsOnly,
            result,
            line_resolutions,
            header_resolutions,
            active_conflict_index: 0,
        }
    }

    pub fn tab_title(&self) -> String {
        with_bundled_i18n(|i18n| self.tab_title_i18n(i18n))
    }

    pub fn tab_title_i18n(&self, i18n: &I18n) -> String {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string());
        let mut args = FluentArgs::new();
        args.set("file", name.as_str());
        i18n.format("source-control-merge-tab-title", &args)
    }

    pub fn remaining_conflicts(&self) -> usize {
        self.line_resolutions.iter().filter(|r| r.is_none()).count()
            + self
                .header_resolutions
                .iter()
                .filter(|r| r.is_none())
                .count()
    }

    pub fn can_finish(&self) -> bool {
        self.remaining_conflicts() == 0
    }

    pub fn resolve_line(&mut self, index: usize, resolution: ConflictResolution) -> bool {
        if let Some(slot) = self.line_resolutions.get_mut(index) {
            *slot = Some(resolution);
            true
        } else {
            false
        }
    }

    pub fn resolve_line_custom(&mut self, index: usize, raw_line: String) -> bool {
        self.resolve_line(index, ConflictResolution::Custom(raw_line))
    }

    pub fn resolve_header(&mut self, index: usize, resolution: HeaderResolution) -> bool {
        if let Some(slot) = self.header_resolutions.get_mut(index) {
            *slot = Some(resolution);
            true
        } else {
            false
        }
    }

    pub fn finish_ass(&self) -> Option<String> {
        if !self.can_finish() {
            return None;
        }
        let line_res: Vec<ConflictResolution> = self
            .line_resolutions
            .iter()
            .map(|r| r.clone().expect("checked remaining_conflicts == 0"))
            .collect();
        let header_res: Vec<HeaderResolution> = self
            .header_resolutions
            .iter()
            .map(|r| r.clone().expect("checked remaining_conflicts == 0"))
            .collect();
        let bytes = self.result.render_resolved(&line_res, &header_res).ok()?;
        String::from_utf8(bytes).ok()
    }
}
