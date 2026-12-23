use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::client::{RestHostClient, encode_segment};
use crate::hosts::overview::{forgejo_status, github_status, gitlab_status};
use crate::hosts::read::{text, unix_time};
use crate::hosts::{
    CheckItem, CheckStatus, HostKind, HttpTransport, RemoteRepoRef, validate_path_segment,
};

const MOST_PAGES: usize = 10;

const GITHUB_CHECKS: &str = "
query($owner: String!, $name: String!, $commit: String!, $after: String) {
  repository(owner: $owner, name: $name) {
    viewerPermission
    object(expression: $commit) { ... on Commit { statusCheckRollup {
      contexts(first: 100, after: $after) {
        pageInfo { hasNextPage endCursor }
        nodes {
          ... on CheckRun {
            name status conclusion startedAt completedAt detailsUrl
            checkSuite { workflowRun { databaseId } }
          }
          ... on StatusContext { context state targetUrl createdAt }
        }
      }
    } } }
  }
}";

const PIPELINE: &str = "
  id retryable userPermissions { updatePipeline }
  jobs(first: 100, retried: false) {
    nodes { name status allowFailure webPath startedAt finishedAt }
  }";

const RETRY_PIPELINE: &str = "
mutation($run: CiPipelineID!) { pipelineRetry(input: {id: $run}) { errors } }";

fn github_check(node: &Value, can_run_again: bool) -> CheckItem {
    if node["context"].is_string() {
        let status = github_status(node["state"].as_str().unwrap_or_default());
        return CheckItem {
            name: text(node, "context"),
            status,
            url: node["targetUrl"].as_str().map(str::to_owned),
            started: unix_time(&node["createdAt"]),
            ended: None,
            run: None,
        };
    }
    let status = match (node["status"].as_str(), node["conclusion"].as_str()) {
        (Some("COMPLETED"), Some("SUCCESS")) => CheckStatus::Passed,
        (Some("COMPLETED"), Some("NEUTRAL" | "SKIPPED" | "STALE")) => CheckStatus::Neutral,
        (Some("COMPLETED"), _) => CheckStatus::Failed,
        _ => CheckStatus::Running,
    };
    let run = node["checkSuite"]["workflowRun"]["databaseId"].as_u64();
    CheckItem {
        name: text(node, "name"),
        status,
        url: node["detailsUrl"].as_str().map(str::to_owned),
        started: unix_time(&node["startedAt"]),
        ended: unix_time(&node["completedAt"]),
        run: run.filter(|_| can_run_again).map(|run| run.to_string()),
    }
}

fn gitlab_checks(pipeline: &Value) -> Vec<CheckItem> {
    let may =
        pipeline["retryable"] == true && pipeline["userPermissions"]["updatePipeline"] == true;
    let run = pipeline["id"].as_str().filter(|_| may);
    let jobs = pipeline["jobs"]["nodes"].as_array().into_iter().flatten();
    jobs.map(|job| {
        let status = gitlab_status(job["status"].as_str().unwrap_or_default());
        let is_allowed = status == CheckStatus::Failed && job["allowFailure"] == true;
        CheckItem {
            name: text(job, "name"),
            status: if is_allowed {
                CheckStatus::Neutral
            } else {
                status
            },
            url: job["webPath"].as_str().map(str::to_owned),
            started: unix_time(&job["startedAt"]),
            ended: unix_time(&job["finishedAt"]),
            run: run.map(str::to_owned),
        }
    })
    .collect()
}

impl<T: HttpTransport> RestHostClient<T> {
    /// The checks of `commit`. GitLab may run them on a merged copy of `pull_request` instead.
    pub fn checks(
        &self,
        repo: &RemoteRepoRef,
        commit: &str,
        pull_request: Option<u64>,
    ) -> Result<Vec<CheckItem>, VcsFailure> {
        self.repo_url(repo)?;
        validate_path_segment("commit", commit)?;
        let mut checks = match self.instance().kind {
            HostKind::GitHub => self.github_checks(repo, commit),
            HostKind::GitLab => self.gitlab_checks(repo, commit, pull_request),
            HostKind::Forgejo => self.forgejo_checks(repo, commit),
        }?;
        for check in &mut checks {
            check.url = check.url.take().and_then(|url| self.page_url(&url));
        }
        Ok(checks)
    }

    /// The address of a page. Whoever reports a check chooses its address, so only web pages count.
    fn page_url(&self, url: &str) -> Option<String> {
        if url.starts_with('/') && !url.starts_with("//") {
            let site = url::Url::parse(self.instance().web_url()).ok()?;
            return Some(site.join(url).ok()?.into());
        }
        let is_page = ["https://", "http://"]
            .iter()
            .any(|start| url.starts_with(start));
        is_page.then(|| url.to_owned())
    }

    fn github_checks(
        &self,
        repo: &RemoteRepoRef,
        commit: &str,
    ) -> Result<Vec<CheckItem>, VcsFailure> {
        let mut checks = Vec::new();
        let mut after = Value::Null;
        for _ in 0..MOST_PAGES {
            let variables = json!({
                "owner": repo.owner, "name": repo.repo, "commit": commit, "after": after,
            });
            let answer = self.graphql(GITHUB_CHECKS, variables, "repository")?;
            let repository = &answer["repository"];
            let permission = repository["viewerPermission"].as_str();
            let may = matches!(permission, Some("ADMIN" | "MAINTAIN" | "WRITE"));
            let page = &repository["object"]["statusCheckRollup"]["contexts"];
            let nodes = page["nodes"].as_array().into_iter().flatten();
            checks.extend(nodes.map(|node| github_check(node, may)));
            after = page["pageInfo"]["endCursor"].clone();
            if page["pageInfo"]["hasNextPage"] != true {
                break;
            }
        }
        Ok(checks)
    }

    fn gitlab_checks(
        &self,
        repo: &RemoteRepoRef,
        commit: &str,
        pull_request: Option<u64>,
    ) -> Result<Vec<CheckItem>, VcsFailure> {
        if let Some(number) = pull_request {
            let query = format!(
                "query($project: ID!, $number: String!) {{ project(fullPath: $project) {{ \
                 mergeRequest(iid: $number) {{ headPipeline {{ {PIPELINE} }} }} }} }}"
            );
            let variables = json!({"project": repo.full_path, "number": number.to_string()});
            let answer = self.graphql(&query, variables, "project")?;
            return Ok(gitlab_checks(
                &answer["project"]["mergeRequest"]["headPipeline"],
            ));
        }
        let query = format!(
            "query($project: ID!, $commit: String!) {{ project(fullPath: $project) {{ \
             pipelines(sha: $commit, first: 1) {{ nodes {{ {PIPELINE} }} }} }} }}"
        );
        let variables = json!({"project": repo.full_path, "commit": commit});
        let answer = self.graphql(&query, variables, "project")?;
        Ok(gitlab_checks(&answer["project"]["pipelines"]["nodes"][0]))
    }

    fn forgejo_checks(
        &self,
        repo: &RemoteRepoRef,
        commit: &str,
    ) -> Result<Vec<CheckItem>, VcsFailure> {
        let at = self.repo_url(repo)?;
        let commit = encode_segment("commit", commit)?;
        let mut statuses = Vec::new();
        for page in 1..=MOST_PAGES {
            let url = format!("{at}/commits/{commit}/status?limit=50&page={page}");
            let mut answer = self.request_json("GET", url, None)?;
            let Value::Array(some) = answer["statuses"].take() else {
                break;
            };
            let is_last = some.len() < 50;
            statuses.extend(some);
            if is_last {
                break;
            }
        }
        let runs = self.forgejo_runs(&at, &commit)?;
        let checks = statuses.iter().map(|status| {
            let url = text(status, "target_url");
            let run = runs.iter().find(|(page, _)| url.contains(page.as_str()));
            let state = forgejo_status(status["status"].as_str().unwrap_or_default());
            CheckItem {
                name: text(status, "context"),
                status: state,
                started: unix_time(&status["created_at"]),
                ended: None,
                run: run.map(|(_, id)| id.clone()),
                url: Some(url),
            }
        });
        Ok(checks.collect())
    }

    /// The Actions runs of `commit` that the user may start again: a part of each one's address,
    /// and its ID. An old Forgejo can't start one.
    fn forgejo_runs(&self, at: &str, commit: &str) -> Result<Vec<(String, String)>, VcsFailure> {
        let repository = self.request_json("GET", at.to_owned(), None)?;
        if repository["permissions"]["push"] != true {
            return Ok(Vec::new());
        }
        let url = format!("{at}/actions/runs?head_sha={commit}&limit=50");
        let answer = match self.request_json("GET", url, None) {
            Err(failure) if failure.problem == VcsProblem::NoFile => return Ok(Vec::new()),
            answer => answer?,
        };
        let runs = answer["workflow_runs"].as_array().into_iter().flatten();
        let runs = runs.filter_map(|run| {
            let page = url::Url::parse(run["html_url"].as_str()?).ok()?;
            Some((format!("{}/", page.path()), run["id"].as_u64()?.to_string()))
        });
        Ok(runs.collect())
    }

    /// Runs the failed ones of `checks` again.
    pub fn run_failed_again(
        &self,
        repo: &RemoteRepoRef,
        checks: &[CheckItem],
    ) -> Result<(), VcsFailure> {
        let failed = checks.iter().filter(|check| check.can_run_again());
        let runs: BTreeSet<&String> = failed.filter_map(|check| check.run.as_ref()).collect();
        for run in runs {
            match self.instance().kind {
                HostKind::GitHub => {
                    let (at, run) = (self.repo_url(repo)?, encode_segment("run", run)?);
                    let url = format!("{at}/actions/runs/{run}/rerun-failed-jobs");
                    self.request_raw("POST", url, None)?;
                }
                HostKind::GitLab => {
                    let variables = json!({ "run": run });
                    let answer = self.graphql(RETRY_PIPELINE, variables, "pipelineRetry")?;
                    if let Some(error) = answer["pipelineRetry"]["errors"][0].as_str() {
                        return Err(VcsFailure::new(VcsProblem::Failed, error));
                    }
                }
                HostKind::Forgejo => {
                    let (at, run) = (self.repo_url(repo)?, encode_segment("run", run)?);
                    let url = format!("{at}/actions/runs/{run}/rerun");
                    self.request_raw("POST", url, None)?;
                }
            }
        }
        Ok(())
    }
}
