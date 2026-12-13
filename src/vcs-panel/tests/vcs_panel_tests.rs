use std::path::PathBuf;

use gpui::{AppContext as _, div, prelude::*, px, size};
use hikari_i18n::I18n;
use hikari_seams::{RowMarkKind, RowMarksStore};
use hikari_shell::{I18nEntity, PanelRegistration, install_shell_globals, set_active_theme};
use hikari_subtitle::LineId;
use hikari_theme::{BuiltinTheme, ThemePicks, builtin_resolved};
use hikari_vcs::ass_merge::{ConflictResolution, HeaderResolution};
use hikari_vcs::hosts::{
    CheckStatus, HostAccount, HostInstance, PullRequest, PullRequestState, SignInMethod,
};
use hikari_vcs::{
    BranchStatus, DriverSetupStatus, FileStatus, FileStatusKind, GitVersion, RepoLocation,
    RepoStatus, StashEntry, TrustMode, VcsRef,
};
use hikari_vcs_panel::{
    ChangesTabState, ChangesTabView, MergeTabState, MergeTabView, PANEL_PULL_REQUESTS,
    PANEL_SOURCE_CONTROL, PullRequestsController, PullRequestsPanelRegistration,
    PullRequestsPanelView, SourceControlBanner, SourceControlController, SourceControlGroup,
    SourceControlPanelRegistration, SourceControlPanelView,
};

const BASE_ASS: &str = "\
[Script Info]
Title: Episode 01
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello world
Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,Second line
Dialogue: 0,0:00:07.00,0:00:09.00,Default,,0,0,0,,Third line
";

const MODIFIED_ASS: &str = "\
[Script Info]
Title: Episode 01 (QC)
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Hello subtitle world
Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,Second line
Dialogue: 0,0:00:07.00,0:00:09.00,Default,,0,0,0,,Third line
Dialogue: 0,0:00:10.00,0:00:12.00,Default,,0,0,0,,Fourth added line
";

const THEIRS_ASS: &str = "\
[Script Info]
Title: Episode 01 (Final)
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Noto Sans,48,&H00FFFFFF,&H000000FF,&H00000000,&H64000000,0,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,Greetings world
Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,Second line
Dialogue: 0,0:00:07.00,0:00:09.00,Default,,0,0,0,,Third line
";

fn sample_repo() -> RepoLocation {
    RepoLocation {
        root: PathBuf::from("/workspace/ep01-subs"),
        is_submodule: false,
    }
}

fn sample_file(path: &str, kind: FileStatusKind, index: char, worktree: char) -> FileStatus {
    FileStatus {
        kind,
        index_status: index,
        worktree_status: worktree,
        path: path.to_owned(),
        orig_path: None,
        score: None,
    }
}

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
fn source_control_banner_priority_commit_state_segments_and_row_marks() {
    let mut ctrl = SourceControlController::new();
    ctrl.repositories.push(sample_repo());
    ctrl.status = RepoStatus {
        branch: BranchStatus {
            oid: Some("1234567890abcdef".to_owned()),
            head: Some("ep01-qc".to_owned()),
            upstream: Some("origin/ep01-qc".to_owned()),
            ahead: 2,
            behind: 1,
        },
        entries: vec![
            sample_file("subs/ep01.ass", FileStatusKind::Ordinary, '.', 'M'),
            sample_file("subs/notes.txt", FileStatusKind::Untracked, '?', '?'),
        ],
    };
    ctrl.driver_status = DriverSetupStatus::NotConfigured;
    ctrl.active_branch_pr = Some((42, Some(CheckStatus::Passed)));

    ctrl.git_available = false;
    assert!(matches!(
        ctrl.active_banner(),
        Some(SourceControlBanner::GitMissingOrOld { .. })
    ));

    ctrl.git_available = true;
    ctrl.git_version = Some(GitVersion {
        major: 2,
        minor: 33,
        patch: 0,
    });
    assert!(matches!(
        ctrl.active_banner(),
        Some(SourceControlBanner::GitMissingOrOld { .. })
    ));

    ctrl.git_version = Some(hikari_vcs::MIN_GIT_VERSION);
    assert_eq!(
        ctrl.active_banner(),
        Some(SourceControlBanner::UntrustedFolder)
    );
    assert!(!ctrl.commit_action().enabled);

    ctrl.trust = TrustMode::Trusted;
    assert!(matches!(
        ctrl.active_banner(),
        Some(SourceControlBanner::DriverSetup { .. })
    ));

    ctrl.status.entries.push(sample_file(
        "subs/conflict.ass",
        FileStatusKind::Unmerged,
        'U',
        'U',
    ));
    assert!(matches!(
        ctrl.active_banner(),
        Some(SourceControlBanner::MergeInProgress { conflicts: 1, .. })
    ));
    assert!(!ctrl.commit_action().enabled);

    ctrl.status.entries.pop();
    ctrl.driver_status = DriverSetupStatus::Configured;
    assert_eq!(ctrl.active_banner(), None);

    let act_no_msg = ctrl.commit_action();
    assert!(!act_no_msg.enabled);
    assert_eq!(act_no_msg.label, "Commit all");
    assert!(act_no_msg.commit_all);

    ctrl.commit_message = "Tighten ep01 timing".to_owned();
    let act_ready = ctrl.commit_action();
    assert!(act_ready.enabled);
    assert_eq!(act_ready.label, "Commit all");

    let segs = ctrl.status_segments();
    assert_eq!(segs.segments.len(), 3);
    assert_eq!(segs.segments[0].text.as_ref(), "ep01-qc");
    assert_eq!(segs.segments[1].text.as_ref(), "↓1 ↑2");
    assert_eq!(segs.segments[2].text.as_ref(), "#42 ✓");

    assert!(ctrl.is_group_collapsed(SourceControlGroup::Branches));
    ctrl.toggle_group(SourceControlGroup::Branches);
    assert!(!ctrl.is_group_collapsed(SourceControlGroup::Branches));

    let mut marks = RowMarksStore::new();
    ctrl.publish_row_marks(&mut marks, BASE_ASS, MODIFIED_ASS, &[10, 20, 30, 40]);
    let snap = marks.snapshot();
    assert_eq!(
        snap.for_line(LineId(10)).first().map(|m| &m.kind),
        Some(&RowMarkKind::Changed)
    );
    assert!(snap.for_line(LineId(20)).is_empty());
    assert_eq!(
        snap.for_line(LineId(40)).first().map(|m| &m.kind),
        Some(&RowMarkKind::Added)
    );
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

#[test]
fn changes_and_merge_tabs_stage_single_line_and_resolve_conflicts() {
    let mut changes = ChangesTabState::from_ass(
        PathBuf::from("subs/ep01.ass"),
        "HEAD → Working copy",
        BASE_ASS,
        MODIFIED_ASS,
    );
    assert_eq!(changes.tab_title(), "ep01.ass · Changes");
    let changed = changes.changed_row_indices();
    assert_eq!(changed.len(), 2);
    assert!(changes.next_change().is_some());
    assert!(changes.prev_change().is_some());

    let patched = changes
        .stage_single_line_text(changed[0])
        .expect("single-line stage produces ASS text");
    assert!(patched.contains("Hello subtitle world"));
    assert!(!patched.contains("Fourth added line"));

    let mut merge = MergeTabState::from_stages(
        PathBuf::from("subs/ep01.ass"),
        "ep01-qc",
        "origin/main",
        BASE_ASS,
        MODIFIED_ASS,
        THEIRS_ASS,
    );
    assert_eq!(merge.tab_title(), "ep01.ass · Merge");
    assert_eq!(merge.remaining_conflicts(), 2);
    assert!(!merge.can_finish());
    assert!(merge.finish_ass().is_none());

    assert!(merge.resolve_header(0, HeaderResolution::TakeOurs));
    assert!(merge.resolve_line(0, ConflictResolution::TakeBoth));
    assert!(merge.can_finish());

    let resolved = merge.finish_ass().expect("resolved ASS renders cleanly");
    assert!(resolved.contains("Title: Episode 01 (QC)"));
    assert!(resolved.contains("Hello subtitle world"));
    assert!(resolved.contains("Greetings world"));
    assert!(resolved.contains("Fourth added line"));
}

#[test]
fn headless_gpui_renders_vcs_panels_and_tabs_across_all_themes_at_1366x768() {
    let result = hikari_test_support::run_headless(|session| async move {
        let i18n = session.update(|cx| {
            install_shell_globals(cx);
            cx.new(|_| I18nEntity::new(I18n::bundled()))
        });

        let sc_reg = SourceControlPanelRegistration;
        let pr_reg = PullRequestsPanelRegistration;
        assert_eq!(sc_reg.descriptor().name.as_ref(), PANEL_SOURCE_CONTROL);
        assert_eq!(pr_reg.descriptor().name.as_ref(), PANEL_PULL_REQUESTS);

        let sc_view = session.update(|cx| {
            cx.new(|cx| {
                let mut v = SourceControlPanelView::new(Some(i18n.clone()), cx);
                let c = v.controller_mut();
                c.repositories.push(sample_repo());
                c.trust = TrustMode::Trusted;
                c.commit_message = "Polish ep01 dialogue".to_owned();
                c.status = RepoStatus {
                    branch: BranchStatus {
                        oid: Some("9988776".to_owned()),
                        head: Some("ep01-qc".to_owned()),
                        upstream: Some("origin/ep01-qc".to_owned()),
                        ahead: 1,
                        behind: 0,
                    },
                    entries: vec![
                        sample_file("subs/ep01.ass", FileStatusKind::Ordinary, 'M', '.'),
                        sample_file("subs/ep02.ass", FileStatusKind::Ordinary, '.', 'M'),
                        sample_file("fonts/note.txt", FileStatusKind::Untracked, '?', '?'),
                    ],
                };
                c.local_branches.push(VcsRef {
                    name: "ep01-qc".to_owned(),
                    commit: "9988776".to_owned(),
                    current: true,
                });
                c.stashes.push(StashEntry {
                    index: 0,
                    commit: "1122334".to_owned(),
                    message: "WIP timing tweak".to_owned(),
                    time: 1_700_000_000,
                });
                v
            })
        });

        let pr_view = session.update(|cx| {
            cx.new(|cx| {
                let mut v = PullRequestsPanelView::new(Some(i18n.clone()), cx);
                let c = v.controller_mut();
                c.host_instance = Some(HostInstance::github_com());
                c.account = Some(HostAccount {
                    host: "github.com".to_owned(),
                    kind: hikari_vcs::hosts::HostKind::GitHub,
                    api_url: "https://api.github.com".to_owned(),
                    username: "kuma".to_owned(),
                    sign_in_method: SignInMethod::DeviceCode,
                    scopes: vec!["repo".to_owned()],
                });
                c.current_branch = Some("ep01-qc".to_owned());
                c.has_upstream = true;
                c.pull_requests = vec![
                    sample_pr(42, "Episode 01 QC", "kuma", "ep01-qc", false),
                    sample_pr(43, "Episode 02 signs", "sora", "ep02-ts", true),
                ];
                c.checks_by_pr.insert(42, CheckStatus::Passed);
                c.checks_by_pr.insert(43, CheckStatus::Running);
                v
            })
        });

        let changes_view = session.update(|cx| {
            cx.new(|cx| {
                ChangesTabView::new(
                    ChangesTabState::from_ass(
                        PathBuf::from("subs/ep01.ass"),
                        "HEAD → Working copy",
                        BASE_ASS,
                        MODIFIED_ASS,
                    ),
                    Some(i18n.clone()),
                    cx,
                )
            })
        });

        let merge_view = session.update(|cx| {
            cx.new(|cx| {
                MergeTabView::new(
                    MergeTabState::from_stages(
                        PathBuf::from("subs/ep01.ass"),
                        "ep01-qc",
                        "origin/main",
                        BASE_ASS,
                        MODIFIED_ASS,
                        THEIRS_ASS,
                    ),
                    Some(i18n.clone()),
                    cx,
                )
            })
        });

        struct CompositeWorkspace {
            sc: gpui::Entity<SourceControlPanelView>,
            pr: gpui::Entity<PullRequestsPanelView>,
            changes: gpui::Entity<ChangesTabView>,
            merge: gpui::Entity<MergeTabView>,
        }
        impl gpui::Render for CompositeWorkspace {
            fn render(
                &mut self,
                _window: &mut gpui::Window,
                _cx: &mut gpui::Context<Self>,
            ) -> impl IntoElement {
                div()
                    .size_full()
                    .flex()
                    .flex_row()
                    .child(div().w(px(300.0)).h_full().child(self.sc.clone()))
                    .child(div().w(px(300.0)).h_full().child(self.pr.clone()))
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(div().flex_1().child(self.changes.clone()))
                            .child(div().flex_1().child(self.merge.clone())),
                    )
            }
        }

        let win = session
            .open_window(size(px(1366.0), px(768.0)), move |_window, cx| {
                cx.new(|_| CompositeWorkspace {
                    sc: sc_view,
                    pr: pr_view,
                    changes: changes_view,
                    merge: merge_view,
                })
            })
            .await?;

        let mut theme_corners = Vec::new();
        for builtin in BuiltinTheme::ALL {
            session.update(|cx| {
                set_active_theme(
                    builtin.id(),
                    builtin_resolved(builtin, &ThemePicks::default()),
                    cx,
                );
            });
            let frame = session.capture_frame(win)?;
            assert_eq!((frame.width, frame.height), (1366, 768));
            assert!(
                frame.rgba.as_chunks::<4>().0.iter().any(|px| px[3] == 255),
                "frame for {:?} should contain opaque pixels",
                builtin
            );
            theme_corners.push(frame.rgba[0..4].to_vec());
        }

        assert_ne!(
            theme_corners[0], theme_corners[1],
            "Light and Dark themes must produce visibly distinct surfaces"
        );
        Ok(())
    });

    result.expect("headless VCS GPUI workspace test should succeed");
}
