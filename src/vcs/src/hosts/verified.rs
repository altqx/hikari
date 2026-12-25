use std::collections::HashSet;
use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::history::is_commit_hash;
use crate::hosts::client::RestHostClient;
use crate::hosts::discussion::is_verified_at_gitlab;
use crate::hosts::shared::Hosts;
use crate::hosts::{HostKind, HttpTransport, RemoteRepoRef};

const GITHUB_BATCH: usize = 25;
const GITLAB_BATCH: usize = 10;

impl Hosts {
    /// Which of `commits` the repository's site verifies, when the user is signed in there.
    pub fn verified_commits(&self, remote_url: &str, commits: &[String]) -> HashSet<String> {
        if commits.is_empty() {
            return HashSet::new();
        }
        let Some((repo, Some(site))) = self.find(remote_url) else {
            return HashSet::new();
        };
        if !matches!(self.sign_ins().read(&site.host), Ok(Some(_))) {
            return HashSet::new();
        }
        self.client(site)
            .verified_commits(&repo, commits)
            .unwrap_or_default()
    }
}

impl<T: HttpTransport> RestHostClient<T> {
    /// Which of `commits` the Host reports as having a verified signature.
    pub fn verified_commits(
        &self,
        repo: &RemoteRepoRef,
        commits: &[String],
    ) -> Result<HashSet<String>, VcsFailure> {
        self.repo_url(repo)?;
        let mut unique = Vec::new();
        for commit in commits {
            if !is_commit_hash(commit) {
                return Err(VcsFailure::new(
                    VcsProblem::Failed,
                    "Invalid commit id for host API request.",
                ));
            }
            if !unique.iter().any(|seen| seen == commit) {
                unique.push(commit.clone());
            }
        }
        if unique.is_empty() {
            return Ok(HashSet::new());
        }
        match self.instance().kind {
            HostKind::GitHub => self.github_verified(repo, &unique),
            HostKind::GitLab => self.gitlab_verified(repo, &unique),
            HostKind::Forgejo => self.forgejo_verified(repo, &unique),
        }
    }

    fn github_verified(
        &self,
        repo: &RemoteRepoRef,
        commits: &[String],
    ) -> Result<HashSet<String>, VcsFailure> {
        let mut verified = HashSet::new();
        for chunk in commits.chunks(GITHUB_BATCH) {
            let query = github_verified_query(chunk);
            let variables = json!({ "owner": repo.owner, "name": repo.repo });
            let answer = self.graphql(&query, variables, "repository")?;
            collect_github_verified(&answer["repository"], chunk, &mut verified);
        }
        Ok(verified)
    }

    fn gitlab_verified(
        &self,
        repo: &RemoteRepoRef,
        commits: &[String],
    ) -> Result<HashSet<String>, VcsFailure> {
        let mut verified = HashSet::new();
        for chunk in commits.chunks(GITLAB_BATCH) {
            let query = gitlab_verified_query(chunk);
            let variables = json!({ "project": repo.full_path });
            let answer = self.graphql(&query, variables, "project")?;
            collect_gitlab_verified(&answer["project"]["repository"], chunk, &mut verified);
        }
        Ok(verified)
    }

    fn forgejo_verified(
        &self,
        repo: &RemoteRepoRef,
        commits: &[String],
    ) -> Result<HashSet<String>, VcsFailure> {
        let at = self.repo_url(repo)?;
        let mut verified = HashSet::new();
        for commit in commits {
            let url = format!("{at}/git/commits/{commit}?stat=false&verification=true&files=false");
            match self.request_json("GET", url, None) {
                Ok(answer) => {
                    if is_verified_at_forgejo(&answer) {
                        verified.insert(commit.clone());
                    }
                }
                Err(failure) if failure.problem == VcsProblem::NoFile => {}
                Err(failure) => return Err(failure),
            }
        }
        Ok(verified)
    }
}

fn github_verified_query(commits: &[String]) -> String {
    let mut query = String::from(
        "query($owner: String!, $name: String!) {\n  repository(owner: $owner, name: $name) {\n",
    );
    for (index, commit) in commits.iter().enumerate() {
        let _ = writeln!(
            query,
            "    c{index}: object(oid: \"{commit}\") {{ ... on Commit {{ signature {{ isValid }} }} }}"
        );
    }
    query.push_str("  }\n}");
    query
}

fn gitlab_verified_query(commits: &[String]) -> String {
    let mut query =
        String::from("query($project: ID!) {\n  project(fullPath: $project) {\n    repository {\n");
    for (index, commit) in commits.iter().enumerate() {
        let _ = writeln!(
            query,
            "      c{index}: commit(ref: \"{commit}\") {{ sha signature {{ verificationStatus }} }}"
        );
    }
    query.push_str("    }\n  }\n}");
    query
}

fn collect_github_verified(repository: &Value, commits: &[String], verified: &mut HashSet<String>) {
    for (index, commit) in commits.iter().enumerate() {
        let alias = format!("c{index}");
        if repository[alias.as_str()]["signature"]["isValid"] == true {
            verified.insert(commit.clone());
        }
    }
}

fn collect_gitlab_verified(repository: &Value, commits: &[String], verified: &mut HashSet<String>) {
    for (index, commit) in commits.iter().enumerate() {
        let alias = format!("c{index}");
        if is_verified_at_gitlab(&repository[alias.as_str()]["signature"]) {
            verified.insert(commit.clone());
        }
    }
}

fn is_verified_at_forgejo(commit: &Value) -> bool {
    commit["commit"]["verification"]["verified"] == true
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use hikari_seams::NoopCredentialStore;

    use super::*;
    use crate::hosts::accounts::TokenGrant;
    use crate::hosts::sign_in::{HostSignIn, HostSignIns, Keep};
    use crate::hosts::{HostInstance, HttpRequest, HttpResponse, SignInMethod, parse_remote_url};

    struct CannedTransport {
        requests: Arc<Mutex<Vec<HttpRequest>>>,
        reply: Box<dyn Fn(&HttpRequest) -> HttpResponse + Send + Sync>,
    }

    impl HttpTransport for CannedTransport {
        fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
            self.requests.lock().unwrap().push(request.clone());
            Ok((self.reply)(&request))
        }
    }

    fn json_response(status: u16, body: Value) -> HttpResponse {
        HttpResponse {
            status,
            headers: Vec::new(),
            body: body.to_string().into_bytes(),
        }
    }

    fn sha(digit: char) -> String {
        std::iter::repeat_n(digit, 40).collect()
    }

    fn client_with(
        instance: HostInstance,
        reply: impl Fn(&HttpRequest) -> HttpResponse + Send + Sync + 'static,
    ) -> (
        RestHostClient<CannedTransport>,
        Arc<Mutex<Vec<HttpRequest>>>,
    ) {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let transport = CannedTransport {
            requests: Arc::clone(&requests),
            reply: Box::new(reply),
        };
        let sign_ins = Arc::new(HostSignIns::new(
            Arc::new(NoopCredentialStore),
            PathBuf::new(),
        ));
        let account = HostSignIn::new(
            "ana".to_owned(),
            SignInMethod::Token,
            TokenGrant::pasted("tok"),
        );
        sign_ins
            .save(&instance.host, &account, Keep::UntilClosed)
            .unwrap();
        (RestHostClient::new(instance, transport, sign_ins), requests)
    }

    #[test]
    fn verified_commits_parses_github_gitlab_and_forgejo_and_rejects_bad_commit_ids() {
        let (a, b, c, d) = (sha('a'), sha('b'), sha('c'), sha('d'));

        let github_repo = parse_remote_url("https://github.com/fansub/show.git").unwrap();
        let (github, github_reqs) = client_with(HostInstance::github_com(), |_| {
            json_response(
                200,
                json!({
                    "data": {
                        "repository": {
                            "c0": { "signature": { "isValid": true } },
                            "c1": { "signature": { "isValid": false } },
                            "c2": { "signature": null },
                            "c3": null
                        }
                    }
                }),
            )
        });
        let found = github
            .verified_commits(&github_repo, &[a.clone(), b.clone(), c.clone(), d.clone()])
            .unwrap();
        assert_eq!(found, HashSet::from([a.clone()]));
        {
            let reqs = github_reqs.lock().unwrap();
            assert_eq!(reqs.len(), 1);
            assert_eq!(reqs[0].url, "https://api.github.com/graphql");
            let sent: Value = serde_json::from_slice(reqs[0].body.as_deref().unwrap()).unwrap();
            let query = sent["query"].as_str().unwrap();
            assert!(query.contains(&format!("c0: object(oid: \"{a}\")")));
            assert!(query.contains("signature { isValid }"));
        }

        let gitlab_repo = parse_remote_url("https://gitlab.com/team/sub/show.git").unwrap();
        let batch_commits: Vec<String> = (0..12).map(|i| format!("{i:040x}")).collect();
        let (gitlab, gitlab_reqs) = client_with(HostInstance::gitlab_com(), |req| {
            let body: Value = serde_json::from_slice(req.body.as_deref().unwrap()).unwrap();
            let q = body["query"].as_str().unwrap();
            let repository = if q.contains(&format!("{:040x}", 0)) {
                json!({
                    "c0": { "sha": format!("{:040x}", 0), "signature": { "verificationStatus": "VERIFIED" } },
                    "c1": { "sha": format!("{:040x}", 1), "signature": { "verificationStatus": "VERIFIED_SYSTEM" } },
                    "c2": { "sha": format!("{:040x}", 2), "signature": { "verificationStatus": "VERIFIED_CA" } },
                    "c3": { "sha": format!("{:040x}", 3), "signature": { "verificationStatus": "UNVERIFIED" } },
                    "c4": { "sha": format!("{:040x}", 4), "signature": { "verificationStatus": "UNKNOWN_KEY" } },
                    "c5": { "sha": format!("{:040x}", 5), "signature": null },
                    "c6": null
                })
            } else {
                json!({
                    "c0": { "sha": format!("{:040x}", 10), "signature": { "verificationStatus": "VERIFIED" } },
                    "c1": { "sha": format!("{:040x}", 11), "signature": { "verificationStatus": "SAME_USER_DIFFERENT_EMAIL" } }
                })
            };
            json_response(
                200,
                json!({ "data": { "project": { "repository": repository } } }),
            )
        });
        let found = gitlab
            .verified_commits(&gitlab_repo, &batch_commits)
            .unwrap();
        assert_eq!(gitlab_reqs.lock().unwrap().len(), 2);
        assert_eq!(
            found,
            HashSet::from([
                batch_commits[0].clone(),
                batch_commits[1].clone(),
                batch_commits[2].clone(),
                batch_commits[10].clone(),
            ])
        );

        let forgejo_repo = parse_remote_url("https://codeberg.org/fansub/show.git").unwrap();
        let (a_url, b_url) = (a.clone(), b.clone());
        let (forgejo, forgejo_reqs) = client_with(HostInstance::codeberg_org(), move |req| {
            if req.url.contains(&a_url) {
                json_response(
                    200,
                    json!({ "commit": { "verification": { "verified": true } } }),
                )
            } else if req.url.contains(&b_url) {
                json_response(404, json!({ "message": "not found" }))
            } else {
                json_response(
                    200,
                    json!({ "commit": { "verification": { "verified": false } } }),
                )
            }
        });
        let found = forgejo
            .verified_commits(&forgejo_repo, &[a.clone(), b.clone(), c.clone()])
            .unwrap();
        assert_eq!(found, HashSet::from([a.clone()]));
        let reqs = forgejo_reqs.lock().unwrap();
        assert_eq!(reqs.len(), 3);
        assert_eq!(
            reqs[0].url,
            format!(
                "https://codeberg.org/api/v1/repos/fansub/show/git/commits/{a}?stat=false&verification=true&files=false"
            )
        );

        let before = github_reqs.lock().unwrap().len();
        for bad in [
            "not-hex",
            "deadbeef\" } { viewer { login }",
            "../deadbeef",
            "abc",
        ] {
            assert!(
                github
                    .verified_commits(&github_repo, &[bad.to_owned()])
                    .is_err(),
                "{bad:?}"
            );
        }
        assert_eq!(github_reqs.lock().unwrap().len(), before);
    }

    #[test]
    fn hosts_verified_commits_only_queries_when_signed_in() {
        let requests = Arc::new(Mutex::new(Vec::new()));
        let transport = Arc::new(CannedTransport {
            requests: Arc::clone(&requests),
            reply: Box::new(|_| {
                json_response(
                    200,
                    json!({ "data": { "repository": { "c0": { "signature": { "isValid": true } } } } }),
                )
            }),
        });
        let sign_ins = Arc::new(HostSignIns::new(
            Arc::new(NoopCredentialStore),
            PathBuf::new(),
        ));
        let hosts = Hosts::new(transport, Arc::clone(&sign_ins));
        let commit = sha('a');
        let remote = "https://github.com/fansub/show.git";

        assert!(
            hosts
                .verified_commits(remote, std::slice::from_ref(&commit))
                .is_empty()
        );
        assert_eq!(requests.lock().unwrap().len(), 0);

        let account = HostSignIn::new(
            "ana".to_owned(),
            SignInMethod::Token,
            TokenGrant::pasted("tok"),
        );
        sign_ins
            .save("github.com", &account, Keep::UntilClosed)
            .unwrap();
        assert_eq!(
            hosts.verified_commits(remote, std::slice::from_ref(&commit)),
            HashSet::from([commit])
        );
        assert_eq!(requests.lock().unwrap().len(), 1);
    }
}
