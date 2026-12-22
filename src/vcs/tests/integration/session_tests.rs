use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use hikari_vcs::{
    JobId, RepoEvent, RepoSession, RepoSnapshot, VcsFailure, VcsProblem, watch_for_repository,
};

use crate::guards_tests::Repo;

struct Events {
    arriving: Receiver<RepoEvent>,
    latest: Option<Box<RepoSnapshot>>,
}

impl Events {
    fn next(&mut self) -> RepoEvent {
        let event = self
            .arriving
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|e| panic!("{e}, last seen: {:?}", self.latest));
        if let RepoEvent::Changed(snapshot) = &event {
            self.latest = Some(snapshot.clone());
        }
        event
    }

    fn until_seen(&mut self, is_right: impl Fn(&RepoSnapshot) -> bool) {
        while !self.latest.as_deref().is_some_and(&is_right) {
            self.next();
        }
    }

    fn next_finished(&mut self) -> (JobId, Result<(), VcsFailure>) {
        loop {
            if let RepoEvent::JobFinished(id, result) = self.next() {
                return (id, result);
            }
        }
    }
}

fn open(repo: &Repo) -> (RepoSession, Events) {
    let (seen, arriving) = channel();
    let session = RepoSession::open(repo.engine.clone(), &repo.root, move |event| {
        let _ = seen.send(event);
    });
    let latest = None;
    (session, Events { arriving, latest })
}

#[test]
fn jobs_run_in_order_and_a_cancelled_waiting_one_never_starts() {
    let repo = Repo::new();
    repo.write("a.ass", "a");
    repo.write("b.ass", "b");
    let (session, mut events) = open(&repo);
    events.until_seen(|s| s.status.entries.len() == 2);

    let (release, held) = channel::<()>();
    let first = session.run(move |git, root| {
        held.recv().unwrap();
        git.stage_files(root, &["a.ass"])
    });
    let cancelled = session.run(|git, root| git.stage_files(root, &["b.ass"]));
    let last = session.run(|git, root| git.commit(root, "First", false).map(|_| ()));
    session.cancel(cancelled);
    release.send(()).unwrap();

    assert_eq!(events.next_finished(), (first, Ok(())));
    let (id, result) = events.next_finished();
    assert_eq!(id, cancelled);
    assert_eq!(result.unwrap_err().problem, VcsProblem::Cancelled);
    assert_eq!(events.next_finished(), (last, Ok(())));
    events.until_seen(|s| {
        let new: Vec<&str> = s.status.entries.iter().map(|e| &*e.path).collect();
        s.branches.len() == 1 && new == ["b.ass"]
    });
}

#[test]
fn a_change_made_outside_shows_and_closing_skips_what_waits() {
    let repo = Repo::new();
    let (session, mut events) = open(&repo);
    events.until_seen(|s| s.status.entries.is_empty());
    repo.write("new.ass", "new");
    events.until_seen(|s| s.status.entries.len() == 1);
    std::fs::create_dir_all(repo.root.join("season 2/signs")).unwrap();
    repo.write("season 2/signs/ep01.ass", "first");
    events.until_seen(|s| s.status.entries.len() == 2);
    repo.write("season 2/signs/ep02.ass", "second");
    events.until_seen(|s| s.status.entries.len() == 3);
    repo.write(".gitignore", "signs/\n");
    events.until_seen(|s| s.status.entries.len() == 2);
    repo.write(".gitignore", "");
    events.until_seen(|s| s.status.entries.len() == 4);
    repo.write("season 2/signs/ep03.ass", "third");
    events.until_seen(|s| s.status.entries.len() == 5);
    repo.git(&[
        "config",
        "remote.origin.url",
        "https://example.com/subs.git",
    ]);
    events.until_seen(|s| s.remotes.len() == 1);

    let (started, has_started) = channel::<()>();
    let (release, held) = channel::<()>();
    session.run(move |git, root| {
        started.send(()).unwrap();
        held.recv().unwrap();
        git.stage_files(root, &["new.ass"])
    });
    session.run(|git, root| git.commit(root, "Never", false).map(|_| ()));
    has_started.recv().unwrap();
    drop(session);
    release.send(()).unwrap();

    while events.arriving.recv().is_ok() {}
    assert!(repo.is_staged("new.ass"));
    assert!(
        repo.engine.log(&repo.root, None, 1).is_err(),
        "nothing was committed"
    );
}

#[test]
fn a_folder_that_becomes_a_repository_is_noticed() {
    let around = Repo::new();
    let folder = around.root.join("season 2");
    std::fs::create_dir(&folder).unwrap();
    let (found, finds) = channel();
    let _watcher = watch_for_repository(&folder, move || found.send(()).unwrap()).unwrap();
    std::fs::write(folder.join("ep01.ass"), "signs").unwrap();
    around.engine.init(&folder, "main").unwrap();
    finds.recv_timeout(Duration::from_secs(60)).unwrap();
}
