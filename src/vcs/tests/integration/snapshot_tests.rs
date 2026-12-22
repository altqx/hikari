use hikari_vcs::{
    LocalBranch, OpenOperation, RefName, RepoOperation, TrustMode, Upstream, UpstreamDistance,
    VcsProblem,
};

use crate::guards_tests::Repo;

fn branch<'a>(branches: &'a [LocalBranch], name: &str) -> &'a LocalBranch {
    branches.iter().find(|b| b.name == name).unwrap()
}

#[test]
fn a_snapshot_shows_branches_stashes_and_an_open_merge_even_when_untrusted() {
    let origin = Repo::new();
    origin.write("ep01.ass", "base");
    origin.commit(&["ep01.ass"]);

    let mut repo = Repo::new();
    let (git, root) = (repo.engine.clone(), repo.root.clone());
    let empty = git.snapshot(&root).unwrap();
    assert_eq!((empty.branches.len(), empty.stashes.len()), (0, 0));

    git.add_remote(&root, "origin", &origin.root.to_string_lossy())
        .unwrap();
    git.fetch(&root, Some("origin")).unwrap();
    git.create_branch(&root, "main2", Some(RefName::RemoteBranch("origin/main")))
        .unwrap();
    git.switch_branch(&root, "main2").unwrap();
    repo.write("ep01.ass", "ours");
    repo.commit(&["ep01.ass"]);
    git.create_branch(&root, "signs", Some(RefName::RemoteBranch("origin/main")))
        .unwrap();
    git.switch_branch(&root, "signs").unwrap();
    repo.write("ep01.ass", "theirs");
    repo.commit(&["ep01.ass"]);
    git.switch_branch(&root, "main2").unwrap();
    repo.write("ep01.ass", "later");
    git.stash_push(&root, Some("Karaoke"), false).unwrap();
    let problem = git
        .merge(&root, RefName::Branch("signs"))
        .unwrap_err()
        .problem;
    assert_eq!(problem, VcsProblem::Conflict);

    repo.engine.set_trust(TrustMode::Untrusted);
    let seen = repo.engine.snapshot(&root).unwrap();
    assert!(branch(&seen.branches, "main2").current);
    assert_eq!(
        branch(&seen.branches, "signs").upstream,
        Some(Upstream {
            name: "origin/main".to_owned(),
            distance: UpstreamDistance::Commits {
                ahead: 1,
                behind: 0
            },
        })
    );
    let remote: Vec<&str> = seen.remote_branches.iter().map(|b| &*b.name).collect();
    assert_eq!(remote, ["origin/main"]);
    assert!(seen.stashes[0].message.ends_with("Karaoke"));
    assert_eq!(
        seen.operation,
        Some(OpenOperation {
            kind: RepoOperation::Merge,
            branch: Some("signs".to_owned()),
        })
    );
}

#[test]
fn a_branch_is_never_mistaken_for_the_tag_with_its_name() {
    let repo = Repo::new();
    repo.write("ep01.ass", "base");
    repo.commit(&["ep01.ass"]);
    repo.git(&["tag", "v1"]);
    repo.engine.create_branch(&repo.root, "v1", None).unwrap();
    repo.engine.switch_branch(&repo.root, "v1").unwrap();
    repo.write("ep02.ass", "signs");
    repo.commit(&["ep02.ass"]);
    repo.engine.switch_branch(&repo.root, "main").unwrap();

    let from_branch = Some(RefName::Branch("v1"));
    let made = repo.engine.create_branch(&repo.root, "next", from_branch);
    made.unwrap();
    let branches = repo.engine.snapshot(&repo.root).unwrap().branches;
    assert_eq!(
        branch(&branches, "next").commit,
        branch(&branches, "v1").commit
    );

    repo.engine
        .merge(&repo.root, RefName::Branch("v1"))
        .unwrap();
    assert!(repo.root.join("ep02.ass").exists());
}

#[test]
fn switching_to_a_remote_branch_follows_it_and_keeps_a_local_one_with_its_name() {
    let origin = Repo::new();
    origin.write("ep01.ass", "base");
    origin.commit(&["ep01.ass"]);
    origin
        .engine
        .create_branch(&origin.root, "signs/ep01", None)
        .unwrap();

    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    git.add_remote(root, "origin", &origin.root.to_string_lossy())
        .unwrap();
    git.fetch(root, Some("origin")).unwrap();
    let signs = RefName::RemoteBranch("origin/signs/ep01");
    git.switch_to(root, signs).unwrap();
    let status = git.status(root).unwrap().branch;
    assert_eq!(status.head.as_deref(), Some("signs/ep01"));
    assert_eq!(status.upstream.as_deref(), Some("origin/signs/ep01"));

    repo.write("ep02.ass", "mine");
    repo.commit(&["ep02.ass"]);
    git.switch_to(root, RefName::RemoteBranch("origin/main"))
        .unwrap();
    git.switch_to(root, signs).unwrap();
    assert!(root.join("ep02.ass").exists());
}

#[test]
fn a_rebase_that_stops_goes_on_once_its_conflicts_are_resolved() {
    let repo = Repo::new();
    let (git, root) = (&repo.engine, &repo.root);
    repo.write("ep01.ass", "base");
    repo.commit(&["ep01.ass"]);
    git.create_branch(root, "signs", None).unwrap();
    repo.write("ep01.ass", "ours");
    repo.commit(&["ep01.ass"]);
    git.switch_branch(root, "signs").unwrap();
    repo.write("ep01.ass", "theirs");
    git.stage_files(root, &["ep01.ass"]).unwrap();
    git.commit(root, "Signs of episode 1", false).unwrap();
    let main = std::process::Command::new("git")
        .args(["rebase", "main"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(!main.status.success());

    repo.write("ep01.ass", "both");
    git.stage_files(root, &["ep01.ass"]).unwrap();
    git.continue_rebase(root).unwrap();
    assert_eq!(git.open_operation(root).unwrap(), None);
    git.commit(root, "", true).unwrap();
    let last = &git.log(root, None, 1).unwrap()[0];
    assert_eq!(last.summary, "Signs of episode 1");
}
