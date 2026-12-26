use gpui::{Bounds, Context, Pixels, Point, SharedString, WeakEntity, Window, point, px};
use hikari_ai::thread::WorkflowMode;
use hikari_shell::{ContextMenuSpec, MenuItem, show_context_menu};

use super::AgentPanelView;
use super::popups::{workflow_mode_detail_id, workflow_mode_name_id};
use super::workflows::localized_template_name;
use crate::tr_cx;

const PANEL_MARGIN: Pixels = px(8.0);
const MODE_MENU_WIDTH: Pixels = px(320.0);
const ATTACH_VISIBLE_ROWS: usize = 8;
const VISIBLE_ROWS: usize = 12;

const COMPACT: &str = "/compact";
const NEW: &str = "/new";
const MODE: &str = "/mode";
const WORKFLOW: &str = "/workflow";
const WORKFLOWS: &str = "/workflows";
const RUN_WORKFLOW_PREFIX: &str = "/run ";
const FORK: &str = "/fork";
const REWIND: &str = "/rewind";
const CLEAR_QUEUE: &str = "/clear-queue";
const DEFAULT_MODE: &str = "default";

const WORKFLOW_MODES: [WorkflowMode; 5] = [
    WorkflowMode::Ask,
    WorkflowMode::Edit,
    WorkflowMode::Plan,
    WorkflowMode::Honya,
    WorkflowMode::Swarm,
];

const MODES: [(&str, &str, &str); 3] = [
    (
        "manual",
        "agent-manual",
        "agent-you-approve-each-subtitle-edit",
    ),
    ("auto", "agent-auto", "agent-the-judge-model-approves-each"),
    (
        "full",
        "agent-full-access",
        "agent-nothing-asks-except-the-always",
    ),
];

#[derive(Debug, PartialEq, Eq)]
pub(super) enum SlashCommand<'a> {
    Compact(&'a str),
    NewThread,
    Mode,
    Workflow(Option<WorkflowMode>),
    ManageWorkflows,
    RunWorkflow(&'a str),
    Fork,
    Rewind,
    ClearQueue,
}

pub(super) fn slash_command(text: &str) -> Option<SlashCommand<'_>> {
    match text {
        NEW => Some(SlashCommand::NewThread),
        MODE => Some(SlashCommand::Mode),
        FORK => Some(SlashCommand::Fork),
        REWIND => Some(SlashCommand::Rewind),
        CLEAR_QUEUE => Some(SlashCommand::ClearQueue),
        WORKFLOW => Some(SlashCommand::Workflow(None)),
        WORKFLOWS => Some(SlashCommand::ManageWorkflows),
        _ => {
            if let Some(rest) = text.strip_prefix(RUN_WORKFLOW_PREFIX) {
                let slug = rest.trim();
                if !slug.is_empty() {
                    return Some(SlashCommand::RunWorkflow(slug));
                }
            }
            if let Some(rest) = text.strip_prefix(WORKFLOW)
                && rest.starts_with(' ')
            {
                let arg = rest.trim();
                return Some(SlashCommand::Workflow(WorkflowMode::from_str_opt(arg)));
            }
            let rest = text.strip_prefix(COMPACT)?;
            (rest.is_empty() || rest.starts_with(' ')).then(|| SlashCommand::Compact(rest.trim()))
        }
    }
}

fn clamp_left(left: Pixels, width: Pixels, panel: Bounds<Pixels>) -> Pixels {
    let min = panel.left() + PANEL_MARGIN;
    let max = (panel.right() - PANEL_MARGIN - width).max(min);
    left.clamp(min, max)
}

type OnChosen = fn(&mut AgentPanelView, &str, &mut Window, &mut Context<AgentPanelView>);

pub(super) fn open(
    spec: ContextMenuSpec,
    on_chosen: OnChosen,
    window: &mut Window,
    cx: &mut Context<AgentPanelView>,
) {
    let panel: WeakEntity<AgentPanelView> = cx.entity().downgrade();
    let spec = spec.on_activate(move |id, _, window, cx| {
        let id = id.to_owned();
        let panel = panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| {
                on_chosen(panel, &id, window, cx);
                cx.notify();
            });
        });
        true
    });
    show_context_menu(window, cx, spec);
}

impl AgentPanelView {
    fn widest_menu(&self) -> Pixels {
        self.anchors.panel.get().size.width - PANEL_MARGIN * 2.0
    }

    pub(super) fn open_attach_menu(
        &mut self,
        typed_at: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attachable = self.controller.attachable();
        if attachable.is_empty() {
            return;
        }
        let attached: Vec<u64> = self
            .controller
            .thread()
            .map(|t| t.attached.iter().map(|a| a.id).collect())
            .unwrap_or_default();
        let mut rows: Vec<MenuItem> = Vec::new();
        let active = self.controller.active_title();
        if !active.is_empty() {
            rows.push(
                MenuItem::literal("active", active)
                    .file_name()
                    .icon("open-subtitles")
                    .detail(tr_cx(cx, "agent-active-tab"))
                    .checked(true)
                    .enabled(false)
                    .into(),
            );
        }
        rows.extend(attachable.into_iter().map(|doc| {
            MenuItem::literal(doc.id.to_string(), doc.title.clone())
                .file_name()
                .icon("open-subtitles")
                .help(doc.title)
                .checked(attached.contains(&doc.id))
                .enabled(true)
                .closes_menu()
                .into()
        }));
        let composer = self.anchors.composer.get();
        let mut spec = ContextMenuSpec::new(composer.origin, rows)
            .upwards(composer.size.width, ATTACH_VISIBLE_ROWS);
        if typed_at {
            spec = spec.highlight_first_row();
        }
        open(spec, Self::attach_chosen, window, cx);
    }

    fn attach_chosen(&mut self, document: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(document) = document.parse::<u64>() else {
            return;
        };
        let attached = self
            .controller
            .thread()
            .is_some_and(|t| t.attached.iter().any(|a| a.id == document));
        if attached {
            self.controller.detach(document);
        } else {
            self.controller.attach(document);
        }
        let text = self.composer.read(cx).value();
        if let Some(kept) = text.strip_suffix('@') {
            self.set_composer_text(kept.to_owned(), window, cx);
        }
        self.focus_composer(window, cx);
    }

    pub(super) fn open_slash_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let row = |command: &'static str, icon: &'static str, label: &str| {
            MenuItem::literal(command, tr_cx(cx, label))
                .icon(icon)
                .detail(command)
                .enabled(true)
        };
        let has_queue = !self.controller.queued_messages().is_empty();
        let template_rows: Vec<MenuItem> = self
            .controller
            .workflow_templates()
            .into_iter()
            .map(|tpl| {
                let cmd = format!("{RUN_WORKFLOW_PREFIX}{}", tpl.id);
                let icon = if tpl.swarm_preset.is_some() {
                    "ai-assistant"
                } else {
                    "builtin-script"
                };
                MenuItem::literal(cmd, localized_template_name(&tpl, cx))
                    .icon(icon)
                    .detail(tr_cx(cx, workflow_mode_name_id(tpl.workflow_mode)))
                    .enabled(true)
                    .closes_menu()
                    .into()
            })
            .collect();
        let mut rows = vec![
            row(COMPACT, "compact", "agent-compact-thread")
                .enabled(self.can_compact())
                .into(),
            row(NEW, "add", "agent-new-thread").into(),
            row(WORKFLOW, "ai-assistant", "agent-slash-workflow").into(),
            row(WORKFLOWS, "settings", "agent-workflows-slash-manage").into(),
            row(MODE, "plugin-sandbox", "agent-change-mode").into(),
            row(FORK, "branch", "agent-slash-fork").into(),
            row(REWIND, "checkpoint", "agent-slash-rewind").into(),
            row(CLEAR_QUEUE, "clear", "agent-slash-clear-queue")
                .enabled(has_queue)
                .into(),
        ];
        if !template_rows.is_empty() {
            rows.push(MenuItem::Separator);
            rows.push(
                MenuItem::submenu(
                    "agent-slash-workflows",
                    "agent-workflows-slash-run",
                    template_rows,
                )
                .submenu_icon("builtin-script"),
            );
        }
        let spec = ContextMenuSpec::new(self.anchors.composer.get().origin, rows)
            .upwards(self.widest_menu(), VISIBLE_ROWS);
        open(spec, Self::slash_chosen, window, cx);
    }

    fn slash_chosen(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) {
        if command == COMPACT {
            self.set_composer_text(format!("{COMPACT} "), window, cx);
            self.focus_composer(window, cx);
            return;
        }
        self.set_composer_text(String::new(), window, cx);
        self.run_slash_command(command, window, cx);
    }

    pub(super) fn run_slash_command(
        &mut self,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match slash_command(text) {
            Some(SlashCommand::Compact(instruction)) => self.controller.compact(instruction),
            Some(SlashCommand::NewThread) => {
                self.controller.new_thread();
            }
            Some(SlashCommand::Mode) => self.open_mode_menu(window, cx),
            Some(SlashCommand::Workflow(Some(mode))) => {
                self.choose_workflow_mode(mode, window, cx);
            }
            Some(SlashCommand::Workflow(None)) => self.open_workflow_mode_menu(window, cx),
            Some(SlashCommand::ManageWorkflows) => self.open_workflow_manager(window, cx),
            Some(SlashCommand::RunWorkflow(slug)) => {
                let _ = self.launch_workflow_template(slug, window, cx);
            }
            Some(SlashCommand::Fork) => self.fork_current_thread(window, cx),
            Some(SlashCommand::Rewind) => {
                self.open_rewind_bar_for_latest(window, cx);
            }
            Some(SlashCommand::ClearQueue) => {
                self.controller.clear_queued();
                self.composer_view
                    .update(cx, |composer, cx| composer.notify_changed(cx));
            }
            None => return false,
        }
        true
    }

    pub(super) fn open_workflow_mode_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_workflow_mode();
        let rows: Vec<MenuItem> = WORKFLOW_MODES
            .into_iter()
            .map(|mode| {
                MenuItem::literal(mode.as_str(), tr_cx(cx, workflow_mode_name_id(mode)))
                    .description(tr_cx(cx, workflow_mode_detail_id(mode)))
                    .radio(current == mode)
                    .enabled(true)
                    .strong()
                    .closes_menu()
                    .into()
            })
            .collect();
        let button = self.anchors.workflow_mode.get();
        let width = MODE_MENU_WIDTH.min(self.widest_menu());
        let left = clamp_left(button.left(), width, self.anchors.panel.get());
        let spec =
            ContextMenuSpec::new(point(left, button.top()), rows).upwards(width, VISIBLE_ROWS);
        open(spec, Self::workflow_mode_chosen, window, cx);
    }

    fn workflow_mode_chosen(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(mode) = WorkflowMode::from_str_opt(id) {
            self.choose_workflow_mode(mode, window, cx);
        }
    }

    pub(super) fn open_mode_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.current_mode();
        let mut rows: Vec<MenuItem> = MODES
            .into_iter()
            .map(|(mode, name, detail)| {
                let row = MenuItem::literal(mode, tr_cx(cx, name))
                    .description(tr_cx(cx, detail))
                    .radio(current == mode)
                    .enabled(true)
                    .strong()
                    .closes_menu();
                if mode == "full" {
                    row.danger().into()
                } else {
                    row.into()
                }
            })
            .collect();
        rows.push(MenuItem::Separator);
        rows.push(
            MenuItem::literal(DEFAULT_MODE, tr_cx(cx, "agent-default-for-new-threads"))
                .icon("settings")
                .enabled(true)
                .into(),
        );
        let button = self.anchors.mode.get();
        let width = MODE_MENU_WIDTH.min(self.widest_menu());
        let left = clamp_left(button.left(), width, self.anchors.panel.get());
        let spec =
            ContextMenuSpec::new(point(left, button.top()), rows).upwards(width, VISIBLE_ROWS);
        open(spec, Self::mode_chosen, window, cx);
    }

    fn mode_chosen(&mut self, mode: &str, window: &mut Window, cx: &mut Context<Self>) {
        if mode == DEFAULT_MODE {
            self.open_settings(hikari_settings::ids::AI_AGENT_MODE, window, cx);
        } else {
            self.choose_mode(mode, window, cx);
        }
    }

    pub(super) fn can_compact(&self) -> bool {
        self.controller.thread().is_some_and(|t| !t.external)
    }

    pub(super) fn open_thread_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let button = self.anchors.thread_menu.get();
        self.open_thread_menu_at(button.origin, Some(button), window, cx);
    }

    pub(super) fn open_thread_menu_at(
        &mut self,
        anchor: Point<Pixels>,
        below: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(thread) = self.controller.thread() else {
            return;
        };
        let can_compact = !thread.external;
        let row = |id: &'static str, icon: &'static str, label: &str| {
            MenuItem::literal(id, tr_cx(cx, label))
                .icon(icon)
                .enabled(true)
        };
        let pin_label = if thread.pinned {
            "agent-unpin-thread"
        } else {
            "agent-pin-thread"
        };
        let archive_label = if thread.archived {
            "agent-unarchive-thread"
        } else {
            "agent-archive-thread"
        };
        let has_turns = self
            .controller
            .threads()
            .into_iter()
            .find(|t| t.id == thread.id)
            .is_some_and(|t| t.turn_count > 0);
        let rows = vec![
            row("pin", "checkpoint", pin_label).into(),
            row("rename", "edit", "agent-rename-thread-9db93a22").into(),
            row("fork", "branch", "agent-fork-thread")
                .enabled(has_turns)
                .into(),
            row(
                "archive",
                if thread.archived { "show" } else { "hide" },
                archive_label,
            )
            .into(),
            row("export", "export", "agent-export-as-markdown-1f89ae59").into(),
            MenuItem::Separator,
            row("compact", "compact", "agent-compact-thread")
                .enabled(can_compact && !thread.compacting)
                .into(),
            row("from-summary", "add", "agent-new-thread-from-summary")
                .enabled(can_compact && !thread.running)
                .into(),
            MenuItem::Separator,
            row("delete", "delete", "agent-delete-thread-039099ac").into(),
        ];
        let mut spec = ContextMenuSpec::new(anchor, rows);
        if let Some(below) = below {
            spec = spec.below(below);
        }
        open(spec, Self::thread_action_chosen, window, cx);
    }

    fn thread_action_chosen(&mut self, action: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(thread) = self.controller.thread() else {
            return;
        };
        match action {
            "pin" => {
                self.controller.set_pinned(&thread.id, !thread.pinned);
            }
            "archive" => {
                self.controller.set_archived(&thread.id, !thread.archived);
            }
            "fork" => {
                let turn_count = self
                    .controller
                    .threads()
                    .into_iter()
                    .find(|t| t.id == thread.id)
                    .map(|t| t.turn_count)
                    .unwrap_or(0);
                if turn_count > 0
                    && let Some(forked) = self
                        .controller
                        .fork_from_turn(&thread.id, (turn_count - 1) as usize)
                {
                    self.show_thread(&forked, window, cx);
                }
            }
            "rename" => self.start_rename(&thread.id, &thread.title, window, cx),
            "export" => self.export_thread(cx),
            "compact" => self.controller.compact(""),
            "from-summary" => {
                self.controller.new_thread_from_summary();
            }
            "delete" => {
                let title = if thread.title.is_empty() {
                    tr_cx(cx, "agent-new-thread")
                } else {
                    SharedString::from(thread.title)
                };
                self.request_delete_thread(&thread.id, &title, cx);
                window.focus(&self.focus_handle, cx);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slash_commands_need_the_whole_word() {
        assert_eq!(slash_command("/compact"), Some(SlashCommand::Compact("")));
        assert_eq!(
            slash_command("/compact  keep names "),
            Some(SlashCommand::Compact("keep names"))
        );
        assert_eq!(slash_command("/new"), Some(SlashCommand::NewThread));
        assert_eq!(slash_command("/mode"), Some(SlashCommand::Mode));
        assert_eq!(
            slash_command("/workflow"),
            Some(SlashCommand::Workflow(None))
        );
        assert_eq!(
            slash_command("/workflow honya"),
            Some(SlashCommand::Workflow(Some(WorkflowMode::Honya)))
        );
        assert_eq!(slash_command("/fork"), Some(SlashCommand::Fork));
        assert_eq!(
            slash_command("/clear-queue"),
            Some(SlashCommand::ClearQueue)
        );
        assert_eq!(slash_command("/compacted"), None);
        assert_eq!(slash_command("/new line"), None);
    }
}
