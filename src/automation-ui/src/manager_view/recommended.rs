use std::collections::BTreeSet;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Entity, EventEmitter,
    FocusHandle, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, Render, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_automation::{RecommendedScriptSpec, recommended_script_specs};
use hikari_shell::controls::{
    BusyIcon, Button, ControlColours, HkTooltip as _, LinkButton, ScrollBar, TextField, ToolButton,
    focus_outline, rgba, tab_focused,
};
use hikari_shell::{
    ContextMenuSpec, EmptyStateView, I18nEntity, LocaleChanged, LocaleDirectionExt as _, MenuItem,
    MessageBoxSpec, MessageChoice, MessageChoiceRole, NoticeSeverity, ask_message,
    panel_padding_px, program_direction, show_context_menu,
};
use serde_json::Value;

use super::row_menu::{MenuAnchors, menu_anchor};
use super::{format_text, section_row};
use crate::packages::{PackageState, ScriptPackages};
use crate::runtime::AutomationRuntime;
use crate::widgets::{icon, small_px};

pub(super) enum RecommendedEvent {
    ShowScript(String),
    ShowRun(i32),
}

enum Row {
    Group { id: &'static str, count: usize },
    Script(&'static RecommendedScriptSpec),
}

/// The scripts that DependencyControl can install for the user.
pub(super) struct RecommendedView {
    runtime: Entity<AutomationRuntime>,
    i18n: Entity<I18nEntity>,
    filter: Entity<InputState>,
    folded: BTreeSet<&'static str>,
    chosen: Option<&'static str>,
    anchors: MenuAnchors,
    focus: FocusHandle,
    scroll: ScrollHandle,
    _subs: Vec<Subscription>,
}

impl EventEmitter<RecommendedEvent> for RecommendedView {}

impl RecommendedView {
    pub(super) fn new(
        runtime: Entity<AutomationRuntime>,
        i18n: Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let hint = |i18n: &Entity<I18nEntity>, cx: &App| {
            SharedString::from(i18n.read(cx).get("automation-filter-scripts").into_owned())
        };
        let shown = hint(&i18n, cx);
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(shown)
                .clean_on_escape()
        });
        let subs = vec![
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
        Self {
            runtime,
            i18n,
            filter,
            folded: BTreeSet::new(),
            chosen: None,
            anchors: MenuAnchors::default(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            _subs: subs,
        }
    }

    fn tr(&self, id: &str, cx: &App) -> SharedString {
        SharedString::from(self.i18n.read(cx).get(id).into_owned())
    }

    fn tr_args(&self, id: &str, args: &[(&str, &str)], cx: &App) -> SharedString {
        format_text(&self.i18n, id, args, cx)
    }

    fn state(&self, script: &RecommendedScriptSpec, cx: &App) -> PackageState {
        self.runtime.read(cx).packages().state(script.namespace)
    }

    fn credit(&self, script: &RecommendedScriptSpec, cx: &App) -> String {
        let needs = script.requirement_ftl_id.map(|id| self.tr(id, cx));
        [
            Some(script.author),
            Some(script.licence),
            needs.as_ref().map(AsRef::as_ref),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ")
    }

    fn rows(&self, cx: &App) -> Vec<Row> {
        let filter = self.filter.read(cx).value().trim().to_lowercase();
        let has = |text: &str| text.to_lowercase().contains(&filter);
        let matching = recommended_script_specs().iter().filter(|script| {
            filter.is_empty()
                || has(script.name)
                || has(&self.tr(script.line_ftl_id, cx))
                || has(&self.credit(script, cx))
        });
        let mut groups: Vec<(&'static str, Vec<&'static RecommendedScriptSpec>)> = Vec::new();
        for script in matching {
            match groups.iter_mut().find(|(id, _)| *id == script.group_ftl_id) {
                Some((_, scripts)) => scripts.push(script),
                None => groups.push((script.group_ftl_id, vec![script])),
            }
        }
        let mut rows = Vec::new();
        for (id, scripts) in groups {
            let count = scripts.len();
            rows.push(Row::Group { id, count });
            if !self.folded.contains(id) {
                rows.extend(scripts.into_iter().map(Row::Script));
            }
        }
        rows
    }

    fn chosen_row(&self, rows: &[Row]) -> Option<(usize, &'static RecommendedScriptSpec)> {
        rows.iter().enumerate().find_map(|(index, row)| match row {
            Row::Script(script) if Some(script.namespace) == self.chosen => Some((index, *script)),
            _ => None,
        })
    }

    fn step(&mut self, down: bool, cx: &mut Context<Self>) {
        let rows = self.rows(cx);
        let at = self.chosen_row(&rows).map(|(index, _)| index);
        let script = |index: usize| match &rows[index] {
            Row::Script(script) => Some((index, script.namespace)),
            Row::Group { .. } => None,
        };
        let next = if down {
            (at.map_or(0, |at| at + 1)..rows.len()).find_map(script)
        } else {
            (0..at.unwrap_or(rows.len())).rev().find_map(script)
        };
        if let Some((index, namespace)) = next {
            self.chosen = Some(namespace);
            self.scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let rows = self.rows(cx);
        let chosen = self.chosen_row(&rows);
        match (keystroke.key.as_str(), chosen) {
            _ if keystroke.modifiers.modified() => return,
            ("up", _) => self.step(false, cx),
            ("down", _) => self.step(true, cx),
            ("enter", Some((_, script))) => self.install(script, cx),
            ("delete", Some((_, script))) => self.ask_uninstall(script, window, cx),
            ("menu", Some((index, script))) => self.open_menu(index, script, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn install(&mut self, script: &'static RecommendedScriptSpec, cx: &mut Context<Self>) {
        self.runtime
            .update(cx, |rt, cx| rt.install_package(script.namespace, cx));
    }

    fn ask_uninstall(
        &mut self,
        script: &'static RecommendedScriptSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state(script, cx) != PackageState::Installed {
            return;
        }
        let text = |id: &str| self.tr(id, cx).to_string();
        let question = self.tr_args(
            "automation-uninstall-ef25ddde",
            &[("arg1", script.name)],
            cx,
        );
        let spec = MessageBoxSpec {
            title: text("automation-uninstall-script"),
            text: question.to_string(),
            detail: Some(text("automation-dependencycontrol-deletes-its-files-from")),
            severity: NoticeSeverity::Warning,
            choices: vec![
                MessageChoice::new(
                    "uninstall",
                    text("automation-uninstall-4641d045"),
                    MessageChoiceRole::Destructive,
                    false,
                ),
                MessageChoice::new(
                    "cancel",
                    text("automation-cancel"),
                    MessageChoiceRole::Reject,
                    true,
                ),
            ],
            ..MessageBoxSpec::default()
        };
        let runtime = self.runtime.clone();
        ask_message(spec, window, cx, move |choice, cx| {
            if choice.as_deref() == Some("uninstall") {
                runtime.update(cx, |rt, cx| rt.uninstall_package(script.namespace, cx));
            }
        });
    }

    fn open_menu(
        &mut self,
        index: usize,
        script: &'static RecommendedScriptSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let state = self.state(script, cx);
        let by_hand = state == PackageState::Manual;
        if !by_hand && state != PackageState::Installed {
            return;
        }
        let file = self.runtime.read(cx).package_file(script);
        let file = file.map(str::to_owned);
        let item = |id, icon, key| MenuItem::literal(id, self.tr(key, cx)).icon(icon);
        let uninstall = item("uninstall", "delete", "automation-uninstall-8704b627");
        let uninstall = if by_hand {
            let why = "automation-not-installed-by-dependencycontrol-remov";
            uninstall
                .enabled(false)
                .detail(self.tr("automation-installed-by-hand", cx))
                .help(self.tr(why, cx))
        } else {
            uninstall.shortcut("Del")
        };
        let items = vec![
            item("show", "automation", "automation-show-in-scripts")
                .enabled(file.is_some())
                .into(),
            item("project", "open-link", "automation-open-project-page").into(),
            MenuItem::Separator,
            uninstall.into(),
        ];
        let at = self
            .anchors
            .borrow()
            .get(&index)
            .map_or_else(|| window.mouse_position(), Bounds::bottom_left);
        let view = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(at, items).on_activate(
            move |command: &str, _: &Value, window, cx| {
                view.update(cx, |view, cx| match (command, &file) {
                    ("show", Some(file)) => cx.emit(RecommendedEvent::ShowScript(file.clone())),
                    ("project", _) => cx.open_url(script.project),
                    ("uninstall", _) => view.ask_uninstall(script, window, cx),
                    _ => {}
                })
                .is_ok()
            },
        );
        show_context_menu(window, cx, spec);
    }

    fn state_words(state: PackageState) -> &'static str {
        match state {
            PackageState::Installed | PackageState::Manual => "automation-installed-4baa4f31",
            PackageState::Installing => "automation-installing-8e25be18",
            PackageState::Uninstalling => "automation-uninstalling-cade6e1c",
            PackageState::Queued => "automation-waiting-to-install",
            PackageState::Failed => "automation-couldn-t-install",
            PackageState::Install => "automation-not-installed",
        }
    }

    fn render_state(
        &self,
        index: usize,
        script: &'static RecommendedScriptSpec,
        window: &Window,
        cx: &Context<Self>,
    ) -> Vec<AnyElement> {
        let c = ControlColours::active(cx);
        let state = self.state(script, cx);
        let doing = |id| {
            div()
                .flex_none()
                .text_color(rgba(c.muted))
                .child(self.tr(id, cx))
                .into_any_element()
        };
        let busy = || BusyIcon::new(14.0).into_any_element();
        match state {
            PackageState::Install | PackageState::Failed => {
                let (role, label) = if state == PackageState::Failed {
                    ("restart", "automation-try-again")
                } else {
                    ("plugin-install", "automation-install-850be234")
                };
                let tip = self.tr_args("automation-install-6948a562", &[("arg1", script.name)], cx);
                let button = Button::new(("install", index), self.tr(label, cx))
                    .icon(role)
                    .tooltip(tip.clone())
                    .aria_label(tip)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.chosen = Some(script.namespace);
                        this.install(script, cx);
                    }));
                vec![button.into_any_element()]
            }
            PackageState::Queued => vec![doing("automation-waiting")],
            PackageState::Installing => vec![busy(), doing("automation-installing-52615eaf")],
            PackageState::Uninstalling => vec![busy(), doing("automation-uninstalling-3d60cf49")],
            PackageState::Installed | PackageState::Manual => {
                let why = "automation-not-installed-by-dependencycontrol-remov";
                let installed = div()
                    .id(("installed", index))
                    .flex_none()
                    .when(state == PackageState::Manual, |label| {
                        label.hk_tooltip(self.tr(why, cx))
                    })
                    .child(self.tr("automation-installed-3be73273", cx));
                let more = ToolButton::new(
                    ("recommendedMenu", index),
                    "panel-menu",
                    self.tr("workspace-more-options", cx),
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    this.chosen = Some(script.namespace);
                    this.open_menu(index, script, window, cx);
                }));
                vec![
                    icon("run-applied", 14.0, c.text, window, cx),
                    installed.into_any_element(),
                    div()
                        .relative()
                        .child(menu_anchor(&self.anchors, index))
                        .child(more)
                        .into_any_element(),
                ]
            }
        }
    }

    fn render_failure(
        &self,
        index: usize,
        packages: &ScriptPackages,
        script: &RecommendedScriptSpec,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let failure = packages.failure(script.namespace)?;
        let run = failure.run;
        let details = LinkButton::new(
            ("recommendedDetails", index),
            self.tr("automation-details", cx),
        )
        .icon("log")
        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
            cx.stop_propagation();
            cx.emit(RecommendedEvent::ShowRun(run));
        }));
        Some(
            div()
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(small_px(window, 1.0))
                        .text_color(rgba(c.danger))
                        .text_align_by(&failure.reason)
                        .child(failure.reason.clone()),
                )
                .when(run > 0, |row| row.child(details))
                .into_any_element(),
        )
    }

    fn render_script(
        &self,
        index: usize,
        script: &'static RecommendedScriptSpec,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let chosen = self.chosen == Some(script.namespace);
        let runtime = self.runtime.read(cx);
        let file = runtime.package_file(script);
        let version = file
            .and_then(|file| runtime.scripts().iter().find(|s| s.path == file))
            .map(|status| status.info.version.clone())
            .filter(|version| !version.is_empty());
        let about = match version {
            Some(version) => self.tr_args(
                "automation-version",
                &[("arg1", script.about), ("arg2", &version)],
                cx,
            ),
            None => script.about.into(),
        };
        let state = self.tr(Self::state_words(self.state(script, cx)), cx);
        let line = self.tr(script.line_ftl_id, cx);
        let credit = self.credit(script, cx);
        let head = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(6.0))
            .min_h(px(26.0))
            .child(
                div()
                    .id(("recommendedName", index))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::BOLD)
                    .hk_tooltip(about)
                    .text_align_by(script.name)
                    .child(script.name),
            )
            .children(self.render_state(index, script, window, cx));
        let hover = rgba(c.select).opacity(0.45);
        div()
            .id(("recommended", index))
            .relative()
            .flex_none()
            .role(gpui::accesskit::Role::ListItem)
            .aria_label(format!("{}, {state}. {line}", script.name))
            .aria_selected(chosen)
            .flex()
            .flex_col()
            .gap(px(1.0))
            .ps_for(dir, px(20.0))
            .pe_for(dir, panel_padding_px())
            .pt(px(6.0))
            .pb(px(7.0))
            .map(|row| {
                if chosen {
                    row.bg(rgba(c.select)).child(
                        div()
                            .absolute()
                            .end_for(dir.flipped(), px(0.0))
                            .top_0()
                            .bottom_0()
                            .w(px(3.0))
                            .bg(rgba(c.accent)),
                    )
                } else {
                    row.hover(move |row| row.bg(hover))
                }
            })
            .when(chosen && self.focus.is_focused(window), |row| {
                row.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(rgba(c.text)),
                )
            })
            .child(head)
            .child(div().pe_for(dir, px(8.0)).text_align_by(&line).child(line))
            .child(
                div()
                    .truncate()
                    .text_size(small_px(window, 1.0))
                    .text_color(rgba(c.muted))
                    .text_align_by(&credit)
                    .child(credit),
            )
            .children(self.render_failure(index, runtime.packages(), script, window, cx))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.chosen = Some(script.namespace);
                window.focus(&this.focus, cx);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    this.chosen = Some(script.namespace);
                    this.open_menu(index, script, window, cx);
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn render_group(
        &self,
        index: usize,
        id: &'static str,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folded = self.folded.contains(id);
        let fold = cx.listener(move |this, _: &(), _, cx| {
            if !this.folded.remove(id) {
                this.folded.insert(id);
            }
            cx.notify();
        });
        section_row(
            ("recommendedGroup", index),
            self.tr(id, cx),
            count,
            folded,
            fold,
            window,
            cx,
        )
    }

    fn render_list(
        &self,
        rows: Vec<Row>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let rows: Vec<AnyElement> = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| match row {
                Row::Group { id, count } => self.render_group(index, id, count, window, cx),
                Row::Script(script) => self.render_script(index, script, window, cx),
            })
            .collect();
        let overflows = self.scroll.max_offset().y > px(0.5);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .child(
                div()
                    .id("recommendedScripts")
                    .role(gpui::accesskit::Role::List)
                    .aria_label(self.tr("automation-recommended-scripts", cx))
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .flex()
                    .flex_col()
                    .children(rows),
            )
            .when(overflows, |list| {
                list.child(
                    ScrollBar::vertical("recommendedBar", &self.scroll)
                        .always_on()
                        .at_edge(),
                )
            })
            .when(
                self.chosen.is_none() && tab_focused(&self.focus, window, cx),
                |list| list.child(focus_outline(0.0, 0.0, &c)),
            )
            .into_any_element()
    }
}

impl Render for RecommendedView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = program_direction(cx);
        let rows = self.rows(cx);
        let list = if rows.is_empty() {
            let empty = EmptyStateView::new(self.tr("automation-no-scripts-match", cx))
                .with_icon("automation");
            div().flex_1().min_h_0().child(empty).into_any_element()
        } else {
            self.render_list(rows, window, cx)
        };
        let filter = TextField::new("recommendedFilter", &self.filter)
            .aria_label(self.tr("automation-filter-scripts", cx));
        let to_list = cx.listener(|this, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "down" && !event.keystroke.modifiers.modified() {
                window.focus(&this.focus, cx);
                cx.stop_propagation();
            }
        });
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(panel_padding_px())
                    .pt(px(8.0))
                    .pb(px(4.0))
                    .capture_key_down(to_list)
                    .child(filter),
            )
            .child(
                div()
                    .px(panel_padding_px())
                    .pb(px(2.0))
                    .text_size(small_px(window, 1.0))
                    .text_color(rgba(c.muted))
                    .text_align_for(dir)
                    .child(self.tr("automation-installs-from-each-author-s", cx)),
            )
            .child(list)
    }
}
