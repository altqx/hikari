mod listed_rows;
mod recommended;
mod recorder;
mod row_menu;
mod runs_view;

use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, ElementId, Entity, EventEmitter,
    FocusHandle, Focusable, KeyDownEvent, MouseButton, MouseDownEvent, Pixels, Point, Render,
    ScrollHandle, SharedString, Stateful, Subscription, Window, canvas, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::ControlA11yExt;
use hikari_automation::script_file_name;
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    BusyIcon, CheckBox, HkTooltip as _, ScrollBar, Segment, SegmentedButtons, TextField,
    paint_fold_arrow,
};
use hikari_shell::{
    CommandRegistry, I18nEntity, KeymapChanged, KeymapHandle, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    program_direction,
};
use hikari_theme::ThemeMetrics;

use crate::macro_keys;
use crate::panel::{AutomationPanelController, PANEL_AUTOMATION, ScriptRow, ScriptRowState};
use crate::runtime::{AutomationRuntime, AutomationRuntimeEvent, AutomationRuntimeHandle};
use crate::widgets::{icon, icon_tool_button, small_px};
use listed_rows::{HeldBack, MissingMacro};
use recommended::{RecommendedEvent, RecommendedView};
use recorder::Recording;
use row_menu::{MenuAnchors, menu_anchor};
use runs_view::RunsView;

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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Current {
    Macro(String, usize),
    /// A saved shortcut whose macro isn't loaded.
    Missing(String),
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
    HeldBack {
        path: String,
        why: HeldBack,
    },
    Missing(MissingMacro),
}

/// The Automation panel: scripts and their macros, the runs log and recommended scripts.
pub struct AutomationPanelView {
    runtime: Entity<AutomationRuntime>,
    i18n: Entity<I18nEntity>,
    view: ManagerView,
    shell_window: WindowId,
    filter: Entity<InputState>,
    folded: BTreeSet<&'static str>,
    current: Option<Current>,
    hovered: Option<(String, usize)>,
    full_errors: BTreeSet<String>,
    runs: Option<Entity<RunsView>>,
    recommended: Option<Entity<RecommendedView>>,
    anchors: MenuAnchors,
    scroll: ScrollHandle,
    focus: FocusHandle,
    recording: Option<Recording>,
    recorder: FocusHandle,
    question: FocusHandle,
    recorder_blur: Option<Subscription>,
    _recorder_keys: Subscription,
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
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = |i18n: &Entity<I18nEntity>, cx: &App| {
            SharedString::from(i18n.read(cx).get("automation-filter-macros").into_owned())
        };
        let shown = hint(&i18n, cx);
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(shown)
                .clean_on_escape()
        });
        let mut subs = vec![
            cx.subscribe(&runtime, |_, _, _: &AutomationRuntimeEvent, cx| cx.notify()),
            cx.observe(&runtime, |_, _, cx| cx.notify()),
            cx.subscribe_in(
                &i18n,
                window,
                move |this, i18n, _: &LocaleChanged, window, cx| {
                    let hint = hint(i18n, cx);
                    this.filter
                        .update(cx, |filter, cx| filter.set_placeholder(hint, window, cx));
                    cx.notify();
                },
            ),
            cx.subscribe(&filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            }),
        ];
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&keymap, |_, _, _: &KeymapChanged, cx| cx.notify()));
        }
        let mut folded = BTreeSet::new();
        folded.insert("missing");
        let panel = cx.weak_entity();
        let recorder_keys = cx.intercept_keystrokes(move |event, window, cx| {
            let taken = panel.update(cx, |panel, cx| {
                panel.record_key(&event.keystroke, window, cx)
            });
            if taken.unwrap_or(false) {
                cx.stop_propagation();
            }
        });
        Self {
            runtime,
            i18n,
            view: ManagerView::Scripts,
            shell_window: WindowId(0),
            filter,
            folded,
            current: None,
            hovered: None,
            full_errors: BTreeSet::new(),
            runs: None,
            recommended: None,
            anchors: MenuAnchors::default(),
            scroll: ScrollHandle::new(),
            focus: cx.focus_handle(),
            recording: None,
            recorder: cx.focus_handle(),
            question: cx.focus_handle(),
            recorder_blur: None,
            _recorder_keys: recorder_keys,
            _subs: subs,
        }
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn tr_args(&self, id: &str, args: &[(&str, String)], cx: &App) -> SharedString {
        let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
        format_text(&self.i18n, id, &args, cx)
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
        let filter = self.filter.read(cx).value().trim().to_lowercase();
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
                let shown = self
                    .runtime
                    .read(cx)
                    .shown_in(&script.path, self.shell_window);
                if doc != in_document || !shown {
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
        let rt = self.runtime.read(cx);
        let untrusted = rt.locked_scripts(self.shell_window);
        let untrusted = untrusted
            .iter()
            .map(|path| (path.clone(), HeldBack::Untrusted));
        let waiting = rt.unapproved_scripts(self.shell_window, cx).into_iter();
        let held: Vec<_> = untrusted
            .chain(waiting.map(|path| (path, HeldBack::NotApproved)))
            .filter(|(path, _)| matches(script_file_name(path)))
            .collect();
        if !held.is_empty() {
            out.push(Row::Section {
                key: "locked",
                title: self.tr("automation-this-project", cx),
                count: held.len(),
            });
            if !self.folded.contains("locked") {
                out.extend(
                    held.into_iter()
                        .map(|(path, why)| Row::HeldBack { path, why }),
                );
            }
        }
        let mut missing = self.missing_macros(cx);
        missing.retain(|found| matches(&found.name) || matches(&found.id));
        if !missing.is_empty() {
            out.push(Row::Section {
                key: "missing",
                title: self.tr("automation-shortcuts-for-missing-macros", cx),
                count: missing.len(),
            });
            if !self.folded.contains("missing") {
                out.extend(missing.into_iter().map(Row::Missing));
            }
        }
        (out, controller.scripts().len())
    }

    fn step(&mut self, by: isize, cx: &mut Context<Self>) {
        let (rows, _) = self.rows(cx);
        let stops: Vec<(usize, Current)> = rows
            .iter()
            .enumerate()
            .filter_map(|(row, r)| match r {
                Row::Macro { path, ordinal, .. } => {
                    Some((row, Current::Macro(path.clone(), *ordinal)))
                }
                Row::Missing(missing) => Some((row, Current::Missing(missing.id.clone()))),
                _ => None,
            })
            .collect();
        if stops.is_empty() {
            return;
        }
        let at = self
            .current
            .as_ref()
            .and_then(|c| stops.iter().position(|(_, stop)| stop == c));
        let next = match at {
            None if by > 0 => 0,
            None => stops.len() - 1,
            Some(i) => (i as isize + by).clamp(0, stops.len() as isize - 1) as usize,
        };
        let (row, current) = stops[next].clone();
        self.current = Some(current);
        self.scroll.scroll_to_item(row);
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
                let Some(Current::Macro(path, ordinal)) = self.current.clone() else {
                    return;
                };
                self.run_macro(&path, ordinal, cx);
            }
            "f2" => {
                let Some(Current::Macro(path, ordinal)) = self.current.clone() else {
                    return;
                };
                self.record(&path, ordinal, window, cx);
            }
            "menu" => {
                let Some(Current::Macro(path, ordinal)) = self.current.clone() else {
                    return;
                };
                let (rows, _) = self.rows(cx);
                let is_current = |row: &Row| matches!(row, Row::Macro { path: p, ordinal: o, .. } if *p == path && *o == ordinal);
                if let Some(index) = rows.iter().position(is_current) {
                    self.open_macro_menu(index, &path, ordinal, window, cx);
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
        let dir = program_direction(cx);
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
        let segments = labels.into_iter().map(Segment::new).collect();
        let tabs = SegmentedButtons::new("automation-view", segments, current)
            .shortens()
            .on_activate(move |index, _, cx| {
                let _ = this.update(cx, |this, cx| {
                    let view = match index {
                        0 => ManagerView::Scripts,
                        1 => ManagerView::Runs,
                        _ => ManagerView::Recommended,
                    };
                    this.show_view(view, cx);
                });
            });
        let tabs_width = px(tabs.least_width(window));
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
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .pt(px(8.0))
            .px(px(8.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .flex()
                    .flex_row_for(dir)
                    .child(div().size_full().max_w(tabs_width).child(tabs)),
            )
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
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folded = self.folded.contains(key);
        let id = ("section", key.len() * 31 + key.as_bytes()[0] as usize);
        section_row(id, title, count, folded, window, cx)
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
        let dir = program_direction(cx);
        let state = script.state;
        let busy = matches!(state, ScriptRowState::Running | ScriptRowState::Loading);
        let mut header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .ps_for(dir, px(if in_document { 28.0 } else { 20.0 }))
            .pe_for(dir, px(8.0))
            .pt(px(4.0));
        if !in_document && !script.built_in {
            let path = script.path.clone();
            let checked = state != ScriptRowState::Disabled;
            let runtime = self.runtime.clone();
            let name = [("arg1", script.name.clone())];
            header = header.child(
                CheckBox::new(("enabled", index), "")
                    .no_padding()
                    .checked(checked)
                    .disabled(busy)
                    .aria_label(self.tr_args("automation-load-at-start-8685c71c", &name, cx))
                    .tooltip(self.tr("automation-load-at-start-5b894005", cx))
                    .on_toggle(move |on, _, cx| {
                        runtime.update(cx, |rt, cx| rt.set_autoload_enabled(&path, on, cx));
                    }),
            );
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
            .text_align_by(&script.name)
            .child(script.name.clone());
        if !script.description.is_empty() {
            title = title.hk_tooltip(SharedString::from(script.description.clone()));
        }
        header = header.child(title);
        let tier = self
            .runtime
            .read(cx)
            .is_project_script(&script.path, self.shell_window, cx);
        if let Some(project) = tier.filter(|_| !in_document) {
            header = header.child(self.tier_chip(project, true, window, cx));
        }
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
                .relative()
                .child(menu_anchor(&self.anchors, index))
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    this.open_script_menu(index, &menu_path, None, window, cx);
                })),
        );

        let right_click_path = script.path.clone();
        let mut column = div()
            .id(("script", index))
            .flex()
            .flex_col()
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let at = Some(event.position);
                    this.open_script_menu(index, &right_click_path, at, window, cx);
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
                    .ps_for(dir, px(28.0))
                    .pe_for(dir, px(12.0))
                    .text_size(small_px(window, 2.0))
                    .text_color(colour_to_rgba(roles.danger()))
                    .text_align_by(&shown)
                    .child(shown),
            );
            if long || full {
                let path = script.path.clone();
                column = column.child(
                    div()
                        .id(("fullError", index))
                        .ms_for(dir, px(24.0))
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
        let dir = program_direction(cx);
        let rt = self.runtime.read(cx);
        let runnable = ready && !rt.running();
        let busy_here = rt.running_macro() == Some((path, ordinal));
        let key = (path.to_owned(), ordinal);
        let current = self.current.as_ref() == Some(&Current::Macro(key.0.clone(), key.1));
        let hovered = self.hovered.as_ref() == Some(&key);
        let select = colour_to_rgba(roles.select());
        let accent = colour_to_rgba(roles.accent());
        let shortcut = macro_keys::shortcut_id(path, ordinal);
        let label = match macro_keys::keys_of(&shortcut, cx) {
            Some((keys, _)) => format!("{name}, {keys}"),
            None => name.to_owned(),
        };
        let mut row = div()
            .id(("macro", index))
            .a11y_button(label)
            .relative()
            .flex()
            .flex_col()
            .ps_for(dir, px(40.0))
            .pe_for(dir, px(8.0))
            .child(menu_anchor(&self.anchors, index));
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
            if self.focus.is_focused(window) {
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
        let mut line = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .min_h(px(28.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(colour_to_rgba(label_colour))
                    .text_align_by(name)
                    .child(name.to_owned()),
            );
        if busy_here {
            line = line.child(BusyIcon::new(14.0));
        }
        if current || hovered {
            let (run_path, run_ordinal) = key.clone();
            line = line.child(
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
        line = line.child(self.render_keys(index, path, ordinal, window, cx));
        row = row
            .child(line)
            .children(self.render_keys_note(&shortcut, window, cx));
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
            this.current = Some(Current::Macro(click_key.0.clone(), click_key.1));
            window.focus(&this.focus, cx);
            if event.click_count() >= 2 && runnable {
                let (p, o) = click_key.clone();
                this.run_macro(&p, o, cx);
            }
            cx.notify();
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                this.open_macro_menu(index, &menu_key.0, menu_key.1, window, cx);
            }),
        )
        .into_any_element()
    }

    fn render_filter(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let to_list = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "down" && !event.keystroke.modifiers.modified() {
                window.focus(&this.focus, cx);
                cx.stop_propagation();
            }
        });
        div().p(px(8.0)).capture_key_down(to_list).child(
            TextField::new("automationFilter", &self.filter)
                .aria_label(self.tr("automation-filter-macros", cx)),
        )
    }

    fn clear_filter(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter
            .update(cx, |filter, cx| filter.set_value("", window, cx));
    }

    fn render_scripts(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let muted = colour_to_rgba(roles.muted());
        let (rows, script_count) = self.rows(cx);
        let mut body = div().flex().flex_col().flex_1().min_h_0();
        body = body.child(self.render_filter(cx));
        body = body.children(self.render_offer(cx));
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
                                .flex_row_for(dir)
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
                                .flex_row_for(dir)
                                .items_center()
                                .gap(px(6.0))
                                .p(px(2.0))
                                .cursor_pointer()
                                .text_color(colour_to_rgba(roles.accent()))
                                .hover(|s| s.underline())
                                .child(icon("plugin-install", 14.0, roles.accent(), window, cx))
                                .child(recommended)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                    this.show_view(ManagerView::Recommended, cx);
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
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .pb(px(8.0));
        for (index, row) in rows.iter().enumerate() {
            let element = match row {
                Row::Section { key, title, count } => {
                    self.render_section(key, title.clone(), *count, window, cx)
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
                Row::HeldBack { path, why } => self.render_held_back(index, path, *why, window, cx),
                Row::Missing(missing) => self.render_missing(index, missing, window, cx),
            };
            list = list.child(element);
        }
        body.child(
            div()
                .id("automation-macros")
                .role(gpui::accesskit::Role::List)
                .aria_label(self.tr("automation-macros", cx))
                .relative()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(list)
                .when(self.scroll.max_offset().y > px(0.5), |macros| {
                    macros.child(
                        ScrollBar::vertical("macrosBar", &self.scroll)
                            .always_on()
                            .at_edge(),
                    )
                }),
        )
        .into_any_element()
    }

    fn runs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<RunsView> {
        self.runs
            .get_or_insert_with(|| {
                let (runtime, i18n) = (self.runtime.clone(), self.i18n.clone());
                cx.new(|cx| RunsView::new(runtime, i18n, window, cx))
            })
            .clone()
    }

    fn show_view(&mut self, view: ManagerView, cx: &mut Context<Self>) {
        if view == ManagerView::Recommended && self.view != view {
            self.runtime.update(cx, |rt, cx| rt.read_packages(cx));
        }
        self.view = view;
        cx.notify();
    }

    fn show_run(&mut self, run: i32, window: &mut Window, cx: &mut Context<Self>) {
        self.show_view(ManagerView::Runs, cx);
        self.runs(window, cx)
            .update(cx, |runs, cx| runs.choose(run, cx));
    }

    fn show_script(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_view(ManagerView::Scripts, cx);
        self.clear_filter(window, cx);
        self.folded.remove("autoload");
        let (rows, _) = self.rows(cx);
        let first = rows.iter().enumerate().find_map(|(index, row)| match row {
            Row::Macro {
                path: of, ordinal, ..
            } if of == path => Some((index, *ordinal)),
            _ => None,
        });
        if let Some((index, ordinal)) = first {
            self.current = Some(Current::Macro(path.to_owned(), ordinal));
            self.scroll.scroll_to_item(index);
            window.focus(&self.focus, cx);
        }
    }

    fn recommended(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<RecommendedView> {
        if let Some(view) = &self.recommended {
            return view.clone();
        }
        let (runtime, i18n) = (self.runtime.clone(), self.i18n.clone());
        let view = cx.new(|cx| RecommendedView::new(runtime, i18n, window, cx));
        let shows = |this: &mut Self,
                     _: &Entity<RecommendedView>,
                     event: &RecommendedEvent,
                     window: &mut Window,
                     cx: &mut Context<Self>| match event {
            RecommendedEvent::ShowScript(path) => this.show_script(path, window, cx),
            RecommendedEvent::ShowRun(run) => this.show_run(*run, window, cx),
        };
        self._subs.push(cx.subscribe_in(&view, window, shows));
        self.recommended = Some(view.clone());
        view
    }
}

fn format_text(
    i18n: &Entity<I18nEntity>,
    id: &str,
    args: &[(&str, &str)],
    cx: &App,
) -> SharedString {
    let mut fluent = FluentArgs::new();
    for (key, value) in args {
        fluent.set(*key, (*value).to_owned());
    }
    SharedString::from(i18n.read(cx).runtime().format(id, &fluent))
}

/// The head of a group of rows; pressing it folds the group.
fn section_row(
    id: impl Into<ElementId>,
    title: SharedString,
    count: usize,
    folded: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let dir = program_direction(cx);
    let text = colour_to_rgba(roles.text());
    div()
        .id(id)
        .a11y_button(title.clone())
        .flex_none()
        .h(px(28.0))
        .px(px(12.0))
        .pt(px(6.0))
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| paint_fold_arrow(window, bounds.origin, folded, text),
            )
            .flex_none()
            .size(px(12.0)),
        )
        .child(
            div()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(text)
                .child(title),
        )
        .child(
            div()
                .text_size(small_px(window, 2.0))
                .text_color(colour_to_rgba(roles.muted()))
                .child(count.to_string()),
        )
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
        if let Some((path, ordinal)) = self.runtime.update(cx, |rt, _| rt.take_recording()) {
            cx.defer_in(window, move |this, window, cx| {
                this.record(&path, ordinal, window, cx);
            });
        }
        self.shell_window = Self::shell_window(window, cx);
        let shell = self.shell_window;
        if let Some(run) = self.runtime.update(cx, |rt, _| rt.take_wanted_run(shell)) {
            self.show_run(run, window, cx);
        }
        if let Some(path) = self.runtime.update(cx, |rt, _| rt.take_wanted_script()) {
            self.show_script(&path, window, cx);
        }
        let roles = active_theme(cx).roles;
        let header = self.render_header(window, cx);
        let body = match self.view {
            ManagerView::Scripts => self.render_scripts(window, cx),
            ManagerView::Runs => div()
                .flex_1()
                .min_h_0()
                .child(self.runs(window, cx))
                .into_any_element(),
            ManagerView::Recommended => div()
                .flex_1()
                .min_h_0()
                .child(self.recommended(window, cx))
                .into_any_element(),
        };
        div()
            .id("hikari-automation-panel")
            .relative()
            .size_full()
            .min_w(px(240.0))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .flex()
            .flex_col()
            .child(header)
            .child(body)
            .children(self.render_question(cx))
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
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let runtime = cx.global::<AutomationRuntimeHandle>().0.clone();
        let i18n = i18n.clone();
        let entity = cx.new(|cx| AutomationPanelView::new(runtime, i18n, window, cx));
        DockPanelEntry::new(meta, entity)
    }
}
