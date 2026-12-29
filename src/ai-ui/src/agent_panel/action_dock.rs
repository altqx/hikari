use std::cell::Cell;
use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, ElementId, Entity, FocusHandle,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity,
    Window, accesskit, canvas, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_a11y::AnnouncementHostHandle;
use hikari_ai::agent_controller::AgentController;
use hikari_shell::controls::{Button, ButtonKind, TextField, ToolButton, theme_icon, tinted_icon};
use hikari_shell::{active_theme, colour_to_rgba, panel_padding_px, program_direction};
use hikari_theme::{ThemeMetrics, TypeRole, UiFont, UiFontStyled as _};
use serde_json::Value;

use super::AgentPanelView;
use super::clear;
use super::items::{
    CODE_LINES_SHOWN, DIFF_ROWS_SHOWN, TAG_FILES, TAG_LINES, TAG_ROWS, about_rows_view, args1,
    args2, arr, ask_id, ask_summary_of, ask_title_of, b, buttons_row, card_title, code_box_view,
    count, diff_rows_view, install_trust_of, s, setting_label_of, wrap_label,
};
use super::threads::chip;
use super::timeline::{card, link_button, money_text, str_of, token_text};
use crate::direction::{flow_row, padded};
use crate::widgets::ScrollBox;
use crate::{tr_cx, tr_fmt_cx};

const ACTION_DOCK_MAX_BODY_HEIGHT_PX: f32 = 260.0;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingActionEntry {
    pub item_index: usize,
    pub ask_id: u64,
    pub kind: String,
    pub status: String,
    pub from_child: Option<String>,
    pub child_id: Option<String>,
}

pub fn is_pending_action_item(item: &Value) -> bool {
    let kind = str_of(item, "kind");
    let status = str_of(item, "status");
    match kind {
        "proposal" => matches!(status, "open" | "stale"),
        "ask" | "script" | "install" | "estimate" => status == "open",
        _ => false,
    }
}

pub fn collect_pending_actions(items: &[Value]) -> Vec<PendingActionEntry> {
    items
        .iter()
        .enumerate()
        .filter(|(_, item)| is_pending_action_item(item))
        .map(|(item_index, item)| PendingActionEntry {
            item_index,
            ask_id: ask_id(item),
            kind: str_of(item, "kind").to_owned(),
            status: str_of(item, "status").to_owned(),
            from_child: item
                .get("fromChild")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
            child_id: item
                .get("childId")
                .and_then(Value::as_str)
                .filter(|v| !v.is_empty())
                .map(str::to_owned),
        })
        .collect()
}

pub fn pending_action_index_set(items: &[Value]) -> BTreeSet<usize> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| is_pending_action_item(item).then_some(idx))
        .collect()
}

pub struct ActionDockView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    dock_focus: FocusHandle,
    proposal_focus: FocusHandle,
    proposal_wants_focus: bool,
    pending: Vec<PendingActionEntry>,
    active_page: usize,
    thread: String,
    expanded: BTreeSet<(usize, u32)>,
    expanded_details: BTreeSet<u64>,
    replying: Option<u64>,
    reply: Entity<InputState>,
    measured_height: Rc<Cell<Option<Pixels>>>,
    measuring: Rc<Cell<bool>>,
    render_count: Cell<usize>,
    _reply_sub: Subscription,
}

impl ActionDockView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        controller: AgentController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let reply = cx.new(|cx| InputState::new(window, cx));
        let _reply_sub =
            cx.subscribe_in(&reply, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(ask) = this.replying
                {
                    this.send_reply(ask, this.reply_answer_for(ask), window, cx);
                }
            });
        let items = controller.items();
        let pending = collect_pending_actions(&items);
        let thread = controller.current();
        Self {
            panel,
            controller,
            dock_focus: cx.focus_handle(),
            proposal_focus: cx.focus_handle(),
            proposal_wants_focus: false,
            pending,
            active_page: 0,
            thread,
            expanded: BTreeSet::new(),
            expanded_details: BTreeSet::new(),
            replying: None,
            reply,
            measured_height: Rc::new(Cell::new(None)),
            measuring: Rc::new(Cell::new(true)),
            render_count: Cell::new(0),
            _reply_sub,
        }
    }

    pub fn is_active(&self) -> bool {
        !self.pending.is_empty()
    }

    pub fn pending_count(&self) -> usize {
        self.pending.len()
    }

    pub fn pending_entries(&self) -> &[PendingActionEntry] {
        &self.pending
    }

    pub fn active_page(&self) -> usize {
        self.active_page
    }

    pub fn active_entry(&self) -> Option<&PendingActionEntry> {
        self.pending.get(self.active_page)
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub(super) fn measured_height(&self) -> Option<Pixels> {
        self.measured_height.get()
    }

    pub(super) fn set_measuring(&self, measuring: bool) {
        self.measuring.set(measuring);
    }

    pub(super) fn notify_changed(&mut self, cx: &mut Context<Self>) {
        self.measured_height.set(None);
        cx.notify();
    }

    fn invalidate_height(&mut self, cx: &mut Context<Self>) {
        self.measured_height.set(None);
        cx.notify();
        let panel = self.panel.clone();
        cx.defer(move |cx| {
            let _ = panel.update(cx, |_, cx| cx.notify());
        });
    }

    pub(super) fn set_reply_placeholder(
        &self,
        text: SharedString,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.reply
            .update(cx, |field, cx| field.set_placeholder(text, window, cx));
    }

    pub fn prev_page(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_page == 0 || self.pending.len() <= 1 {
            return false;
        }
        self.active_page -= 1;
        self.replying = None;
        self.invalidate_height(cx);
        true
    }

    pub fn next_page(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active_page + 1 >= self.pending.len() {
            return false;
        }
        self.active_page += 1;
        self.replying = None;
        self.invalidate_height(cx);
        true
    }

    pub fn toggle_details(&mut self, ask: u64, cx: &mut Context<Self>) {
        if !self.expanded_details.remove(&ask) {
            self.expanded_details.insert(ask);
        }
        self.invalidate_height(cx);
    }

    pub fn details_expanded(&self, ask: u64) -> bool {
        self.expanded_details.contains(&ask)
    }

    pub(super) fn cancel_reply(&mut self, cx: &mut Context<Self>) -> bool {
        if self.replying.take().is_some() {
            self.invalidate_height(cx);
            true
        } else {
            false
        }
    }

    pub(super) fn mark_proposal_wants_focus(&mut self, wants: bool) {
        self.proposal_wants_focus = wants;
    }

    pub(super) fn focus_new_proposal(
        &mut self,
        composer_focused: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.proposal_wants_focus
            && !composer_focused
            && self
                .active_entry()
                .is_some_and(|entry| entry.kind == "proposal")
        {
            self.proposal_wants_focus = false;
            window.focus(&self.proposal_focus, cx);
        }
    }

    /// Synchronizes pending items from `controller`. Returns `true` if visibility
    /// or height changed so the host panel can update its layout.
    pub(super) fn sync_from_controller(&mut self, cx: &mut Context<Self>) -> bool {
        let items = self.controller.items();
        let next = collect_pending_actions(&items);
        let was_active = !self.pending.is_empty();
        let prev_len = self.pending.len();
        let prev_active_ask = self.pending.get(self.active_page).map(|e| e.ask_id);

        let thread = self.controller.current();
        let mut collapsed = false;
        if thread != self.thread {
            self.thread = thread;
            collapsed = !self.expanded.is_empty();
            self.expanded.clear();
        }

        if next == self.pending && !collapsed {
            return false;
        }

        self.pending = next;
        if let Some(ask) = prev_active_ask
            && let Some(pos) = self.pending.iter().position(|e| e.ask_id == ask)
        {
            self.active_page = pos;
        } else if self.pending.is_empty() {
            self.active_page = 0;
            self.replying = None;
        } else {
            self.active_page = self.active_page.min(self.pending.len() - 1);
        }

        if let Some(replying) = self.replying
            && !self.pending.iter().any(|e| e.ask_id == replying)
        {
            self.replying = None;
        }

        if self.pending.len() > prev_len
            && let Some(host) = cx
                .try_global::<AnnouncementHostHandle>()
                .map(|h| h.0.clone())
        {
            let text = tr_fmt_cx(cx, "agent-pending-action-count", &count(self.pending.len()));
            host.update(cx, |host, cx| host.announce_polite(text.to_string(), cx));
        }

        self.measured_height.set(None);
        cx.notify();
        let now_active = !self.pending.is_empty();
        was_active != now_active || now_active
    }

    fn expanded_has(&self, index: usize, tag: u32) -> bool {
        self.expanded.contains(&(index, tag))
    }

    fn toggle_expanded(&mut self, index: usize, tag: u32, cx: &mut Context<Self>) {
        if !self.expanded.remove(&(index, tag)) {
            self.expanded.insert((index, tag));
        }
        self.invalidate_height(cx);
    }

    fn reply_answer_for(&self, ask: u64) -> &'static str {
        let kind = self
            .pending
            .iter()
            .find(|entry| entry.ask_id == ask)
            .map(|entry| entry.kind.as_str())
            .unwrap_or("");
        match kind {
            "proposal" => "decline",
            _ => "deny",
        }
    }

    fn send_reply(&mut self, ask: u64, answer: &str, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.reply.read(cx).value();
        self.controller.answer(ask, answer, &text);
        self.replying = None;
        self.invalidate_height(cx);
        let panel = self.panel.clone();
        window.defer(cx, move |window, cx| {
            let _ = panel.update(cx, |panel, cx| panel.focus_panel(window, cx));
        });
    }

    fn answer_button(
        &self,
        id: impl Into<ElementId>,
        label: SharedString,
        highlighted: bool,
        ask: u64,
        answer: &'static str,
        cx: &mut Context<Self>,
    ) -> Button {
        let kind = if highlighted {
            ButtonKind::Highlighted
        } else {
            ButtonKind::Normal
        };
        let panel = self.panel.clone();
        Button::new(id, label).kind(kind).on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                this.controller.answer(ask, answer, "");
                if this.replying.take().is_some() {
                    let panel = panel.clone();
                    window.defer(cx, move |window, cx| {
                        let _ = panel.update(cx, |panel, cx| panel.focus_composer(window, cx));
                    });
                }
                this.invalidate_height(cx);
            },
        ))
    }

    fn tell_button(&self, id: &'static str, ask: u64, cx: &mut Context<Self>) -> Button {
        Button::new(id, tr_cx(cx, "agent-tell-the-agent-instead"))
            .flat()
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.replying = Some(ask);
                clear(&this.reply, window, cx);
                this.reply.update(cx, |reply, cx| reply.focus(window, cx));
                this.invalidate_height(cx);
            }))
    }

    fn reply_row(
        &self,
        ask: u64,
        action_label: SharedString,
        answer: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        flow_row(cx)
            .w_full()
            .items_center()
            .gap(px(6.0))
            .child(
                div().flex_1().min_w(px(80.0)).child(
                    TextField::new("agentDockReplyField", &self.reply)
                        .aria_label(tr_cx(cx, "agent-what-should-it-do-instead")),
                ),
            )
            .child(
                Button::new(("agentDockReplySend", ask as usize), action_label).on_click(
                    cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.send_reply(ask, answer, window, cx);
                    }),
                ),
            )
    }

    fn show_all_link(
        &self,
        id: impl Into<ElementId>,
        label: SharedString,
        index: usize,
        tag: u32,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        flow_row(cx).child(link_button(id, "chevron-down", label, window, cx).on_click(
            cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.toggle_expanded(index, tag, cx);
            }),
        ))
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        if self.replying.is_some() || self.pending.len() <= 1 {
            return;
        }
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let rtl = program_direction(cx).is_rtl();
        let handled = if (mods.alt && key == "left") || (!mods.control && !mods.alt && key == "[") {
            if rtl {
                self.next_page(cx)
            } else {
                self.prev_page(cx)
            }
        } else if (mods.alt && key == "right") || (!mods.control && !mods.alt && key == "]") {
            if rtl {
                self.prev_page(cx)
            } else {
                self.next_page(cx)
            }
        } else {
            false
        };
        if handled {
            cx.stop_propagation();
        }
    }

    fn render_open_proposal(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let status = s(item, "status");
        let open = status == "open";
        let stale = status == "stale";
        let rows = arr(item, "rows");
        let ask = ask_id(item);
        let edge = if stale {
            roles.warning()
        } else {
            roles.accent()
        };
        let mut spoken = args1(s(item, "name"));
        spoken.set("count", rows.len() as i64);
        let mut proposal = card(("agentDockProposal", index), edge, cx)
            .role(accesskit::Role::Group)
            .aria_label(tr_fmt_cx(cx, "agent-proposal-lines", &spoken));

        let mut title = if item.get("fromChild").is_some() {
            tr_fmt_cx(
                cx,
                "agent-proposes",
                &args2(s(item, "fromChild"), s(item, "name")),
            )
            .to_string()
        } else {
            tr_fmt_cx(cx, "agent-proposed", &args1(s(item, "name"))).to_string()
        };
        if !s(item, "title").is_empty() {
            title.push_str(" · ");
            title.push_str(s(item, "title"));
        }
        let chip_view = if stale {
            chip(tr_cx(cx, "agent-out-of-date"), roles.warning())
        } else {
            chip(
                tr_fmt_cx(cx, "agent-lines", &count(rows.len())),
                roles.muted(),
            )
        };
        let all = self.expanded_has(index, TAG_ROWS);
        let document = item.get("document").and_then(Value::as_u64);
        proposal = proposal
            .child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(card_title(
                        if stale { "notice-warning" } else { "edit" },
                        SharedString::from(title),
                        window,
                        cx,
                    ))
                    .child(chip_view),
            )
            .child(diff_rows_view(
                self.controller.clone(),
                index,
                rows,
                document,
                all,
                cx,
            ));
        if !all && rows.len() > DIFF_ROWS_SHOWN {
            proposal = proposal.child(self.show_all_link(
                ("agentDockProposalAll", index),
                tr_fmt_cx(cx, "agent-show-all-lines", &count(rows.len())),
                index,
                TAG_ROWS,
                window,
                cx,
            ));
        }
        proposal = proposal.child(wrap_label(
            tr_cx(
                cx,
                if stale {
                    "agent-the-subtitles-changed-after-the"
                } else {
                    "agent-click-a-row-to-select"
                },
            ),
            if stale {
                roles.warning()
            } else {
                roles.muted()
            },
        ));
        if self.replying == Some(ask) {
            proposal =
                proposal.child(self.reply_row(ask, tr_cx(cx, "agent-decline"), "decline", cx));
        } else {
            let mut buttons = buttons_row(cx);
            buttons = buttons.child(if open {
                self.answer_button(
                    ("agentDockProposalApply", index),
                    tr_cx(cx, "agent-apply"),
                    true,
                    ask,
                    "apply",
                    cx,
                )
                .track_focus(&self.proposal_focus)
            } else {
                Button::new(("agentDockProposalApply", index), tr_cx(cx, "agent-apply"))
                    .disabled(true)
            });
            if stale {
                buttons = buttons.child(self.answer_button(
                    ("agentDockProposalAskAgain", index),
                    tr_cx(cx, "agent-ask-again"),
                    true,
                    ask,
                    "askAgain",
                    cx,
                ));
            }
            buttons = buttons.child(self.answer_button(
                ("agentDockProposalDecline", index),
                tr_cx(cx, "agent-decline"),
                false,
                ask,
                "decline",
                cx,
            ));
            if open {
                buttons = buttons.child(self.tell_button("agentDockProposalTell", ask, cx));
            }
            proposal = proposal.child(buttons);
        }
        proposal.into_any_element()
    }

    fn render_open_ask(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let always = s(item, "type") == "always";
        let from_child = item.get("fromChild").is_some();
        let rows = arr(item, "rows");
        let ask = ask_id(item);
        let mut card_view = card(
            ("agentDockAsk", index),
            if always {
                roles.danger()
            } else {
                roles.warning()
            },
            cx,
        );
        let chip_view = (always || from_child).then(|| {
            let key = if !from_child {
                "agent-asks-in-every-mode"
            } else if always {
                "agent-sub-agent-asks-in-every"
            } else {
                "agent-sub-agent-c2b47f19"
            };
            chip(
                tr_cx(cx, key),
                if always {
                    roles.danger()
                } else {
                    roles.muted()
                },
            )
        });
        card_view = card_view.child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(card_title(
                    if always {
                        "notice-error"
                    } else {
                        "notice-warning"
                    },
                    SharedString::from(ask_title_of(item, cx)),
                    window,
                    cx,
                ))
                .children(chip_view),
        );
        let summary = ask_summary_of(item, cx);
        if !summary.is_empty() {
            card_view = card_view.child(wrap_label(summary, roles.text()));
        }
        card_view = card_view.children(about_rows_view(index, item, cx));
        if s(item, "area") == "setting" && setting_label_of(s(item, "setting"), cx).is_empty() {
            card_view = card_view.child(
                wrap_label(
                    format!("{} → {}", s(item, "setting"), s(item, "value")),
                    roles.muted(),
                )
                .font_family(UiFont::mono_family(cx))
                .type_role(TypeRole::SMALL, cx),
            );
        }
        if rows.len() > 1 {
            let document = item.get("document").and_then(Value::as_u64);
            card_view = card_view.child(diff_rows_view(
                self.controller.clone(),
                index,
                rows,
                document,
                false,
                cx,
            ));
        }
        if from_child {
            card_view = card_view.child(wrap_label(
                tr_cx(cx, "agent-only-you-can-answer-the"),
                roles.muted(),
            ));
        }
        let reason = s(item, "reason");
        if !reason.is_empty() {
            let text = if s(item, "type") == "judge" {
                tr_fmt_cx(cx, "agent-why", &args1(reason)).to_string()
            } else {
                reason.to_owned()
            };
            card_view = card_view.child(wrap_label(text, roles.text()));
        }
        let details_open = self.details_expanded(ask);
        let details = format!("{}\n{}", s(item, "operation"), s(item, "params"));
        card_view = card_view.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    flow_row(cx).child(
                        link_button(
                            ("agentDockDetailsToggle", index),
                            if details_open {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            tr_cx(cx, "agent-details"),
                            window,
                            cx,
                        )
                        .on_click(cx.listener(
                            move |this, _: &ClickEvent, _, cx| {
                                this.toggle_details(ask, cx);
                            },
                        )),
                    ),
                )
                .when(details_open, |d| {
                    d.child(
                        div()
                            .w_full()
                            .p(px(4.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(colour_to_rgba(roles.field()))
                            .border_1()
                            .border_color(colour_to_rgba(roles.line()))
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .text_left()
                            .child(ScrollBox {
                                id: ("agentDockDetails", index).into(),
                                max_height: 10.0 * 16.0,
                                content: div()
                                    .child(SharedString::from(details))
                                    .into_any_element(),
                            }),
                    )
                }),
        );
        if self.replying == Some(ask) {
            card_view = card_view.child(self.reply_row(ask, tr_cx(cx, "agent-deny"), "deny", cx));
        } else {
            let mut buttons = buttons_row(cx).child(self.answer_button(
                ("agentDockAllowOnce", index),
                tr_cx(
                    cx,
                    if s(item, "type") == "judge" {
                        "agent-allow"
                    } else {
                        "agent-allow-once"
                    },
                ),
                true,
                ask,
                "allowOnce",
                cx,
            ));
            if !always {
                buttons = buttons.child(self.answer_button(
                    ("agentDockAllowInThread", index),
                    tr_cx(cx, "agent-allow-in-this-thread"),
                    false,
                    ask,
                    "allowInThread",
                    cx,
                ));
            }
            buttons = buttons.child(self.answer_button(
                ("agentDockDeny", index),
                tr_cx(cx, "agent-deny"),
                false,
                ask,
                "deny",
                cx,
            ));
            if !always {
                buttons = buttons.child(self.tell_button("agentDockAskTell", ask, cx));
            }
            card_view = card_view.child(buttons);
        }
        card_view.into_any_element()
    }

    fn render_open_script(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let ask = ask_id(item);
        let mut lua = card(("agentDockScript", index), roles.danger(), cx);
        let title = if item.get("fromChild").is_some() {
            tr_fmt_cx(
                cx,
                "agent-asks-to-run-this-lua",
                &args1(s(item, "fromChild")),
            )
        } else {
            tr_cx(cx, "agent-run-this-lua-script")
        };
        lua = lua.child(
            flow_row(cx)
                .w_full()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(card_title("run-script", title, window, cx))
                .child(chip(tr_cx(cx, "agent-asks-in-every-mode"), roles.danger())),
        );
        let name = if s(item, "macro").is_empty() {
            s(item, "name").to_owned()
        } else {
            tr_fmt_cx(cx, "agent-macro", &args2(s(item, "name"), s(item, "macro"))).to_string()
        };
        let on = if s(item, "title").is_empty() {
            String::new()
        } else {
            tr_fmt_cx(cx, "agent-on", &args1(s(item, "title"))).to_string()
        };
        let info = [name, on]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("   ");
        lua = lua.child(wrap_label(info, roles.muted()));
        let script = s(item, "script");
        let script = script.strip_suffix('\n').unwrap_or(script);
        let lines: Vec<&str> = script.split('\n').collect();
        let all = self.expanded_has(index, TAG_LINES);
        lua = lua.child(code_box_view(&lines, all, cx));
        if !all && lines.len() > CODE_LINES_SHOWN {
            lua = lua.child(self.show_all_link(
                ("agentDockScriptShowAll", index),
                tr_fmt_cx(cx, "agent-show-all-lines", &count(lines.len())),
                index,
                TAG_LINES,
                window,
                cx,
            ));
        }
        for need in arr(item, "needs") {
            let installed = need.get("installed").is_some();
            let text = if installed {
                [s(need, "module"), s(need, "installed")]
                    .into_iter()
                    .filter(|t| !t.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            } else {
                tr_fmt_cx(
                    cx,
                    "agent-isn-t-installed-so-the",
                    &args1(s(need, "module")),
                )
                .to_string()
            };
            lua = lua.child(
                flow_row(cx)
                    .w_full()
                    .items_start()
                    .gap(px(6.0))
                    .child(theme_icon(
                        if installed {
                            "karaoke-check"
                        } else {
                            "notice-warning"
                        },
                        14.0,
                        true,
                        window,
                        cx,
                    ))
                    .child(wrap_label(
                        text,
                        if installed {
                            roles.success()
                        } else {
                            roles.warning()
                        },
                    )),
            );
        }
        lua = lua.child(wrap_label(
            tr_cx(cx, "agent-runs-as-an-automation-macro"),
            roles.muted(),
        ));
        if self.replying == Some(ask) {
            lua = lua.child(self.reply_row(ask, tr_cx(cx, "agent-don-t-run"), "deny", cx));
        } else {
            lua = lua.child(
                buttons_row(cx)
                    .child(self.answer_button(
                        ("agentDockScriptRun", index),
                        tr_cx(cx, "agent-run"),
                        true,
                        ask,
                        "allowOnce",
                        cx,
                    ))
                    .child(self.answer_button(
                        ("agentDockScriptDecline", index),
                        tr_cx(cx, "agent-don-t-run"),
                        false,
                        ask,
                        "deny",
                        cx,
                    ))
                    .child(self.tell_button("agentDockScriptTell", ask, cx)),
            );
        }
        lua.into_any_element()
    }

    fn render_open_install(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let full_trust = s(item, "tier") == "unrestricted";
        let needs_retrust = b(item, "needsRetrust");
        let ask = ask_id(item);
        let name = s(item, "name");
        let version = s(item, "version");
        let mut install = card(("agentDockInstall", index), roles.danger(), cx)
            .child(
                flow_row(cx)
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(card_title(
                        if full_trust {
                            "plugin-full-access"
                        } else {
                            "plugin-install"
                        },
                        tr_cx(
                            cx,
                            if full_trust {
                                "agent-install-with-full-trust-title"
                            } else {
                                "agent-install-this-plugin"
                            },
                        ),
                        window,
                        cx,
                    ))
                    .child(chip(tr_cx(cx, "agent-asks-in-every-mode"), roles.danger())),
            )
            .child(wrap_label(
                format!("{name} {version} · {}", s(item, "plugin")),
                roles.muted(),
            ));
        let notes = [
            (
                if full_trust {
                    "plugin-full-access"
                } else {
                    "plugin-sandbox"
                },
                full_trust,
                tr_cx(
                    cx,
                    if full_trust {
                        "agent-full-trust-it-may-show"
                    } else {
                        "agent-restricted-it-runs-in-the"
                    },
                )
                .to_string(),
            ),
            ("notice-warning", needs_retrust, install_trust_of(item, cx)),
        ];
        for (icon, danger, text) in notes {
            install = install.child(
                flow_row(cx)
                    .w_full()
                    .items_start()
                    .gap(px(6.0))
                    .child(theme_icon(icon, 14.0, true, window, cx))
                    .child(wrap_label(
                        text,
                        if danger {
                            roles.danger()
                        } else {
                            roles.warning()
                        },
                    )),
            );
        }
        let permissions = arr(item, "permissions");
        install = install.child(wrap_label(
            tr_cx(
                cx,
                if permissions.is_empty() {
                    "agent-it-asks-for-no-permissions"
                } else {
                    "agent-it-asks-for-these-permissions"
                },
            ),
            roles.text(),
        ));
        for permission in permissions {
            install = install.child(
                padded(flow_row(cx), 4.0, 0.0, cx)
                    .w_full()
                    .items_start()
                    .gap(px(6.0))
                    .child(theme_icon("notice-info", 14.0, true, window, cx))
                    .child(wrap_label(
                        permission.as_str().unwrap_or("").to_owned(),
                        roles.text(),
                    )),
            );
        }
        let commands: Vec<String> = arr(item, "commands")
            .iter()
            .filter_map(Value::as_str)
            .map(|c| format!("“{c}”"))
            .collect();
        if !commands.is_empty() {
            let key = if commands.len() == 1 {
                "agent-adds-the-command"
            } else {
                "agent-adds-the-commands"
            };
            install = install.child(wrap_label(
                tr_fmt_cx(cx, key, &args1(commands.join(", "))),
                roles.text(),
            ));
        }
        let files = arr(item, "files");
        let all = self.expanded_has(index, TAG_FILES);
        let shown = if all { files.len() } else { files.len().min(1) };
        let mut main_lines = 0;
        for (n, file) in files.iter().take(shown).enumerate() {
            let text = s(file, "text");
            let text = text.strip_suffix('\n').unwrap_or(text);
            let lines: Vec<&str> = text.split('\n').collect();
            if n == 0 {
                main_lines = lines.len();
            }
            install = install.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .type_role(TypeRole::SMALL, cx)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(SharedString::from(s(file, "path").to_owned())),
                    )
                    .child(code_box_view(&lines, all, cx)),
            );
        }
        if !all && (files.len() > 1 || main_lines > CODE_LINES_SHOWN) {
            install = install.child(self.show_all_link(
                ("agentDockInstallShowAll", index),
                tr_fmt_cx(cx, "agent-show-all-files", &count(files.len())),
                index,
                TAG_FILES,
                window,
                cx,
            ));
        }
        install = install.child(wrap_label(
            tr_cx(cx, "agent-installs-as-install-from-file"),
            roles.muted(),
        ));
        if self.replying == Some(ask) {
            install =
                install.child(self.reply_row(ask, tr_cx(cx, "agent-don-t-install"), "deny", cx));
        } else {
            let mut buttons = buttons_row(cx);
            if full_trust || needs_retrust {
                let label = tr_cx(
                    cx,
                    if needs_retrust {
                        "agent-trust-and-install"
                    } else {
                        "agent-install-with-full-trust"
                    },
                );
                buttons = buttons.child(
                    Button::new(("agentDockInstallRisky", index), label)
                        .danger()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.controller.answer(ask, "allowOnce", "");
                            this.invalidate_height(cx);
                        })),
                );
            } else {
                buttons = buttons.child(self.answer_button(
                    ("agentDockInstallAccept", index),
                    tr_cx(cx, "agent-install"),
                    true,
                    ask,
                    "allowOnce",
                    cx,
                ));
            }
            buttons = buttons
                .child(self.answer_button(
                    ("agentDockInstallDecline", index),
                    tr_cx(cx, "agent-don-t-install"),
                    false,
                    ask,
                    "deny",
                    cx,
                ))
                .child(self.tell_button("agentDockInstallTell", ask, cx));
            install = install.child(buttons);
        }
        install.into_any_element()
    }

    fn render_open_estimate(
        &self,
        index: usize,
        item: &Value,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let ask = ask_id(item);
        let tokens = token_text(item.get("tokens").and_then(Value::as_i64).unwrap_or(0));
        let text = match item.get("cost").and_then(Value::as_f64) {
            Some(cost) => tr_fmt_cx(cx, "agent-about-tokens", &args2(tokens, money_text(cost))),
            None => tr_fmt_cx(cx, "agent-about-tokens-this-agent-doesn", &args1(tokens)),
        };
        let children = item.get("children").and_then(Value::as_u64).unwrap_or(0) as usize;
        card(("agentDockEstimate", index), roles.warning(), cx)
            .child(card_title(
                "notice-info",
                tr_fmt_cx(cx, "agent-estimate-for-sub-agent-s", &count(children)),
                window,
                cx,
            ))
            .child(wrap_label(text, roles.text()))
            .child(
                flow_row(cx)
                    .gap(px(6.0))
                    .child(self.answer_button(
                        ("agentDockRunEstimate", index),
                        tr_cx(cx, "agent-run"),
                        true,
                        ask,
                        "allowOnce",
                        cx,
                    ))
                    .child(self.answer_button(
                        ("agentDockCancelEstimate", index),
                        tr_cx(cx, "agent-cancel"),
                        false,
                        ask,
                        "deny",
                        cx,
                    )),
            )
            .into_any_element()
    }
}

impl Render for ActionDockView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let items = self.controller.items();
        let Some(entry) = self.pending.get(self.active_page).cloned() else {
            return div().id("agentActionDockEmpty").w_full().into_any_element();
        };
        let Some(item) = items.get(entry.item_index) else {
            return div().id("agentActionDockEmpty").w_full().into_any_element();
        };

        let roles = active_theme(cx).roles;
        let total = self.pending.len();
        let page_num = self.active_page + 1;
        let rtl = program_direction(cx).is_rtl();

        let body = match entry.kind.as_str() {
            "proposal" => self.render_open_proposal(entry.item_index, item, window, cx),
            "ask" => self.render_open_ask(entry.item_index, item, window, cx),
            "script" => self.render_open_script(entry.item_index, item, window, cx),
            "install" => self.render_open_install(entry.item_index, item, window, cx),
            "estimate" => self.render_open_estimate(entry.item_index, item, window, cx),
            _ => div().into_any_element(),
        };

        let worker_badge = entry.from_child.as_ref().map(|worker| {
            let label = tr_fmt_cx(cx, "agent-pending-from-worker", &args1(worker.clone()));
            if let Some(child_id) = entry.child_id.clone() {
                let panel = self.panel.clone();
                let open_label = tr_fmt_cx(cx, "agent-open-worker-thread", &args1(worker.clone()));
                link_button("agentDockWorkerLink", "ai-assistant", label, window, cx)
                    .aria_label(open_label)
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.show_thread(&child_id, window, cx);
                        });
                    })
                    .into_any_element()
            } else {
                chip(label, roles.accent()).into_any_element()
            }
        });

        let header = flow_row(cx)
            .id("agentActionDockHeader")
            .w_full()
            .items_center()
            .gap(px(6.0))
            .child(tinted_icon(
                "notice-warning",
                14.0,
                roles.warning(),
                roles.warning(),
                window,
                cx,
            ))
            .child(
                div()
                    .type_role(TypeRole::SMALL, cx)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colour_to_rgba(roles.text()))
                    .child(tr_fmt_cx(cx, "agent-pending-action-count", &count(total))),
            )
            .children(worker_badge)
            .child(div().flex_1())
            .when(total > 1, |row| {
                let prev_icon = if rtl { "chevron-right" } else { "chevron-left" };
                let next_icon = if rtl { "chevron-left" } else { "chevron-right" };
                let page_label = tr_fmt_cx(
                    cx,
                    "agent-pending-page-counter",
                    &args2(page_num.to_string(), total.to_string()),
                );
                row.child(
                    ToolButton::new(
                        "agentActionDockPrev",
                        prev_icon,
                        tr_cx(cx, "agent-previous-pending-action"),
                    )
                    .disabled(self.active_page == 0)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.prev_page(cx);
                    })),
                )
                .child(
                    div()
                        .id("agentActionDockPage")
                        .font_family(UiFont::mono_family(cx))
                        .type_role(TypeRole::SMALL, cx)
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(page_label),
                )
                .child(
                    ToolButton::new(
                        "agentActionDockNext",
                        next_icon,
                        tr_cx(cx, "agent-next-pending-action"),
                    )
                    .disabled(self.active_page + 1 >= total)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.next_page(cx);
                    })),
                )
            });

        let measured = Rc::clone(&self.measured_height);
        let measuring = Rc::clone(&self.measuring);
        div()
            .id("agentActionDock")
            .role(accesskit::Role::Region)
            .aria_label(tr_cx(cx, "agent-pending-actions"))
            .track_focus(&self.dock_focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .w_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .px(panel_padding_px())
            .py(px(6.0))
            .bg(colour_to_rgba(roles.panel()))
            .border_t_1()
            .border_color(colour_to_rgba(roles.warning()))
            .child(
                canvas(
                    move |bounds, _, _| {
                        let h: f32 = bounds.size.height.into();
                        if measuring.get() && h > 0.0 {
                            measured.set(Some(bounds.size.height));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            )
            .child(header)
            .child(ScrollBox {
                id: "agentActionDockScroll".into(),
                max_height: ACTION_DOCK_MAX_BODY_HEIGHT_PX,
                content: body,
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn collects_pending_actions_with_child_attribution_and_excludes_resolved() {
        let items = vec![
            json!({ "kind": "user", "text": "Help" }),
            json!({ "kind": "ask", "ask": 10, "status": "allowed", "summary": "Old" }),
            json!({
                "kind": "ask",
                "ask": 11,
                "status": "open",
                "summary": "Parent ask"
            }),
            json!({
                "kind": "proposal",
                "ask": 12,
                "status": "open",
                "name": "Match sign",
                "fromChild": "ts-signs",
                "childId": "child-1",
                "rows": []
            }),
            json!({
                "kind": "script",
                "ask": 13,
                "status": "open",
                "name": "retime.lua",
                "fromChild": "tl-act1",
                "childId": "child-2"
            }),
            json!({
                "kind": "proposal",
                "ask": 14,
                "status": "applied",
                "name": "Done"
            }),
            json!({
                "kind": "proposal",
                "ask": 15,
                "status": "stale",
                "name": "Stale"
            }),
        ];

        let pending = collect_pending_actions(&items);
        assert_eq!(pending.len(), 4);
        assert_eq!(pending[0].ask_id, 11);
        assert_eq!(pending[0].status, "open");
        assert_eq!(pending[0].from_child, None);
        assert_eq!(pending[1].ask_id, 12);
        assert_eq!(pending[1].status, "open");
        assert_eq!(pending[1].from_child.as_deref(), Some("ts-signs"));
        assert_eq!(pending[1].child_id.as_deref(), Some("child-1"));
        assert_eq!(pending[2].ask_id, 13);
        assert_eq!(pending[2].from_child.as_deref(), Some("tl-act1"));
        assert_eq!(pending[3].ask_id, 15);
        assert_eq!(pending[3].kind, "proposal");
        assert_eq!(pending[3].status, "stale");

        let mut stale_items = items.clone();
        stale_items[3]["status"] = json!("stale");
        let after_stale = collect_pending_actions(&stale_items);
        assert_ne!(
            pending, after_stale,
            "open -> stale transition must change PendingActionEntry equality"
        );
        assert_eq!(after_stale[1].status, "stale");

        let idx_set = pending_action_index_set(&items);
        assert_eq!(idx_set, BTreeSet::from([2, 3, 4, 6]));
    }
}
