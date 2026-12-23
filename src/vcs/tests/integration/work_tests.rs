use std::fs;
use std::path::Path;

use hikari_vcs::{GitEngine, GitWork, TrustMode, VcsFailure, VcsProblem, WorkAround};
use serde_json::{Value, json};

const HEAD: &str = "[Script Info]\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

fn work(git: &GitEngine, repo: &Path, operation: &str, params: Value) -> Result<Value, VcsFailure> {
    let around = WorkAround {
        line: None,
        is_kept_back: &|path| path == "secret.txt",
        trash: &|path| fs::remove_file(path),
    };
    let work = GitWork::read(operation, &params).expect(operation);
    work.run(git, repo, around)
}

#[test]
fn a_thread_reads_and_commits_but_never_sees_kept_files_or_loses_commits() {
    let folder = format!("work-{}", std::process::id());
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(folder);
    fs::create_dir_all(&folder).unwrap();
    let mut git = crate::engine();
    git.set_trust(TrustMode::Trusted);
    git.init(&folder, "main").unwrap();
    for (key, value) in [
        ("user.name", "Ana"),
        ("user.email", "ana@example.com"),
        ("commit.gpgSign", "false"),
        ("core.autocrlf", "false"),
    ] {
        git.config_set_local(&folder, key, value).unwrap();
    }
    let write = |name: &str, text: &str| fs::write(folder.join(name), text).unwrap();
    let line = |text: &str| {
        let line = "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,";
        format!("{HEAD}{line}{text}\n")
    };
    let run = |operation: &str, params| work(&git, &folder, operation, params);
    let refused = |operation: &str, params| run(operation, params).unwrap_err().problem;

    write("ep01.ass", &line("One"));
    write("secret.txt", "password");
    let kept = json!({ "path": "secret.txt" });
    assert_eq!(refused("vcs.log", kept), VcsProblem::NoFile);
    let status = run("vcs.status", json!({})).unwrap();
    assert_eq!(
        status["changes"],
        json!([{ "path": "ep01.ass", "change": "new" }])
    );
    assert_eq!(status["leftOut"], 1);
    assert!(!status.to_string().contains("secret"));
    let outside = json!({ "paths": ["../ep01.ass"] });
    assert_eq!(refused("vcs.stage", outside), VcsProblem::NoFile);
    let message = json!({ "message": "First" });
    assert_eq!(refused("vcs.commit", message.clone()), VcsProblem::Failed);
    let episode = json!({ "paths": ["ep01.ass"] });
    run("vcs.stage", episode.clone()).unwrap();
    let settle = |operation: &str, params: &Value| {
        let work = GitWork::read(operation, params).unwrap();
        let mut params = params.clone();
        let settled = work.settle(&git, &folder).unwrap();
        params.as_object_mut().unwrap().extend(settled.params);
        params
    };
    let asked = settle("vcs.commit", &message);
    write("ep02.ass", &line("Added while the question is open"));
    run("vcs.stage", json!({ "paths": ["ep02.ass"] })).unwrap();
    assert_eq!(refused("vcs.commit", asked), VcsProblem::ChangedMeanwhile);
    run("vcs.unstage", json!({ "paths": ["ep02.ass"] })).unwrap();
    fs::remove_file(folder.join("ep02.ass")).unwrap();
    let asked = settle("vcs.commit", &message);
    let first = run("vcs.commit", asked).unwrap()["commit"].clone();

    write("ep01.ass", &line("Staged"));
    run("vcs.stage", episode.clone()).unwrap();
    write("ep01.ass", &line("Two"));
    for operation in ["vcs.stage", "vcs.unstage"] {
        assert_eq!(refused(operation, episode.clone()), VcsProblem::Failed);
        let work = GitWork::read(operation, &episode).unwrap();
        assert!(work.settle(&git, &folder).unwrap().must_ask);
    }
    run("vcs.unstage", settle("vcs.unstage", &episode)).unwrap();
    let diff = run("vcs.diff", json!({})).unwrap();
    assert_eq!(diff["text"], "ep01.ass: changed\n  #1 text “One” → “Two”\n");
    assert_eq!(diff["leftOut"], 1);
    let of_first = run("vcs.diff", json!({ "commit": first })).unwrap();
    assert!(of_first["text"].as_str().unwrap().contains("+ #1"));
    let two = json!({ "commit": first, "staged": true });
    assert_eq!(refused("vcs.diff", two), VcsProblem::Failed);
    write("ep01.ass", "<<<<<<< ours\na\n=======\nb\n>>>>>>> theirs\n");
    assert_eq!(refused("vcs.stage", episode.clone()), VcsProblem::Conflict);
    run("vcs.discard", episode).unwrap();
    assert_eq!(
        fs::read_to_string(folder.join("ep01.ass")).unwrap(),
        line("One")
    );

    fs::write(
        folder.join(".git/HEAD"),
        format!("{}\n", first.as_str().unwrap()),
    )
    .unwrap();
    let to_main = json!({ "branch": "main" });
    let amended = json!({ "message": "On no branch", "amend": true });
    run("vcs.commit", amended).unwrap();
    assert_eq!(refused("vcs.switch", to_main.clone()), VcsProblem::Failed);
    run("vcs.branch_create", json!({ "name": "kept" })).unwrap();
    run("vcs.switch", to_main).unwrap();

    let mut untrusted = git.clone();
    untrusted.set_trust(TrustMode::Untrusted);
    let push = work(&untrusted, &folder, "vcs.push", json!({})).unwrap_err();
    assert_eq!(push.problem, VcsProblem::Untrusted);
    fs::remove_dir_all(&folder).unwrap();
}
