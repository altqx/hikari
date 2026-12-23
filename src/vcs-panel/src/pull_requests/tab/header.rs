use gpui::{
    App, Bounds, ClickEvent, ClipboardItem, Context, Div, FontWeight, ParentElement as _, Pixels,
    SharedString, Styled as _, Window, div, px,
};
use hikari_shell::controls::{Button, ControlColours, ICON, ToolButton, icon_element, rgba};
use hikari_shell::{
    ContextMenuSpec, DialogButton, DialogButtonRole, DialogSpec, LocaleDirectionExt as _, MenuItem,
    panel_padding_px, show_context_menu,
};
use hikari_theme::ThemeMetrics;
use hikari_vcs::RequestedBranch;
use hikari_vcs::hosts::discussion::{Blocked, Discussion};
use hikari_vcs::hosts::{GitHostClient as _, MergeMethod, PullRequestState};

use super::super::state_glyph;
use super::view::PullRequestView;
use crate::source_control::{
    Actions, GO, ask, button, buttons, column, danger, direction, one_line, tr, tr_args,
};

const GAP: f32 = 8.0;
const OPEN_AT_SITE: &str = "source-control-pr-open-at-site";
const COPY_LINK: &str = "source-control-pr-copy-link";
const MARK_READY: &str = "source-control-pr-mark-ready";
const TO_DRAFT: &str = "source-control-pr-to-draft";
const REVIEW_WITH_AI: &str = "source-control-pr-review-with-ai";
const CLOSE: &str = "source-control-pr-close";

fn method_name(method: MergeMethod) -> &'static str {
    match method {
        MergeMethod::Merge => "source-control-pr-merge-commit",
        MergeMethod::Squash => "source-control-pr-squash",
        MergeMethod::Rebase => "source-control-pr-rebase",
    }
}

/// Why the pull request can't merge, unless its state already says so.
fn blocked_text(blocked: &Blocked, cx: &App) -> Option<SharedString> {
    let id = match blocked {
        Blocked::Finished => return None,
        Blocked::NotAllowed => "source-control-pr-blocked-account",
        Blocked::Draft => "source-control-pr-blocked-draft",
        Blocked::Conflicts => "source-control-pr-blocked-conflicts",
        Blocked::Behind => "source-control-pr-blocked-behind",
        Blocked::ChecksFailed => "source-control-checks-failed",
        Blocked::ChecksRunning => "source-control-checks-running",
        Blocked::Approvals(Some(count)) => {
            let count = [("count", (*count).into())];
            return Some(tr_args(cx, "source-control-pr-blocked-approvals", count));
        }
        Blocked::Approvals(None) => "source-control-pr-blocked-approval",
        Blocked::ChangesRequested => "source-control-pr-changes-requested",
        Blocked::OpenThreads => "source-control-pr-blocked-threads",
        Blocked::Unknown => "source-control-pr-blocked-unknown",
        Blocked::Other(reason) if reason.is_empty() => "source-control-pr-blocked-rule",
        Blocked::Other(reason) => return Some(reason.clone().into()),
    };
    Some(tr(cx, id))
}

fn merge_question(number: u64, base: &str, method: MergeMethod, cx: &App) -> DialogSpec {
    let values = [("number", number.to_string().into()), ("base", base.into())];
    DialogSpec::new("mergePullRequest", method_name(method))
        .message(tr_args(cx, "source-control-pr-merge-question", values))
        .buttons(vec![
            button(GO, "source-control-merge-now", DialogButtonRole::Primary),
            DialogButton::cancel(),
        ])
}

impl PullRequestView {
    pub(super) fn requested_branch(&self, about: &Discussion) -> RequestedBranch {
        let request = &about.request;
        let is_here = request
            .head_repository
            .as_ref()
            .is_some_and(|repo| repo.eq_ignore_ascii_case(&self.at.repo.full_path));
        RequestedBranch {
            remote: self.at.remote.clone(),
            site: self.at.instance.kind,
            number: request.number,
            head_branch: request.head_branch.clone(),
            is_on_remote: is_here && request.is_open(),
            head_commit: request.head_commit.clone(),
            base_branch: request.base_branch.clone(),
            base_commit: about.base_commit.clone(),
        }
    }

    pub(super) fn is_checked_out(&self, cx: &App) -> bool {
        let repo = self.source_control.read(cx).repository(&self.root);
        let snapshot = repo.and_then(|repo| repo.snapshot.as_ref());
        let commit = snapshot.and_then(|snapshot| snapshot.status.branch.oid.as_ref());
        let is_its_branch = self.at.head.as_ref().is_some_and(|head| {
            let from = self.request.head_repository.as_ref();
            from.is_some_and(|from| from.eq_ignore_ascii_case(&head.repository))
                && head.name == self.request.head_branch
        });
        is_its_branch || commit == Some(&self.request.head_commit)
    }

    pub(super) fn header(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let request = &self.request;
        let title = div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(GAP))
            .child(self.state_pill(window, cx))
            .child(one_line(request.title.clone()).font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgba(c.muted))
                    .child(format!("#{}", request.number)),
            );
        let wants = tr_args(
            cx,
            "source-control-pr-wants",
            [
                ("author", request.author.as_str().into()),
                ("branch", request.head_branch.as_str().into()),
                ("base", request.base_branch.as_str().into()),
            ],
        );
        div()
            .flex()
            .flex_wrap()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(GAP))
            .p(panel_padding_px())
            .child(
                column()
                    .flex_1()
                    .min_w(px(240.0))
                    .child(title)
                    .child(one_line(wants).text_color(rgba(c.muted))),
            )
            .child(self.main_buttons(cx))
    }

    fn state_pill(&self, window: &Window, cx: &App) -> Div {
        let (icon, name, colour) = state_glyph(self.request.state, cx);
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_shrink_0()
            .items_center()
            .gap(px(4.0))
            .px(px(6.0))
            .border_1()
            .border_color(rgba(colour))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(rgba(colour))
            .children(icon_element(icon, ICON, colour, false, window, cx))
            .child(tr(cx, name))
    }

    fn main_buttons(&self, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let about = self.about.as_deref();
        let blocked = about.and_then(|about| about.blocked.as_ref());
        let reason = blocked.and_then(|blocked| blocked_text(blocked, cx));
        let is_checked_out = self.is_checked_out(cx);
        let check_out = if is_checked_out {
            "source-control-pr-checked-out"
        } else {
            "source-control-pr-check-out"
        };
        let repo = self.source_control.read(cx).repository(&self.root);
        let can_check_out = repo
            .and_then(|repo| Some((repo.is_busy, repo.side_bar()?.can_fetch())))
            .is_some_and(|(is_busy, can_fetch)| !is_busy && can_fetch);
        let check_out = Button::new("check-out", tr(cx, check_out))
            .checked(is_checked_out)
            .disabled(is_checked_out || about.is_none() || !can_check_out)
            .on_click(cx.listener(|this, _, window, cx| {
                if let Some(about) = &this.about {
                    let request = this.requested_branch(about);
                    Actions::new(&this.source_control, this.opened_in)
                        .in_repository(&this.root)
                        .check_out_pull_request(request, window, cx);
                }
            }));
        let more = ToolButton::new("more", "menu-more", tr(cx, "source-control-more"))
            .disabled(about.is_none())
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                this.open_more(event, window, cx);
            }));
        buttons(cx)
            .items_center()
            .children(reason.map(|reason| div().text_color(rgba(c.muted)).child(reason)))
            .child(check_out)
            .children(self.merge_button(cx))
            .child(more)
    }

    fn merge_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        if !self.request.is_open() {
            return None;
        }
        let about = self.about.as_ref()?;
        let methods = about.methods.clone();
        let first = *methods.first()?;
        let view = cx.weak_entity();
        let open = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let row = |method: &MergeMethod| {
                let id = method_name(*method);
                MenuItem::literal(id, tr(cx, id)).into()
            };
            let rows = methods.iter().map(row).collect();
            let (view, methods) = (view.clone(), methods.clone());
            let menu = ContextMenuSpec::new(bounds.bottom_left(), rows);
            let menu = menu.on_activate(move |id, _, window, cx| {
                let mut known = methods.iter();
                let method = known.find(|method| method_name(**method) == id).copied();
                let Some(method) = method else {
                    return false;
                };
                let _ = view.update(cx, |this, cx| this.merge(method, window, cx));
                true
            });
            show_context_menu(window, cx, menu);
        };
        Some(
            Button::new("merge", tr(cx, "source-control-pr-merge"))
                .primary()
                .disabled(about.blocked.is_some() || self.is_sending())
                .menu(tr(cx, "source-control-pr-merge-methods"), open)
                .on_click(cx.listener(move |this, _, window, cx| this.merge(first, window, cx))),
        )
    }

    /// Asks, then merges what the tab shows.
    fn merge(&mut self, method: MergeMethod, window: &mut Window, cx: &mut Context<Self>) {
        let Some(about) = self.about.clone() else {
            return;
        };
        cx.spawn_in(window, async move |this, cx| {
            let request = about.request.clone();
            let asked = ask(cx, |_, cx| {
                merge_question(request.number, &request.base_branch, method, cx)
            });
            if asked.await.is_err() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let about = Discussion::clone(&about);
                this.send(
                    window,
                    cx,
                    move |client, repo| client.merge(repo, &about, method),
                    |_, _, _| {},
                );
            });
        })
        .detach();
    }

    fn open_more(&mut self, event: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(about) = self.about.clone() else {
            return;
        };
        let row = |id: &'static str, icon| MenuItem::literal(id, tr(cx, id)).icon(icon).into();
        let mut rows = vec![row(OPEN_AT_SITE, "open-link"), row(COPY_LINK, "link")];
        if self.is_ai_offered(cx) {
            let is_ready = self.ai_review.is_none() && self.files.changes().is_some();
            let name = tr(cx, REVIEW_WITH_AI);
            let row = MenuItem::literal(REVIEW_WITH_AI, name).icon("ai-assistant");
            rows.push(row.enabled(is_ready).into());
        }
        if about.may_edit && self.request.is_open() {
            rows.push(match self.request.state {
                PullRequestState::Draft => row(MARK_READY, "pull-request"),
                _ => row(TO_DRAFT, "pull-request-draft"),
            });
            rows.push(row(CLOSE, "pull-request-closed"));
        }
        let view = cx.weak_entity();
        let url = self.request.url.clone();
        let menu = ContextMenuSpec::new(event.position(), rows);
        let menu = menu.on_activate(move |id, _, window, cx| {
            match id {
                OPEN_AT_SITE => cx.open_url(&url),
                COPY_LINK => cx.write_to_clipboard(ClipboardItem::new_string(url.clone())),
                MARK_READY | TO_DRAFT => {
                    let is_draft = id == TO_DRAFT;
                    let _ = view.update(cx, |this, cx| this.set_draft(is_draft, window, cx));
                }
                REVIEW_WITH_AI => {
                    let _ = view.update(cx, |this, cx| this.review_with_ai(window, cx));
                }
                CLOSE => {
                    let _ = view.update(cx, |this, cx| this.close(window, cx));
                }
                _ => return false,
            }
            true
        });
        show_context_menu(window, cx, menu);
    }

    fn set_draft(&mut self, is_draft: bool, window: &Window, cx: &mut Context<Self>) {
        let Some(about) = self.about.clone() else {
            return;
        };
        let about = Discussion::clone(&about);
        self.send(
            window,
            cx,
            move |client, repo| client.set_draft(repo, &about, is_draft),
            |_, _, _| {},
        );
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let number = self.request.number;
        cx.spawn_in(window, async move |this, cx| {
            let asked = ask(cx, |_, cx| {
                let values = [("number", number.to_string().into())];
                let question = tr_args(cx, "source-control-pr-close-question", values);
                danger(
                    "source-control-pr-close-title",
                    question,
                    "source-control-pr-close-now",
                )
            });
            if asked.await.is_err() {
                return;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                this.send(
                    window,
                    cx,
                    move |client, repo| client.close(repo, number),
                    |_, _, _| {},
                );
            });
        })
        .detach();
    }
}
