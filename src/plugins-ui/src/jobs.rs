use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, Global, IntoElement, Render,
    SharedString, Task, Window, accesskit, div, prelude::*, px,
};
use hikari_plugin_runtime::process::Work;
use hikari_shell::controls::{
    Button, ControlColours, ICON, ProgressBar, icon_element, popover_surface, rgba,
};
use hikari_shell::{
    LocaleDirectionExt as _, StatusBarHandle, ToastHandle, WorkingPlugin, program_direction,
};

use crate::formats::format_title;
use crate::processes::{
    PluginWork, cancel_plugin_job, command_title, force_stop_plugin, plugins_at_work,
};
use crate::wiring::{plugin_name, tr};

const PLACE_IN_NOTICES: u32 = 10;
const CANCEL_GRACE: Duration = Duration::from_secs(5);
const INDENT: f32 = 26.0;

enum Stage {
    Running,
    Cancelling(#[expect(dead_code, reason = "dropping the task ends the grace time")] Task<()>),
    Stuck,
}

struct Job {
    plugin: String,
    title: String,
    fraction: Option<f32>,
    text: String,
    stage: Stage,
}

#[derive(Clone, PartialEq, Eq)]
struct AtWork {
    plugin: String,
    name: String,
    what: String,
    in_background: bool,
    still_working: bool,
}

/// The cards of running plugin jobs, newest first, then of plugins that work for a long time.
#[derive(Default)]
struct JobCards {
    jobs: Vec<Job>,
    working: Vec<AtWork>,
}

impl JobCards {
    fn is_shown(&self) -> bool {
        !self.jobs.is_empty() || self.working.iter().any(|at| at.still_working)
    }
}

struct JobCardsHandle(Entity<JobCards>);

impl Global for JobCardsHandle {}

fn cards(cx: &mut App) -> Entity<JobCards> {
    if let Some(handle) = cx.try_global::<JobCardsHandle>() {
        return handle.0.clone();
    }
    let cards = cx.new(|_| JobCards::default());
    cx.set_global(JobCardsHandle(cards.clone()));
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |toasts, cx| {
            toasts.pin(PLACE_IN_NOTICES, cards.clone(), JobCards::is_shown, cx);
        });
    }
    cards
}

fn change(cx: &mut App, edit: impl FnOnce(&mut JobCards, &mut Context<JobCards>)) {
    cards(cx).update(cx, |cards, cx| {
        edit(cards, cx);
        cx.notify();
    });
}

fn title_of(plugin: &str, work: &Work, cx: &App) -> String {
    match work {
        Work::Load => tr(cx, "plugins-starting", &[]),
        Work::Timer => tr(cx, "plugins-a-timer", &[]),
        Work::Command(id) | Work::Event(id) => command_title(plugin, id, cx),
        Work::Format(id) => format_title(plugin, id, cx),
        Work::Provider => tr(cx, "plugins-suggestions", &[]),
    }
}

pub(crate) fn job_began(plugin: &str, work: &Work, title: String, cx: &mut App) {
    let title = if title.is_empty() {
        title_of(plugin, work, cx)
    } else {
        title
    };
    let job = Job {
        plugin: plugin.to_owned(),
        title,
        fraction: None,
        text: String::new(),
        stage: Stage::Running,
    };
    change(cx, |cards, _| {
        cards.jobs.retain(|known| known.plugin != job.plugin);
        cards.jobs.insert(0, job);
    });
}

pub(crate) fn job_progressed(plugin: &str, fraction: Option<f64>, text: String, cx: &mut App) {
    cards(cx).update(cx, |cards, cx| {
        let Some(job) = cards.jobs.iter_mut().find(|job| job.plugin == plugin) else {
            return;
        };
        let fraction = fraction.map(|f| f as f32);
        if job.fraction != fraction || job.text != text {
            job.fraction = fraction;
            job.text = text;
            cx.notify();
        }
    });
}

pub(crate) fn job_ended(plugin: &str, cx: &mut App) {
    if cards(cx)
        .read(cx)
        .jobs
        .iter()
        .any(|job| job.plugin == plugin)
    {
        change(cx, |cards, _| cards.jobs.retain(|job| job.plugin != plugin));
    }
}

/// Asks the plugin to end its job. One that doesn't within the grace time can be stopped.
fn cancel(plugin: &str, cx: &mut App) {
    cancel_plugin_job(plugin, cx);
    change(cx, |cards, cx| {
        let grace = cx.spawn({
            let plugin = plugin.to_owned();
            async move |cards, cx| {
                cx.background_executor().timer(CANCEL_GRACE).await;
                let _ = cards.update(cx, |cards, cx| {
                    if let Some(job) = cards.jobs.iter_mut().find(|job| job.plugin == plugin) {
                        job.stage = Stage::Stuck;
                        cx.notify();
                    }
                });
            }
        });
        if let Some(job) = cards.jobs.iter_mut().find(|job| job.plugin == plugin)
            && matches!(job.stage, Stage::Running)
        {
            job.stage = Stage::Cancelling(grace);
        }
    });
}

/// Shows which plugins work now: the long ones as cards, the background ones in the status bar.
pub(crate) fn work_changed(cx: &mut App) {
    let shown = cards(cx);
    let mut working: Vec<AtWork> = plugins_at_work(cx)
        .into_iter()
        .filter(|(_, at)| {
            let in_background = at.in_background && (at.in_job || at.work == Work::Timer);
            at.still_working || in_background
        })
        .map(|(plugin, at)| {
            let PluginWork {
                work,
                in_background,
                still_working,
                ..
            } = at;
            let jobs = &shown.read(cx).jobs;
            let job = jobs.iter().find(|job| job.plugin == plugin);
            AtWork {
                name: plugin_name(&plugin, cx),
                what: job.map_or_else(|| title_of(&plugin, &work, cx), |job| job.title.clone()),
                plugin,
                in_background,
                still_working,
            }
        })
        .collect();
    working.sort_by_cached_key(|at| at.name.to_lowercase());
    if working == shown.read(cx).working {
        return;
    }
    let in_bar = working
        .iter()
        .filter(|at| at.in_background)
        .map(|at| WorkingPlugin {
            id: at.plugin.clone().into(),
            name: at.name.clone().into(),
            what: at.what.clone().into(),
        })
        .collect();
    if let Some(bar) = cx.try_global::<StatusBarHandle>().map(|h| h.0.clone()) {
        let stop = Rc::new(|plugin: &str, cx: &mut App| force_stop_plugin(plugin, cx));
        bar.update(cx, |bar, cx| bar.set_working_plugins(in_bar, stop, cx));
    }
    change(cx, |cards, _| cards.working = working);
}

fn stop_button(id: impl Into<gpui::ElementId>, plugin: &str, cx: &App) -> Button {
    let plugin = plugin.to_owned();
    Button::new(id, tr(cx, "plugins-stop", &[]))
        .danger()
        .on_click(move |_, _, cx| {
            let plugin = plugin.clone();
            cx.defer(move |cx| force_stop_plugin(&plugin, cx));
        })
}

fn card(id: (&'static str, usize), title: SharedString, cx: &App) -> gpui::Stateful<gpui::Div> {
    let dir = program_direction(cx);
    let (left, right) = if dir.is_rtl() {
        (8.0, 12.0)
    } else {
        (12.0, 8.0)
    };
    popover_surface(&ControlColours::active(cx))
        .id(id)
        .role(accesskit::Role::Group)
        .aria_label(title)
        .w_full()
        .pt(px(10.0))
        .pb(px(8.0))
        .pl(px(left))
        .pr(px(right))
        .flex()
        .flex_col()
        .gap(px(6.0))
}

fn head(
    title: SharedString,
    end: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let colours = ControlColours::active(cx);
    let dir = program_direction(cx);
    let icon = icon_element("run-busy", ICON, colours.text, false, window, cx);
    div()
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(10.0))
        .children(icon)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .children(end.map(|end| div().mr(px(4.0)).text_color(rgba(colours.muted)).child(end)))
}

impl Job {
    fn card(&self, at: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let colours = ControlColours::active(cx);
        let name = plugin_name(&self.plugin, cx);
        let title = tr(
            cx,
            "plugins-text-c31e6138",
            &[("arg1", name), ("arg2", self.title.clone())],
        );
        let title = SharedString::from(title);
        let percent = self.fraction.map(|f| format!("{} %", (f * 100.0).round()));
        let is_cancelling = matches!(self.stage, Stage::Cancelling(_));
        let is_stuck = matches!(self.stage, Stage::Stuck);
        let cancelling = tr(cx, "plugins-cancelling", &[]);
        let text = if is_cancelling || is_stuck {
            cancelling.clone()
        } else {
            self.text.clone()
        };
        let bar = ProgressBar::new(("plugin-job-bar", at), self.fraction).aria_label(tr(
            cx,
            "plugins-progress",
            &[],
        ));
        let end = if is_stuck {
            stop_button(("plugin-job-stop", at), &self.plugin, cx)
        } else {
            let label = if is_cancelling {
                cancelling
            } else {
                tr(cx, "plugins-cancel", &[])
            };
            let plugin = self.plugin.clone();
            Button::new(("plugin-job-cancel", at), label)
                .icon("run-cancelled")
                .disabled(is_cancelling)
                .on_click(move |_, _, cx| {
                    let plugin = plugin.clone();
                    cx.defer(move |cx| cancel(&plugin, cx));
                })
        };
        let dir = program_direction(cx);
        let indented = || {
            if dir.is_rtl() {
                div().mr(px(INDENT))
            } else {
                div().ml(px(INDENT))
            }
        };
        card(("plugin-job", at), title.clone(), cx)
            .text_align_for(dir)
            .child(head(title, percent, window, cx))
            .children((!text.is_empty()).then(|| indented().line_clamp(3).child(text)))
            .child(indented().mt(px(2.0)).child(bar))
            .children(is_stuck.then(|| {
                indented().text_color(rgba(colours.warning)).child(tr(
                    cx,
                    "plugins-the-plugin-hasn-t-stopped",
                    &[],
                ))
            }))
            .child(
                div()
                    .mt(px(2.0))
                    .flex()
                    .flex_row_for(dir)
                    .justify_end()
                    .child(end),
            )
            .into_any_element()
    }
}

impl AtWork {
    fn card(&self, at: usize, window: &mut Window, cx: &mut App) -> AnyElement {
        let colours = ControlColours::active(cx);
        let title = tr(
            cx,
            "plugins-is-still-working",
            &[("arg1", self.name.clone())],
        );
        let title = SharedString::from(title);
        let dir = program_direction(cx);
        let what = div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_color(rgba(colours.muted))
            .child(self.what.clone());
        let row = div().flex().flex_row_for(dir).items_center().gap(px(6.0));
        let row = if dir.is_rtl() {
            row.mr(px(INDENT))
        } else {
            row.ml(px(INDENT))
        };
        card(("plugin-still-working", at), title.clone(), cx)
            .text_align_for(dir)
            .child(head(title.clone(), None, window, cx))
            .child(row.child(what).child(
                stop_button(("plugin-still-working-stop", at), &self.plugin, cx).tooltip(title),
            ))
            .into_any_element()
    }
}

impl Render for JobCards {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let jobs: Vec<_> = self
            .jobs
            .iter()
            .enumerate()
            .map(|(at, job)| job.card(at, window, cx))
            .collect();
        let working: Vec<_> = self
            .working
            .iter()
            .filter(|at| at.still_working)
            .enumerate()
            .map(|(ix, at)| at.card(ix, window, cx))
            .collect();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .children(jobs)
            .children(working)
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::*;

    #[gpui::test]
    fn a_job_that_ignores_cancel_offers_stop_after_the_grace_time(cx: &mut TestAppContext) {
        let stage = |cx: &mut TestAppContext| {
            cx.update(|cx| match cards(cx).read(cx).jobs.first()?.stage {
                Stage::Running => Some("running"),
                Stage::Cancelling(_) => Some("cancelling"),
                Stage::Stuck => Some("stuck"),
            })
        };
        cx.update(|cx| job_began("p", &Work::Timer, "Reading".to_owned(), cx));
        assert_eq!(stage(cx), Some("running"));

        cx.update(|cx| cancel("p", cx));
        cx.executor().advance_clock(CANCEL_GRACE / 2);
        cx.run_until_parked();
        assert_eq!(stage(cx), Some("cancelling"));

        cx.update(|cx| cancel("p", cx));
        cx.executor().advance_clock(CANCEL_GRACE / 2);
        cx.run_until_parked();
        assert_eq!(stage(cx), Some("stuck"));

        cx.update(|cx| job_ended("p", cx));
        assert_eq!(stage(cx), None);
    }
}
