use gpui::{
    AnyElement, App, Context, Div, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, Window, accesskit, div, px,
};
use hikari_shell::controls::{
    Button, ControlColours, ICON, LinkButton, ScrollBar, icon_element, rgba,
};
use hikari_shell::{LocaleDirectionExt as _, panel_padding_px};
use hikari_vcs::hosts::{CheckItem, CheckStatus, GitHostClient as _};

use super::super::checks_glyph;
use super::view::PullRequestView;
use crate::source_control::{age, buttons, column, direction, one_line, tr, tr_args};

const GAP: f32 = 8.0;
const ROW_HEIGHT: f32 = 28.0;
const MINUTE: i64 = 60;

/// How long a finished check took, or how long ago a running one started.
fn time_text(check: &CheckItem, cx: &App) -> Option<SharedString> {
    let started = check.started?;
    let Some(ended) = check.ended else {
        return Some(age(started, cx));
    };
    let seconds = (ended - started).max(0);
    let values = [
        ("minutes", (seconds / MINUTE).into()),
        ("seconds", (seconds % MINUTE).into()),
    ];
    let id = if seconds < MINUTE {
        "source-control-pr-took-seconds"
    } else {
        "source-control-pr-took-minutes"
    };
    Some(tr_args(cx, id, values))
}

impl PullRequestView {
    pub(super) fn checks(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        if self.checks.is_empty() {
            let text = self
                .about
                .is_some()
                .then(|| tr(cx, "source-control-pr-no-checks"));
            return div()
                .flex_1()
                .p(panel_padding_px())
                .text_color(rgba(c.muted))
                .children(text)
                .into_any_element();
        }
        let can_run_again = self.checks.iter().any(CheckItem::can_run_again);
        let again = can_run_again.then(|| {
            let name = tr(cx, "source-control-pr-run-failed-again");
            let again = Button::new("run-failed-again", name)
                .disabled(self.is_sending())
                .on_click(cx.listener(|this, _, window, cx| {
                    let commit = this.request.head_commit.clone();
                    this.send(
                        window,
                        cx,
                        move |client, repo| client.run_failed_checks_again(repo, &commit),
                        |_, _, _| {},
                    );
                }));
            buttons(cx)
                .flex_shrink_0()
                .p(panel_padding_px())
                .child(again)
        });
        let rows = self.checks.iter().enumerate();
        let rows: Vec<AnyElement> = rows
            .map(|(index, check)| check_row(index, check, window, cx))
            .collect();
        let rows = column()
            .id("check-rows")
            .role(accesskit::Role::List)
            .aria_label(tr(cx, "source-control-pr-checks-label"))
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.checks_scroll)
            .children(rows);
        let scrolled: Div = div().relative().flex_1().min_h_0().child(rows).child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .child(ScrollBar::vertical("check-scroll", &self.checks_scroll)),
        );
        column()
            .flex_1()
            .min_h_0()
            .children(again)
            .child(scrolled)
            .into_any_element()
    }
}

fn check_row(index: usize, check: &CheckItem, window: &Window, cx: &App) -> AnyElement {
    let c = ControlColours::active(cx);
    let glyph = checks_glyph(check.status, cx);
    let (icon, state, colour) = glyph.unwrap_or(("remove", "source-control-pr-skipped", c.muted));
    let time = time_text(check, cx).filter(|_| check.status != CheckStatus::Neutral);
    let log = check.url.clone().map(|url| {
        LinkButton::new(("open-log", index), tr(cx, "source-control-pr-open-log"))
            .on_click(move |_, _, cx| cx.open_url(&url))
    });
    div()
        .id(("check", index))
        .role(accesskit::Role::ListItem)
        .aria_label(format!("{}, {}", check.name, tr(cx, state)))
        .flex()
        .flex_row_for(direction(cx))
        .flex_shrink_0()
        .items_center()
        .gap(px(GAP))
        .h(px(ROW_HEIGHT))
        .px(panel_padding_px())
        .children(icon_element(icon, ICON, colour, false, window, cx))
        .child(one_line(check.name.clone()).flex_1())
        .children(time.map(|time| div().flex_shrink_0().text_color(rgba(c.muted)).child(time)))
        .children(log.map(|log| div().flex_shrink_0().child(log)))
        .into_any_element()
}
