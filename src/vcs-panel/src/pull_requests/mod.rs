mod panel;
mod rows;
mod service;
mod tab;
mod thread_marks;

pub use panel::{PANEL_PULL_REQUESTS, PullRequestsPanelRegistration, PullRequestsPanelView};
pub(crate) use panel::{checks_glyph, explain, state_glyph};
pub use service::{Hosted, Lists, PullRequests, PullRequestsHandle, Whereabouts};
pub(crate) use service::{pull_requests, whereabouts};
pub(crate) use tab::open_pull_request;
pub use thread_marks::install_thread_marks;

use hikari_vcs::hosts::HostKind;

/// `pull_request`, or `merge_request` at a site that calls it that.
pub(crate) fn by_kind(
    kind: HostKind,
    pull_request: &'static str,
    merge_request: &'static str,
) -> &'static str {
    match kind {
        HostKind::GitHub | HostKind::Forgejo => pull_request,
        HostKind::GitLab => merge_request,
    }
}
