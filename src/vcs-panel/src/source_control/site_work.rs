use std::path::PathBuf;

use gpui::{App, AppContext as _, AsyncApp};
use hikari_vcs::hosts::discussion::{Discussion, TextLine, Thread};
use hikari_vcs::hosts::review::{LineComment, NewReview};
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::hosts::{CheckItem, GitHostClient, MergeMethod, ReviewEvent};
use hikari_vcs::{GitWork, SettledWork, VcsFailure, VcsProblem};
use serde_json::{Value, json};

use super::thread_work::{StillWanted, require_wanted};
use crate::accounts::accounts;
use crate::pull_requests::{Hosted, pull_requests};

fn failed(problem: VcsProblem, message: &str) -> VcsFailure {
    VcsFailure::new(problem, message)
}

fn changed_meanwhile() -> VcsFailure {
    let message = "The pull request or the repository changed since the user was asked.";
    failed(VcsProblem::ChangedMeanwhile, message)
}

pub(super) fn place_of(at: &Hosted) -> String {
    format!("{}/{}", at.instance.host, at.repo.full_path)
}

pub(super) fn instances(cx: &App) -> Value {
    let accounts = accounts(cx);
    let sites = accounts.iter().flat_map(|it| it.read(cx).sites());
    let instances = sites.map(|site| {
        let mut told = json!({ "host": site.instance.host, "kind": site.instance.kind });
        if let Some(user) = site.user() {
            told["user"] = json!(user);
        }
        told
    });
    json!({ "instances": instances.collect::<Vec<_>>() })
}

pub(super) fn checks_told(checks: &[CheckItem]) -> Vec<Value> {
    let told = checks.iter().map(|check| {
        let mut told = json!({ "name": check.name, "status": check.status });
        if let Some(url) = &check.url {
            told["url"] = json!(url);
        }
        told
    });
    told.collect()
}

fn commit_of(at: &Hosted, asked: Option<&String>) -> Result<String, VcsFailure> {
    let pushed = || at.head.as_ref().map(|head| head.commit.clone());
    asked.cloned().or_else(pushed).ok_or_else(|| {
        let message = "The current branch isn't pushed. Give a commit.";
        failed(VcsProblem::NoRef, message)
    })
}

fn find_thread<'a>(about: &'a Discussion, id: &str) -> Result<&'a Thread, VcsFailure> {
    let found = about.threads.iter().find(|thread| thread.id == id);
    found.ok_or_else(|| {
        let message = "The pull request has no such thread.";
        failed(VcsProblem::NoRef, message)
    })
}

fn method_of(about: &Discussion, asked: Option<MergeMethod>) -> Result<MergeMethod, VcsFailure> {
    let allowed = &about.methods;
    let method = asked.or(allowed.first().copied());
    let method = method.filter(|method| allowed.contains(method));
    method.ok_or_else(|| {
        let message = "The site doesn't let the user merge this way.";
        failed(VcsProblem::Conflict, message)
    })
}

fn method_name(method: MergeMethod) -> (&'static str, &'static str) {
    match method {
        MergeMethod::Merge => ("merge", "merges"),
        MergeMethod::Squash => ("squash", "squashes"),
        MergeMethod::Rebase => ("rebase", "rebases"),
    }
}

fn text_line(line: Option<TextLine>) -> String {
    let line = line.and_then(|line| line.new.or(line.old));
    line.map(|line| format!(":{line}")).unwrap_or_default()
}

fn tell_thread(settled: &mut SettledWork, thread: &Thread) {
    let place = format!("{}{}", thread.path, text_line(thread.line));
    settled.tell("place", place);
    if let Some(first) = thread.comments.first() {
        settled.tell("thread", format!("{}: {}", first.author, first.body));
    }
}

fn line_comment(work: &GitWork) -> Result<Option<LineComment>, VcsFailure> {
    let GitWork::Comment {
        text,
        thread,
        path,
        line,
        old_line,
        old_path,
        ..
    } = work
    else {
        return Ok(None);
    };
    let has_line = line.is_some() || old_line.is_some();
    match path {
        None if !has_line && old_path.is_none() => Ok(None),
        Some(path) if has_line && thread.is_none() => Ok(Some(LineComment {
            path: path.clone(),
            old_path: old_path.clone(),
            line: TextLine {
                old: *old_line,
                new: *line,
            },
            body: text.clone(),
        })),
        _ => {
            let message = "Give a path with line or oldLine, or a thread, or none of them.";
            Err(failed(VcsProblem::Failed, message))
        }
    }
}

fn settle_about(
    work: &GitWork,
    about: &Discussion,
    settled: &mut SettledWork,
) -> Result<(), VcsFailure> {
    let request = &about.request;
    let shown = format!("#{} {}", request.number, request.title);
    match work {
        GitWork::Comment { text, thread, .. } => {
            settled.tell("comments_on", shown);
            if let Some(thread) = thread {
                tell_thread(settled, find_thread(about, thread)?);
            }
            if let Some(comment) = line_comment(work)? {
                settled.pin("head", &*request.head_commit);
                let place = format!("{}{}", comment.path, text_line(Some(comment.line)));
                settled.tell("place", place);
            }
            settled.tell("text", text);
        }
        GitWork::SubmitReview { verdict, text, .. } => {
            settled.pin("head", &*request.head_commit);
            let what = match verdict {
                ReviewEvent::Comment => "comments_on",
                ReviewEvent::Approve => "approves",
                ReviewEvent::RequestChanges => "requests_changes_in",
            };
            settled.tell(what, shown);
            settled.tell("text", text);
        }
        GitWork::ResolveThread {
            thread, resolved, ..
        } => {
            let what = if *resolved {
                "resolves_thread_in"
            } else {
                "reopens_thread_in"
            };
            settled.tell(what, shown);
            tell_thread(settled, find_thread(about, thread)?);
        }
        GitWork::MergePullRequest { method, .. } => {
            let (name, what) = method_name(method_of(about, *method)?);
            settled.pin("method", name);
            settled.pin("head", &*request.head_commit);
            settled.tell(what, shown);
            settled.pin("target", &*request.base_branch);
            settled.tell("target", &*request.base_branch);
        }
        _ => {}
    }
    Ok(())
}

fn number_of(work: &GitWork) -> Option<u64> {
    match work {
        GitWork::Comment { number, .. }
        | GitWork::SubmitReview { number, .. }
        | GitWork::ResolveThread { number, .. }
        | GitWork::MergePullRequest { number, .. } => Some(*number),
        _ => None,
    }
}

/// Reads what the pull request is now, for the question to the user.
pub(super) async fn settle_site_work(
    work: &GitWork,
    (at, hosts): (Hosted, Hosts),
    settled: &mut SettledWork,
    cx: &AsyncApp,
) -> Result<(), VcsFailure> {
    let place = place_of(&at);
    settled.pin("to", &*place);
    settled.tell("to", place);
    if let GitWork::RerunChecks { commit, .. } = work {
        let commit = commit_of(&at, commit.as_ref())?;
        settled.tell("runs_again", &*commit);
        settled.pin("commit", commit);
    }
    let Some(number) = number_of(work) else {
        return Ok(());
    };
    let read = cx.background_spawn(async move {
        let client = hosts.client(at.instance);
        client.discussion(&at.repo, number)
    });
    settle_about(work, &read.await?, settled)
}

fn require_same_request(work: &GitWork, about: &Discussion) -> Result<(), VcsFailure> {
    let (GitWork::Comment { head, .. }
    | GitWork::SubmitReview { head, .. }
    | GitWork::MergePullRequest { head, .. }) = work
    else {
        return Ok(());
    };
    let target = match work {
        GitWork::MergePullRequest { target, .. } => target.as_ref(),
        _ => None,
    };
    let is_other = |asked: Option<&String>, now: &String| asked.is_some_and(|asked| asked != now);
    let now = &about.request;
    if is_other(head.as_ref(), &now.head_commit) || is_other(target, &now.base_branch) {
        return Err(changed_meanwhile());
    }
    Ok(())
}

fn do_at_site(
    work: &GitWork,
    at: &Hosted,
    client: &dyn GitHostClient,
) -> Result<Value, VcsFailure> {
    let repo = &at.repo;
    let about = number_of(work).map(|number| client.discussion(repo, number));
    let about = about.transpose()?;
    let send = |about: &Discussion, review: &NewReview| {
        let unsent = client.submit_review(repo, about, review)?;
        unsent.map_or(Ok(()), |unsent| Err(unsent.failure))
    };
    match (work, &about) {
        (GitWork::Checks { commit }, _) => {
            let commit = commit_of(at, commit.as_ref())?;
            let checks = client.checks_of(repo, &commit)?;
            return Ok(json!({ "commit": commit, "checks": checks_told(&checks) }));
        }
        (GitWork::RerunChecks { commit, .. }, _) => {
            client.run_failed_checks_again(repo, &commit_of(at, commit.as_ref())?)?;
        }
        (
            GitWork::Comment {
                number,
                text,
                thread,
                ..
            },
            Some(about),
        ) => {
            require_same_request(work, about)?;
            if let Some(comment) = line_comment(work)? {
                let review = NewReview {
                    event: ReviewEvent::Comment,
                    body: String::new(),
                    comments: vec![comment],
                };
                send(about, &review)?;
            } else if let Some(thread) = thread {
                client.reply(repo, *number, find_thread(about, thread)?, text)?;
            } else {
                client.comment(repo, *number, text)?;
            }
        }
        (GitWork::SubmitReview { verdict, text, .. }, Some(about)) => {
            require_same_request(work, about)?;
            let review = NewReview {
                event: *verdict,
                body: text.clone(),
                comments: Vec::new(),
            };
            send(about, &review)?;
        }
        (
            GitWork::ResolveThread {
                number,
                thread,
                resolved,
                ..
            },
            Some(about),
        ) => {
            let thread = find_thread(about, thread)?;
            client.set_resolved(repo, *number, &thread.id, *resolved)?;
        }
        (GitWork::MergePullRequest { method, .. }, Some(about)) => {
            require_same_request(work, about)?;
            client.merge(repo, about, method_of(about, *method)?)?;
        }
        _ => return Err(failed(VcsProblem::Failed, "This isn't done at the site.")),
    }
    Ok(json!({}))
}

/// Does `work` at the site of the repository at `root`.
pub(super) async fn do_site_work(
    (work, still_wanted): (GitWork, StillWanted),
    (at, hosts): (Hosted, Hosts),
    root: PathBuf,
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    let (GitWork::Comment { to, .. }
    | GitWork::SubmitReview { to, .. }
    | GitWork::ResolveThread { to, .. }
    | GitWork::MergePullRequest { to, .. }
    | GitWork::RerunChecks { to, .. }) = &work
    else {
        let read = cx.background_spawn(async move {
            let client = hosts.client(at.instance.clone());
            do_at_site(&work, &at, &client)
        });
        return read.await;
    };
    if to.as_ref().is_some_and(|asked| *asked != place_of(&at)) {
        return Err(changed_meanwhile());
    }
    let sent = cx.background_spawn(async move {
        require_wanted(&still_wanted)?;
        let client = hosts.client(at.instance.clone());
        do_at_site(&work, &at, &client)
    });
    let done = sent.await;
    cx.update(|cx| {
        if let Some(pull_requests) = pull_requests(cx) {
            pull_requests.update(cx, |it, cx| it.read(&root, cx));
        }
    });
    done
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::{env, process};

    use hikari_seams::NoopCredentialStore;
    use hikari_vcs::hosts::accounts::TokenGrant;
    use hikari_vcs::hosts::sign_in::{HostSignIn, HostSignIns, Keep};
    use hikari_vcs::hosts::{
        HostInstance, HttpRequest, HttpResponse, HttpTransport, SignInMethod, parse_remote_url,
    };

    use super::*;

    /// A pull request that can get another commit or target. It keeps what is sent to it.
    struct Site {
        head: Mutex<&'static str>,
        target: Mutex<&'static str>,
        sent: Mutex<Vec<String>>,
    }

    impl HttpTransport for Site {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
            if !request.url.ends_with("/graphql") {
                let sent = format!("{} {}", request.method, request.url);
                self.sent.lock().unwrap().push(sent);
                return Ok(HttpResponse {
                    status: 200,
                    headers: Vec::new(),
                    body: b"{}".to_vec(),
                });
            }
            let answer = json!({"data": {"repository": {
                "viewerPermission": "WRITE",
                "squashMergeAllowed": true,
                "pullRequest": {
                    "number": 7, "title": "Signs", "state": "OPEN",
                    "baseRefName": *self.target.lock().unwrap(),
                    "headRefOid": *self.head.lock().unwrap(),
                },
            }}});
            Ok(HttpResponse {
                status: 200,
                headers: Vec::new(),
                body: answer.to_string().into_bytes(),
            })
        }
    }

    #[test]
    fn a_pull_request_that_changed_since_the_question_isnt_merged_or_approved() {
        let site = Arc::new(Site {
            head: Mutex::new("seen"),
            target: Mutex::new("main"),
            sent: Mutex::default(),
        });
        let locks = env::temp_dir().join(format!("hikari-site-work-{}", process::id()));
        let sign_ins = HostSignIns::new(Arc::new(NoopCredentialStore), locks);
        let grant = TokenGrant::pasted("token");
        let ana = HostSignIn::new("ana".to_owned(), SignInMethod::Token, grant);
        sign_ins
            .save("github.com", &ana, Keep::UntilClosed)
            .unwrap();
        let hosts = Hosts::new(site.clone(), Arc::new(sign_ins));
        let client = hosts.client(HostInstance::github_com());
        let at = Hosted {
            instance: HostInstance::github_com(),
            repo: parse_remote_url("https://github.com/fansub/show.git").unwrap(),
            remote: "origin".to_owned(),
            user: "ana".to_owned(),
            head: None,
        };
        let ask = |operation: &str, mut params: Value| {
            let work = GitWork::read(operation, &params).unwrap();
            let about = client.discussion(&at.repo, 7).unwrap();
            let mut settled = SettledWork::default();
            settle_about(&work, &about, &mut settled).unwrap();
            params.as_object_mut().unwrap().extend(settled.params);
            GitWork::read(operation, &params).unwrap()
        };
        let merge = ask("hosts.merge", json!({ "number": 7 }));
        let approval = json!({ "number": 7, "verdict": "approve" });
        let approve = ask("hosts.review_submit", approval);

        *site.head.lock().unwrap() = "pushed later";
        for work in [&merge, &approve] {
            let refused = do_at_site(work, &at, &client).unwrap_err();
            assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile);
        }
        *site.head.lock().unwrap() = "seen";
        *site.target.lock().unwrap() = "release";
        let refused = do_at_site(&merge, &at, &client).unwrap_err();
        assert_eq!(refused.problem, VcsProblem::ChangedMeanwhile);
        assert_eq!(*site.sent.lock().unwrap(), Vec::<String>::new());

        *site.target.lock().unwrap() = "main";
        do_at_site(&merge, &at, &client).unwrap();
        let sent = "PUT https://api.github.com/repos/fansub/show/pulls/7/merge";
        assert_eq!(*site.sent.lock().unwrap(), [sent]);
    }
}
