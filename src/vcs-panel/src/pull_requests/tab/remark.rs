use std::sync::Arc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::TextareaState;
use hikari_shell::controls::{Button, ControlColours, LinkButton, TextArea, rgba};
use hikari_shell::markdown::{OpenLink, markdown, prepare_markdown};
use hikari_shell::{LocaleDirectionExt as _, active_theme};
use hikari_theme::{ThemeMetrics, UiFont};
use hikari_vcs::hosts::discussion::{Discussion, EventKind, Thread, ThreadComment};
use hikari_vcs::hosts::words::{Said, Suggestion, said, with_links};
use hikari_vcs::hosts::{GitHostClient as _, HostKind};

use super::review::Draft;
use super::view::{PullRequestView, text_area};
use crate::source_control::{age, buttons, column, direction, tr, tr_args};

const GAP: f32 = 8.0;
const MOST_BYTES: usize = 64 * 1024;
const THREAD: &str = "thread:";
const DRAFT: &str = "draft:";

pub(super) fn thread_id(thread: &str) -> SharedString {
    format!("{THREAD}{thread}").into()
}

pub(super) fn draft_id(draft: u64) -> SharedString {
    format!("{DRAFT}{draft}").into()
}

fn first_words(text: &str) -> &str {
    &text[..text.floor_char_boundary(MOST_BYTES)]
}

pub(super) fn prepare_words(about: &Discussion, numbers_url: &str) {
    let prepare = |text: &str| prepare_markdown(&with_links(first_words(text), numbers_url));
    prepare(&about.body);
    for event in &about.events {
        if let EventKind::Comment(body) | EventKind::Review { body, .. } = &event.kind {
            prepare(body);
        }
    }
    for comment in about.threads.iter().flat_map(|thread| &thread.comments) {
        for part in said(&comment.body) {
            if let Said::Text(text) = part {
                prepare(&text);
            }
        }
    }
}

fn open_link() -> OpenLink {
    Arc::new(|url: &str, cx: &mut App| cx.open_url(url))
}

pub(super) fn byline(author: &str, at: i64, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    div()
        .flex()
        .flex_row_for(direction(cx))
        .gap(px(GAP))
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .child(author.to_owned()),
        )
        .child(div().text_color(rgba(c.muted)).child(age(at, cx)))
}

pub(super) fn framed(id: impl Into<ElementId>, cx: &App) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    column()
        .id(id)
        .role(accesskit::Role::Group)
        .gap(px(GAP))
        .p(px(GAP))
        .border_1()
        .border_color(rgba(c.line))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(rgba(c.panel))
}

impl PullRequestView {
    pub(super) fn numbers_url(&self) -> String {
        let repo = &self.at.repo;
        let issues = match self.at.instance.kind {
            HostKind::GitHub | HostKind::Forgejo => "issues",
            HostKind::GitLab => "-/issues",
        };
        format!("https://{}/{}/{issues}", repo.host, repo.full_path)
    }

    pub(super) fn words(&self, prefix: &str, text: &str, cx: &App) -> Div {
        let shown = first_words(text);
        let linked = with_links(shown, &self.numbers_url());
        let words = markdown(prefix.to_owned(), &linked, open_link(), cx);
        if shown.len() == text.len() || self.request.url.is_empty() {
            return words;
        }
        let url = self.request.url.clone();
        let id = ElementId::Name(format!("{prefix}-rest").into());
        let rest = LinkButton::new(id, tr(cx, "source-control-pr-read-the-rest"))
            .on_click(move |_, _, cx| cx.open_url(&url));
        words.child(rest)
    }

    pub(super) fn draw_remark(&mut self, id: &SharedString, cx: &mut Context<Self>) -> AnyElement {
        if let Some(thread) = id.strip_prefix(THREAD) {
            let about = self.about.clone();
            let mut threads = about.iter().flat_map(|about| &about.threads);
            if let Some(thread) = threads.find(|it| it.id == thread) {
                return self.thread(thread, cx).into_any_element();
            }
        }
        let draft = id.strip_prefix(DRAFT).and_then(|id| id.parse().ok());
        match self.drafts.iter().find(|it| Some(it.id) == draft) {
            Some(draft) => self.draft(draft, cx).into_any_element(),
            None => div().into_any_element(),
        }
    }

    fn thread(&self, thread: &Thread, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let id = thread_id(&thread.id);
        let is_folded = thread.is_resolved && !self.unfolded.contains(&thread.id);
        let tag = |name| div().text_color(rgba(c.muted)).child(tr(cx, name));
        let count = [("count", thread.comments.len().into())];
        let count = tr_args(cx, "source-control-pr-comment-count", count);
        let first = thread.comments.first();
        let author = first.map(|first| first.author.clone()).unwrap_or_default();
        let has_tags = thread.is_outdated || thread.is_resolved;
        let tags = has_tags.then(|| {
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(GAP))
                .when(thread.is_resolved, |tags| {
                    tags.child(tag("source-control-pr-resolved"))
                })
                .when(thread.is_outdated, |tags| {
                    tags.child(tag("source-control-pr-outdated"))
                })
        });
        let card = framed(id.clone(), cx)
            .aria_label(format!("{author}, {count}"))
            .children(tags);
        if is_folded {
            let name = thread.id.clone();
            let show = LinkButton::new((ElementId::from(id), "show"), count).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.unfolded.insert(name.clone());
                    cx.notify();
                },
            ));
            return card.child(show);
        }
        let comments = thread.comments.iter().enumerate();
        let comments: Vec<Div> = comments
            .map(|(index, comment)| self.comment(&format!("{id}-{index}"), thread, comment, cx))
            .collect();
        let writing = self.replies.get(&thread.id).cloned();
        card.children(comments).child(match writing {
            Some(text) => self.reply_field(thread, &text, cx),
            None => self.thread_buttons(thread, cx),
        })
    }

    fn comment(
        &self,
        prefix: &str,
        thread: &Thread,
        comment: &ThreadComment,
        cx: &mut Context<Self>,
    ) -> Div {
        let parts = said(&comment.body).into_iter().enumerate();
        let parts: Vec<Div> = parts
            .map(|(index, part)| match part {
                Said::Text(text) => self.words(&format!("{prefix}-{index}"), &text, cx),
                Said::Suggestion(suggestion) => {
                    let apply = self.suggestion_button(prefix, index, thread, &suggestion, cx);
                    suggested(&suggestion, cx).children(apply.map(|apply| buttons(cx).child(apply)))
                }
            })
            .collect();
        column()
            .gap(px(4.0))
            .child(byline(&comment.author, comment.at, cx))
            .children(parts)
    }

    fn thread_buttons(&self, thread: &Thread, cx: &mut Context<Self>) -> Div {
        let id = ElementId::from(thread_id(&thread.id));
        let replied = thread.id.clone();
        let reply = Button::new((id.clone(), "reply"), tr(cx, "source-control-pr-reply")).on_click(
            cx.listener(move |this, _, window, cx| {
                let text = text_area(2, "source-control-pr-write-reply", window, cx);
                window.focus(&text.read(cx).focus_handle(cx), cx);
                this.replies.insert(replied.clone(), text);
                cx.notify();
            }),
        );
        let resolve = thread.can_resolve.then(|| {
            let name = if thread.is_resolved {
                "source-control-pr-unresolve"
            } else {
                "source-control-pr-resolve"
            };
            let (resolved, is_resolved) = (thread.id.clone(), !thread.is_resolved);
            Button::new((id, "resolve"), tr(cx, name))
                .disabled(self.is_sending())
                .on_click(cx.listener(move |this, _, window, cx| {
                    let (number, thread) = (this.request.number, resolved.clone());
                    this.send(
                        window,
                        cx,
                        move |client, repo| client.set_resolved(repo, number, &thread, is_resolved),
                        |_, (), _, _| {},
                    );
                }))
        });
        buttons(cx).child(reply).children(resolve)
    }

    fn reply_field(
        &self,
        thread: &Thread,
        text: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Div {
        let id = ElementId::from(thread_id(&thread.id));
        let label = tr(cx, "source-control-pr-write-reply");
        let (sent, dropped) = (thread.clone(), thread.id.clone());
        let send = Button::new((id.clone(), "send"), tr(cx, "source-control-pr-reply"))
            .primary()
            .disabled(self.is_sending() || text.read(cx).value().trim().is_empty())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.send_reply(sent.clone(), window, cx);
            }));
        let cancel = Button::new((id.clone(), "cancel"), tr(cx, "source-control-cancel")).on_click(
            cx.listener(move |this, _, _, cx| {
                this.replies.remove(&dropped);
                cx.notify();
            }),
        );
        column()
            .gap(px(GAP))
            .child(TextArea::new((id, "text"), text).aria_label(label))
            .child(buttons(cx).child(send).child(cancel))
    }

    fn send_reply(&mut self, thread: Thread, window: &Window, cx: &mut Context<Self>) {
        let Some(text) = self.replies.get(&thread.id) else {
            return;
        };
        let body = text.read(cx).value().trim().to_owned();
        let (number, id) = (self.request.number, thread.id.clone());
        let said = body.clone();
        self.send(
            window,
            cx,
            move |client, repo| client.reply(repo, number, &thread, &body),
            move |this, (), _, cx| {
                let field = this.replies.get(&id);
                if field.is_some_and(|field| field.read(cx).value().trim() == said) {
                    this.replies.remove(&id);
                }
            },
        );
    }

    fn draft(&self, draft: &Draft, cx: &mut Context<Self>) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let (id, name) = (draft.id, draft_id(draft.id));
        let key = ElementId::from(name.clone());
        let title = if draft.is_by_ai {
            "source-control-pr-draft-by-ai"
        } else if draft.is_open {
            "source-control-pr-new-comment"
        } else {
            "source-control-pr-pending-comment"
        };
        let title = tr(cx, title);
        let card = framed(name.clone(), cx).aria_label(title.clone());
        let remove = |label| {
            Button::new((key.clone(), "remove"), tr(cx, label))
                .on_click(cx.listener(move |this, _, _, cx| this.drop_draft(id, cx)))
        };
        let text = draft.text.read(cx).value().to_string();
        if draft.is_open {
            let add = Button::new(
                (key.clone(), "add"),
                tr(cx, "source-control-pr-add-to-review"),
            )
            .primary()
            .disabled(text.trim().is_empty())
            .on_click(cx.listener(move |this, _, _, cx| this.keep_draft(id, cx)));
            let field = TextArea::new((key.clone(), "text"), &draft.text).aria_label(title);
            let row = buttons(cx)
                .child(add)
                .child(remove("source-control-cancel"));
            return card.child(field).child(row);
        }
        let edit = Button::new(
            (key.clone(), "edit"),
            tr(cx, "source-control-pr-edit-comment"),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            if let Some(draft) = this.drafts.iter_mut().find(|draft| draft.id == id) {
                draft.is_open = true;
                window.focus(&draft.text.read(cx).focus_handle(cx), cx);
                cx.notify();
            }
        }));
        card.child(div().text_color(rgba(c.muted)).child(title))
            .child(self.words(&name, &text, cx))
            .child(
                buttons(cx)
                    .child(edit)
                    .child(remove("source-control-pr-remove-comment")),
            )
    }
}

fn suggested(suggestion: &Suggestion, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let lines = suggestion.lines.iter();
    let lines = lines.map(|line| div().child(line.clone()));
    column()
        .gap(px(4.0))
        .child(
            div()
                .text_color(rgba(c.muted))
                .child(tr(cx, "source-control-pr-suggested-change")),
        )
        .child(
            column()
                .p(px(6.0))
                .bg(rgba(active_theme(cx).success_fill()))
                .font_family(UiFont::mono_family(cx))
                .children(lines),
        )
}
