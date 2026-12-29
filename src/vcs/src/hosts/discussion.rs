use std::collections::HashMap;

use serde::Serialize;
use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::client::{RestHostClient, encode_segment};
use crate::hosts::overview::{
    FORGEJO_PAGES, GITHUB_ROW, GITLAB_ROW, PAGE, PAID_FIELD, PullRequestRow, ReviewState,
    forgejo_review, forgejo_row, github_row, gitlab_row, nodes,
};
use crate::hosts::read::{missing, text, unix_time};
use crate::hosts::{
    CheckStatus, HostKind, HttpTransport, MergeMethod, PullRequestState, RemoteRepoRef, ReviewEvent,
};

const MOST_PAGES: usize = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Comment(String),
    Review {
        verdict: Verdict,
        body: String,
    },
    Commit {
        commit: String,
        summary: String,
        /// The site checked its signature.
        is_verified: bool,
    },
    /// What GitLab says that somebody did.
    Note(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Event {
    pub author: String,
    /// Seconds since 1970.
    pub at: i64,
    pub kind: EventKind,
}

/// A place in a changed file: the text line before the change, after it, or both for a line that
/// didn't change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TextLine {
    pub old: Option<u32>,
    pub new: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ThreadComment {
    pub author: String,
    pub at: i64,
    pub body: String,
}

/// Comments on one place in a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Thread {
    pub id: String,
    pub path: String,
    /// `None` for the whole file.
    pub line: Option<TextLine>,
    /// How many text lines it is about, with `line` as the last.
    pub length: usize,
    /// The commit in which `line` counts, unless that is unknown.
    pub commit: Option<String>,
    /// The line changed after the comment.
    pub is_outdated: bool,
    pub is_resolved: bool,
    pub can_resolve: bool,
    pub comments: Vec<ThreadComment>,
    /// The review a reply joins on Forgejo.
    #[serde(skip)]
    pub(super) review: Option<u64>,
    /// What the text line was when Forgejo took the comment.
    #[serde(skip)]
    pub(super) said_of: Option<String>,
}

/// Why a pull request can't be merged now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Blocked {
    /// The account may not merge here.
    NotAllowed,
    Finished,
    Draft,
    Conflicts,
    Behind,
    ChecksFailed,
    ChecksRunning,
    /// How many are missing, when the site says so.
    Approvals(Option<u32>),
    ChangesRequested,
    OpenThreads,
    /// The site is still finding out.
    Unknown,
    /// A rule of the site, as the site names it.
    Other(String),
}

/// Everything the Pull request tab shows besides the files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Discussion {
    pub request: PullRequestRow,
    pub body: String,
    /// The base branch's commit when the site last looked.
    pub base_commit: String,
    pub methods: Vec<MergeMethod>,
    pub blocked: Option<Blocked>,
    /// Whether the account may close it, or make it a draft.
    pub may_edit: bool,
    pub can_request_changes: bool,
    /// The account approved it on GitLab, which takes that only once.
    pub has_approved: bool,
    /// The oldest first.
    pub events: Vec<Event>,
    pub threads: Vec<Thread>,
    /// What GraphQL calls it on GitHub.
    #[serde(skip)]
    pub(super) id: String,
    /// GitLab's `base_sha` and `start_sha`.
    #[serde(skip)]
    pub(super) positions: (String, String),
}

impl Discussion {
    /// Whether it has other commits than `shown`, so that comments being written for `shown` would
    /// land on other lines.
    pub fn has_to_wait(&self, shown: &Self, is_reviewing: bool) -> bool {
        let is_pushed = shown.request.head_commit != self.request.head_commit;
        let is_moved = shown.base_commit != self.base_commit;
        if is_reviewing {
            is_pushed || is_moved
        } else {
            is_pushed && self.request.is_open()
        }
    }

    pub fn require_can_submit(&self, event: ReviewEvent) -> Result<(), VcsFailure> {
        if event == ReviewEvent::RequestChanges && !self.can_request_changes {
            let message = "The site has no reviews that request changes.";
            return Err(VcsFailure::new(VcsProblem::Failed, message));
        }
        Ok(())
    }

    /// What people said and did since, on the commits and lines of `shown`. A new thread is left
    /// out unless its line counts in these commits.
    pub fn on_commits_of(&self, shown: &Self) -> Self {
        let head = &shown.request.head_commit;
        let threads = self.threads.iter().filter_map(|thread| {
            let known = shown.threads.iter().find(|known| known.id == thread.id);
            let Some(known) = known else {
                let is_here = thread.commit.as_ref() == Some(head);
                return is_here.then(|| thread.clone());
            };
            Some(Thread {
                path: known.path.clone(),
                line: known.line,
                length: known.length,
                commit: known.commit.clone(),
                is_outdated: known.is_outdated,
                said_of: known.said_of.clone(),
                ..thread.clone()
            })
        });
        Self {
            request: PullRequestRow {
                head_commit: head.clone(),
                checks: shown.request.checks,
                ..self.request.clone()
            },
            base_commit: shown.base_commit.clone(),
            positions: shown.positions.clone(),
            threads: threads.collect(),
            ..self.clone()
        }
    }
}

pub(super) fn is_verified_at_gitlab(signature: &Value) -> bool {
    let status = signature["verificationStatus"].as_str();
    matches!(status, Some("VERIFIED" | "VERIFIED_SYSTEM" | "VERIFIED_CA"))
}

const GITHUB_DISCUSSION: &str = "
query($owner: String!, $name: String!, $number: Int!,
      $comments: String, $reviews: String, $threads: String) {
  repository(owner: $owner, name: $name) {
    viewerPermission mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed
    pullRequest(number: $number) {
      ...Row
      id body mergeable mergeStateStatus viewerCanUpdate baseRefOid
      comments(first: 100, after: $comments) {
        pageInfo { hasNextPage endCursor }
        nodes { author { login } body createdAt }
      }
      reviews(first: 100, after: $reviews) {
        pageInfo { hasNextPage endCursor }
        nodes { author { login } body state submittedAt }
      }
      commits(last: 100) {
        nodes { commit { oid messageHeadline committedDate signature { isValid } author { name user { login } } } }
      }
      reviewThreads(first: 100, after: $threads) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id isResolved isOutdated path line originalLine startLine originalStartLine diffSide subjectType
          viewerCanResolve viewerCanUnresolve
          comments(first: 100) {
            nodes { author { login } body createdAt originalCommit { oid } }
          }
        }
      }
    }
  }
}";

const GITLAB_DISCUSSION: &str = "
query($project: ID!, $number: String!, $after: String) {
  project(fullPath: $project) {
    squashReadOnly
    mergeRequest(iid: $number) {
      ...Row
      description squash detailedMergeStatus
      userPermissions { canMerge updateMergeRequest }
      diffRefs { baseSha startSha headSha }
      commitsWithoutMergeCommits(first: 100) {
        nodes { sha title authorName authoredDate author { username } signature { verificationStatus } }
      }
      discussions(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          id resolvable resolved userPermissions { resolveNote }
          notes(first: 100) {
            nodes {
              author { username } body createdAt system
              position { newPath oldPath newLine oldLine diffRefs { headSha } }
            }
          }
        }
      }
    }
  }
}";

fn time(value: &Value) -> i64 {
    unix_time(value).unwrap_or_default()
}

fn line(value: &Value) -> Option<u32> {
    let line = u32::try_from(value.as_u64()?).ok()?;
    (line > 0).then_some(line)
}

fn with_row(query: &str, row: &str) -> String {
    format!("{query}\n{row}")
}

fn github_blocked(request: &Value, row: &PullRequestRow, may_write: bool) -> Option<Blocked> {
    if !row.is_open() {
        return Some(Blocked::Finished);
    }
    if !may_write {
        return Some(Blocked::NotAllowed);
    }
    if request["mergeable"] == "CONFLICTING" {
        return Some(Blocked::Conflicts);
    }
    match request["mergeStateStatus"].as_str() {
        _ if row.state == PullRequestState::Draft => Some(Blocked::Draft),
        Some("CLEAN" | "HAS_HOOKS" | "UNSTABLE") => None,
        Some("DIRTY") => Some(Blocked::Conflicts),
        Some("BEHIND") => Some(Blocked::Behind),
        Some("BLOCKED") => Some(match (row.review, row.checks) {
            (Some(ReviewState::ChangesRequested), _) => Blocked::ChangesRequested,
            (Some(ReviewState::Approvals { given, needed }), _) => {
                Blocked::Approvals(Some(needed.saturating_sub(given).max(1)))
            }
            (_, Some(CheckStatus::Failed)) => Blocked::ChecksFailed,
            (_, Some(CheckStatus::Running)) => Blocked::ChecksRunning,
            _ => Blocked::Other(String::new()),
        }),
        _ => Some(Blocked::Unknown),
    }
}

fn github_thread(thread: &Value) -> Option<Thread> {
    let comments = nodes(&thread["comments"]).map(|comment| ThreadComment {
        author: text(&comment["author"], "login"),
        at: time(&comment["createdAt"]),
        body: text(comment, "body"),
    });
    let is_resolved = thread["isResolved"] == true;
    let is_outdated = thread["isOutdated"] == true;
    let now = line(&thread["line"]);
    let number = now.or_else(|| line(&thread["originalLine"]));
    let place = number.filter(|_| thread["subjectType"] != "FILE");
    let first = line(&thread["startLine"]).or_else(|| line(&thread["originalStartLine"]));
    let above = number
        .zip(first)
        .map(|(last, first)| last.saturating_sub(first));
    let started = nodes(&thread["comments"]).next()?;
    let commit = started["originalCommit"]["oid"].as_str();
    Some(Thread {
        id: text(thread, "id"),
        path: text(thread, "path"),
        line: place.map(|line| match thread["diffSide"].as_str() {
            Some("LEFT") => TextLine {
                old: Some(line),
                new: None,
            },
            _ => TextLine {
                old: None,
                new: Some(line),
            },
        }),
        length: above.map_or(1, |above| above as usize + 1),
        commit: commit.filter(|_| now.is_none()).map(str::to_owned),
        is_outdated,
        is_resolved,
        can_resolve: thread[if is_resolved {
            "viewerCanUnresolve"
        } else {
            "viewerCanResolve"
        }] == true,
        comments: comments.collect(),
        review: None,
        said_of: None,
    })
}

fn github_event(review: &Value) -> Option<Event> {
    let body = text(review, "body");
    let verdict = match review["state"].as_str()? {
        "APPROVED" => Verdict::Approved,
        "CHANGES_REQUESTED" => Verdict::ChangesRequested,
        "DISMISSED" => Verdict::Dismissed,
        "COMMENTED" if !body.is_empty() => Verdict::Commented,
        _ => return None,
    };
    Some(Event {
        author: text(&review["author"], "login"),
        at: time(&review["submittedAt"]),
        kind: EventKind::Review { verdict, body },
    })
}

fn gitlab_blocked(request: &Value, row: &PullRequestRow) -> Option<Blocked> {
    if !row.is_open() {
        return Some(Blocked::Finished);
    }
    if request["userPermissions"]["canMerge"] != true {
        return Some(Blocked::NotAllowed);
    }
    let missing = match row.review {
        Some(ReviewState::Approvals { given, needed }) => Some(needed.saturating_sub(given)),
        _ => None,
    };
    let is_running = row.checks == Some(CheckStatus::Running);
    Some(match request["detailedMergeStatus"].as_str()? {
        "MERGEABLE" => return None,
        "CHECKING" | "UNCHECKED" | "PREPARING" | "APPROVALS_SYNCING" => Blocked::Unknown,
        "DRAFT_STATUS" => Blocked::Draft,
        "CONFLICT" => Blocked::Conflicts,
        "NEED_REBASE" => Blocked::Behind,
        "CI_MUST_PASS" if !is_running => Blocked::ChecksFailed,
        "CI_MUST_PASS" | "CI_STILL_RUNNING" => Blocked::ChecksRunning,
        "NOT_APPROVED" => Blocked::Approvals(missing),
        "REQUESTED_CHANGES" => Blocked::ChangesRequested,
        "DISCUSSIONS_NOT_RESOLVED" => Blocked::OpenThreads,
        other => Blocked::Other(other.to_lowercase().replace('_', " ")),
    })
}

fn gitlab_note(note: &Value) -> Option<Event> {
    let body = text(note, "body");
    let kind = if note["system"] != true {
        EventKind::Comment(body)
    } else if body.starts_with("approved this merge request") {
        EventKind::Review {
            verdict: Verdict::Approved,
            body: String::new(),
        }
    } else if body.starts_with("requested changes") {
        EventKind::Review {
            verdict: Verdict::ChangesRequested,
            body: String::new(),
        }
    } else if body.starts_with("added ") && body.contains(" commit") {
        return None;
    } else {
        EventKind::Note(body.lines().next().unwrap_or_default().to_owned())
    };
    Some(Event {
        author: text(&note["author"], "username"),
        at: time(&note["createdAt"]),
        kind,
    })
}

fn gitlab_thread(discussion: &Value, head: &str) -> Option<Thread> {
    let notes = || nodes(&discussion["notes"]).filter(|note| note["system"] != true);
    let position = &notes().next()?["position"];
    if position.is_null() {
        return None;
    }
    let commit = position["diffRefs"]["headSha"].as_str();
    let is_outdated = commit.is_some_and(|commit| commit != head);
    let place = TextLine {
        old: line(&position["oldLine"]),
        new: line(&position["newLine"]),
    };
    let comments = notes().map(|note| ThreadComment {
        author: text(&note["author"], "username"),
        at: time(&note["createdAt"]),
        body: text(note, "body"),
    });
    let id = text(discussion, "id");
    let path = position["newPath"]
        .as_str()
        .or(position["oldPath"].as_str());
    Some(Thread {
        id: id.rsplit('/').next().unwrap_or_default().to_owned(),
        path: path?.to_owned(),
        line: (place.old.is_some() || place.new.is_some()).then_some(place),
        length: 1,
        commit: commit.filter(|_| is_outdated).map(str::to_owned),
        is_outdated,
        is_resolved: discussion["resolved"] == true,
        can_resolve: discussion["resolvable"] == true
            && discussion["userPermissions"]["resolveNote"] == true,
        comments: comments.collect(),
        review: None,
        said_of: None,
    })
}

fn add_forgejo_comment(threads: &mut Vec<Thread>, comment: &Value) {
    let place = TextLine {
        old: line(&comment["original_position"]),
        new: line(&comment["position"]),
    };
    let path = text(comment, "path");
    let said = ThreadComment {
        author: text(&comment["user"], "login"),
        at: time(&comment["created_at"]),
        body: text(comment, "body"),
    };
    let hunk = comment["diff_hunk"].as_str().unwrap_or_default();
    let last = hunk.lines().rfind(|line| !line.starts_with('\\'));
    let said_of = last.and_then(|line| line.get(1..)).map(str::to_owned);
    let is_here = |thread: &&mut Thread| {
        thread.path == path && thread.line == Some(place) && thread.said_of == said_of
    };
    if let Some(thread) = threads.iter_mut().find(is_here) {
        thread.is_resolved |= comment["resolver"].is_object();
        thread.comments.push(said);
        return;
    }
    threads.push(Thread {
        id: comment["id"].to_string(),
        path,
        line: Some(place),
        length: 1,
        commit: None,
        is_outdated: false,
        is_resolved: comment["resolver"].is_object(),
        can_resolve: false,
        comments: vec![said],
        review: comment["pull_request_review_id"].as_u64(),
        said_of,
    });
}

fn in_order(mut events: Vec<Event>) -> Vec<Event> {
    events.sort_by_key(|event| event.at);
    events
}

impl<T: HttpTransport> RestHostClient<T> {
    pub(super) fn read_discussion(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
    ) -> Result<Discussion, VcsFailure> {
        self.repo_url(repo)?;
        let mut about = match self.instance().kind {
            HostKind::GitHub => self.github_discussion(repo, number),
            HostKind::GitLab => self.gitlab_discussion(repo, number),
            HostKind::Forgejo => self.forgejo_discussion(repo, number),
        }?;
        about.request.url = self.page_url(&about.request.url).unwrap_or_default();
        Ok(about)
    }

    fn find_outdated(&self, at: &str, head: &str, threads: &mut [Thread]) {
        let mut files: HashMap<String, Option<String>> = HashMap::new();
        for thread in threads {
            let line = thread.line.and_then(|line| line.new);
            let (Some(line), Some(said_of)) = (line, &thread.said_of) else {
                continue;
            };
            let file = files
                .entry(thread.path.clone())
                .or_insert_with(|| self.forgejo_file(at, &thread.path, head).ok());
            let now = file.as_ref();
            let now = now.and_then(|file| file.lines().nth(line as usize - 1));
            thread.is_outdated = now != Some(said_of);
        }
    }

    fn forgejo_file(&self, at: &str, path: &str, commit: &str) -> Result<String, VcsFailure> {
        let parts = path.split('/').map(|part| encode_segment("path", part));
        let path = parts.collect::<Result<Vec<_>, _>>()?.join("/");
        let commit = encode_segment("commit", commit)?;
        let file = self.request_raw("GET", format!("{at}/raw/{path}?ref={commit}"), None)?;
        Ok(String::from_utf8_lossy(&file.body).into_owned())
    }

    fn github_discussion(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
    ) -> Result<Discussion, VcsFailure> {
        let query = with_row(GITHUB_DISCUSSION, GITHUB_ROW);
        let lists = ["comments", "reviews", "reviewThreads"];
        let mut after = [Value::Null, Value::Null, Value::Null];
        let (mut events, mut threads) = (Vec::new(), Vec::new());
        let mut page = 0;
        let (repository, request) = loop {
            let variables = json!({
                "owner": repo.owner, "name": repo.repo, "number": number,
                "comments": after[0], "reviews": after[1], "threads": after[2],
            });
            let mut answer = self.graphql(&query, variables, "repository")?;
            let mut repository = answer["repository"].take();
            let request = repository["pullRequest"].take();
            events.extend(nodes(&request["comments"]).map(|comment| Event {
                author: text(&comment["author"], "login"),
                at: time(&comment["createdAt"]),
                kind: EventKind::Comment(text(comment, "body")),
            }));
            events.extend(nodes(&request["reviews"]).filter_map(github_event));
            threads.extend(nodes(&request["reviewThreads"]).filter_map(github_thread));
            let mut has_more = false;
            for (after, list) in after.iter_mut().zip(lists) {
                let info = &request[list]["pageInfo"];
                if info["endCursor"].is_string() {
                    *after = info["endCursor"].clone();
                }
                has_more |= info["hasNextPage"] == true;
            }
            page += 1;
            if !has_more || page == MOST_PAGES {
                break (repository, request);
            }
        };
        let row = github_row(&request).ok_or_else(missing)?;
        events.extend(nodes(&request["commits"]).map(|node| {
            let commit = &node["commit"];
            let login = commit["author"]["user"]["login"].as_str();
            Event {
                author: login.map_or_else(|| text(&commit["author"], "name"), str::to_owned),
                at: time(&commit["committedDate"]),
                kind: EventKind::Commit {
                    commit: text(commit, "oid"),
                    summary: text(commit, "messageHeadline"),
                    is_verified: commit["signature"]["isValid"] == true,
                },
            }
        }));
        let permission = repository["viewerPermission"].as_str();
        let may_write = matches!(permission, Some("ADMIN" | "MAINTAIN" | "WRITE"));
        let methods = [
            ("mergeCommitAllowed", MergeMethod::Merge),
            ("squashMergeAllowed", MergeMethod::Squash),
            ("rebaseMergeAllowed", MergeMethod::Rebase),
        ];
        let methods = methods.into_iter();
        let methods = methods.filter(|(name, _)| repository[*name] == true);
        Ok(Discussion {
            blocked: github_blocked(&request, &row, may_write),
            request: row,
            body: text(&request, "body"),
            base_commit: text(&request, "baseRefOid"),
            methods: methods.map(|(_, method)| method).collect(),
            may_edit: request["viewerCanUpdate"] == true,
            can_request_changes: true,
            has_approved: false,
            events: in_order(events),
            threads,
            id: text(&request, "id"),
            positions: Default::default(),
        })
    }

    fn gitlab_discussion(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
    ) -> Result<Discussion, VcsFailure> {
        let mut query = with_row(GITLAB_DISCUSSION, GITLAB_ROW);
        let mut after = Value::Null;
        let (mut events, mut threads) = (Vec::new(), Vec::new());
        let mut page = 0;
        let (project, request) = loop {
            let variables = json!({
                "project": repo.full_path, "number": number.to_string(), "after": after,
            });
            let mut answer = match self.graphql(&query, variables.clone(), "project") {
                Err(failure) if failure.message.contains(PAID_FIELD) => {
                    query = query.replace(PAID_FIELD, "");
                    self.graphql(&query, variables, "project")?
                }
                answer => answer?,
            };
            let mut project = answer["project"].take();
            let request = project["mergeRequest"].take();
            let head = text(&request["diffRefs"], "headSha");
            for discussion in nodes(&request["discussions"]) {
                match gitlab_thread(discussion, &head) {
                    Some(thread) => threads.push(thread),
                    None => events.extend(nodes(&discussion["notes"]).filter_map(gitlab_note)),
                }
            }
            after = request["discussions"]["pageInfo"]["endCursor"].clone();
            page += 1;
            let has_more = request["discussions"]["pageInfo"]["hasNextPage"] == true;
            if !has_more || page == MOST_PAGES {
                break (project, request);
            }
        };
        let row = gitlab_row(&request).ok_or_else(missing)?;
        events.extend(nodes(&request["commitsWithoutMergeCommits"]).map(|commit| {
            let user = commit["author"]["username"].as_str();
            Event {
                author: user.map_or_else(|| text(commit, "authorName"), str::to_owned),
                at: time(&commit["authoredDate"]),
                kind: EventKind::Commit {
                    commit: text(commit, "sha"),
                    summary: text(commit, "title"),
                    is_verified: is_verified_at_gitlab(&commit["signature"]),
                },
            }
        }));
        let methods = match (project["squashReadOnly"] == true, request["squash"] == true) {
            (false, _) => vec![MergeMethod::Merge, MergeMethod::Squash],
            (true, true) => vec![MergeMethod::Squash],
            (true, false) => vec![MergeMethod::Merge],
        };
        let refs = &request["diffRefs"];
        let user = self.sign_in()?.username;
        let has_approved = nodes(&request["approvedBy"]).any(|it| it["username"] == *user);
        Ok(Discussion {
            blocked: gitlab_blocked(&request, &row),
            request: row,
            body: text(&request, "description"),
            base_commit: text(refs, "startSha"),
            methods,
            may_edit: request["userPermissions"]["updateMergeRequest"] == true,
            can_request_changes: false,
            has_approved,
            events: in_order(events),
            threads,
            id: String::new(),
            positions: (text(refs, "baseSha"), text(refs, "startSha")),
        })
    }

    fn forgejo_discussion(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
    ) -> Result<Discussion, VcsFailure> {
        let at = self.repo_url(repo)?;
        let repository = self.request_json("GET", at.clone(), None)?;
        let request = self.request_json("GET", format!("{at}/pulls/{number}"), None)?;
        let mut row = forgejo_row(&request).ok_or_else(missing)?;
        let list = |path: &str| {
            let url = format!("{at}/{path}?limit=50&page=");
            self.pages(&url, PAGE, FORGEJO_PAGES)
        };
        let comments = self.request_json("GET", format!("{at}/issues/{number}/comments"), None)?;
        let comments = comments.as_array().into_iter().flatten();
        let mut events: Vec<Event> = comments
            .map(|comment| Event {
                author: text(&comment["user"], "login"),
                at: time(&comment["created_at"]),
                kind: EventKind::Comment(text(comment, "body")),
            })
            .collect();
        let reviews = list(&format!("pulls/{number}/reviews"))?;
        let mut threads = Vec::new();
        for review in &reviews {
            let body = text(review, "body");
            let verdict = match review["state"].as_str() {
                _ if review["dismissed"] == true => Some(Verdict::Dismissed),
                Some("APPROVED") => Some(Verdict::Approved),
                Some("REQUEST_CHANGES") => Some(Verdict::ChangesRequested),
                Some("COMMENT") if !body.is_empty() => Some(Verdict::Commented),
                _ => None,
            };
            events.extend(verdict.map(|verdict| Event {
                author: text(&review["user"], "login"),
                at: time(&review["submitted_at"]),
                kind: EventKind::Review { verdict, body },
            }));
            if review["comments_count"].as_u64().unwrap_or(0) > 0
                && let Some(id) = review["id"].as_u64()
            {
                let url = format!("{at}/pulls/{number}/reviews/{id}/comments");
                let said = self.request_json("GET", url, None)?;
                for comment in said.as_array().into_iter().flatten() {
                    add_forgejo_comment(&mut threads, comment);
                }
            }
        }
        for thread in &mut threads {
            thread.comments.sort_by_key(|comment| comment.at);
        }
        self.find_outdated(&at, &row.head_commit, &mut threads);
        let commits = list(&format!("pulls/{number}/commits"))?;
        events.extend(commits.iter().map(|commit| {
            let author = &commit["commit"]["author"];
            let login = commit["author"]["login"].as_str();
            let message = commit["commit"]["message"].as_str().unwrap_or_default();
            Event {
                author: login.map_or_else(|| text(author, "name"), str::to_owned),
                at: time(&author["date"]),
                kind: EventKind::Commit {
                    commit: text(commit, "sha"),
                    summary: message.lines().next().unwrap_or_default().to_owned(),
                    is_verified: commit["commit"]["verification"]["verified"] == true,
                },
            }
        }));
        row.review = forgejo_review(&reviews);
        row.checks = self.forgejo_rollup(&at, &row.head_commit)?;
        let methods = [
            ("allow_merge_commits", MergeMethod::Merge),
            ("allow_squash_merge", MergeMethod::Squash),
            ("allow_rebase", MergeMethod::Rebase),
        ];
        let methods = methods.into_iter();
        let methods = methods.filter(|(name, _)| repository[*name] == true);
        let may_write = repository["permissions"]["push"] == true;
        let is_mine = self.sign_in()?.username == row.author;
        let blocked = match row.state {
            PullRequestState::Merged | PullRequestState::Closed => Some(Blocked::Finished),
            _ if !may_write => Some(Blocked::NotAllowed),
            PullRequestState::Draft => Some(Blocked::Draft),
            PullRequestState::Open => (request["mergeable"] != true).then_some(Blocked::Conflicts),
        };
        Ok(Discussion {
            request: row,
            body: text(&request, "body"),
            base_commit: text(&request["base"], "sha"),
            methods: methods.map(|(_, method)| method).collect(),
            blocked,
            may_edit: may_write || is_mine,
            can_request_changes: true,
            has_approved: false,
            events: in_order(events),
            threads,
            id: String::new(),
            positions: Default::default(),
        })
    }
}
