use futures::channel::oneshot;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, accesskit, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::swarm::{QaArtifactKind, QaStatus, QaTimelineEntry, SwarmCommand, SwarmSnapshot};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ButtonKind, TextField, theme_icon};
use hikari_shell::{
    LocaleDirectionExt as _, active_theme, colour_to_rgba, panel_padding_px, program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};

use super::overview::SwarmOverviewView;
use super::{format_timestamp_ms, keyboard_button, request_command};
use crate::agent_panel::threads::chip;
use crate::agent_panel::{TimelineAction, TimelineActionCb};
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum QaFilter {
    #[default]
    All,
    Pending,
    Approved,
    FixRequested,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FixTarget {
    seq: u64,
    artifact_index: usize,
    worker: String,
}

pub(super) struct SentFix {
    pub target: FixTarget,
    pub note: String,
    pub accepted: oneshot::Receiver<bool>,
}

pub struct SwarmQaTimelineState {
    filter: QaFilter,
    fix_target: Option<FixTarget>,
    fix_input: Entity<InputState>,
    scroll: ScrollHandle,
    _fix_sub: Subscription,
}

impl SwarmQaTimelineState {
    pub fn new(window: &mut Window, cx: &mut Context<SwarmOverviewView>) -> Self {
        let fix_input = cx.new(|cx| InputState::new(window, cx));
        let _fix_sub = cx.subscribe_in(
            &fix_input,
            window,
            |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.submit_active_qa_fix(window, cx);
                }
            },
        );
        Self {
            filter: QaFilter::All,
            fix_target: None,
            fix_input,
            scroll: ScrollHandle::new(),
            _fix_sub,
        }
    }

    pub fn filter(&self) -> QaFilter {
        self.filter
    }

    pub fn set_filter(&mut self, filter: QaFilter) {
        self.filter = filter;
    }

    pub fn begin_fix(
        &mut self,
        seq: u64,
        artifact_index: usize,
        worker: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        let target = FixTarget {
            seq,
            artifact_index,
            worker,
        };
        self.show_fix(target, String::new(), window, cx);
        self.fix_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn show_fix(&mut self, target: FixTarget, note: String, window: &mut Window, cx: &mut App) {
        let mut args = FluentArgs::new();
        args.set("worker", target.worker.as_str());
        let placeholder = tr_fmt_cx(cx, "agent-swarm-qa-fix-placeholder", &args);
        self.fix_target = Some(target);
        self.fix_input.update(cx, |input, cx| {
            input.set_placeholder(placeholder, window, cx);
            input.set_value(note, window, cx);
        });
    }

    pub(super) fn put_back_unsent(
        &mut self,
        target: FixTarget,
        note: String,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.fix_target.is_none() {
            self.show_fix(target, note, window, cx);
        }
    }

    pub fn cancel_fix(&mut self) -> bool {
        self.fix_target.take().is_some()
    }

    pub fn active_fix_target(&self) -> Option<(u64, usize)> {
        self.fix_target.as_ref().map(|t| (t.seq, t.artifact_index))
    }

    pub(super) fn submit_fix(
        &mut self,
        controller: &AgentController,
        swarm_id: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<SentFix> {
        let target = self.fix_target.take()?;
        let note = self.fix_input.read(cx).value().trim().to_owned();
        self.fix_input.update(cx, |input, cx| {
            input.set_value("", window, cx);
        });
        let command = request_fix_command(target.seq, target.artifact_index, &note);
        let accepted = request_command(controller, swarm_id, command);
        Some(SentFix {
            target,
            note,
            accepted,
        })
    }

    pub fn dispatch_jump(
        entry: &QaTimelineEntry,
        timeline_action: Option<&TimelineActionCb>,
        cx: &mut App,
    ) {
        let Some(cb) = timeline_action else {
            return;
        };
        cb(TimelineAction::SeekVideoMs(entry.timestamp_ms), cx);
        if let Some(line_id) = entry.line_id {
            let line_number = u32::try_from(line_id).unwrap_or(u32::MAX);
            cb(TimelineAction::SelectGridLine { line_number }, cx);
        }
    }

    pub fn dispatch_approve(
        controller: &AgentController,
        swarm_id: &str,
        seq: u64,
        artifact_index: usize,
    ) {
        let _ = controller.send_swarm_command(
            swarm_id,
            SwarmCommand::SetQaStatus {
                seq,
                artifact_index: Some(artifact_index),
                status: QaStatus::Approved,
                note: None,
            },
        );
    }

    pub fn dispatch_request_fix(
        controller: &AgentController,
        swarm_id: &str,
        seq: u64,
        artifact_index: usize,
        note: &str,
    ) {
        let _ =
            controller.send_swarm_command(swarm_id, request_fix_command(seq, artifact_index, note));
    }

    pub fn render(
        &self,
        snapshot: &SwarmSnapshot,
        window: &Window,
        cx: &mut Context<SwarmOverviewView>,
    ) -> AnyElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let muted = colour_to_rgba(roles.muted());

        let entries: Vec<&QaTimelineEntry> = snapshot
            .qa_timeline
            .iter()
            .filter(|entry| match self.filter {
                QaFilter::All => true,
                QaFilter::Pending => entry.status == QaStatus::Pending,
                QaFilter::Approved => entry.status == QaStatus::Approved,
                QaFilter::FixRequested => entry.status == QaStatus::FixRequested,
            })
            .collect();

        let filter_pills = {
            let defs: [(QaFilter, &'static str, &'static str); 4] = [
                (
                    QaFilter::All,
                    "swarmQaFilterAll",
                    "agent-swarm-qa-filter-all",
                ),
                (
                    QaFilter::Pending,
                    "swarmQaFilterPending",
                    "agent-swarm-qa-filter-pending",
                ),
                (
                    QaFilter::Approved,
                    "swarmQaFilterApproved",
                    "agent-swarm-qa-filter-approved",
                ),
                (
                    QaFilter::FixRequested,
                    "swarmQaFilterFix",
                    "agent-swarm-qa-filter-fix",
                ),
            ];
            let mut row = flow_row(cx).gap(px(4.0)).flex_wrap();
            for (kind, id, label_id) in defs {
                let active = self.filter == kind;
                let fill = if active {
                    theme.tint_fill(roles.accent(), 0.16)
                } else {
                    roles.raised()
                };
                let border = if active { roles.accent() } else { roles.line() };
                let label = tr_cx(cx, label_id);
                row = row.child(
                    keyboard_button(div().id(id), label.clone(), cx)
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(colour_to_rgba(fill))
                        .border_1()
                        .border_color(colour_to_rgba(border))
                        .type_role(TypeRole::SMALL, cx)
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.set_qa_filter(kind, cx);
                        }))
                        .child(label),
                );
            }
            row
        };

        let header = flow_row(cx)
            .w_full()
            .items_center()
            .flex_wrap()
            .gap(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(100.0))
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr_cx(cx, "agent-swarm-qa-title")),
            )
            .child(filter_pills);

        let body: AnyElement = if entries.is_empty() {
            div()
                .id("swarmQaEmpty")
                .py(px(8.0))
                .type_role(TypeRole::SMALL, cx)
                .text_color(muted)
                .child(tr_cx(cx, "agent-swarm-qa-empty"))
                .into_any_element()
        } else {
            let mut strip = flow_row(cx)
                .id("swarmQaStrip")
                .w_full()
                .overflow_x_scroll()
                .track_scroll(&self.scroll)
                .gap(px(8.0))
                .pb(px(4.0));
            for (ix, entry) in entries.into_iter().enumerate() {
                strip = strip.child(self.render_qa_card(ix, entry, window, cx));
            }
            strip.into_any_element()
        };

        let fix_bar = self.fix_target.as_ref().map(|target| {
            let worker_tag = SharedString::from(format!("@{}", target.worker));
            flow_row(cx)
                .id("swarmQaFixBar")
                .w_full()
                .items_center()
                .gap(px(6.0))
                .pt(px(4.0))
                .child(chip(worker_tag, roles.warning()))
                .child(
                    div().flex_1().min_w(px(100.0)).child(
                        TextField::new("swarmQaFixInput", &self.fix_input)
                            .height(24.0)
                            .aria_label(tr_cx(cx, "agent-swarm-qa-request-fix")),
                    ),
                )
                .child(
                    Button::new("swarmQaFixSend", tr_cx(cx, "agent-swarm-qa-fix-send"))
                        .kind(ButtonKind::Highlighted)
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.submit_active_qa_fix(window, cx);
                        })),
                )
                .child(
                    Button::new("swarmQaFixCancel", tr_cx(cx, "agent-cancel"))
                        .flat()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.cancel_qa_fix(cx);
                        })),
                )
        });

        div()
            .id("swarmQaTimeline")
            .role(accesskit::Role::Region)
            .aria_label(tr_cx(cx, "agent-swarm-qa-title"))
            .w_full()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(panel_padding_px())
            .border_t_1()
            .border_color(colour_to_rgba(roles.line()))
            .bg(colour_to_rgba(roles.panel()))
            .text_align_for(program_direction(cx))
            .child(header)
            .child(body)
            .children(fix_bar)
            .into_any_element()
    }

    fn render_qa_card(
        &self,
        ix: usize,
        entry: &QaTimelineEntry,
        window: &Window,
        cx: &mut Context<SwarmOverviewView>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let (kind_icon, kind_id) = match entry.kind {
            QaArtifactKind::Screenshot => ("image", "agent-swarm-qa-kind-screenshot"),
            QaArtifactKind::Clip => ("video", "agent-swarm-qa-kind-clip"),
        };
        let (status_id, status_tint) = qa_status_style(entry.status, &roles);
        let ts_text = SharedString::from(format_timestamp_ms(entry.timestamp_ms));
        let line_chip = entry
            .line_id
            .map(|line| SharedString::from(format!("L{line}")));
        let artifact_leaf = entry
            .uri
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(&entry.uri);
        let preview_label = SharedString::from(artifact_leaf.to_owned());

        let seq = entry.seq;
        let artifact_index = entry.artifact_index;
        let worker_for_fix = entry.worker.clone();

        let is_fixing = self
            .fix_target
            .as_ref()
            .is_some_and(|t| t.seq == seq && t.artifact_index == artifact_index);

        div()
            .id(("swarmQaCard", ix))
            .role(accesskit::Role::Group)
            .aria_label(SharedString::from(format!(
                "{} · {} · {}",
                ts_text, entry.worker, entry.caption
            )))
            .flex_none()
            .w(px(216.0))
            .p(px(8.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(if is_fixing {
                roles.warning()
            } else {
                roles.line()
            }))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .gap(px(4.0))
                    .child(theme_icon(kind_icon, 13.0, true, window, cx))
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(ts_text),
                    )
                    .when_some(line_chip, |row, line| row.child(chip(line, roles.accent())))
                    .child(div().flex_1())
                    .child(chip(tr_cx(cx, status_id), status_tint)),
            )
            .child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .py(px(5.0))
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        flow_row(cx)
                            .items_center()
                            .gap(px(4.0))
                            .child(chip(tr_cx(cx, kind_id), roles.muted()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .font_family(UiFont::mono_family(cx))
                                    .type_role(TypeRole::SMALL, cx)
                                    .text_color(colour_to_rgba(roles.muted()))
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(preview_label),
                            ),
                    )
                    .child(
                        div()
                            .type_role(TypeRole::SMALL, cx)
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(SharedString::from(entry.caption.clone())),
                    ),
            )
            .child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .child(SharedString::from(entry.worker.clone())),
            )
            .child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .gap(px(4.0))
                    .child(
                        Button::new(("swarmQaJump", ix), tr_cx(cx, "agent-swarm-qa-jump"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.jump_qa_entry(seq, artifact_index, cx);
                            })),
                    )
                    .child(
                        Button::new(("swarmQaApprove", ix), tr_cx(cx, "agent-swarm-qa-approve"))
                            .kind(if entry.status == QaStatus::Approved {
                                ButtonKind::Highlighted
                            } else {
                                ButtonKind::Normal
                            })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.approve_qa_entry(seq, artifact_index, cx);
                            })),
                    )
                    .child(
                        Button::new(("swarmQaFix", ix), tr_cx(cx, "agent-swarm-qa-request-fix"))
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.begin_qa_fix(
                                    seq,
                                    artifact_index,
                                    worker_for_fix.clone(),
                                    window,
                                    cx,
                                );
                            })),
                    ),
            )
            .into_any_element()
    }
}

fn request_fix_command(seq: u64, artifact_index: usize, note: &str) -> SwarmCommand {
    let note = note.trim();
    SwarmCommand::SetQaStatus {
        seq,
        artifact_index: Some(artifact_index),
        status: QaStatus::FixRequested,
        note: (!note.is_empty()).then(|| note.to_owned()),
    }
}

fn qa_status_style(status: QaStatus, roles: &hikari_theme::Roles) -> (&'static str, Colour) {
    match status {
        QaStatus::Pending => ("agent-swarm-qa-status-pending", roles.muted()),
        QaStatus::Approved => ("agent-swarm-qa-status-approved", roles.accent()),
        QaStatus::FixRequested => ("agent-swarm-qa-status-fix", roles.warning()),
    }
}
