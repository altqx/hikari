use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, FocusHandle,
    FollowMode, FontWeight, KeyDownEvent, ListAlignment, ListState, Render, ScrollHandle,
    SharedString, Subscription, Window, div, list, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_automation::{AutomationRun, AutomationRunLines, AutomationRuns, RunLineLevel};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids};
use hikari_shell::controls::{
    BusyIcon, ComboBox, ControlColours, HkTooltip as _, ProgressBar, ScrollBar, TextField,
    ToolButton, focus_outline, rgba, tab_focused,
};
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nEntity, LastDirMemory,
    LocaleChanged, LocaleDirectionExt as _, SaveFileRequest, SettingsChanged, SettingsHandle,
    ToastHandle, ToastLevel, all_files_filter, program_direction,
};

use crate::run_log::run_log_line;
use crate::runtime::{AutomationRuntime, AutomationRuntimeEvent};
use crate::widgets::{icon, small_px};

const LEVELS: [&str; 6] = [
    "automation-up-to-fatal",
    "automation-up-to-error",
    "automation-up-to-warning",
    "automation-up-to-hint",
    "automation-up-to-debug",
    "automation-all-levels",
];
const LIST_HEIGHT: f32 = 5.0 * 52.0;
const LOG_ROLE: FileDialogRole = FileDialogRole::Custom("runLog");
const SAVE_PROMPT: &str = "automation-save-the-run-s-log";

/// The runs with their state, and the log of the chosen one.
pub(super) struct RunsView {
    runtime: Entity<AutomationRuntime>,
    i18n: Entity<I18nEntity>,
    /// 0 shows the newest run.
    chosen: i32,
    shown: i32,
    level: i32,
    lines: AutomationRunLines,
    filter: Entity<InputState>,
    log: ListState,
    log_focus: FocusHandle,
    runs_focus: FocusHandle,
    runs_scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl RunsView {
    pub(super) fn new(
        runtime: Entity<AutomationRuntime>,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = SharedString::from(i18n.read(cx).get("automation-filter").into_owned());
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(hint)
                .clean_on_escape()
        });
        let mut subs = vec![
            cx.subscribe(&runtime, |this, _, event: &AutomationRuntimeEvent, cx| {
                if let AutomationRuntimeEvent::RunFinished(_) = event {
                    this.chosen = 0;
                }
                this.read_log(false, cx);
            }),
            cx.observe(&runtime, |this, _, cx| this.read_log(false, cx)),
            cx.subscribe_in(
                &i18n,
                window,
                |this, i18n, _: &LocaleChanged, window, cx| {
                    let hint =
                        SharedString::from(i18n.read(cx).get("automation-filter").into_owned());
                    this.filter
                        .update(cx, |filter, cx| filter.set_placeholder(hint, window, cx));
                    cx.notify();
                },
            ),
            cx.subscribe(&filter, |this, filter, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = filter.read(cx).value();
                    let runs = this.runtime.read(cx).progress().runs();
                    this.lines.set_filter_text(runs, &text);
                    this.read_log(true, cx);
                }
            }),
        ];
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            subs.push(
                cx.subscribe(&settings, |this, _, event: &SettingsChanged, cx| {
                    if event.full_reload
                        || event.changed_ids.contains(&ids::AUTOMATION_RUN_LOG_TIMES)
                    {
                        this.lines.set_times(times_setting(cx));
                        this.log.remeasure();
                        cx.notify();
                    }
                }),
            );
        }
        let log = ListState::new(0, ListAlignment::Top, px(200.0));
        log.set_follow_mode(FollowMode::Tail);
        let mut lines = AutomationRunLines::new();
        lines.set_times(times_setting(cx));
        let mut view = Self {
            runtime,
            i18n,
            chosen: 0,
            shown: 0,
            level: LEVELS.len() as i32 - 1,
            lines,
            filter,
            log,
            log_focus: cx.focus_handle().tab_stop(true),
            runs_focus: cx.focus_handle().tab_stop(true),
            runs_scroll: ScrollHandle::new(),
            _subs: subs,
        };
        view.read_log(true, cx);
        view
    }

    pub(super) fn choose(&mut self, run: i32, cx: &mut Context<Self>) {
        self.chosen = run;
        self.read_log(false, cx);
        let runs = self.runtime.read(cx).progress().runs();
        if let Some(row) = runs.row_of(self.shown) {
            self.runs_scroll.scroll_to_item(row);
        }
    }

    fn read_log(&mut self, filter_changed: bool, cx: &mut Context<Self>) {
        let runs = self.runtime.read(cx).progress().runs();
        let shown = if self.chosen > 0 && runs.row_of(self.chosen).is_some() {
            self.chosen
        } else {
            runs.id_at(0)
        };
        let other_run = shown != self.shown;
        self.shown = shown;
        self.lines.set_run(runs, shown);
        let (before, now) = (self.log.item_count(), self.lines.count());
        if other_run || filter_changed || now < before {
            self.log.reset(now);
            self.log.set_follow_mode(FollowMode::Tail);
        } else {
            let last = before.saturating_sub(1);
            self.log.splice(last..before, now - last);
        }
        cx.notify();
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let runs = self.runtime.read(cx).progress().runs();
        let last = runs.count().saturating_sub(1);
        let row = runs.row_of(self.shown).unwrap_or(0);
        let id = runs.id_at(row.saturating_add_signed(by).min(last));
        self.choose(id, cx);
    }

    fn on_runs_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn format(&self, id: &str, args: &FluentArgs, cx: &App) -> String {
        self.i18n.read(cx).runtime().format(id, args)
    }

    fn summary(&self, run: &AutomationRun, cx: &App) -> String {
        if run.state == "running" {
            let done = (run.progress >= 0.0).then(|| format!("{} %", run.progress.round()));
            return [Some(run.task.clone()).filter(|task| !task.is_empty()), done]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · ");
        }
        let word = match run.state.as_str() {
            "applied" => self.tr("automation-applied", cx),
            "problems" => self.tr("automation-applied-problems-named", cx),
            "cancelled" => self.tr("automation-cancelled-de829e4f", cx),
            "failed" => self.tr("automation-failed-3f4ee3f8", cx),
            _ => SharedString::default(),
        };
        let lines = match run.lines.len() {
            0 => self
                .tr("automation-nothing-logged-082026da", cx)
                .to_string(),
            1 => self.tr("automation-1-line", cx).to_string(),
            count => {
                let mut args = FluentArgs::new();
                args.set("count", count);
                self.format("automation-lines", &args, cx)
            }
        };
        let duration = super::duration_text(run.duration_ms.unwrap_or(0));
        [format!("{word}, {duration}"), run.document.clone(), lines]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn run_row(
        &self,
        row: usize,
        run: &AutomationRun,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let running = run.state == "running";
        let (role, tint) = match run.state.as_str() {
            "applied" => ("run-applied", c.text),
            "problems" => ("notice-warning", c.warning),
            "cancelled" => ("run-cancelled", c.warning),
            _ => ("notice-error", c.danger),
        };
        let mark = if running {
            BusyIcon::new(16.0).into_any_element()
        } else {
            icon(role, 16.0, tint, window, cx)
        };
        let summary = self.summary(run, cx);
        let chosen = run.id == self.shown;
        let spoken = format!("{} ({}), {summary}", run.macro_name, run.script);
        let title = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(6.0))
            .whitespace_nowrap()
            .child(
                div()
                    .max_w_full()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(run.macro_name.clone()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(rgba(c.muted))
                    .text_align_by(&run.script)
                    .child(run.script.clone()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_color(rgba(c.muted))
                    .child(format!("{:02}:{:02}", run.started.hour, run.started.minute)),
            );
        let id = run.id;
        let hover = rgba(c.raised);
        div()
            .id(("run", row))
            .relative()
            .flex_shrink_0()
            .role(gpui::accesskit::Role::ListItem)
            .aria_label(spoken)
            .aria_selected(chosen)
            .flex()
            .flex_row_for(dir)
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(6.0))
            .when(row > 0, |item| item.border_t_1().border_color(rgba(c.line)))
            .map(|item| {
                if chosen {
                    item.bg(rgba(c.select)).child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(2.0))
                            .bg(rgba(c.accent)),
                    )
                } else {
                    item.hover(move |item| item.bg(hover))
                }
            })
            .child(div().pt(px(1.0)).child(mark))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(title)
                    .child(
                        div()
                            .truncate()
                            .text_size(small_px(window, 1.0))
                            .text_color(rgba(c.muted))
                            .text_align_by(&summary)
                            .child(summary),
                    )
                    .when(running, |item| {
                        let done = (run.progress >= 0.0).then(|| (run.progress / 100.0) as f32);
                        item.child(ProgressBar::new("run-progress", done).height(4.0))
                    }),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.runs_focus, cx);
                this.choose(id, cx);
            }))
            .into_any_element()
    }

    fn render_runs(&self, window: &Window, cx: &Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let runs = self.runtime.read(cx).progress().runs();
        let rows: Vec<AnyElement> = (0..runs.count())
            .filter_map(|row| Some(self.run_row(row, runs.run_at(row)?, window, cx)))
            .collect();
        let overflows = self.runs_scroll.max_offset().y > px(0.5);
        div()
            .relative()
            .flex_shrink_0()
            .flex()
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .child(
                div()
                    .id("runList")
                    .role(gpui::accesskit::Role::List)
                    .aria_label(self.tr("automation-runs-e3c18931", cx))
                    .track_focus(&self.runs_focus)
                    .on_key_down(cx.listener(Self::on_runs_key))
                    .flex_1()
                    .min_w_0()
                    .max_h(px(LIST_HEIGHT))
                    .overflow_y_scroll()
                    .track_scroll(&self.runs_scroll)
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .when(overflows, |list| {
                list.child(
                    ScrollBar::vertical("runListBar", &self.runs_scroll)
                        .always_on()
                        .at_edge(),
                )
            })
            .when(tab_focused(&self.runs_focus, window, cx), |list| {
                list.child(focus_outline(0.0, 0.0, &c))
            })
            .into_any_element()
    }

    fn matches(&self, runs: &AutomationRuns, cx: &App) -> Option<String> {
        let filtering = !self.filter.read(cx).value().trim().is_empty();
        filtering.then(|| {
            let mut args = FluentArgs::new();
            args.set("arg1", self.lines.count().to_string());
            args.set("arg2", self.lines.total(runs).to_string());
            self.format("automation-of", &args, cx)
        })
    }

    fn render_tools(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let runs = self.runtime.read(cx).progress().runs();
        let counts = (0..LEVELS.len() as i32)
            .map(|level| {
                let count = self.lines.count_at(runs, RunLineLevel::Debug(level));
                SharedString::from(format!("{level} · {count}"))
            })
            .collect();
        let labels = LEVELS.iter().map(|id| self.tr(id, cx)).collect();
        let view = cx.weak_entity();
        let level = ComboBox::new("runLogLevel", labels, usize::try_from(self.level).ok())
            .details(counts)
            .aria_label(self.tr("automation-levels-shown", cx))
            .on_select(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.level = index as i32;
                    let runs = this.runtime.read(cx).progress().runs();
                    this.lines.set_level_limit(runs, this.level);
                    this.read_log(true, cx);
                });
            });
        let mut filter = TextField::new("runLogFilter", &self.filter)
            .aria_label(self.tr("automation-filter-the-run-s-log", cx));
        if let Some(matches) = self.matches(runs, cx) {
            let text = SharedString::from(matches);
            let width = f32::from(small_px(window, 0.0)) * 0.62 * text.chars().count() as f32;
            filter = filter.trailing(
                div()
                    .px(px(8.0))
                    .whitespace_nowrap()
                    .text_color(rgba(c.muted))
                    .child(text),
                width + 16.0,
            );
        }
        let empty = self.lines.count() == 0;
        let times = self.lines.times();
        div()
            .flex_shrink_0()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .id("runLogLevelTip")
                    .flex_shrink_0()
                    .hk_tooltip(self.tr("automation-lines-without-a-level-always", cx))
                    .child(level),
            )
            .child(div().flex_1().min_w_0().child(filter))
            .child(
                ToolButton::new(
                    "runLogTimes",
                    "history",
                    self.tr("automation-show-times", cx),
                )
                .checked(times)
                .on_click(cx.listener(move |this, _, _, cx| this.show_times(!times, cx))),
            )
            .child(
                ToolButton::new(
                    "runLogCopy",
                    "edit-copy",
                    self.tr("automation-copy-the-lines-shown", cx),
                )
                .disabled(empty)
                .on_click(cx.listener(|this, _, _, cx| {
                    let text = this
                        .lines
                        .shown_text(this.runtime.read(cx).progress().runs());
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                })),
            )
            .child(
                ToolButton::new(
                    "runLogSave",
                    "save",
                    self.tr("automation-save-the-lines-shown", cx),
                )
                .disabled(empty)
                .on_click(cx.listener(|this, _, _, cx| this.save_as(cx))),
            )
            .into_any_element()
    }

    fn show_times(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(ids::AUTOMATION_RUN_LOG_TIMES, on, cx);
            });
        }
        self.lines.set_times(on);
        self.log.remeasure();
        cx.notify();
    }

    fn save_as(&mut self, cx: &mut Context<Self>) {
        let Some(dialogs) = cx
            .try_global::<FileDialogService>()
            .map(|service| Arc::clone(service.backend()))
        else {
            return;
        };
        let folder = cx
            .try_global::<LastDirMemory>()
            .and_then(|memory| memory.directory_for(LOG_ROLE))
            .map(PathBuf::from)
            .unwrap_or_default();
        let runs = self.runtime.read(cx).progress().runs();
        let request = SaveFileRequest {
            role: LOG_ROLE,
            prompt_ftl: Cow::Borrowed(SAVE_PROMPT),
            filters: vec![
                FileFilter::new("automation-log-files-log-txt", ["log", "txt"]),
                all_files_filter(),
            ],
            suggested_name: Some(self.lines.suggested_name(runs)),
            default_extension: None,
            initial_dir: None,
        };
        let prompt = self.tr(SAVE_PROMPT, cx);
        let view = cx.weak_entity();
        let done = move |outcome, cx: &mut App| {
            let FileDialogOutcome::Selected(files) = outcome else {
                return;
            };
            if let Some(file) = files.into_iter().next() {
                let _ = view.update(cx, |this, cx| this.save(&file, cx));
            }
        };
        dialogs.save_file(request, folder, prompt, cx, Box::new(done));
    }

    fn save(&mut self, file: &Path, cx: &mut Context<Self>) {
        if cx.has_global::<LastDirMemory>() {
            cx.global_mut::<LastDirMemory>()
                .remember_chosen(LOG_ROLE, file, false);
        }
        let runs = self.runtime.read(cx).progress().runs();
        let problem = if runs.run(self.shown).is_none() {
            self.tr("automation-the-run-is-no-longer", cx).to_string()
        } else {
            match self.lines.save_shown(runs, file) {
                Ok(()) => return,
                Err(error) => error.to_string(),
            }
        };
        let text = format!("{}\n{problem}", self.tr(SAVE_PROMPT, cx));
        if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
            toasts.update(cx, |host, cx| {
                host.push(ToastLevel::Error, text, None, cx);
            });
        }
    }

    fn render_log(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let frame = div()
            .relative()
            .flex_1()
            .min_h_0()
            .bg(rgba(c.field))
            .border_1()
            .border_color(rgba(c.line))
            .p(px(3.0));
        if self.lines.count() == 0 {
            let total = self.lines.total(self.runtime.read(cx).progress().runs());
            let text = if total > 0 {
                "automation-no-lines-match"
            } else {
                "automation-nothing-logged-fd0c978b"
            };
            return frame
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgba(c.muted))
                .child(self.tr(text, cx))
                .into_any_element();
        }
        let line = cx.processor(|this: &mut Self, row: usize, window, cx| {
            let runs = this.runtime.read(cx).progress().runs();
            let size = small_px(window, 1.0);
            this.lines.line_at(runs, row).map_or_else(
                || div().into_any_element(),
                |line| run_log_line(row, line, size, this.lines.times(), window, cx),
            )
        });
        let overflows = self.log.max_offset_for_scrollbar().y > px(0.5);
        frame
            .flex()
            .child(
                div()
                    .id("runLog")
                    .role(gpui::accesskit::Role::List)
                    .aria_label(self.tr("automation-log", cx))
                    .track_focus(&self.log_focus)
                    .on_key_down(cx.listener(Self::on_log_key))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(list(self.log.clone(), line).size_full()),
            )
            .when(overflows, |frame| {
                frame.child(
                    ScrollBar::vertical("runLogBar", &self.log)
                        .always_on()
                        .at_edge(),
                )
            })
            .when(tab_focused(&self.log_focus, window, cx), |frame| {
                frame.child(focus_outline(0.0, 0.0, &c))
            })
            .into_any_element()
    }

    fn on_log_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let line = f32::from(small_px(window, 1.0)) * 1.5;
        let page = f32::from(self.log.viewport_bounds().size.height) - line;
        match event.keystroke.key.as_str() {
            "up" => self.log.scroll_by(px(-line)),
            "down" => self.log.scroll_by(px(line)),
            "pageup" => self.log.scroll_by(px(-page)),
            "pagedown" => self.log.scroll_by(px(page)),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for RunsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.shown == 0 {
            let c = ControlColours::active(cx);
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgba(c.muted))
                .child(self.tr("automation-no-macro-has-run-yet", cx));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(8.0))
            .child(self.render_runs(window, cx))
            .child(self.render_tools(window, cx))
            .child(self.render_log(window, cx))
    }
}

fn times_setting(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        settings
            .0
            .read(cx)
            .boolean(ids::AUTOMATION_RUN_LOG_TIMES, WindowId(0))
    })
}
