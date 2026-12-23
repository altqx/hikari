use hikari_vcs::hosts::{HostAccount, HostInstance, PullRequest, PullRequestState, SignInMethod};
use hikari_vcs_panel::PullRequestsController;

fn sample_pr(
    number: u64,
    title: &str,
    author: &str,
    head: &str,
    review_requested: bool,
) -> PullRequest {
    PullRequest {
        number,
        title: title.to_owned(),
        body: String::new(),
        state: PullRequestState::Open,
        author: author.to_owned(),
        head_branch: head.to_owned(),
        head_sha: "abc1234".to_owned(),
        base_branch: "main".to_owned(),
        url: format!("https://github.com/org/repo/pull/{number}"),
        mergeable: true,
        merge_blocked_reason: None,
        review_requested,
    }
}

#[test]
fn pull_requests_controller_sections_filter_and_gitlab_wording() {
    let mut pr = PullRequestsController::new();
    pr.host_instance = Some(HostInstance::gitlab_com());
    pr.account = Some(HostAccount {
        host: "gitlab.com".to_owned(),
        kind: hikari_vcs::hosts::HostKind::GitLab,
        api_url: "https://gitlab.com/api/v4".to_owned(),
        username: "kuma".to_owned(),
        sign_in_method: SignInMethod::Token,
        scopes: vec!["api".to_owned()],
    });
    pr.current_branch = Some("ep01-qc".to_owned());
    pr.has_upstream = false;
    assert_eq!(pr.request_noun(), "merge request");
    assert_eq!(
        pr.create_action_label(),
        "Publish branch and create merge request…"
    );
    pr.has_upstream = true;
    assert_eq!(pr.create_action_label(), "Create merge request…");

    pr.pull_requests = vec![
        sample_pr(12, "Episode 01 QC", "kuma", "ep01-qc", false),
        sample_pr(13, "Episode 02 typesetting", "sora", "ep02-ts", true),
        sample_pr(14, "OP karaoke timing", "ren", "op-kfx", true),
    ];
    assert_eq!(pr.this_branch_pr().map(|p| p.number), Some(12));
    assert_eq!(pr.waiting_for_review().len(), 2);
    assert_eq!(pr.yours().len(), 1);
    assert_eq!(pr.review_badge_count(), 2);

    pr.filter_query = "sora".to_owned();
    assert_eq!(pr.all_open().len(), 1);
    assert_eq!(pr.all_open()[0].number, 13);
}
