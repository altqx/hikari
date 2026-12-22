use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, ClipboardItem, Context, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    SharedString, Subscription, Window, anchored, deferred, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_automation::{AutomationRun, AutomationRuns, RunLineLevel, script_file_name};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_i18n::FluentArgs;
use hikari_lua_protocol::ScriptStatus;
use hikari_shell::controls::HkTooltip as _;
use hikari_shell::{
    CommandRegistry, I18nEntity, LocaleChanged, PanelDescriptor, PanelRegistration, active_theme,
    colour_to_rgba,
};
use hikari_theme::ThemeMetrics;

use crate::panel::{AutomationPanelController, PANEL_AUTOMATION, ScriptRow, ScriptRowState};
use crate::runtime::{AutomationRuntime, AutomationRuntimeEvent, AutomationRuntimeHandle};
use crate::widgets::{
    TextField, TextFieldEvent, checkbox, chevron, icon, icon_tool_button, segmented, small_px,
};

pub const COMMAND_LOAD_SCRIPT: &str = "GLOBAL_AUTOMATION_LOAD_SCRIPT";
pub const COMMAND_RELOAD_AUTOLOAD: &str = "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD";
pub const COMMAND_RERUN_LAST: &str = "GLOBAL_AUTOMATION_RERUN_LAST_MACRO";
pub const COMMAND_REPEAT_LAST: &str = "GLOBAL_AUTOMATION_REPEAT_LAST_RUN";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ManagerView {
    Scripts,
    Runs,
    Recommended,
}

#[derive(Debug, Clone)]
enum Row {
    Section {
        key: &'static str,
        title: SharedString,
        count: usize,
    },
    Script {
        script: ScriptRow,
        in_document: bool,
    },
    Macro {
        path: String,
        ordinal: usize,
        name: String,
        description: String,
        ready: bool,
    },
}

#[derive(Debug, Clone)]
enum RowMenu {
    Script {
        path: String,
        at: Point<Pixels>,
    },
    Macro {
        path: String,
        ordinal: usize,
        at: Point<Pixels>,
    },
}

/// The Automation panel: scripts and their macros, the runs log and recommended scripts.
pub struct AutomationPanelView {
    runtime: Entity<AutomationRuntime>,
    i18n: Entity<I18nEntity>,
    view: ManagerView,
    filter: Entity<TextField>,
    log_filter: Entity<TextField>,
    folded: BTreeSet<&'static str>,
    current: Option<(String, usize)>,
    hovered: Option<(String, usize)>,
    full_errors: BTreeSet<String>,
    chosen_run: i32,
    menu: Option<RowMenu>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<PanelEvent> for AutomationPanelView {}

impl Focusable for AutomationPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BasePanel for AutomationPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_AUTOMATION
    }
}

impl Panel for AutomationPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tr("automation-automation", cx)
    }
}

impl AutomationPanelView {
    pub fn new(
        runtime: Entity<AutomationRuntime>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter_hint =
            SharedString::from(i18n.read(cx).get("automation-filter-macros").into_owned());
        let log_hint = SharedString::from(i18n.read(cx).get("automation-filter").into_owned());
        let filter = cx.new(|cx| TextField::new(filter_hint, cx));
        let log_filter = cx.new(|cx| TextField::new(log_hint, cx));
        let subs = vec![
            cx.subscribe(&runtime, |this, _, event: &AutomationRuntimeEvent, cx| {
                if let AutomationRuntimeEvent::RunFinished { .. } = event {
                    this.chosen_run = 0;
                }
                cx.notify();
            }),
            cx.observe(&runtime, |_, _, cx| cx.notify()),
            cx.subscribe(&i18n, |this, i18n, _: &LocaleChanged, cx| {
                let hint =
                    SharedString::from(i18n.read(cx).get("automation-filter-macros").into_owned());
                let log = SharedString::from(i18n.read(cx).get("automation-filter").into_owned());
                this.filter.update(cx, |f, _| f.set_placeholder(hint));
                this.log_filter.update(cx, |f, _| f.set_placeholder(log));
                cx.notify();
            }),
            cx.subscribe(&filter, |this, _, event: &TextFieldEvent, cx| match event {
                TextFieldEvent::Down => this.step(1, cx),
                TextFieldEvent::Edited(_) | TextFieldEvent::Escape => cx.notify(),
            }),
            cx.subscribe(&log_filter, |_, _, _: &TextFieldEvent, cx| cx.notify()),
        ];
        let mut folded = BTreeSet::new();
        folded.insert("missing");
        Self {
            runtime,
            i18n,
            view: ManagerView::Scripts,
            filter,
            log_filter,
            folded,
            current: None,
            hovered: None,
            full_errors: BTreeSet::new(),
            chosen_run: 0,
            menu: None,
            focus: cx.focus_handle(),
            _subs: subs,
        }
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn tr_args(&self, id: &str, args: &[(&str, String)], cx: &App) -> SharedString {
        let mut fluent = FluentArgs::new();
        for (k, v) in args {
            fluent.set(*k, v.clone());
        }
        SharedString::from(self.i18n.read(cx).runtime().format(id, &fluent))
    }

    fn model(&self, cx: &App) -> (AutomationPanelController, Vec<(String, bool)>) {
        let rt = self.runtime.read(cx);
        let mut enabled = Vec::new();
        let mut disabled = Vec::new();
        for path in rt.autoload_paths() {
            if rt.autoload_enabled(&path, cx) {
                enabled.push(path);
            } else {
                disabled.push(path);
            }
        }
        let mut controller = AutomationPanelController::new();
        controller.set_autoload(enabled, disabled);
        for status in rt.scripts() {
            controller.upsert_status(status);
        }
        let membership = controller
            .scripts()
            .iter()
            .map(|s| (s.path.clone(), rt.is_document_script(&s.path)))
            .collect();
        (controller, membership)
    }

    fn rows(&self, cx: &App) -> (Vec<Row>, usize) {
        let (controller, membership) = self.model(cx);
        let filter = self.filter.read(cx).text().trim().to_lowercase();
        let matches = |text: &str| filter.is_empty() || text.to_lowercase().contains(&filter);
        let mut out = Vec::new();
        for (key, title_id, in_document) in [
            ("document", "automation-subtitle-scripts", true),
            ("autoload", "automation-autoload", false),
        ] {
            let mut members = Vec::new();
            for script in controller.scripts() {
                let doc = membership
                    .iter()
                    .find(|(p, _)| *p == script.path)
                    .is_some_and(|(_, d)| *d);
                if doc != in_document {
                    continue;
                }
                let named = matches(&script.name);
                let macros: Vec<_> = script
                    .macros
                    .iter()
                    .filter(|m| named || matches(&m.name))
                    .cloned()
                    .collect();
                if named || !macros.is_empty() {
                    members.push((script.clone(), macros));
                }
            }
            if members.is_empty() {
                continue;
            }
            out.push(Row::Section {
                key,
                title: self.tr(title_id, cx),
                count: members.len(),
            });
            if self.folded.contains(key) {
                continue;
            }
            for (script, macros) in members {
                let ready = script.state == ScriptRowState::Ready;
                for m in &macros {
                    let _ = m;
                }
                let path = script.path.clone();
                out.push(Row::Script {
                    script,
                    in_document,
                });
                for m in macros {
                    out.push(Row::Macro {
                        path: path.clone(),
                        ordinal: m.ordinal,
                        name: m.name,
                        description: m.description,
                        ready,
                    });
                }
            }
        }
        (out, controller.scripts().len())
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let (rows, _) = self.rows(cx);
        let macros: Vec<(String, usize)> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Macro { path, ordinal, .. } => Some((path.clone(), *ordinal)),
                _ => None,
            })
            .collect();
        if macros.is_empty() {
            return;
        }
        let at = self
            .current
            .as_ref()
            .and_then(|c| macros.iter().position(|m| m == c));
        let next = match at {
            None if by > 0 => 0,
            None => macros.len() - 1,
            Some(i) => (i as isize + by).clamp(0, macros.len() as isize - 1) as usize,
        };
        self.current = Some(macros[next].clone());
        cx.notify();
    }

    fn run_macro(&mut self, path: &str, ordinal: usize, cx: &mut Context<Self>) {
        self.runtime.update(cx, |rt, cx| {
            rt.run(path, ordinal, cx);
        });
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != ManagerView::Scripts {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" => self.step(-1, cx),
            "down" => self.step(1, cx),
            "enter" => {
                let Some((path, ordinal)) = self.current.clone() else {
                    return;
                };
                self.run_macro(&path, ordinal, cx);
            }
            "menu" => {
                if let Some((path, ordinal)) = self.current.clone() {
                    let at = window.mouse_position();
                    self.menu = Some(RowMenu::Macro { path, ordinal, at });
                    cx.notify();
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn dispatch(id: &str, window: &mut Window, cx: &mut App) {
        let _ = CommandRegistry::dispatch_global(id, &serde_json::Value::Null, Some(window), cx);
    }

    fn render_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let rt = self.runtime.read(cx);
        let run_count = rt.progress().runs().count();
        let can_rerun = rt.can_rerun();
        let can_repeat = rt.can_repeat();
        let repeat_tip = SharedString::from(rt.repeat_text());
        let running = rt.running();
        let labels = [
            self.tr("automation-scripts", cx),
            if run_count > 0 {
                self.tr_args(
                    "automation-runs-e36a7951",
                    &[("arg1", run_count.to_string())],
                    cx,
                )
            } else {
                self.tr("automation-runs-e3c18931", cx)
            },
            self.tr("automation-recommended", cx),
        ];
        let current = match self.view {
            ManagerView::Scripts => 0,
            ManagerView::Runs => 1,
            ManagerView::Recommended => 2,
        };
        let this = cx.entity().downgrade();
        let tabs = segmented(
            "automation-view",
            &labels,
            current,
            move |index, _window, cx| {
                let _ = this.update(cx, |this, cx| {
                    this.view = match index {
                        0 => ManagerView::Scripts,
                        1 => ManagerView::Runs,
                        _ => ManagerView::Recommended,
                    };
                    cx.notify();
                });
            },
            cx,
        );
        let load = icon_tool_button("automation-load", "automation", true, window, cx)
            .a11y_button(self.tr("automation-load-script", cx))
            .hk_tooltip(self.tr("automation-load-script", cx))
            .on_click(|_, window, cx| Self::dispatch(COMMAND_LOAD_SCRIPT, window, cx));
        let refresh = icon_tool_button("automation-refresh", "refresh", !running, window, cx)
            .a11y_button(self.tr("main-window-refresh-autoload-scripts", cx))
            .hk_tooltip(self.tr("main-window-refresh-autoload-scripts", cx))
            .when(!running, |b| {
                b.on_click(|_, window, cx| Self::dispatch(COMMAND_RELOAD_AUTOLOAD, window, cx))
            });
        let rerun = icon_tool_button("automation-rerun", "rerun-macro", can_rerun, window, cx)
            .a11y_button(self.tr("main-window-run-the-last-macro-again", cx))
            .hk_tooltip(self.tr("main-window-run-the-last-macro-again", cx))
            .when(can_rerun, |b| {
                b.on_click(|_, window, cx| Self::dispatch(COMMAND_RERUN_LAST, window, cx))
            });
        let repeat = icon_tool_button("automation-repeat", "repeat-run", can_repeat, window, cx)
            .a11y_button(self.tr("main-window-repeat-last-run", cx))
            .hk_tooltip(repeat_tip)
            .when(can_repeat, |b| {
                b.on_click(|_, window, cx| Self::dispatch(COMMAND_REPEAT_LAST, window, cx))
            });
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pt(px(8.0))
            .px(px(8.0))
            .child(tabs)
            .child(div().flex_1())
            .child(load)
            .child(refresh)
            .child(rerun)
            .child(repeat)
            .into_any_element()
    }

    fn render_section(
        &self,
        key: &'static str,
        title: SharedString,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let folded = self.folded.contains(key);
        div()
            .id(("section", key.len() * 31 + key.as_bytes()[0] as usize))
            .a11y_button(title.clone())
            .h(px(28.0))
            .pl(px(12.0))
            .pr(px(12.0))
            .pt(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .cursor_pointer()
            .child(chevron(folded, colour_to_rgba(roles.text()).into()))
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .text_color(colour_to_rgba(roles.text()))
                    .child(title),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(count.to_string()),
            )
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                if !this.folded.remove(key) {
                    this.folded.insert(key);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_script(
        &self,
        index: usize,
        script: &ScriptRow,
        in_document: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let state = script.state;
        let busy = matches!(state, ScriptRowState::Running | ScriptRowState::Loading);
        let mut header = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .pl(px(if in_document { 28.0 } else { 20.0 }))
            .pr(px(8.0))
            .pt(px(4.0));
        if !in_document && !script.built_in {
            let path = script.path.clone();
            let checked = state != ScriptRowState::Disabled;
            let mut cb = checkbox(("enabled", index), checked, !busy, cx)
                .a11y_checkbox(
                    self.tr_args(
                        "automation-load-at-start-8685c71c",
                        &[("arg1", script.name.clone())],
                        cx,
                    ),
                    checked,
                )
                .hk_tooltip(self.tr("automation-load-at-start-5b894005", cx));
            if !busy {
                let runtime = self.runtime.clone();
                cb = cb.on_click(move |_, _, cx| {
                    runtime.update(cx, |rt, cx| rt.set_autoload_enabled(&path, !checked, cx));
                });
            }
            header = header.child(cb);
        }
        if script.built_in {
            header = header.child(
                div()
                    .id(("builtIn", index))
                    .hk_tooltip(self.tr("automation-built-in", cx))
                    .child(icon("builtin-script", 14.0, roles.text(), window, cx)),
            );
        }
        let title_colour = if state == ScriptRowState::Disabled {
            roles.muted()
        } else {
            roles.text()
        };
        let mut title = div()
            .id(("scriptTitle", index))
            .flex_1()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .font_weight(gpui::FontWeight::BOLD)
            .text_color(colour_to_rgba(title_colour))
            .child(script.name.clone());
        if !script.description.is_empty() {
            title = title.hk_tooltip(SharedString::from(script.description.clone()));
        }
        header = header.child(title);
        let state_text = match state {
            ScriptRowState::Loading => Some(("automation-loading", roles.muted())),
            ScriptRowState::Running => Some(("automation-running", roles.muted())),
            ScriptRowState::Failed => Some(("automation-failed-to-load", roles.danger())),
            ScriptRowState::Unavailable => Some(("automation-stopped", roles.danger())),
            ScriptRowState::Ready | ScriptRowState::Disabled => None,
        };
        if let Some((id, colour)) = state_text {
            header = header.child(
                div()
                    .text_size(small_px(window, 2.0))
                    .text_color(colour_to_rgba(colour))
                    .child(self.tr(id, cx)),
            );
        }
        if state != ScriptRowState::Disabled {
            let path = script.path.clone();
            let runtime = self.runtime.clone();
            header = header.child(
                icon_tool_button(("reload", index), "refresh", !busy, window, cx)
                    .a11y_button(self.tr("automation-reload", cx))
                    .hk_tooltip(self.tr("automation-reload", cx))
                    .when(!busy, |b| {
                        b.on_click(move |_, _, cx| {
                            runtime.update(cx, |rt, cx| {
                                rt.reload(&path, cx);
                            });
                        })
                    }),
            );
        }
        let menu_path = script.path.clone();
        header = header.child(
            icon_tool_button(("scriptMenu", index), "panel-menu", true, window, cx)
                .a11y_button(self.tr("workspace-more-options", cx))
                .hk_tooltip(self.tr("workspace-more-options", cx))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    let at = event.position();
                    let at = if at == Point::default() {
                        window.mouse_position()
                    } else {
                        at
                    };
                    this.menu = Some(RowMenu::Script {
                        path: menu_path.clone(),
                        at,
                    });
                    cx.notify();
                })),
        );

        let right_click_path = script.path.clone();
        let mut column = div()
            .id(("script", index))
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.menu = Some(RowMenu::Script {
                        path: right_click_path.clone(),
                        at: event.position,
                    });
                    cx.notify();
                }),
            )
            .child(header);
        let error = if state == ScriptRowState::Unavailable && script.error.is_empty() {
            self.tr("automation-the-script-s-process-ended", cx)
                .to_string()
        } else {
            shown_error(script)
        };
        if !error.is_empty() {
            let full = self.full_errors.contains(&script.path);
            let long = error.lines().count() > 2 || error.chars().count() > 160;
            let shown = if full || !long {
                error.clone()
            } else {
                let mut cut: String = error.lines().take(2).collect::<Vec<_>>().join("\n");
                if cut.chars().count() > 160 {
                    cut = cut.chars().take(157).collect();
                }
                format!("{cut}…")
            };
            column = column.child(
                div()
                    .pl(px(28.0))
                    .pr(px(12.0))
                    .text_size(small_px(window, 2.0))
                    .text_color(colour_to_rgba(roles.danger()))
                    .child(shown),
            );
            if long || full {
                let path = script.path.clone();
                column = column.child(
                    div()
                        .id(("fullError", index))
                        .ml(px(24.0))
                        .px(px(4.0))
                        .py(px(2.0))
                        .cursor_pointer()
                        .text_color(colour_to_rgba(roles.text()))
                        .hover(|s| s.bg(colour_to_rgba(roles.raised())))
                        .child(if full {
                            self.tr("automation-show-less", cx)
                        } else {
                            self.tr("automation-show-full-error", cx)
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if !this.full_errors.remove(&path) {
                                this.full_errors.insert(path.clone());
                            }
                            cx.notify();
                        })),
                );
            }
        }
        column.into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn render_macro(
        &self,
        index: usize,
        path: &str,
        ordinal: usize,
        name: &str,
        description: &str,
        ready: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let rt = self.runtime.read(cx);
        let runnable = ready && !rt.running();
        let busy_here = rt.running_macro() == Some((path, ordinal));
        let key = (path.to_owned(), ordinal);
        let current = self.current.as_ref() == Some(&key);
        let hovered = self.hovered.as_ref() == Some(&key);
        let select = colour_to_rgba(roles.select());
        let accent = colour_to_rgba(roles.accent());
        let mut row = div()
            .id(("macro", index))
            .a11y_button(SharedString::from(name.to_owned()))
            .relative()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .min_h(px(28.0))
            .pl(px(40.0))
            .pr(px(8.0));
        if current {
            row = row.bg(select).child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(3.0))
                    .bg(accent),
            );
            if self.focus.contains_focused(window, cx) {
                row = row.border_1().border_color(colour_to_rgba(roles.text()));
            }
        } else if hovered {
            row = row.bg(select.opacity(0.45));
        }
        if !description.is_empty() {
            row = row.hk_tooltip(SharedString::from(description.to_owned()));
        }
        let label_colour = if ready {
            roles.text()
        } else {
            roles.disabled()
        };
        row = row.child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_color(colour_to_rgba(label_colour))
                .child(name.to_owned()),
        );
        if busy_here {
            row = row.child(icon("run-busy", 14.0, roles.text(), window, cx));
        }
        if current || hovered {
            let (run_path, run_ordinal) = key.clone();
            row = row.child(
                icon_tool_button(("run", index), "media-play", runnable, window, cx)
                    .a11y_button(self.tr("automation-run", cx))
                    .hk_tooltip(self.tr("automation-run-enter", cx))
                    .when(runnable, |b| {
                        b.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            this.run_macro(&run_path, run_ordinal, cx);
                        }))
                    }),
            );
        }
        let hover_key = key.clone();
        let click_key = key.clone();
        let menu_key = key;
        row.on_hover(cx.listener(move |this, over: &bool, _, cx| {
            if *over {
                this.hovered = Some(hover_key.clone());
            } else if this.hovered.as_ref() == Some(&hover_key) {
                this.hovered = None;
            }
            cx.notify();
        }))
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.current = Some(click_key.clone());
            window.focus(&this.focus, cx);
            if event.click_count() >= 2 && runnable {
                let (p, o) = click_key.clone();
                this.run_macro(&p, o, cx);
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                this.current = Some(menu_key.clone());
                this.menu = Some(RowMenu::Macro {
                    path: menu_key.0.clone(),
                    ordinal: menu_key.1,
                    at: event.position,
                });
                cx.notify();
            }),
        )
        .into_any_element()
    }

    fn render_scripts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let (rows, script_count) = self.rows(cx);
        let mut body = div().flex().flex_col().flex_1().min_h_0();
        body = body.child(div().p(px(8.0)).child(self.filter.clone()));
        if script_count == 0 && rows.is_empty() {
            let load_label = self.tr("automation-load-script", cx);
            let recommended = self.tr("automation-browse-recommended-scripts", cx);
            return body
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_color(muted)
                                .child(self.tr("automation-no-scripts-loaded", cx)),
                        )
                        .child(
                            div()
                                .id("scriptsEmptyLoad")
                                .a11y_button(load_label.clone())
                                .hk_tooltip(self.tr("automation-load-an-automation-script", cx))
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .h(px(ThemeMetrics::CONTROL_HEIGHT + 4.0))
                                .px(px(10.0))
                                .rounded(px(ThemeMetrics::RADIUS))
                                .bg(colour_to_rgba(roles.control()))
                                .text_color(colour_to_rgba(roles.text()))
                                .cursor_pointer()
                                .hover(|s| s.bg(colour_to_rgba(roles.hover())))
                                .child(icon("automation", 16.0, roles.text(), window, cx))
                                .child(load_label)
                                .on_click(|_, window, cx| {
                                    Self::dispatch(COMMAND_LOAD_SCRIPT, window, cx)
                                }),
                        )
                        .child(
                            div()
                                .id("scriptsEmptyRecommended")
                                .a11y_button(recommended.clone())
                                .flex()
                                .flex_row()
                                .items_center()
                                .gap(px(6.0))
                                .p(px(2.0))
                                .cursor_pointer()
                                .text_color(colour_to_rgba(roles.accent()))
                                .hover(|s| s.underline())
                                .child(icon("plugin-install", 14.0, roles.accent(), window, cx))
                                .child(recommended)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.view = ManagerView::Recommended;
                                    cx.notify();
                                })),
                        ),
                )
                .into_any_element();
        }
        if rows.is_empty() {
            return body
                .child(
                    div()
                        .m(px(12.0))
                        .flex()
                        .justify_center()
                        .text_color(muted)
                        .child(self.tr("automation-no-macros-match", cx)),
                )
                .into_any_element();
        }
        let mut list = div()
            .id("automation-scripts")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .pb(px(8.0));
        for (index, row) in rows.iter().enumerate() {
            let element = match row {
                Row::Section { key, title, count } => {
                    self.render_section(key, title.clone(), *count, cx)
                }
                Row::Script {
                    script,
                    in_document,
                } => self.render_script(index, script, *in_document, window, cx),
                Row::Macro {
                    path,
                    ordinal,
                    name,
                    description,
                    ready,
                } => {
                    self.render_macro(index, path, *ordinal, name, description, *ready, window, cx)
                }
            };
            list = list.child(element);
        }
        body.child(
            div()
                .id("automation-macros")
                .role(gpui::accesskit::Role::List)
                .aria_label(self.tr("automation-macros", cx))
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(list),
        )
        .into_any_element()
    }

    fn run_summary(&self, run: &AutomationRun, cx: &App) -> String {
        if run.state == "running" {
            let pct = (run.progress >= 0.0).then(|| format!("{} %", run.progress.round()));
            return match (run.task.is_empty(), pct) {
                (false, Some(p)) => format!("{} · {p}", run.task),
                (true, Some(p)) => p,
                _ => run.task.clone(),
            };
        }
        let word = match run.state.as_str() {
            "applied" => self.tr("automation-applied", cx).to_string(),
            "problems" => self.tr("automation-applied-problems-named", cx).to_string(),
            "cancelled" => self.tr("automation-cancelled-de829e4f", cx).to_string(),
            "failed" => self.tr("automation-failed-3f4ee3f8", cx).to_string(),
            _ => String::new(),
        };
        let lines = match run.lines.len() {
            0 => self
                .tr("automation-nothing-logged-082026da", cx)
                .to_string(),
            1 => self.tr("automation-1-line", cx).to_string(),
            n => {
                let mut args = FluentArgs::new();
                args.set("count", n);
                self.i18n
                    .read(cx)
                    .runtime()
                    .format("automation-lines", &args)
            }
        };
        let duration = duration_text(run.duration_ms.unwrap_or(0));
        [format!("{word}, {duration}"), run.document.clone(), lines]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn render_runs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let runs = self.runtime.read(cx).progress().runs();
        if runs.count() == 0 {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(muted)
                .child(self.tr("automation-no-macro-has-run-yet", cx))
                .into_any_element();
        }
        let shown = if self.chosen_run > 0 && runs.row_of(self.chosen_run).is_some() {
            self.chosen_run
        } else {
            runs.id_at(0)
        };
        let field = colour_to_rgba(roles.field());
        let line = colour_to_rgba(roles.line());
        let mut list = div()
            .id("runList")
            .max_h(px(5.0 * 52.0 + 2.0))
            .overflow_y_scroll()
            .bg(field)
            .border_1()
            .border_color(line)
            .flex()
            .flex_col();
        let runs_snapshot: Vec<AutomationRun> = (0..runs.count())
            .filter_map(|i| runs.run_at(i).cloned())
            .collect();
        for (row, run) in runs_snapshot.iter().enumerate() {
            let chosen = run.id == shown;
            let (role, tint) = match run.state.as_str() {
                "applied" => ("run-applied", roles.text()),
                "problems" => ("notice-warning", roles.warning()),
                "cancelled" => ("run-cancelled", roles.warning()),
                "failed" => ("notice-error", roles.danger()),
                _ => ("run-busy", roles.text()),
            };
            let id = run.id;
            let mut item = div()
                .id(("run", row))
                .relative()
                .flex()
                .flex_row()
                .gap(px(10.0))
                .px(px(10.0))
                .py(px(6.0))
                .cursor_pointer()
                .child(div().pt(px(1.0)).child(icon(role, 16.0, tint, window, cx)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    div()
                                        .font_weight(gpui::FontWeight::SEMIBOLD)
                                        .text_color(colour_to_rgba(roles.text()))
                                        .child(run.macro_name.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(muted)
                                        .child(run.script.clone()),
                                )
                                .child(div().text_color(muted).child(format!(
                                    "{:02}:{:02}",
                                    run.started.hour, run.started.minute
                                ))),
                        )
                        .child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(small_px(window, 1.0))
                                .text_color(muted)
                                .child(self.run_summary(run, cx)),
                        ),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.chosen_run = id;
                    cx.notify();
                }));
            if chosen {
                item = item.bg(colour_to_rgba(roles.select())).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.0))
                        .bg(colour_to_rgba(roles.accent())),
                );
            } else {
                let raised = colour_to_rgba(roles.raised());
                item = item.hover(move |s| s.bg(raised));
            }
            if row > 0 {
                item = item.border_t_1().border_color(line);
            }
            list = list.child(item);
        }

        let filter = self.log_filter.read(cx).text().trim().to_lowercase();
        let run = runs.run(shown).cloned();
        let lines: Vec<(RunLineLevel, String)> = run
            .as_ref()
            .map(|r| {
                r.lines
                    .iter()
                    .filter(|l| filter.is_empty() || l.text.to_lowercase().contains(&filter))
                    .map(|l| (l.level, l.text.clone()))
                    .collect()
            })
            .unwrap_or_default();
        let total = run.as_ref().map_or(0, |r| r.lines.len());
        let copy_text = runs.text(
            shown,
            false,
            |l| filter.is_empty() || l.text.to_lowercase().contains(&filter),
            false,
        );
        let can_copy = !lines.is_empty();
        let tools = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(div().flex_1().child(self.log_filter.clone()))
            .child(
                icon_tool_button("runLogCopy", "edit-copy", can_copy, window, cx)
                    .a11y_button(self.tr("automation-copy", cx))
                    .hk_tooltip(self.tr("automation-copy-the-lines-shown", cx))
                    .when(can_copy, |b| {
                        b.on_click(move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone()));
                        })
                    }),
            );
        let mono_size = small_px(window, 1.0);
        let mono = move || div().font_family("monospace").text_size(mono_size);
        let mut log = div()
            .id("runLog")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .bg(field)
            .border_1()
            .border_color(line)
            .p(px(4.0))
            .flex()
            .flex_col();
        if lines.is_empty() {
            log = log
                .items_center()
                .justify_center()
                .child(div().text_color(muted).child(if total > 0 {
                    self.tr("automation-no-lines-match", cx)
                } else {
                    self.tr("automation-nothing-logged-fd0c978b", cx)
                }));
        } else {
            for (level, text) in lines {
                let colour = match level {
                    RunLineLevel::Debug(0) | RunLineLevel::Debug(1) | RunLineLevel::HostError => {
                        roles.danger()
                    }
                    RunLineLevel::Debug(2) => roles.warning(),
                    RunLineLevel::HostInfo => roles.muted(),
                    _ => roles.text(),
                };
                let prefix = match level {
                    RunLineLevel::Debug(_) => format!("[{}] ", AutomationRuns::level_name(level)),
                    _ => String::new(),
                };
                log = log.child(
                    mono()
                        .text_color(colour_to_rgba(colour))
                        .child(format!("{prefix}{text}")),
                );
            }
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .p(px(8.0))
            .child(list)
            .child(tools)
            .child(log)
            .into_any_element()
    }

    fn render_recommended(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let muted = colour_to_rgba(roles.muted());
        let mut body = div().flex_1().min_h_0().flex().flex_col();
        body = body.child(
            div()
                .px(px(10.0))
                .pt(px(8.0))
                .pb(px(2.0))
                .text_size(small_px(window, 1.0))
                .text_color(muted)
                .child(self.tr("automation-installs-from-each-author-s", cx)),
        );
        let mut list = div()
            .id("recommendedScripts")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();
        let autoload = self.runtime.read(cx).autoload_paths();
        let installed =
            |file: &str| !file.is_empty() && autoload.iter().any(|p| script_file_name(p) == file);
        let mut group = String::new();
        for (i, script) in crate::packages::recommended_scripts()
            .into_iter()
            .enumerate()
        {
            if script.group != group {
                group = script.group.clone();
                list = list.child(
                    div()
                        .h(px(28.0))
                        .pl(px(12.0))
                        .pt(px(6.0))
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colour_to_rgba(roles.text()))
                        .child(group.clone()),
                );
            }
            let is_installed = installed(&script.file_name);
            let mut head = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .min_h(px(26.0))
                .child(
                    div()
                        .flex_1()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(colour_to_rgba(roles.text()))
                        .child(script.name.clone()),
                );
            if is_installed {
                head = head
                    .child(icon("run-applied", 14.0, roles.text(), window, cx))
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.text()))
                            .child(self.tr("automation-installed-3be73273", cx)),
                    );
            }
            list = list.child(
                div()
                    .id(("recommended", i))
                    .pl(px(20.0))
                    .pr(px(8.0))
                    .pt(px(6.0))
                    .pb(px(7.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(head)
                    .child(
                        div()
                            .pr(px(8.0))
                            .text_color(colour_to_rgba(roles.text()))
                            .child(script.line.clone()),
                    )
                    .child(
                        div()
                            .text_size(small_px(window, 1.0))
                            .text_color(muted)
                            .child(script.author.clone()),
                    ),
            );
        }
        body.child(list).into_any_element()
    }

    fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.menu.clone()?;
        let roles = active_theme(cx).roles;
        let rt = self.runtime.read(cx);
        let mut items: Vec<Option<(SharedString, bool, MenuAction)>> = Vec::new();
        let at = match &menu {
            RowMenu::Script { path, at } => {
                let status = rt.scripts().iter().find(|s| s.path == *path);
                let state = status.map(|s| ScriptRowState::from_protocol(s.state));
                let builtin = hikari_automation::is_builtin_script(path);
                let idle = !matches!(
                    state,
                    Some(ScriptRowState::Running) | Some(ScriptRowState::Loading) | None
                );
                items.push(Some((
                    self.tr("automation-reload", cx),
                    idle,
                    MenuAction::Reload(path.clone()),
                )));
                items.push(Some((
                    self.tr("automation-edit-script", cx),
                    !builtin,
                    MenuAction::Edit(path.clone()),
                )));
                items.push(None);
                items.push(Some((
                    self.tr("automation-unload", cx),
                    state.is_some() && state != Some(ScriptRowState::Running) && !builtin,
                    MenuAction::Unload(path.clone()),
                )));
                *at
            }
            RowMenu::Macro { path, ordinal, at } => {
                let ready = rt.scripts().iter().find(|s| s.path == *path).is_some_and(
                    |s: &ScriptStatus| s.state == hikari_lua_protocol::ScriptState::Ready,
                );
                items.push(Some((
                    self.tr("automation-run", cx),
                    ready && !rt.running(),
                    MenuAction::Run(path.clone(), *ordinal),
                )));
                *at
            }
        };
        let raised = colour_to_rgba(roles.raised());
        let hover = colour_to_rgba(roles.hover());
        let line = colour_to_rgba(roles.line());
        let mut popup = div()
            .id("automation-row-menu")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .min_w(px(180.0))
            .py(px(4.0))
            .bg(raised)
            .border_1()
            .border_color(line)
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .shadow_md()
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }));
        for (i, item) in items.into_iter().enumerate() {
            match item {
                None => {
                    popup = popup.child(div().h(px(1.0)).my(px(4.0)).mx(px(8.0)).bg(line));
                }
                Some((label, enabled, action)) => {
                    let colour = if enabled {
                        roles.text()
                    } else {
                        roles.disabled()
                    };
                    let mut row = div()
                        .id(("menu-item", i))
                        .a11y_menu_item(label.clone(), None, None, !enabled)
                        .h(px(ThemeMetrics::CONTROL_HEIGHT))
                        .px(px(12.0))
                        .flex()
                        .items_center()
                        .text_color(colour_to_rgba(colour))
                        .child(label);
                    if enabled {
                        row =
                            row.cursor_pointer()
                                .hover(move |s| s.bg(hover))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.menu = None;
                                    this.apply(action.clone(), cx);
                                }));
                    }
                    popup = popup.child(row);
                }
            }
        }
        Some(
            deferred(anchored().position(at).snap_to_window().child(popup))
                .with_priority(1)
                .into_any_element(),
        )
    }

    fn apply(&mut self, action: MenuAction, cx: &mut Context<Self>) {
        match action {
            MenuAction::Reload(path) => self.runtime.update(cx, |rt, cx| {
                rt.reload(&path, cx);
            }),
            MenuAction::Unload(path) => self.runtime.update(cx, |rt, cx| rt.unload(&path, cx)),
            MenuAction::Edit(path) => crate::runtime::edit_script(&path, cx),
            MenuAction::Run(path, ordinal) => self.run_macro(&path, ordinal, cx),
        }
        cx.notify();
    }
}

#[derive(Debug, Clone)]
enum MenuAction {
    Reload(String),
    Edit(String),
    Unload(String),
    Run(String, usize),
}

fn shown_error(script: &ScriptRow) -> String {
    let error = &script.error;
    let file = script_file_name(&script.path);
    let mut out = String::with_capacity(error.len());
    let mut rest = error.as_str();
    while let Some(start) = rest.find("[string \"") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 9..];
        let Some(end) = after.find("\"]") else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let name = &after[..end];
        let head = name.strip_suffix("...").unwrap_or(name);
        if !head.is_empty() && script.path.starts_with(head) {
            out.push_str(file);
        } else {
            out.push_str(&rest[start..start + 9 + end + 2]);
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

fn duration_text(ms: i64) -> String {
    let s = ms as f64 / 1000.0;
    if s < 60.0 {
        if s < 10.0 {
            format!("{s:.1} s")
        } else {
            format!("{} s", s.round())
        }
    } else {
        format!("{} min {} s", (s / 60.0).floor(), (s % 60.0).round())
    }
}

impl Render for AutomationPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let header = self.render_header(window, cx);
        let body = match self.view {
            ManagerView::Scripts => self.render_scripts(window, cx),
            ManagerView::Runs => self.render_runs(window, cx),
            ManagerView::Recommended => self.render_recommended(window, cx),
        };
        let mut root = div()
            .id("hikari-automation-panel")
            .size_full()
            .min_w(px(240.0))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .flex()
            .flex_col()
            .child(header)
            .child(body);
        if let Some(menu) = self.render_menu(cx) {
            root = root.child(menu);
        }
        root
    }
}

/// Registers the Automation panel (`hikari.automation`) with the dock.
pub struct AutomationPanelRegistration;

impl PanelRegistration for AutomationPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_AUTOMATION, "automation-automation");
        desc.icon = Some("automation-manager".into());
        desc.minimum_body_hint = gpui::size(px(240.0), px(160.0));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let runtime = cx.global::<AutomationRuntimeHandle>().0.clone();
        let i18n = i18n.clone();
        let entity = cx.new(|cx| AutomationPanelView::new(runtime, i18n, cx));
        DockPanelEntry::new(meta, entity)
    }
}
