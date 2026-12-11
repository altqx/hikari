use std::sync::Mutex;

use hikari_vcs::{
    VcsApiCaller, VcsApiDocumentHost, VcsApiHost, VcsApiProjectHost, VcsCommit, VcsFailure,
    VcsFile, VcsPort, VcsProblem, VcsRef, VcsRefs, handle_vcs_refs, handle_vcs_show,
};
use serde_json::{Value, json};

struct FakeDocs;

impl VcsApiDocumentHost for FakeDocs {
    fn active_document_id(&self) -> Option<u64> {
        Some(1)
    }

    fn document_path(&self, id: u64) -> Option<String> {
        match id {
            1 => Some("/subs/a.ass".to_owned()),
            2 => None,
            _ => None,
        }
    }

    fn has_document(&self, id: u64) -> bool {
        matches!(id, 1 | 2)
    }
}

struct FakeProject {
    root: Option<String>,
}

impl VcsApiProjectHost for FakeProject {
    fn project_root(&self) -> Option<String> {
        self.root.clone()
    }
}

struct FakeVcs {
    asked: Mutex<Vec<String>>,
    problem: Mutex<Option<VcsFailure>>,
}

impl FakeVcs {
    fn new() -> Self {
        Self {
            asked: Mutex::new(Vec::new()),
            problem: Mutex::new(None),
        }
    }

    fn set_problem(&self, failure: Option<VcsFailure>) {
        *self.problem.lock().unwrap() = failure;
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl VcsPort for FakeVcs {
    fn refs(&self, at: &str, commits: usize) -> Result<VcsRefs, VcsFailure> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("refs {at} {commits}"));
        if let Some(err) = self.problem.lock().unwrap().clone() {
            return Err(err);
        }
        Ok(VcsRefs {
            root: "/subs".to_owned(),
            prefix: "season1/".to_owned(),
            head: Some("main".to_owned()),
            head_commit: "c2".to_owned(),
            branches: vec![VcsRef {
                name: "main".to_owned(),
                commit: "c2".to_owned(),
                current: true,
            }],
            tags: vec![VcsRef {
                name: "v1".to_owned(),
                commit: "c1".to_owned(),
                current: false,
            }],
            commits: vec![
                VcsCommit {
                    commit: "c2".to_owned(),
                    summary: "Two".to_owned(),
                    author: "Ana".to_owned(),
                    time: 200,
                },
                VcsCommit {
                    commit: "c1".to_owned(),
                    summary: "One".to_owned(),
                    author: "Bo".to_owned(),
                    time: 100,
                },
            ],
        })
    }

    fn show(&self, file: &str, reference: &str) -> Result<VcsFile, VcsFailure> {
        self.asked
            .lock()
            .unwrap()
            .push(format!("show {file} {reference}"));
        if let Some(err) = self.problem.lock().unwrap().clone() {
            return Err(err);
        }
        Ok(VcsFile {
            commit: "c1".to_owned(),
            path: "season1/a.ass".to_owned(),
            text: "[Script Info]\n".to_owned(),
        })
    }
}

fn chains(vcs_read: bool) -> VcsApiCaller {
    VcsApiCaller {
        id: "plugin:example.chains".to_owned(),
        vcs_read,
        all_documents: false,
    }
}

fn reason_of(res: &Result<Value, hikari_vcs::VcsApiError>) -> String {
    match res {
        Ok(_) => "ok".to_owned(),
        Err(e) => e.reason_key(),
    }
}

// parity: Vcs.ANonOfficialPluginWithVcsReadReachesBothOperations
#[test]
fn a_non_official_plugin_with_vcs_read_reaches_both_operations() {
    let docs = FakeDocs;
    let project = FakeProject {
        root: Some("/work/show".to_owned()),
    };
    let vcs = FakeVcs::new();
    let host = VcsApiHost {
        documents: &docs,
        project: Some(&project),
        vcs: Some(&vcs),
    };

    let refs = handle_vcs_refs(&host, &chains(true), &json!({"limit": 2})).unwrap();
    assert_eq!(refs["root"], "/subs");
    assert_eq!(refs["path"], "season1/a.ass");
    assert_eq!(refs["head"]["ref"], "main");
    assert_eq!(refs["branches"][0]["current"], true);
    assert_eq!(refs["tags"][0]["commit"], "c1");
    assert_eq!(refs["commits"][1]["author"], "Bo");

    let shown = handle_vcs_show(&host, &chains(true), &json!({"ref": "v1"})).unwrap();
    assert_eq!(shown["ref"], "v1");
    assert_eq!(shown["commit"], "c1");
    assert_eq!(shown["text"], "[Script Info]\n");
    assert_eq!(vcs.asked(), vec!["refs /subs 2", "show /subs/a.ass v1"]);
}

// parity: Vcs.OnlyAPluginWhoseManifestAsksForVcsReadIsGranted
#[test]
fn only_a_plugin_whose_manifest_asks_for_vcs_read_is_granted() {
    let docs = FakeDocs;
    let project = FakeProject {
        root: Some("/work/show".to_owned()),
    };
    let vcs = FakeVcs::new();
    let host = VcsApiHost {
        documents: &docs,
        project: Some(&project),
        vcs: Some(&vcs),
    };

    assert_eq!(
        reason_of(&handle_vcs_refs(&host, &chains(false), &json!({}))),
        "not_granted/"
    );
    assert_eq!(
        reason_of(&handle_vcs_show(
            &host,
            &chains(false),
            &json!({"ref": "HEAD"})
        )),
        "not_granted/"
    );
    let ai = VcsApiCaller {
        id: "ai:thread".to_owned(),
        vcs_read: true,
        all_documents: false,
    };
    assert_eq!(
        reason_of(&handle_vcs_refs(&host, &ai, &json!({}))),
        "not_granted/"
    );
    assert_eq!(
        reason_of(&handle_vcs_show(&host, &ai, &json!({"ref": "HEAD"}))),
        "not_granted/"
    );
    assert!(vcs.asked().is_empty());
}

// parity: Vcs.AnUnsavedDocumentListsTheProjectsRepositoryButHasNoFileToShow
#[test]
fn an_unsaved_document_lists_the_projects_repository_but_has_no_file_to_show() {
    let docs = FakeDocs;
    let project = FakeProject {
        root: Some("/work/show".to_owned()),
    };
    let vcs = FakeVcs::new();
    let host = VcsApiHost {
        documents: &docs,
        project: Some(&project),
        vcs: Some(&vcs),
    };
    let mut all = chains(true);
    all.all_documents = true;

    let refs = handle_vcs_refs(&host, &all, &json!({"document": 2})).unwrap();
    assert!(refs["path"].is_null());
    assert_eq!(vcs.asked(), vec!["refs /work/show 50"]);

    assert_eq!(
        reason_of(&handle_vcs_show(
            &host,
            &all,
            &json!({"document": 2, "ref": "HEAD"})
        )),
        "not_found/no_path"
    );

    let no_project = FakeProject { root: None };
    let host_no_proj = VcsApiHost {
        documents: &docs,
        project: Some(&no_project),
        vcs: Some(&vcs),
    };
    assert_eq!(
        reason_of(&handle_vcs_refs(
            &host_no_proj,
            &all,
            &json!({"document": 2})
        )),
        "not_found/no_path"
    );
}

// parity: Vcs.ARefThatCouldBeAnOptionOrAPathIsRefusedBeforeGitRuns
#[test]
fn a_ref_that_could_be_an_option_or_a_path_is_refused_before_git_runs() {
    let docs = FakeDocs;
    let vcs = FakeVcs::new();
    let host = VcsApiHost {
        documents: &docs,
        project: None,
        vcs: Some(&vcs),
    };
    for bad in ["", "-p", "--output=x", "HEAD:a.ass", "a b", "a\nb", ":/fix"] {
        assert_eq!(
            reason_of(&handle_vcs_show(&host, &chains(true), &json!({"ref": bad}))),
            "invalid_params/",
            "{bad}"
        );
    }
    assert_eq!(
        reason_of(&handle_vcs_show(
            &host,
            &chains(true),
            &json!({"ref": "HEAD~2"})
        )),
        "ok"
    );
    assert_eq!(
        reason_of(&handle_vcs_show(
            &host,
            &chains(true),
            &json!({"ref": "@{1}"})
        )),
        "ok"
    );
    assert_eq!(vcs.asked().len(), 2);
}

// parity: Vcs.EachGitProblemKeepsItsOwnReason
#[test]
fn each_git_problem_keeps_its_own_reason() {
    let docs = FakeDocs;
    let vcs = FakeVcs::new();
    let host = VcsApiHost {
        documents: &docs,
        project: None,
        vcs: Some(&vcs),
    };
    let cases = [
        (VcsProblem::NoGit, "unavailable/no_git"),
        (VcsProblem::TimedOut, "unavailable/timed_out"),
        (VcsProblem::NoRepository, "not_found/no_repository"),
        (VcsProblem::UnsafeRepository, "refused/unsafe_repository"),
        (VcsProblem::NoRef, "not_found/no_ref"),
        (VcsProblem::NoFile, "not_found/no_file"),
        (VcsProblem::TooLarge, "refused/too_large"),
        (VcsProblem::NotText, "refused/not_text"),
        (VcsProblem::Failed, "unavailable/failed"),
    ];
    for (problem, expected) in cases {
        vcs.set_problem(Some(VcsFailure::new(problem, "why")));
        let shown = handle_vcs_show(&host, &chains(true), &json!({"ref": "HEAD"}));
        assert_eq!(reason_of(&shown), expected);
        assert_eq!(shown.unwrap_err().message, "why");
        assert_eq!(
            reason_of(&handle_vcs_refs(&host, &chains(true), &json!({}))),
            expected
        );
    }
}

// parity: VcsUnwired.WithoutGitTheOperationsAreUnavailable
#[test]
fn without_git_the_operations_are_unavailable() {
    let docs = FakeDocs;
    let host = VcsApiHost {
        documents: &docs,
        project: None,
        vcs: None,
    };
    assert_eq!(
        reason_of(&handle_vcs_refs(&host, &chains(true), &json!({}))),
        "unavailable/"
    );
}
