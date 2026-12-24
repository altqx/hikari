use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, accesskit, div, list,
    prelude::FluentBuilder as _, px,
};
use hikari_shell::controls::{
    Button, ControlColours, ICON, LinkButton, ScrollBar, TextArea, icon_element, rgba,
};
use hikari_shell::{LocaleDirectionExt as _, UiFont, active_theme, panel_padding_px};
use hikari_theme::Colour;
use hikari_vcs::hosts::ReviewEvent;
use hikari_vcs::hosts::discussion::{Event, EventKind, Verdict};

use super::super::checks_glyph;
use super::remark::{byline, framed};
use super::review::event_name;
use super::view::{PullRequestView, Section};
use crate::source_control::{age, buttons, column, direction, one_line, tr, tr_args};

const GAP: f32 = 8.0;
/// The description over the events, and the checks and the reply under them.
const AROUND_EVENTS: usize = 3;

fn verdict_look(verdict: Verdict, cx: &App) -> (&'static str, &'static str, Colour) {
    let roles = active_theme(cx).roles;
    match verdict {
        Verdict::Approved => (
            "review-approved",
            "source-control-pr-did-approve",
            roles.success(),
        ),
        Verdict::ChangesRequested => (
            "review-changes-requested",
            "source-control-pr-did-request-changes",
            roles.danger(),
        ),
        Verdict::Commented => (
            "review-comment",
            "source-control-pr-did-review",
            roles.muted(),
        ),
        Verdict::Dismissed => (
            "review-comment",
            "source-control-pr-was-dismissed",
            roles.muted(),
        ),
    }
}

impl PullRequestView {
    pub(super) fn conversation_len(&self) -> usize {
        let about = self.about.as_ref();
        about.map_or(0, |about| about.events.len() + AROUND_EVENTS)
    }

    pub(super) fn conversation(&self, _: &Window, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity();
        let rows = list(self.events.clone(), move |index, window, cx| {
            view.update(cx, |this, cx| this.conversation_row(index, window, cx))
        });
        div()
            .id("conversation")
            .role(accesskit::Role::List)
            .aria_label(tr(cx, "source-control-pr-conversation"))
            .relative()
            .flex_1()
            .min_h_0()
            .child(rows.size_full())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .child(ScrollBar::vertical("conversation-scroll", &self.events)),
            )
            .into_any_element()
    }

    fn conversation_row(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(about) = self.about.clone() else {
            return div().into_any_element();
        };
        let after = index.checked_sub(1 + about.events.len());
        let row = match (index, after) {
            (0, _) => self.description(&about.body, cx),
            (_, None) => self.event(index, &about.events[index - 1], window, cx),
            (_, Some(0)) => self.checks_result(window, cx),
            (_, Some(_)) => self.reply_box(cx),
        };
        let has_row = row.is_some();
        div()
            .id(("conversation-row", index))
            .role(accesskit::Role::ListItem)
            .w_full()
            .px(panel_padding_px())
            .when(has_row, |it| it.py(px(GAP / 2.0)))
            .children(row)
            .into_any_element()
    }

    fn description(&self, body: &str, cx: &App) -> Option<AnyElement> {
        let c = ControlColours::active(cx);
        let words = if body.trim().is_empty() {
            let nothing = tr(cx, "source-control-pr-no-description");
            div().text_color(rgba(c.muted)).child(nothing)
        } else {
            self.words("description", body, cx)
        };
        let card = framed("description", cx)
            .aria_label(tr(cx, "source-control-pr-description"))
            .child(byline(&self.request.author, self.request.created, cx))
            .child(words);
        Some(card.into_any_element())
    }

    fn event(&self, index: usize, event: &Event, window: &Window, cx: &App) -> Option<AnyElement> {
        let c = ControlColours::active(cx);
        let prefix = format!("event-{index}");
        let said = |body: &str| {
            framed(SharedString::from(prefix.clone()), cx)
                .aria_label(event.author.clone())
                .child(byline(&event.author, event.at, cx))
                .child(self.words(&prefix, body, cx))
        };
        let line = |icon: &str, colour: Colour, text: SharedString| {
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(GAP))
                .children(icon_element(icon, ICON, colour, false, window, cx))
                .child(one_line(text))
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgba(c.muted))
                        .child(age(event.at, cx)),
                )
        };
        let who = [("author", event.author.as_str().into())];
        Some(match &event.kind {
            EventKind::Comment(body) => said(body).into_any_element(),
            EventKind::Review { verdict, body } => {
                let (icon, name, colour) = verdict_look(*verdict, cx);
                column()
                    .gap(px(GAP / 2.0))
                    .child(line(icon, colour, tr_args(cx, name, who)))
                    .children((!body.trim().is_empty()).then(|| said(body)))
                    .into_any_element()
            }
            EventKind::Commit {
                commit,
                summary,
                is_verified,
            } => {
                let short: String = commit.chars().take(7).collect();
                let badge = is_verified.then(|| {
                    let good = active_theme(cx).roles.success();
                    div()
                        .flex()
                        .flex_row_for(direction(cx))
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(GAP / 2.0))
                        .text_color(rgba(good))
                        .children(icon_element("verified", ICON, good, false, window, cx))
                        .child(tr(cx, "source-control-pr-verified"))
                });
                line("git-commit", c.muted, summary.clone().into())
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(UiFont::mono_family(cx))
                            .text_color(rgba(c.muted))
                            .child(short),
                    )
                    .children(badge)
                    .into_any_element()
            }
            EventKind::Note(text) => {
                let text = format!("{} {text}", event.author);
                line("review-comment", c.muted, text.into()).into_any_element()
            }
        })
    }

    fn checks_result(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let checks = self.request.checks?;
        let (icon, name, colour) = checks_glyph(checks, cx)?;
        let show =
            LinkButton::new("show-checks", tr(cx, name)).on_click(cx.listener(|this, _, _, cx| {
                this.section = Section::Checks;
                cx.notify();
            }));
        Some(
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(GAP))
                .children(icon_element(icon, ICON, colour, false, window, cx))
                .child(show)
                .into_any_element(),
        )
    }

    fn reply_box(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let label = tr(cx, "source-control-pr-write-comment");
        let is_empty = self.reply.read(cx).value().trim().is_empty();
        let is_sending = self.is_sending();
        let comment = Button::new("send-comment", tr(cx, "source-control-pr-comment"))
            .primary()
            .disabled(is_sending || is_empty)
            .on_click(cx.listener(|this, _, window, cx| this.send_comment(window, cx)));
        let verdicts = self.verdicts().into_iter().map(|event| {
            let needs_words = event == ReviewEvent::RequestChanges;
            Button::new(event_name(event), tr(cx, event_name(event)))
                .disabled(is_sending || (needs_words && is_empty))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let reply = this.reply.clone();
                    this.submit(event, &reply, window, cx);
                }))
        });
        let verdicts: Vec<Button> = verdicts.collect();
        let field: Div = column()
            .gap(px(GAP))
            .child(TextArea::new("reply", &self.reply).aria_label(label))
            .child(buttons(cx).child(comment).children(verdicts));
        Some(field.into_any_element())
    }
}
