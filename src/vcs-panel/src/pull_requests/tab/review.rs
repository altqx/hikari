use gpui::{
    App, Bounds, Context, Div, Entity, Focusable as _, ParentElement as _, Pixels, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::TextareaState;
use hikari_shell::controls::{Button, ControlColours, TextArea, rgba};
use hikari_shell::{
    ContextMenuSpec, DialogSpec, LocaleDirectionExt as _, MenuItem, panel_padding_px,
    show_context_menu,
};
use hikari_vcs::hosts::discussion::{Discussion, TextLine};
use hikari_vcs::hosts::review::{LineComment, NewReview, Unsent};
use hikari_vcs::hosts::{GitHostClient as _, ReviewEvent};

use super::view::{PullRequestView, text_area};
use crate::source_control::{danger, direction, tr, tr_args};

pub(super) const NO_SITE: &str = "Nobody is signed in to this site.";

const GAP: f32 = 8.0;

/// A comment on a text line that isn't sent yet.
pub(super) struct Draft {
    pub id: u64,
    pub path: String,
    pub old_path: Option<String>,
    pub line: TextLine,
    pub text: Entity<TextareaState>,
    /// Still being written, so it doesn't go out with the review.
    pub is_open: bool,
    pub is_by_ai: bool,
}

pub(super) fn leave_review(cx: &App) -> DialogSpec {
    danger(
        "source-control-pr-leave-title",
        tr(cx, "source-control-pr-leave-question"),
        "source-control-pr-leave-now",
    )
}

pub(super) fn event_name(event: ReviewEvent) -> &'static str {
    match event {
        ReviewEvent::Comment => "source-control-pr-comment",
        ReviewEvent::Approve => "source-control-pr-approve",
        ReviewEvent::RequestChanges => "source-control-pr-request-changes",
    }
}

fn text_of(state: &Entity<TextareaState>, cx: &App) -> String {
    state.read(cx).value().trim().to_owned()
}

fn clear_sent(field: &Entity<TextareaState>, sent: &str, window: &mut Window, cx: &mut App) {
    if text_of(field, cx) == sent {
        field.update(cx, |field, cx| field.set_value("", window, cx));
    }
}

impl PullRequestView {
    pub(super) fn has_unsent_text(&self, cx: &App) -> bool {
        let drafts = self.drafts.iter().map(|draft| &draft.text);
        let written = drafts.chain(self.replies.values());
        let mut written = written.chain([&self.reply, &self.summary]);
        written.any(|text| !text_of(text, cx).is_empty())
    }

    pub(super) fn verdicts(&self) -> Vec<ReviewEvent> {
        let is_mine = self.request.author == self.at.user;
        let Some(about) = self.about.as_ref().filter(|_| !is_mine) else {
            return Vec::new();
        };
        let known = [
            (ReviewEvent::Approve, !about.has_approved),
            (ReviewEvent::RequestChanges, about.can_request_changes),
        ];
        let known = known.into_iter().filter(|_| self.request.is_open());
        known
            .filter(|(_, can)| *can)
            .map(|(event, _)| event)
            .collect()
    }

    pub(super) fn start_comment(
        &mut self,
        line: TextLine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(file) = self.files.picked_file().cloned() else {
            return;
        };
        let is_here = |draft: &&mut Draft| draft.path == file.path && draft.line == line;
        let text = if let Some(draft) = self.drafts.iter_mut().find(is_here) {
            draft.is_open = true;
            draft.text.clone()
        } else {
            let text = text_area(2, "source-control-pr-write-comment", window, cx);
            self.drafts.push(Draft {
                id: self.next_draft,
                path: file.path,
                old_path: file.old_path,
                line,
                text: text.clone(),
                is_open: true,
                is_by_ai: false,
            });
            self.next_draft += 1;
            text
        };
        self.show_remarks(cx);
        window.focus(&text.read(cx).focus_handle(cx), cx);
    }

    pub(super) fn keep_draft(&mut self, id: u64, cx: &mut Context<Self>) {
        let draft = self.drafts.iter_mut().find(|draft| draft.id == id);
        if let Some(draft) = draft.filter(|draft| !text_of(&draft.text, cx).is_empty()) {
            draft.is_open = false;
            cx.notify();
        }
    }

    pub(super) fn drop_draft(&mut self, id: u64, cx: &mut Context<Self>) {
        self.drafts.retain(|draft| draft.id != id);
        self.show_remarks(cx);
    }

    fn pending(&self) -> impl Iterator<Item = &Draft> {
        self.drafts.iter().filter(|draft| !draft.is_open)
    }

    pub(super) fn submit(
        &mut self,
        event: ReviewEvent,
        words: &Entity<TextareaState>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(about) = self.about.clone() else {
            return;
        };
        let comments = self.pending().map(|draft| LineComment {
            path: draft.path.clone(),
            old_path: draft.old_path.clone(),
            line: draft.line,
            body: text_of(&draft.text, cx),
        });
        let review = NewReview {
            event,
            body: text_of(words, cx),
            comments: comments.collect(),
        };
        let sent: Vec<u64> = self.pending().map(|draft| draft.id).collect();
        let (about, words) = (Discussion::clone(&about), words.clone());
        let said = review.clone();
        self.send(
            window,
            cx,
            move |client, repo| client.submit_review(repo, &about, &review),
            move |this, unsent: Option<Unsent>, window, cx| {
                let count = said.comments.len();
                let first = unsent.as_ref().map_or(count + 1, |unsent| unsent.first);
                let gone: Vec<(u64, String)> = sent
                    .into_iter()
                    .zip(said.comments)
                    .map(|(id, comment)| (id, comment.body))
                    .take(first)
                    .collect();
                this.drafts.retain(|draft| {
                    let text = text_of(&draft.text, cx);
                    !gone
                        .iter()
                        .any(|(id, body)| *id == draft.id && *body == text)
                });
                this.wants_newest |= !this.is_reviewing();
                if first > count {
                    clear_sent(&words, &said.body, window, cx);
                }
                if let Some(unsent) = unsent {
                    this.show_unsent(&unsent.failure, cx);
                }
            },
        );
    }

    pub(super) fn send_comment(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (number, body) = (self.request.number, text_of(&self.reply, cx));
        if body.is_empty() {
            return;
        }
        let said = body.clone();
        self.send(
            window,
            cx,
            move |client, repo| client.comment(repo, number, &body),
            move |this, (), window, cx| clear_sent(&this.reply, &said, window, cx),
        );
    }

    pub(super) fn review_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let count = self.pending().count();
        if count == 0 && text_of(&self.summary, cx).is_empty() {
            return None;
        }
        let c = ControlColours::active(cx);
        let summary = tr(cx, "source-control-pr-review-summary");
        let pending = tr_args(cx, "source-control-pr-pending", [("count", count.into())]);
        let bar = div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .flex_shrink_0()
            .gap(px(GAP))
            .p(panel_padding_px())
            .border_t_1()
            .border_color(rgba(c.line))
            .bg(rgba(c.raised))
            .children((count > 0).then(|| div().flex_shrink_0().child(pending)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(TextArea::new("review-summary", &self.summary).aria_label(summary)),
            );
        Some(bar.child(self.submit_button(cx)))
    }

    fn submit_button(&self, cx: &mut Context<Self>) -> Button {
        let view = cx.weak_entity();
        let mut events = vec![ReviewEvent::Comment];
        events.extend(self.verdicts());
        let open = move |bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App| {
            let rows = events.iter().map(|event| {
                let id = event_name(*event);
                MenuItem::literal(id, tr(cx, id)).into()
            });
            let rows = rows.collect();
            let (view, events) = (view.clone(), events.clone());
            let menu = ContextMenuSpec::new(bounds.bottom_left(), rows);
            let menu = menu.on_activate(move |id, _, window, cx| {
                let mut known = events.iter();
                let Some(event) = known.find(|event| event_name(**event) == id).copied() else {
                    return false;
                };
                let _ = view.update(cx, |this, cx| {
                    let summary = this.summary.clone();
                    this.submit(event, &summary, window, cx);
                });
                true
            });
            show_context_menu(window, cx, menu);
        };
        let name: SharedString = tr(cx, "source-control-pr-submit");
        Button::new("submit-review", name)
            .primary()
            .disabled(self.is_sending() || self.about.is_none())
            .menu(tr(cx, "source-control-pr-submit-as"), open)
            .on_click(cx.listener(|this, _, window, cx| {
                let summary = this.summary.clone();
                this.submit(ReviewEvent::Comment, &summary, window, cx);
            }))
    }
}
