use std::collections::BTreeSet;

use hikari_i18n::I18n;
use hikari_vcs::hosts::{CheckStatus, HostAccount, HostInstance, HostKind, PullRequest};

thread_local! {
    static BUNDLED_I18N: I18n = I18n::bundled();
}

fn with_bundled_i18n<R>(f: impl FnOnce(&I18n) -> R) -> R {
    BUNDLED_I18N.with(f)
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
