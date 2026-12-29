use serde_json::{Value, json};

use crate::error::VcsFailure;
use crate::hosts::client::{RestHostClient, encode_segment};
use crate::hosts::discussion::{Discussion, TextLine, Thread};
use crate::hosts::read::missing;
use crate::hosts::{
    HostKind, HttpTransport, MergeMethod, RemoteRepoRef, ReviewEvent, validate_path_segment,
};

/// A comment on a text line, not sent yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineComment {
    pub path: String,
    /// Where the base has the file, if it was renamed.
    pub old_path: Option<String>,
    pub line: TextLine,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewReview {
    pub event: ReviewEvent,
    pub body: String,
    pub comments: Vec<LineComment>,
}

/// The end of a review that a site took only in part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsent {
    pub failure: VcsFailure,
    /// The comments before this one are at the site. The review's own text comes after them all.
    pub first: usize,
}

const REPLY: &str = "
mutation($thread: ID!, $body: String!) {
  addPullRequestReviewThreadReply(input: {pullRequestReviewThreadId: $thread, body: $body}) {
    comment { id }
  }
}";
const RESOLVE: &str = "
mutation($id: ID!) { resolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }";
const UNRESOLVE: &str = "
mutation($id: ID!) { unresolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }";
const READY: &str = "
mutation($id: ID!) {
  markPullRequestReadyForReview(input: {pullRequestId: $id}) { pullRequest { isDraft } }
}";
const TO_DRAFT: &str = "
mutation($id: ID!) {
  convertPullRequestToDraft(input: {pullRequestId: $id}) { pullRequest { isDraft } }
}";

const DRAFT_MARKS: [&str; 4] = ["Draft:", "[Draft]", "(Draft)", "WIP:"];

fn without_draft_mark(title: &str) -> &str {
    let mut title = title.trim_start();
    while let Some(rest) = DRAFT_MARKS.iter().find_map(|mark| {
        let start = title.get(..mark.len())?;
        start
            .eq_ignore_ascii_case(mark)
            .then(|| &title[mark.len()..])
    }) {
        title = rest.trim_start();
    }
    title
}

impl<T: HttpTransport> RestHostClient<T> {
    fn post(&self, url: String, body: Value) -> Result<Value, VcsFailure> {
        self.request_json("POST", url, Some(body))
    }

    fn request_url(&self, repo: &RemoteRepoRef, number: u64) -> Result<String, VcsFailure> {
        let requests = match self.instance().kind {
            HostKind::GitHub | HostKind::Forgejo => "pulls",
            HostKind::GitLab => "merge_requests",
        };
        Ok(format!("{}/{requests}/{number}", self.repo_url(repo)?))
    }

    pub(super) fn send_comment(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        body: &str,
    ) -> Result<(), VcsFailure> {
        let url = match self.instance().kind {
            HostKind::GitLab => format!("{}/notes", self.request_url(repo, number)?),
            _ => format!("{}/issues/{number}/comments", self.repo_url(repo)?),
        };
        self.post(url, json!({ "body": body })).map(|_| ())
    }

    pub(super) fn send_reply(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread: &Thread,
        body: &str,
    ) -> Result<(), VcsFailure> {
        let at = self.request_url(repo, number)?;
        let answer = match self.instance().kind {
            HostKind::GitHub => {
                let variables = json!({"thread": thread.id, "body": body});
                self.graphql(REPLY, variables, "addPullRequestReviewThreadReply")
            }
            HostKind::GitLab => {
                let thread = encode_segment("thread", &thread.id)?;
                let url = format!("{at}/discussions/{thread}/notes");
                self.post(url, json!({ "body": body }))
            }
            HostKind::Forgejo => {
                let mut comment = forgejo_place(&thread.path, thread.line);
                comment["body"] = json!(body);
                match thread.review {
                    Some(review) => self.post(format!("{at}/reviews/{review}/comments"), comment),
                    None => {
                        let review = json!({"event": "COMMENT", "comments": [comment]});
                        self.post(format!("{at}/reviews"), review)
                    }
                }
            }
        };
        answer.map(|_| ())
    }

    pub(super) fn resolve_thread(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread: &str,
        is_resolved: bool,
    ) -> Result<(), VcsFailure> {
        let at = self.request_url(repo, number)?;
        validate_path_segment("thread", thread)?;
        if self.instance().kind == HostKind::GitHub {
            let (query, needed) = if is_resolved {
                (RESOLVE, "resolveReviewThread")
            } else {
                (UNRESOLVE, "unresolveReviewThread")
            };
            let variables = json!({ "id": thread });
            return self.graphql(query, variables, needed).map(|_| ());
        }
        let thread = encode_segment("thread", thread)?;
        let url = format!("{at}/discussions/{thread}");
        let body = json!({ "resolved": is_resolved });
        self.request_json("PUT", url, Some(body)).map(|_| ())
    }

    pub(super) fn send_review(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        review: &NewReview,
    ) -> Result<Option<Unsent>, VcsFailure> {
        about.require_can_submit(review.event)?;
        let at = self.request_url(repo, about.request.number)?;
        let kind = self.instance().kind;
        if kind == HostKind::GitLab {
            return self.submit_gitlab_review(&at, about, review);
        }
        let event = match (review.event, kind) {
            (ReviewEvent::Comment, _) => "COMMENT",
            (ReviewEvent::Approve, HostKind::Forgejo) => "APPROVED",
            (ReviewEvent::Approve, _) => "APPROVE",
            (ReviewEvent::RequestChanges, _) => "REQUEST_CHANGES",
        };
        let comments = review.comments.iter().map(|comment| {
            let mut sent = match (kind, comment.line) {
                (HostKind::Forgejo, line) => forgejo_place(&comment.path, Some(line)),
                (_, TextLine { new: Some(new), .. }) => {
                    json!({"path": comment.path, "side": "RIGHT", "line": new})
                }
                (_, TextLine { old, .. }) => {
                    json!({"path": comment.path, "side": "LEFT", "line": old})
                }
            };
            sent["body"] = json!(comment.body);
            sent
        });
        let body = json!({
            "commit_id": about.request.head_commit,
            "event": event,
            "body": review.body,
            "comments": comments.collect::<Vec<_>>(),
        });
        self.post(format!("{at}/reviews"), body).map(|_| None)
    }

    fn drop_drafts(&self, at: &str, drafts: &[u64]) {
        for draft in drafts {
            let _ = self.request_raw("DELETE", format!("{at}/draft_notes/{draft}"), None);
        }
    }

    fn submit_gitlab_review(
        &self,
        at: &str,
        about: &Discussion,
        review: &NewReview,
    ) -> Result<Option<Unsent>, VcsFailure> {
        let (base, start) = &about.positions;
        let mut notes: Vec<Value> = review
            .comments
            .iter()
            .map(|comment| {
                let old_path = comment.old_path.as_ref().unwrap_or(&comment.path);
                json!({"note": comment.body, "position": {
                    "position_type": "text",
                    "base_sha": base,
                    "start_sha": start,
                    "head_sha": about.request.head_commit,
                    "old_path": old_path,
                    "new_path": comment.path,
                    "old_line": comment.line.old,
                    "new_line": comment.line.new,
                }})
            })
            .collect();
        if !review.body.is_empty() {
            notes.push(json!({ "note": review.body }));
        }
        let mut drafts = Vec::new();
        for note in &notes {
            let made = self.post(format!("{at}/draft_notes"), note.clone());
            match made.and_then(|made| made["id"].as_u64().ok_or_else(missing)) {
                Ok(draft) => drafts.push(draft),
                Err(failure) => {
                    self.drop_drafts(at, &drafts);
                    return Err(failure);
                }
            }
        }
        let approves = review.event == ReviewEvent::Approve && !about.has_approved;
        if approves {
            let body = json!({ "sha": about.request.head_commit });
            if let Err(failure) = self.post(format!("{at}/approve"), body) {
                self.drop_drafts(at, &drafts);
                return Err(failure);
            }
        }
        for (first, draft) in drafts.iter().enumerate() {
            let url = format!("{at}/draft_notes/{draft}/publish");
            if let Err(failure) = self.request_raw("PUT", url, None) {
                self.drop_drafts(at, &drafts[first..]);
                return Ok(Some(Unsent { failure, first }));
            }
        }
        Ok(None)
    }

    pub(super) fn merge_request(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        method: MergeMethod,
    ) -> Result<(), VcsFailure> {
        let at = self.request_url(repo, about.request.number)?;
        let name = match method {
            MergeMethod::Merge => "merge",
            MergeMethod::Squash => "squash",
            MergeMethod::Rebase => "rebase",
        };
        let head = &about.request.head_commit;
        let (how, body) = match self.instance().kind {
            HostKind::GitHub => ("PUT", json!({"merge_method": name, "sha": head})),
            HostKind::GitLab => {
                let squash = method == MergeMethod::Squash;
                ("PUT", json!({"squash": squash, "sha": head}))
            }
            HostKind::Forgejo => ("POST", json!({"Do": name, "head_commit_id": head})),
        };
        self.request_json(how, format!("{at}/merge"), Some(body))
            .map(|_| ())
    }

    fn edit(&self, at: String, body: Value) -> Result<(), VcsFailure> {
        let how = match self.instance().kind {
            HostKind::GitLab => "PUT",
            _ => "PATCH",
        };
        self.request_json(how, at, Some(body)).map(|_| ())
    }

    pub fn close(&self, repo: &RemoteRepoRef, number: u64) -> Result<(), VcsFailure> {
        let body = match self.instance().kind {
            HostKind::GitLab => json!({"state_event": "close"}),
            _ => json!({"state": "closed"}),
        };
        self.edit(self.request_url(repo, number)?, body)
    }

    pub fn set_draft(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        is_draft: bool,
    ) -> Result<(), VcsFailure> {
        let at = self.request_url(repo, about.request.number)?;
        let kind = self.instance().kind;
        if kind == HostKind::GitHub {
            let (query, needed) = if is_draft {
                (TO_DRAFT, "convertPullRequestToDraft")
            } else {
                (READY, "markPullRequestReadyForReview")
            };
            return self
                .graphql(query, json!({ "id": about.id }), needed)
                .map(|_| ());
        }
        let title = without_draft_mark(&about.request.title);
        let title = match (is_draft, kind) {
            (false, _) => title.to_owned(),
            (true, HostKind::GitLab) => format!("Draft: {title}"),
            (true, _) => format!("WIP: {title}"),
        };
        self.edit(at, json!({ "title": title }))
    }
}

fn forgejo_place(path: &str, line: Option<TextLine>) -> Value {
    let line = line.unwrap_or(TextLine {
        old: None,
        new: None,
    });
    let old = line.old.filter(|_| line.new.is_none());
    json!({
        "path": path,
        "new_position": line.new.unwrap_or(0),
        "old_position": old.unwrap_or(0),
    })
}
