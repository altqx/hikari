use gpui::{
    AnyElement, Context, Entity, FontWeight, Render, ScrollHandle, SharedString, Subscription,
    Window, div, prelude::*, px,
};
use hikari_automation::AutomationRunLine;
use hikari_shell::controls::{
    BusyIcon, Button, ControlColours, ProgressBar, ToolButton, popover_surface, rgba,
};
use hikari_theme::Colour;

use crate::panel::PANEL_AUTOMATION;
use crate::progress::ProgressCardState;
use crate::run_log::run_log_line;
use crate::runtime::AutomationRuntime;
use crate::script_dialog::{tr, tr_1, tr_count};
use crate::widgets::{icon, small_px};
use crate::wiring::ShowPanelHook;

const WIDTH: f32 = 360.0;
const PILL_HEIGHT: f32 = 36.0;
const TEXT_INDENT: f32 = 26.0;
const LOG_LINES: f32 = 6.0;
const ICON: f32 = 16.0;
const TASK_LINES: usize = 3;

/// qt-final's `AutomationProgress`: a small notice for a quick macro, then a card with its
/// progress, its log, and how it ended.
pub(crate) struct ProgressCard {
    runtime: Entity<AutomationRuntime>,
    show_panel: ShowPanelHook,
    run: i32,
    lines: usize,
    log_open: bool,
    log_chosen: bool,
    log_scroll: ScrollHandle,
    state: ProgressCardState,
    _changes: Subscription,
}

fn text(id: &str) -> SharedString {
    tr(id).into()
}

fn one_or_many(one: &str, many: &str, count: usize) -> String {
    if count == 1 {
        tr(one)
    } else {
        tr_count(many, count)
    }
}

/// The error itself, without Lua's `File "…", line …` lines around it.
fn first_meaningful_line(text: &str) -> &str {
    let parts = || text.lines().filter(|line| !line.trim().is_empty());
    parts()
        .find(|line| !(line.starts_with("File \"") && line.contains("\", line ")))
        .or_else(|| parts().next())
        .unwrap_or_default()
}

impl ProgressCard {
    pub(crate) fn new(
        runtime: Entity<AutomationRuntime>,
        show_panel: ShowPanelHook,
        cx: &mut Context<Self>,
    ) -> Self {
        let changes = cx.observe(&runtime, |this, _, cx| this.follow(cx));
        Self {
            runtime,
            show_panel,
            run: 0,
            lines: 0,
            log_open: false,
            log_chosen: false,
            log_scroll: ScrollHandle::new(),
            state: ProgressCardState::Hidden,
            _changes: changes,
        }
    }

    pub(crate) fn is_shown(&self) -> bool {
        self.state != ProgressCardState::Hidden
    }

    fn runs(&self) -> bool {
        matches!(
            self.state,
            ProgressCardState::Notice | ProgressCardState::Running
        )
    }

    fn follow(&mut self, cx: &mut Context<Self>) {
        let runtime = self.runtime.clone();
        let progress = runtime.read(cx).progress();
        let run = progress.run_id();
        if run != self.run {
            self.run = run;
            self.lines = 0;
            self.log_open = false;
            self.log_chosen = false;
        }
        self.state = progress.card_state();
        let lines = progress.run(run).map_or(0, |run| run.lines.len());
        if lines != self.lines {
            let max = self.log_scroll.max_offset().y;
            if self.log_scroll.offset().y <= -max + px(1.0) {
                self.log_scroll.scroll_to_bottom();
            }
            self.lines = lines;
        }
        let opens_itself = self.runs() && lines > 0 || self.state == ProgressCardState::Problems;
        if !self.log_chosen && opens_itself {
            self.log_open = true;
        }
        cx.notify();
    }

    fn title(&self, name: &str) -> String {
        match self.state {
            ProgressCardState::Problems => tr_1("automation-reported-problems", name),
            ProgressCardState::Cancelled => tr_1("automation-cancelled-4114730f", name),
            ProgressCardState::Failed => tr_1("automation-failed-2b236e66", name),
            _ => name.to_owned(),
        }
    }

    fn doing(&self, cx: &gpui::App) -> String {
        let progress = self.runtime.read(cx).progress();
        match self.state {
            ProgressCardState::Applied => one_or_many(
                "automation-applied-the-script-wrote-1",
                "automation-applied-the-script-wrote-lines",
                self.lines,
            ),
            ProgressCardState::Problems => one_or_many(
                "automation-applied-the-templates-have-1",
                "automation-applied-the-templates-have-problems",
                progress.problems(),
            ),
            ProgressCardState::Cancelled | ProgressCardState::Failed => {
                first_meaningful_line(progress.card_text()).to_owned()
            }
            _ if progress.cancelling() => tr("automation-cancelling"),
            _ => progress.task().to_owned(),
        }
    }

    fn note(&self, cx: &gpui::App) -> String {
        let runtime = self.runtime.read(cx);
        let progress = runtime.progress();
        if progress.cancelling() && runtime.force_stop_offered() {
            return tr("automation-the-script-has-not-stopped");
        }
        progress
            .run(self.run)
            .map(|run| run.document.as_str())
            .filter(|document| !document.is_empty())
            .map(|document| tr_1("automation-is-read-only-until-the", document))
            .unwrap_or_default()
    }

    fn state_icon(&self, colours: &ControlColours, window: &Window, cx: &gpui::App) -> AnyElement {
        let drawn = |role: &str, colour: Colour| icon(role, ICON, colour, window, cx);
        match self.state {
            ProgressCardState::Applied => drawn("run-applied", colours.text),
            ProgressCardState::Problems => drawn("notice-warning", colours.warning),
            ProgressCardState::Cancelled => drawn("run-cancelled", colours.warning),
            ProgressCardState::Failed => drawn("notice-error", colours.danger),
            _ => BusyIcon::new(ICON).into_any_element(),
        }
    }

    fn fraction(&self, cx: &gpui::App) -> Option<f32> {
        let progress = self.runtime.read(cx).progress();
        progress
            .progress_known()
            .then(|| (progress.progress_percent() / 100.0) as f32)
    }

    fn pill(&self, name: String, colours: &ControlColours, cx: &gpui::App) -> AnyElement {
        div()
            .w(px(WIDTH))
            .flex()
            .justify_end()
            .child(
                popover_surface(colours)
                    .id("automation-notice")
                    .h(px(PILL_HEIGHT))
                    .max_w(px(WIDTH))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(BusyIcon::new(ICON))
                    .child(
                        div()
                            .max_w(px(200.0))
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .child(
                        div()
                            .w(px(100.0))
                            .child(ProgressBar::new("automation-notice-bar", self.fraction(cx))),
                    ),
            )
            .into_any_element()
    }

    fn log(
        &self,
        lines: &[AutomationRunLine],
        colours: &ControlColours,
        window: &Window,
        cx: &gpui::App,
    ) -> AnyElement {
        let size = small_px(window, 1.0);
        let row = size * 1.4;
        div()
            .ml(px(TEXT_INDENT))
            .mr(px(4.0))
            .bg(rgba(colours.field))
            .border_1()
            .border_color(rgba(colours.line))
            .child(
                div()
                    .id("automation-card-log")
                    .m(px(3.0))
                    .max_h(row * LOG_LINES)
                    .overflow_y_scroll()
                    .track_scroll(&self.log_scroll)
                    .flex()
                    .flex_col()
                    .children(
                        lines.iter().enumerate().map(|(index, line)| {
                            run_log_line(index, line, size, false, window, cx)
                        }),
                    ),
            )
            .into_any_element()
    }

    fn actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.runs();
        let runtime = self.runtime.read(cx);
        let cancelling = runtime.progress().cancelling();
        let force_stop = running && runtime.force_stop_offered();
        let chevron = if self.log_open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let spoken = if self.log_open {
            "automation-fold-the-log"
        } else {
            "automation-show-the-log"
        };
        div()
            .ml(px(20.0))
            .mt(px(2.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .when(self.lines > 0, |row| {
                let label =
                    one_or_many("automation-log-1-line", "automation-log-lines", self.lines);
                row.child(
                    Button::new("automation-card-log-toggle", label)
                        .flat()
                        .min_width(0.0)
                        .icon(chevron)
                        .aria_label(tr(spoken))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.log_chosen = true;
                            this.log_open = !this.log_open;
                            cx.notify();
                        })),
                )
            })
            .child(div().flex_1())
            .when(!running, |row| {
                row.child(
                    Button::new("automation-open-run", text("automation-open-in-panel"))
                        .flat()
                        .min_width(0.0)
                        .icon("automation-manager")
                        .on_click(cx.listener(|this, _, _, cx| this.open_run(cx))),
                )
            })
            .when(force_stop, |row| {
                row.child(
                    Button::new("automation-force-stop", text("automation-force-stop"))
                        .danger()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.runtime.update(cx, |rt, _| rt.force_stop_run());
                        })),
                )
            })
            .when(running, |row| {
                let label = if cancelling {
                    "automation-cancelling"
                } else {
                    "automation-cancel"
                };
                row.child(
                    Button::new("automation-card-cancel", text(label))
                        .icon("run-cancelled")
                        .disabled(cancelling)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.runtime.update(cx, |rt, cx| rt.cancel_run(cx));
                        })),
                )
            })
            .into_any_element()
    }

    fn open_run(&mut self, cx: &mut Context<Self>) {
        let run = self.run;
        (self.show_panel)(PANEL_AUTOMATION, cx);
        self.runtime.update(cx, |rt, cx| rt.ask_run(run, cx));
    }
}

impl Render for ProgressCard {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_shown() {
            return div().into_any_element();
        }
        let colours = ControlColours::active(cx);
        let progress = self.runtime.read(cx).progress();
        let title = self.title(progress.title());
        if self.state == ProgressCardState::Notice {
            return self.pill(title, &colours, cx);
        }
        let running = self.runs();
        let percent = (running && progress.progress_known())
            .then(|| format!("{} %", progress.progress_percent().round()));
        let lines = progress
            .run(self.run)
            .filter(|_| self.log_open)
            .map(|run| run.lines.clone())
            .unwrap_or_default();
        let doing = self.doing(cx);
        let note = self.note(cx);
        let muted = rgba(colours.muted);
        popover_surface(&colours)
            .id("automation-card")
            .role(gpui::accesskit::Role::Group)
            .aria_label(title.clone())
            .w(px(WIDTH))
            .pt(px(9.0))
            .pb(px(7.0))
            .pl(px(11.0))
            .pr(px(7.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .text_color(rgba(colours.text))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .child(self.state_icon(&colours, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title),
                    )
                    .children(
                        percent.map(|percent| div().mr(px(4.0)).text_color(muted).child(percent)),
                    )
                    .when(!running, |row| {
                        row.child(
                            ToolButton::new(
                                "automation-card-close",
                                "tab-close",
                                text("automation-close"),
                            )
                            .icon_size(14.0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.runtime.update(cx, |rt, cx| rt.dismiss_card(cx));
                            })),
                        )
                    }),
            )
            .when(!doing.is_empty(), |card| {
                card.child(
                    div()
                        .ml(px(TEXT_INDENT))
                        .line_clamp(TASK_LINES)
                        .child(doing),
                )
            })
            .when(running, |card| {
                card.child(
                    div()
                        .ml(px(TEXT_INDENT))
                        .mr(px(4.0))
                        .mt(px(2.0))
                        .child(ProgressBar::new("automation-card-bar", self.fraction(cx))),
                )
                .when(!note.is_empty(), |card| {
                    card.child(
                        div()
                            .ml(px(TEXT_INDENT))
                            .text_size(small_px(window, 1.0))
                            .text_color(muted)
                            .child(note),
                    )
                })
            })
            .when(!lines.is_empty(), |card| {
                card.child(self.log(&lines, &colours, window, cx))
            })
            .child(self.actions(cx))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_macro_shows_its_error_not_where_it_was() {
        let trace =
            "\nFile \"a.lua\", line 3\nattempt to index a nil value\nFile \"b.lua\", line 9";
        assert_eq!(first_meaningful_line(trace), "attempt to index a nil value");
        assert_eq!(
            first_meaningful_line("File \"a.lua\", line 3"),
            "File \"a.lua\", line 3"
        );
    }
}
