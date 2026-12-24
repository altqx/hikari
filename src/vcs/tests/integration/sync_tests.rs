use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use hikari_vcs::hosts::HostKind;
use hikari_vcs::{
    AskpassBridge, GitEngine, PushTarget, RepoOperation, RequestedBranch, RequestedFileKind,
    SignInPrompt, TrustMode, VcsProblem, askpass_client_exchange,
};

use crate::git_engine_tests::{TempDir, commit_file, configure_repo_identity};

fn git(folder: &Path, args: &[&str]) -> String {
    let out = crate::git_command()
        .args(args)
        .current_dir(folder)
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn trusted_engine() -> GitEngine {
    let mut engine = crate::engine();
    engine.set_trust(TrustMode::Trusted);
    engine
}

/// `hub.git`, and `mine` with one commit pushed to it.
fn hub_and_mine(tmp: &TempDir, engine: &GitEngine) -> (PathBuf, PathBuf) {
    let (hub, mine) = (tmp.path.join("hub.git"), tmp.path.join("mine"));
    for folder in [&hub, &mine] {
        fs::create_dir_all(folder).unwrap();
    }
    git(&hub, &["init", "-q", "--bare", "-b", "main"]);
    engine.init(&mine, "main").unwrap();
    configure_repo_identity(&mine);
    commit_file(engine, &mine, "base\n", "Base");
    engine
        .add_remote(&mine, "origin", &hub.to_string_lossy())
        .unwrap();
    let target = engine.push_target(&mine, "main").unwrap().unwrap();
    assert!(target.sets_upstream);
    engine.push(&mine, "main", &target).unwrap();
    (hub, mine)
}

fn clone_of(hub: &Path, dest: PathBuf, engine: &GitEngine) -> PathBuf {
    engine.clone_repo(&hub.to_string_lossy(), &dest).unwrap();
    configure_repo_identity(&dest);
    dest
}

#[cfg(unix)]
#[test]
fn a_new_clone_shows_no_filtered_file_as_changed_before_it_is_trusted() {
    let tmp = TempDir::new("filtered");
    let mut engine = trusted_engine();
    let (hub, mine) = hub_and_mine(&tmp, &engine);
    fs::write(mine.join(".gitattributes"), "*.ass filter=upper\n").unwrap();
    git(&mine, &["add", ".gitattributes"]);
    git(&mine, &["commit", "-qm", "Filter"]);
    git(&mine, &["push", "-q", "origin", "main"]);
    let filter = "[filter \"upper\"]\n\tsmudge = tr a-z A-Z\n\tclean = tr A-Z a-z\n";
    fs::write(tmp.path.join(".gitconfig"), filter).unwrap();
    engine.set_home_override(Some(tmp.path.clone()));

    let dest = tmp.path.join("clone");
    engine.clone_repo(&hub.to_string_lossy(), &dest).unwrap();
    assert_eq!(fs::read(dest.join("ep01.ass")).unwrap(), b"BASE\n");
    engine.set_trust(TrustMode::Untrusted);
    assert!(engine.status(&dest).unwrap().entries.is_empty());
}

#[test]
fn push_clone_and_pull_report_progress_and_conflicts_can_be_aborted() {
    let tmp = TempDir::new("remote");
    let phases = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&phases);
    let engine = trusted_engine().for_job(Arc::new(AtomicBool::new(false)), move |p| {
        seen.lock().unwrap().push((p.phase, p.percent));
    });
    let (hub, mine) = hub_and_mine(&tmp, &engine);
    assert!(
        phases
            .lock()
            .unwrap()
            .contains(&("Writing objects".to_owned(), 100))
    );

    let theirs = clone_of(&hub, tmp.path.join("theirs"), &engine);
    commit_file(&engine, &theirs, "theirs\n", "Theirs");
    let target = engine.push_target(&theirs, "main").unwrap().unwrap();
    assert!(!target.sets_upstream);
    engine.push(&theirs, "main", &target).unwrap();
    commit_file(&engine, &mine, "mine\n", "Mine");

    for (rebase, operation) in [(false, RepoOperation::Merge), (true, RepoOperation::Rebase)] {
        let stopped = engine.pull(&mine, rebase).unwrap_err();
        assert_eq!(stopped.problem, VcsProblem::Conflict);
        assert_eq!(engine.open_operation(&mine).unwrap(), Some(operation));
        engine.abort_operation(&mine).unwrap();
        assert_eq!(engine.open_operation(&mine).unwrap(), None);
        assert_eq!(fs::read(mine.join("ep01.ass")).unwrap(), b"mine\n");
    }
}

#[test]
fn a_rejected_push_is_forced_only_over_commits_the_branch_held_and_never_on_the_default() {
    let tmp = TempDir::new("force");
    let engine = trusted_engine();
    let (hub, mine) = hub_and_mine(&tmp, &engine);
    let on_hub = |branch: &str| git(&hub, &["log", "-1", "--format=%s", branch]);

    git(&mine, &["switch", "-q", "-c", "signs", "origin/main"]);
    let target = engine.push_target(&mine, "signs").unwrap().unwrap();
    assert_eq!(
        target,
        PushTarget {
            remote: "origin".to_owned(),
            branch: "signs".to_owned(),
            sets_upstream: true,
        }
    );
    commit_file(&engine, &mine, "signs\n", "Signs");
    engine.push(&mine, "signs", &target).unwrap();
    engine.commit(&mine, "Signs, better", true).unwrap();
    let target = engine.push_target(&mine, "signs").unwrap().unwrap();
    let rejected = engine.push(&mine, "signs", &target).unwrap_err();
    assert_eq!(rejected.problem, VcsProblem::PushRejected);
    engine.force_push(&mine, "signs", &target).unwrap();
    assert_eq!(on_hub("signs"), "Signs, better");

    let theirs = clone_of(&hub, tmp.path.join("theirs"), &engine);
    git(&theirs, &["switch", "-q", "signs"]);
    commit_file(&engine, &theirs, "theirs\n", "Theirs");
    engine.push(&theirs, "signs", &target).unwrap();
    engine.fetch_in_background(&mine).unwrap();
    engine.commit(&mine, "Signs, best", true).unwrap();
    let kept = engine.force_push(&mine, "signs", &target).unwrap_err();
    assert_eq!(kept.problem, VcsProblem::PushRejected);
    assert_eq!(on_hub("signs"), "Theirs");

    git(&mine, &["switch", "-q", "-c", "local", "--track", "main"]);
    let local = engine.push_target(&mine, "local").unwrap().unwrap();
    assert_eq!((&*local.remote, local.sets_upstream), ("origin", true));
    git(&mine, &["config", "branch.local.pushRemote", "origin"]);
    let local = engine.push_target(&mine, "local").unwrap().unwrap();
    assert_eq!((&*local.remote, local.sets_upstream), ("origin", false));

    git(&mine, &["switch", "-q", "main"]);
    engine.commit(&mine, "Base, again", true).unwrap();
    let main = engine.push_target(&mine, "main").unwrap().unwrap();
    let refused = engine.force_push(&mine, "main", &main).unwrap_err();
    assert_eq!(refused.problem, VcsProblem::Failed);
    assert_eq!(on_hub("main"), "Base");
}

#[test]
fn a_rejected_push_pulls_from_where_it_was_going() {
    let tmp = TempDir::new("pull-from");
    let engine = trusted_engine();
    let (hub, mine) = hub_and_mine(&tmp, &engine);
    let theirs = clone_of(&hub, tmp.path.join("theirs"), &engine);
    let theirs_adds = |branch: &str, file: &str| {
        git(&theirs, &["switch", "-q", "-C", branch, "origin/main"]);
        fs::write(theirs.join(file), "theirs").unwrap();
        engine.stage_files(&theirs, &[file]).unwrap();
        engine.commit(&theirs, file, false).unwrap();
        git(&theirs, &["push", "-q", "origin", branch]);
    };
    let pull_then_push = |branch: &str, file: &str| {
        commit_file(&engine, &mine, &format!("{branch}\n"), "Mine");
        let target = engine.push_target(&mine, branch).unwrap().unwrap();
        let rejected = engine.push(&mine, branch, &target).unwrap_err();
        assert_eq!(rejected.problem, VcsProblem::PushRejected, "{branch}");
        engine.pull_from(&mine, &target).unwrap();
        assert!(mine.join(file).exists(), "{branch}");
        engine.push(&mine, branch, &target).unwrap();
    };

    theirs_adds("signs", "first.txt");
    git(&mine, &["switch", "-q", "-c", "signs", "main"]);
    pull_then_push("signs", "first.txt");

    theirs_adds("karaoke", "second.txt");
    git(&mine, &["switch", "-q", "-c", "karaoke", "origin/main"]);
    git(&mine, &["config", "push.default", "current"]);
    pull_then_push("karaoke", "second.txt");
}

#[test]
fn the_bridge_answers_only_with_its_token_and_passes_a_refusal_on() {
    let bridge = AskpassBridge::start(|prompt| {
        matches!(prompt, SignInPrompt::UserName { .. }).then(|| "alice".to_owned())
    })
    .unwrap();
    let addr = bridge.addr().to_string();
    let ask =
        |token: &str, prompt: &str| askpass_client_exchange(&addr, token, prompt, true).unwrap();
    let user = "Username for 'https://git.example.org': ";
    assert_eq!(ask(bridge.token(), user).as_deref(), Some("alice"));
    assert_eq!(ask(bridge.token(), "Password for 'https://a@b': "), None);
    assert_eq!(ask("bad-token", user), None);
}

#[cfg(unix)]
mod over_http {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    use super::*;

    const ANA_AND_RIGHT: &str = "Authorization: Basic YW5hOnJpZ2h0";

    fn answer(stream: TcpStream, hub: &Path) -> std::io::Result<()> {
        let mut lines = BufReader::new(&stream).lines();
        let request = lines.next().unwrap_or(Ok(String::new()))?;
        let mut signed_in = false;
        for line in lines {
            let line = line?;
            signed_in |= line == ANA_AND_RIGHT;
            if line.is_empty() {
                break;
            }
        }
        let path = request.split(['?', ' ']).nth(1).unwrap_or("/");
        let file = fs::read(hub.join(path.trim_start_matches("/hub.git/")));
        let (status, body) = match file {
            _ if !signed_in => ("401 Unauthorized", Vec::new()),
            Ok(body) => ("200 OK", body),
            Err(_) => ("404 Not Found", Vec::new()),
        };
        let mut stream = &stream;
        write!(
            stream,
            "HTTP/1.1 {status}\r\nWWW-Authenticate: Basic realm=\"hub\"\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )?;
        stream.write_all(&body)
    }

    fn serve(hub: PathBuf) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = answer(stream, &hub);
            }
        });
        address.to_string()
    }

    #[test]
    fn a_clone_asks_for_the_sign_in_and_keeps_no_password() {
        let tmp = TempDir::new("sign-in");
        let mut engine = trusted_engine();
        let (hub, _) = hub_and_mine(&tmp, &engine);
        git(&hub, &["update-server-info"]);
        let site = serve(hub);
        fs::write(tmp.path.join(".gitconfig"), "[credential]\n\thelper =\n").unwrap();
        engine.set_home_override(Some(tmp.path.clone()));

        let bridge = AskpassBridge::start(|_| None).unwrap();
        let mut signed_in_with = |password: &str| {
            let helper = tmp.path.join(format!("answer-{password}"));
            let script =
                format!("#!/bin/sh\ncase $1 in Username*) echo ana;; *) echo {password};; esac\n");
            crate::write_script(&helper, &script);
            engine.set_askpass(&helper, &bridge);
            engine.clone()
        };
        let address = format!("http://eve:s3cret@{site}/hub.git");

        let dest = tmp.path.join("wrong");
        let refused = signed_in_with("wr0ng")
            .clone_repo(&address, &dest)
            .unwrap_err();
        assert_eq!(refused.problem, VcsProblem::SignInNeeded);
        for private in ["s3cret", "wr0ng", "ana", "eve"] {
            assert!(!refused.message.contains(private), "{}", refused.message);
        }
        assert!(!dest.exists());

        let dest = tmp.path.join("right");
        signed_in_with("right").clone_repo(&address, &dest).unwrap();
        assert_eq!(fs::read(dest.join("ep01.ass")).unwrap(), b"base\n");
        assert_eq!(
            git(&dest, &["remote", "get-url", "origin"]),
            format!("http://{site}/hub.git")
        );
    }
}

#[test]
fn a_pull_request_of_a_fork_is_compared_from_where_it_branched_and_checked_out_once() {
    let tmp = TempDir::new("pull-request");
    let engine = trusted_engine();
    let (hub, mine) = hub_and_mine(&tmp, &engine);
    let fork = clone_of(&hub, tmp.path.join("fork"), &engine);
    git(&fork, &["mv", "ep01.ass", "signs.ass"]);
    fs::write(fork.join("new.txt"), "new\n").unwrap();
    git(&fork, &["add", "new.txt"]);
    git(&fork, &["commit", "-qm", "Signs"]);
    git(&fork, &["push", "-q", "origin", "HEAD:refs/pull/7/head"]);
    commit_file(&engine, &fork, "later\n", "Not in the pull request");
    git(&fork, &["reset", "-q", "--hard", "HEAD~2"]);
    let since = git(&fork, &["rev-parse", "HEAD"]);
    commit_file(&engine, &fork, "base moved on\n", "Base again");
    git(&fork, &["push", "-q", "origin", "main"]);

    let request = RequestedBranch {
        remote: "origin".to_owned(),
        site: HostKind::GitHub,
        number: 7,
        head_branch: "main".to_owned(),
        is_on_remote: false,
        head_commit: git(&hub, &["rev-parse", "refs/pull/7/head"]),
        base_branch: "main".to_owned(),
        base_commit: git(&hub, &["rev-parse", "main"]),
    };
    assert!(!engine.has_pull_request(&mine, &request).unwrap());
    engine.fetch_pull_request(&mine, &request).unwrap();
    assert!(engine.has_pull_request(&mine, &request).unwrap());

    let changes = engine.requested_changes(&mine, &request).unwrap();
    assert_eq!(changes.since, since);
    let files: Vec<_> = changes
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.old_path.as_deref(), file.kind))
        .collect();
    assert_eq!(
        files,
        [
            ("new.txt", None, RequestedFileKind::Added),
            ("signs.ass", Some("ep01.ass"), RequestedFileKind::Renamed),
        ]
    );

    let main_before = git(&mine, &["rev-parse", "main"]);
    for _ in 0..2 {
        engine.check_out_pull_request(&mine, &request).unwrap();
        assert_eq!(git(&mine, &["branch", "--show-current"]), "pull-request-7");
        assert_eq!(git(&mine, &["rev-parse", "HEAD"]), request.head_commit);
        git(&mine, &["switch", "-q", "main"]);
    }
    assert_eq!(git(&mine, &["rev-parse", "main"]), main_before);
}
