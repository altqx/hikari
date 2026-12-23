use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::client::RestHostClient;
use crate::hosts::read::{text, unix_time};
use crate::hosts::{
    CheckStatus, HostInstance, HostKind, HttpTransport, PullRequestState, RemoteRepoRef,
};

/// How many open pull requests one page has.
pub const PAGE: usize = 50;
pub(super) const FORGEJO_PAGES: usize = 10;
/// How many seconds after a change its checks may still start.
const CHECKS_MAY_START: i64 = 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewState {
    Approved,
    ChangesRequested,
    Approvals { given: u32, needed: u32 },
}

/// A pull request as lists show it. GitLab calls it a merge request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PullRequestRow {
    pub number: u64,
    pub title: String,
    pub state: PullRequestState,
    pub author: String,
    pub url: String,
    /// Seconds since 1970.
    pub created: i64,
    pub updated: String,
    pub head_branch: String,
    pub head_commit: String,
    /// The owner and name of the repository that the head branch is in, unless that is gone.
    pub head_repository: Option<String>,
    pub base_branch: String,
    pub checks: Option<CheckStatus>,
    pub review: Option<ReviewState>,
}

impl PullRequestRow {
    /// One of which only the number is known yet.
    pub fn unread(number: u64) -> Self {
        Self {
            number,
            title: String::new(),
            state: PullRequestState::Open,
            author: String::new(),
            url: String::new(),
            created: 0,
            updated: String::new(),
            head_branch: String::new(),
            head_commit: String::new(),
            head_repository: None,
            base_branch: String::new(),
            checks: None,
            review: None,
        }
    }

    pub fn is_open(&self) -> bool {
        matches!(self.state, PullRequestState::Open | PullRequestState::Draft)
    }
}

/// The branch that is checked out, as it is at the site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadBranch {
    /// The owner and name of the repository it is pushed to.
    pub repository: String,
    pub name: String,
    pub commit: String,
}

impl HeadBranch {
    fn is_head_of(&self, row: &PullRequestRow) -> bool {
        let is_same = |other: &String| other.eq_ignore_ascii_case(&self.repository);
        row.head_branch == self.name && row.head_repository.as_ref().is_some_and(is_same)
    }

    fn pick(&self, rows: &[PullRequestRow]) -> Option<u64> {
        let mine = || rows.iter().filter(|row| self.is_head_of(row));
        let open = mine().find(|row| row.is_open());
        let row = open.or_else(|| mine().find(|row| row.head_commit == self.commit))?;
        Some(row.number)
    }
}

/// The pull requests of one repository that concern the user.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Overview {
    pub rows: BTreeMap<u64, PullRequestRow>,
    pub branch: Option<u64>,
    pub waiting: Vec<u64>,
    pub yours: Vec<u64>,
    /// The newest first.
    pub open: Vec<u64>,
    pub has_more: bool,
    pub default_branch: String,
}

impl Overview {
    pub fn row(&self, number: u64) -> Option<&PullRequestRow> {
        self.rows.get(&number)
    }

    pub fn open_rows(&self) -> impl Iterator<Item = &PullRequestRow> {
        self.open.iter().filter_map(|number| self.row(*number))
    }

    /// Shows the checks and reviews of `before` until the site told them again.
    pub fn carry(&mut self, before: &Self) {
        for row in self.rows.values_mut() {
            let Some(known) = before.row(row.number) else {
                continue;
            };
            if row.head_commit == known.head_commit {
                row.checks = row.checks.or(known.checks);
            }
            row.review = row.review.or(known.review);
        }
    }

    fn take(&mut self, rows: Vec<PullRequestRow>) -> Vec<u64> {
        let take = |row: PullRequestRow| {
            let number = row.number;
            self.rows.insert(number, row);
            number
        };
        rows.into_iter().map(take).collect()
    }
}

pub(super) fn nodes(list: &Value) -> impl Iterator<Item = &Value> {
    list["nodes"].as_array().into_iter().flatten()
}

fn count(value: &Value) -> Option<u32> {
    u32::try_from(value.as_u64()?).ok()
}

const GITHUB_LISTS: &str = "
query($owner: String!, $name: String!, $after: String, $isFirst: Boolean!,
      $branch: String!, $waiting: String!, $yours: String!) {
  repository(owner: $owner, name: $name) {
    defaultBranchRef { name }
    open: pullRequests(states: OPEN, first: 50, after: $after,
                       orderBy: {field: CREATED_AT, direction: DESC}) {
      pageInfo { hasNextPage endCursor }
      nodes { ...Row }
    }
    branch: pullRequests(headRefName: $branch, first: 10,
                         orderBy: {field: CREATED_AT, direction: DESC})
        @include(if: $isFirst) {
      nodes { ...Row }
    }
  }
  waiting: search(type: ISSUE, query: $waiting, first: 50) @include(if: $isFirst) {
    nodes { ...Row }
  }
  yours: search(type: ISSUE, query: $yours, first: 50) @include(if: $isFirst) {
    nodes { ...Row }
  }
}";

pub(super) const GITHUB_ROW: &str = "
fragment Row on PullRequest {
  number title state isDraft createdAt updatedAt url author { login }
  headRefName headRefOid headRepository { nameWithOwner } baseRefName
  reviewDecision latestOpinionatedReviews(first: 50, writersOnly: true) { nodes { state } }
  baseRef { refUpdateRule { requiredApprovingReviewCount } }
  statusCheckRollup { state }
}";

const GITLAB_LISTS: &str = "
query($project: ID!, $after: String, $isFirst: Boolean!, $branch: [String!], $user: String!) {
  project(fullPath: $project) {
    repository { rootRef }
    open: mergeRequests(state: opened, first: 50, after: $after, sort: CREATED_DESC) {
      pageInfo { hasNextPage endCursor }
      nodes { ...Row }
    }
    branch: mergeRequests(sourceBranches: $branch, first: 10, sort: CREATED_DESC)
        @include(if: $isFirst) {
      nodes { ...Row }
    }
    waiting: mergeRequests(state: opened, reviewerUsername: $user, first: 50, sort: CREATED_DESC)
        @include(if: $isFirst) {
      nodes { ...Row }
    }
    yours: mergeRequests(state: opened, authorUsername: $user, first: 50, sort: CREATED_DESC)
        @include(if: $isFirst) {
      nodes { ...Row }
    }
  }
}";

pub(super) const GITLAB_ROW: &str = "
fragment Row on MergeRequest {
  iid title state draft createdAt updatedAt webUrl author { username }
  sourceBranch diffHeadSha sourceProject { fullPath } targetBranch
  approvalsRequired approved approvedBy { nodes { username } }
  reviewers { nodes { username mergeRequestInteraction { reviewState } } }
  headPipeline { status }
}";

/// Only GitLab's paid edition knows this field.
pub(super) const PAID_FIELD: &str = "approvalsRequired";

fn github_review(row: &Value) -> Option<ReviewState> {
    let states = || nodes(&row["latestOpinionatedReviews"]).filter_map(|it| it["state"].as_str());
    let given = states().filter(|state| *state == "APPROVED").count();
    match row["reviewDecision"].as_str() {
        Some("APPROVED") => Some(ReviewState::Approved),
        Some("CHANGES_REQUESTED") => Some(ReviewState::ChangesRequested),
        Some(_) => {
            let rule = &row["baseRef"]["refUpdateRule"]["requiredApprovingReviewCount"];
            let needed = count(rule).filter(|needed| *needed > 0)?;
            let given = u32::try_from(given).unwrap_or(needed);
            Some(ReviewState::Approvals { given, needed })
        }
        None if states().any(|state| state == "CHANGES_REQUESTED") => {
            Some(ReviewState::ChangesRequested)
        }
        None => (given > 0).then_some(ReviewState::Approved),
    }
}

pub(super) fn github_status(state: &str) -> CheckStatus {
    match state {
        "SUCCESS" => CheckStatus::Passed,
        "FAILURE" | "ERROR" => CheckStatus::Failed,
        _ => CheckStatus::Running,
    }
}

pub(super) fn github_row(row: &Value) -> Option<PullRequestRow> {
    let state = match row["state"].as_str()? {
        "MERGED" => PullRequestState::Merged,
        "CLOSED" => PullRequestState::Closed,
        _ if row["isDraft"] == true => PullRequestState::Draft,
        _ => PullRequestState::Open,
    };
    Some(PullRequestRow {
        number: row["number"].as_u64()?,
        title: text(row, "title"),
        state,
        author: text(&row["author"], "login"),
        url: text(row, "url"),
        created: unix_time(&row["createdAt"]).unwrap_or_default(),
        updated: text(row, "updatedAt"),
        head_branch: text(row, "headRefName"),
        head_commit: text(row, "headRefOid"),
        head_repository: row["headRepository"]["nameWithOwner"]
            .as_str()
            .map(str::to_owned),
        base_branch: text(row, "baseRefName"),
        checks: row["statusCheckRollup"]["state"]
            .as_str()
            .map(github_status),
        review: github_review(row),
    })
}

pub(super) fn gitlab_status(status: &str) -> CheckStatus {
    match status {
        "SUCCESS" => CheckStatus::Passed,
        "FAILED" | "CANCELED" => CheckStatus::Failed,
        "SKIPPED" | "MANUAL" | "SCHEDULED" => CheckStatus::Neutral,
        _ => CheckStatus::Running,
    }
}

fn gitlab_review(row: &Value) -> Option<ReviewState> {
    let mut reviewers = nodes(&row["reviewers"]);
    if reviewers.any(|it| it["mergeRequestInteraction"]["reviewState"] == "REQUESTED_CHANGES") {
        return Some(ReviewState::ChangesRequested);
    }
    let given = u32::try_from(nodes(&row["approvedBy"]).count()).ok()?;
    match count(&row[PAID_FIELD]).filter(|needed| *needed > 0) {
        Some(needed) if row["approved"] != true => Some(ReviewState::Approvals { given, needed }),
        _ => (given > 0).then_some(ReviewState::Approved),
    }
}

pub(super) fn gitlab_row(row: &Value) -> Option<PullRequestRow> {
    let state = match row["state"].as_str()? {
        "merged" => PullRequestState::Merged,
        "closed" => PullRequestState::Closed,
        _ if row["draft"] == true => PullRequestState::Draft,
        _ => PullRequestState::Open,
    };
    Some(PullRequestRow {
        number: row["iid"].as_str()?.parse().ok()?,
        title: text(row, "title"),
        state,
        author: text(&row["author"], "username"),
        url: text(row, "webUrl"),
        created: unix_time(&row["createdAt"]).unwrap_or_default(),
        updated: text(row, "updatedAt"),
        head_branch: text(row, "sourceBranch"),
        head_commit: text(row, "diffHeadSha"),
        head_repository: row["sourceProject"]["fullPath"].as_str().map(str::to_owned),
        base_branch: text(row, "targetBranch"),
        checks: row["headPipeline"]["status"].as_str().map(gitlab_status),
        review: gitlab_review(row),
    })
}

fn waits_for(user: &str, row: &Value) -> bool {
    let mut reviewers = nodes(&row["reviewers"]);
    let mine = reviewers.find(|it| it["username"].as_str() == Some(user));
    let state = mine.and_then(|it| it["mergeRequestInteraction"]["reviewState"].as_str());
    !matches!(state, Some("APPROVED" | "REVIEWED" | "REQUESTED_CHANGES"))
}

pub(super) fn forgejo_row(row: &Value) -> Option<PullRequestRow> {
    let state = match row["state"].as_str()? {
        _ if row["merged"] == true => PullRequestState::Merged,
        "closed" => PullRequestState::Closed,
        _ if row["draft"] == true => PullRequestState::Draft,
        _ => PullRequestState::Open,
    };
    Some(PullRequestRow {
        number: row["number"].as_u64()?,
        title: text(row, "title"),
        state,
        author: text(&row["user"], "login"),
        url: text(row, "html_url"),
        created: unix_time(&row["created_at"]).unwrap_or_default(),
        updated: text(row, "updated_at"),
        head_branch: text(&row["head"], "ref"),
        head_commit: text(&row["head"], "sha"),
        head_repository: row["head"]["repo"]["full_name"].as_str().map(str::to_owned),
        base_branch: text(&row["base"], "ref"),
        checks: None,
        review: None,
    })
}

pub(super) fn forgejo_review(reviews: &[Value]) -> Option<ReviewState> {
    let mut latest = BTreeMap::new();
    for review in reviews {
        let counts = review["official"] == true && review["dismissed"] != true;
        if let Some(state @ ("APPROVED" | "REQUEST_CHANGES")) = review["state"].as_str()
            && counts
        {
            latest.insert(text(&review["user"], "login"), state);
        }
    }
    if latest.values().any(|state| *state == "REQUEST_CHANGES") {
        return Some(ReviewState::ChangesRequested);
    }
    (!latest.is_empty()).then_some(ReviewState::Approved)
}

pub(super) fn forgejo_status(status: &str) -> CheckStatus {
    match status {
        "success" => CheckStatus::Passed,
        "failure" | "error" => CheckStatus::Failed,
        "pending" => CheckStatus::Running,
        _ => CheckStatus::Neutral,
    }
}

impl HostInstance {
    /// Whether [`RestHostClient::overview`] leaves the checks and reviews to
    /// [`RestHostClient::complete`].
    pub fn needs_completing(&self) -> bool {
        self.kind == HostKind::Forgejo
    }
}

impl<T: HttpTransport> RestHostClient<T> {
    /// The lists of the Pull requests side bar, with `pages` pages of the open ones. Forgejo's
    /// rows get their checks and reviews from [`Self::complete`].
    pub fn overview(
        &self,
        repo: &RemoteRepoRef,
        branch: Option<&HeadBranch>,
        pages: usize,
    ) -> Result<Overview, VcsFailure> {
        self.repo_url(repo)?;
        let mut overview = match self.instance().kind {
            HostKind::GitHub => self.github_overview(repo, branch, pages),
            HostKind::GitLab => self.gitlab_overview(repo, branch, pages),
            HostKind::Forgejo => self.forgejo_overview(repo, branch, pages),
        }?;
        for row in overview.rows.values_mut() {
            row.url = self.page_url(&row.url).unwrap_or_default();
        }
        Ok(overview)
    }

    fn read_open(
        &self,
        overview: &mut Overview,
        pages: usize,
        read: fn(&Value) -> Option<PullRequestRow>,
        mut read_page: impl FnMut(&mut Overview, Option<String>) -> Result<Value, VcsFailure>,
    ) -> Result<(), VcsFailure> {
        let mut after = None;
        for _ in 0..pages.max(1) {
            let page = read_page(overview, after)?;
            let rows = overview.take(nodes(&page).filter_map(read).collect());
            overview.open.extend(rows);
            overview.has_more = page["pageInfo"]["hasNextPage"] == true;
            after = page["pageInfo"]["endCursor"].as_str().map(str::to_owned);
            if !overview.has_more {
                break;
            }
        }
        Ok(())
    }

    fn github_overview(
        &self,
        repo: &RemoteRepoRef,
        branch: Option<&HeadBranch>,
        pages: usize,
    ) -> Result<Overview, VcsFailure> {
        let open_in = format!("repo:{} is:pr is:open archived:false", repo.full_path);
        let query = format!("{GITHUB_LISTS}\n{GITHUB_ROW}");
        let mut overview = Overview::default();
        self.read_open(&mut overview, pages, github_row, |overview, after| {
            let is_first = after.is_none();
            let variables = json!({
                "owner": repo.owner,
                "name": repo.repo,
                "after": after,
                "isFirst": is_first,
                "branch": branch.map_or("", |branch| &branch.name),
                "waiting": format!("{open_in} review-requested:@me"),
                "yours": format!("{open_in} author:@me"),
            });
            let mut answer = self.graphql(&query, variables, "repository")?;
            if is_first {
                let read = |list: &Value| nodes(list).filter_map(github_row).collect::<Vec<_>>();
                let of_branch = read(&answer["repository"]["branch"]);
                overview.branch = branch.and_then(|branch| branch.pick(&of_branch));
                overview.take(of_branch);
                overview.waiting = overview.take(read(&answer["waiting"]));
                overview.yours = overview.take(read(&answer["yours"]));
                overview.default_branch = text(&answer["repository"]["defaultBranchRef"], "name");
            }
            Ok(answer["repository"]["open"].take())
        })?;
        Ok(overview)
    }

    fn gitlab_overview(
        &self,
        repo: &RemoteRepoRef,
        branch: Option<&HeadBranch>,
        pages: usize,
    ) -> Result<Overview, VcsFailure> {
        let user = self.sign_in()?.username;
        let mut query = format!("{GITLAB_LISTS}\n{GITLAB_ROW}");
        let mut overview = Overview::default();
        self.read_open(&mut overview, pages, gitlab_row, |overview, after| {
            let is_first = after.is_none();
            let branches: Vec<&str> = branch.iter().map(|branch| &*branch.name).collect();
            let variables = json!({
                "project": repo.full_path,
                "after": after,
                "isFirst": is_first,
                "branch": if branches.is_empty() { vec![""] } else { branches },
                "user": user,
            });
            let mut answer = match self.graphql(&query, variables.clone(), "project") {
                Err(failure) if failure.message.contains(PAID_FIELD) => {
                    query = query.replace(PAID_FIELD, "");
                    self.graphql(&query, variables, "project")?
                }
                answer => answer?,
            };
            let project = &mut answer["project"];
            if is_first {
                let read = |list: &Value| nodes(list).filter_map(gitlab_row).collect::<Vec<_>>();
                let of_branch = read(&project["branch"]);
                overview.branch = branch.and_then(|branch| branch.pick(&of_branch));
                overview.take(of_branch);
                let waiting = nodes(&project["waiting"]).filter(|row| waits_for(&user, row));
                overview.waiting = overview.take(waiting.filter_map(gitlab_row).collect());
                overview.yours = overview.take(read(&project["yours"]));
                overview.default_branch = text(&project["repository"], "rootRef");
            }
            Ok(project["open"].take())
        })?;
        Ok(overview)
    }

    fn forgejo_overview(
        &self,
        repo: &RemoteRepoRef,
        branch: Option<&HeadBranch>,
        pages: usize,
    ) -> Result<Overview, VcsFailure> {
        let at = self.repo_url(repo)?;
        let user = self.sign_in()?.username;
        let mut overview = Overview {
            default_branch: text(
                &self.request_json("GET", at.clone(), None)?,
                "default_branch",
            ),
            ..Overview::default()
        };
        let open = self.pages(
            &format!("{at}/pulls?state=open&limit=50&page="),
            PAGE,
            FORGEJO_PAGES,
        )?;
        let asks_me = |row: &&Value| {
            let mut asked = row["requested_reviewers"].as_array().into_iter().flatten();
            asked.any(|reviewer| reviewer["login"].as_str() == Some(&*user))
        };
        let asked = open.iter().filter(asks_me);
        overview.waiting = asked.filter_map(|row| row["number"].as_u64()).collect();
        let rows: Vec<PullRequestRow> = open.iter().filter_map(forgejo_row).collect();
        let mine = rows.iter().filter(|row| row.author == user);
        overview.yours = mine.map(|row| row.number).collect();
        if let Some(branch) = branch {
            overview.branch = branch.pick(&rows);
            if overview.branch.is_none() {
                let name = super::percent_encode(&branch.name);
                let url = format!("{at}/pulls?state=closed&head={name}&limit=10&page=");
                let closed = self.pages(&url, 10, 1)?;
                let closed: Vec<PullRequestRow> = closed.iter().filter_map(forgejo_row).collect();
                overview.branch = branch.pick(&closed);
                overview.take(closed);
            }
        }
        overview.open = overview.take(rows);
        overview.has_more = overview.open.len() > pages * PAGE;
        overview.open.truncate(pages * PAGE);
        Ok(overview)
    }

    /// Reads the checks and reviews that Forgejo gives only one pull request at a time. It keeps
    /// what `before`, which is complete, knows about rows that didn't change.
    pub fn complete(
        &self,
        repo: &RemoteRepoRef,
        overview: &mut Overview,
        before: Option<&Overview>,
    ) -> Result<(), VcsFailure> {
        let at = self.repo_url(repo)?;
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        let now = now.map_or(0, |now| now.as_secs() as i64);
        let of_branch = overview.branch;
        let shown: Vec<u64> = [&overview.waiting, &overview.yours, &overview.open]
            .into_iter()
            .flatten()
            .chain(&overview.branch)
            .copied()
            .collect();
        for number in shown {
            let Some(row) = overview.rows.get_mut(&number) else {
                continue;
            };
            let known = before.and_then(|before| before.row(number));
            let same = known.filter(|known| known.updated == row.updated);
            if row.review.is_none() {
                row.review = match same {
                    Some(known) => known.review,
                    None => {
                        let url = format!("{at}/pulls/{number}/reviews?limit=50&page=");
                        forgejo_review(&self.pages(&url, PAGE, FORGEJO_PAGES)?)
                    }
                };
            }
            if row.checks.is_none() {
                let updated = unix_time(&json!(row.updated)).unwrap_or_default();
                let may_start = of_branch == Some(number) || now - updated < CHECKS_MAY_START;
                let is_settled = |known: &&PullRequestRow| {
                    known.head_commit == row.head_commit
                        && match known.checks {
                            Some(CheckStatus::Passed) => true,
                            Some(CheckStatus::Running) => false,
                            _ => !may_start,
                        }
                };
                row.checks = match known.filter(is_settled) {
                    Some(known) => known.checks,
                    None => self.forgejo_rollup(&at, &row.head_commit)?,
                };
            }
        }
        Ok(())
    }

    pub(super) fn forgejo_rollup(
        &self,
        at: &str,
        commit: &str,
    ) -> Result<Option<CheckStatus>, VcsFailure> {
        let commit = super::client::encode_segment("commit", commit)?;
        let url = format!("{at}/commits/{commit}/status?limit=1");
        match self.request_json("GET", url, None) {
            Ok(answer) => {
                let has_checks = answer["total_count"].as_u64().unwrap_or(0) > 0;
                let state = answer["state"].as_str().filter(|_| has_checks);
                Ok(state.map(forgejo_status))
            }
            Err(failure) if failure.problem == VcsProblem::NoFile => Ok(None),
            Err(failure) => Err(failure),
        }
    }
}
