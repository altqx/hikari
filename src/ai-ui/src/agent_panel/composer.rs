use std::cell::Cell;
use std::ops::Range;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, ClipboardEntry, Context, Entity, Focusable as _,
    FontWeight, Image, ImageFormat, InteractiveElement as _, IntoElement, MouseDownEvent,
    ParentElement as _, Pixels, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    WeakEntity, Window, accesskit, anchored, canvas, deferred, div, point,
    prelude::FluentBuilder as _, px, relative, size,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Textarea, TextareaState};
use hikari_ai::agent_controller::{AgentController, OpenThreadView};
use hikari_ai::mentions::{
    BudgetLevel, ContextAttachment, ContextBudget, ContextPayload, MentionCandidate, MentionKind,
    MentionTrigger, attachment_from_clipboard_image, compute_context_budget, encode_bgra_as_png,
    mention_suggestions, parse_mention_trigger, snap_char_boundary_down, strip_mention_trigger,
};
use hikari_ai::thread::{QueuedMessage, QueuedMessageMode, WorkflowMode};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{
    BODY_TEXT, Button, ControlColours, ToolButton, ToolFill, focus_outline, list_surface, rgba,
    tab_focused, theme_icon, tinted_icon, with_opacity, with_tooltip,
};
use hikari_shell::{
    LocaleDirectionExt as _, TextMenu, active_theme, colour_to_rgba, file_drop_area,
    panel_padding_px, program_direction,
};
use hikari_theme::{Colour, ThemeMetrics, TypeRole, UiFontStyled as _};

use super::popups::{
    PopupAnchors, chip_remove_button, chooser_button, file_chip, mode_name_id, track_bounds,
    workflow_mode_name_id,
};
use super::timeline::token_text;
use super::{
    AGENT_COMPOSER_RADIUS_PX, AgentPanelView, COMPOSER_LINE_HEIGHT, COMPOSER_TEXT_INSET,
    compute_popup_rect_above, visible_file_chips,
};
use crate::direction::{flow_row, padded};
use crate::model_picker::reasoning_effort_label_id;
use crate::widgets::tnum;
use crate::{tr_cx, tr_fmt_cx};

const MENTION_ROW_HEIGHT: f32 = 28.0;
const MENTION_MAX_VISIBLE: usize = 8;
const MENTION_HEADER_HEIGHT: f32 = 24.0;
const MENTION_PADDING: f32 = 6.0;
const MAX_VISIBLE_CONTEXT_CHIPS: usize = 6;

pub(super) fn mention_window_range(
    total: usize,
    selected: usize,
    max_visible: usize,
) -> Range<usize> {
    if total == 0 || max_visible == 0 {
        return 0..0;
    }
    if total <= max_visible {
        return 0..total;
    }
    let half = max_visible / 2;
    let start = selected
        .min(total - 1)
        .saturating_sub(half)
        .min(total - max_visible);
    start..(start + max_visible)
}

#[derive(Debug, Clone)]
struct MentionPopoverState {
    trigger: Option<MentionTrigger>,
    candidates: Vec<MentionCandidate>,
    selected: usize,
}

fn mention_kind_label_id(kind: MentionKind) -> &'static str {
    match kind {
        MentionKind::Lines => "agent-mention-lines",
        MentionKind::Selection => "agent-mention-selection",
        MentionKind::Style => "agent-mention-style",
        MentionKind::Hss => "agent-mention-hss",
        MentionKind::Frame => "agent-mention-frame",
        MentionKind::Video => "agent-mention-video",
        MentionKind::Audio => "agent-mention-audio",
        MentionKind::Glossary => "agent-mention-glossary",
        MentionKind::Skill => "agent-mention-skill",
        MentionKind::Thread => "agent-mention-thread",
        MentionKind::Tab => "agent-mention-tab",
        MentionKind::Image => "agent-mention-image",
    }
}

fn mention_kind_detail_id(kind: MentionKind) -> &'static str {
    match kind {
        MentionKind::Lines => "agent-mention-lines-detail",
        MentionKind::Selection => "agent-mention-selection-detail",
        MentionKind::Style => "agent-mention-style-detail",
        MentionKind::Hss => "agent-mention-hss-detail",
        MentionKind::Frame => "agent-mention-frame-detail",
        MentionKind::Video => "agent-mention-video-detail",
        MentionKind::Audio => "agent-mention-audio-detail",
        MentionKind::Glossary => "agent-mention-glossary-detail",
        MentionKind::Skill => "agent-mention-skill-detail",
        MentionKind::Thread => "agent-mention-thread-detail",
        MentionKind::Tab => "agent-mention-tab-detail",
        MentionKind::Image => "agent-mention-image",
    }
}

fn clipboard_image_attachment(id: u64, image: &Image, cx: &App) -> Option<ContextAttachment> {
    let format = image.format();
    if matches!(
        format,
        ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::Webp
    ) {
        return attachment_from_clipboard_image(id, format.mime_type(), image.bytes(), 0, 0);
    }
    let decoded = image.to_image_data(cx.svg_renderer()).ok()?;
    let size = decoded.size(0);
    let (width, height) = (u32::from(size.width), u32::from(size.height));
    let png = encode_bgra_as_png(decoded.as_bytes(0)?, width, height)?;
    attachment_from_clipboard_image(id, "image/png", &png, width, height)
}

pub struct ComposerView {
    panel: WeakEntity<AgentPanelView>,
    controller: AgentController,
    composer: Entity<TextareaState>,
    anchors: Rc<PopupAnchors>,
    placeholder: SharedString,
    attachments: Vec<ContextAttachment>,
    next_attachment_id: u64,
    mention_popover: Option<MentionPopoverState>,
    measured_height: Rc<Cell<Option<Pixels>>>,
    measuring: Rc<Cell<bool>>,
    render_count: Cell<usize>,
}

impl ComposerView {
    pub(super) fn new(
        panel: WeakEntity<AgentPanelView>,
        controller: AgentController,
        composer: Entity<TextareaState>,
        anchors: Rc<PopupAnchors>,
    ) -> Self {
        Self {
            panel,
            controller,
            composer,
            anchors,
            placeholder: SharedString::default(),
            attachments: Vec::new(),
            next_attachment_id: 1,
            mention_popover: None,
            measured_height: Rc::new(Cell::new(None)),
            measuring: Rc::new(Cell::new(true)),
            render_count: Cell::new(0),
        }
    }

    pub(super) fn measured_height(&self) -> Option<Pixels> {
        self.measured_height.get()
    }

    pub(super) fn set_measuring(&self, measuring: bool) {
        self.measuring.set(measuring);
    }

    pub(super) fn set_placeholder(&mut self, placeholder: SharedString, cx: &mut Context<Self>) {
        if self.placeholder != placeholder {
            self.placeholder = placeholder;
            self.measured_height.set(None);
            cx.notify();
        }
    }

    pub(super) fn notify_changed(&mut self, cx: &mut Context<Self>) {
        self.measured_height.set(None);
        cx.notify();
    }

    pub fn render_count(&self) -> usize {
        self.render_count.get()
    }

    pub fn attachments(&self) -> &[ContextAttachment] {
        &self.attachments
    }

    pub fn take_attachments(&mut self, cx: &mut Context<Self>) -> Vec<ContextAttachment> {
        let out = std::mem::take(&mut self.attachments);
        if !out.is_empty() {
            self.notify_changed(cx);
        }
        out
    }

    pub fn set_attachments(&mut self, attachments: Vec<ContextAttachment>, cx: &mut Context<Self>) {
        self.attachments.clear();
        for mut att in attachments {
            att.id = self.alloc_attachment_id();
            self.attachments.push(att);
        }
        self.notify_changed(cx);
    }

    pub fn clear_draft_state(&mut self, cx: &mut Context<Self>) {
        let had_state = !self.attachments.is_empty() || self.mention_popover.is_some();
        self.attachments.clear();
        self.mention_popover = None;
        if had_state {
            self.notify_changed(cx);
        }
    }

    pub fn remove_attachment(&mut self, id: u64, cx: &mut Context<Self>) {
        let before = self.attachments.len();
        self.attachments.retain(|att| att.id != id);
        if self.attachments.len() != before {
            self.notify_changed(cx);
        }
    }

    pub fn attach_dropped_paths(&mut self, paths: &[PathBuf], cx: &mut Context<Self>) -> usize {
        let mut added = 0;
        for path in paths {
            let id = self.alloc_attachment_id();
            if let Some(att) = self.controller.classify_dropped_path(id, path) {
                self.attachments.push(att);
                added += 1;
            }
        }
        if added > 0 {
            self.notify_changed(cx);
        }
        added
    }

    pub fn paste_clipboard_attachments(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else {
            return false;
        };
        let mut added = false;
        for entry in item.entries() {
            match entry {
                ClipboardEntry::Image(image) if !image.bytes().is_empty() => {
                    let id = self.alloc_attachment_id();
                    if let Some(att) = clipboard_image_attachment(id, image, cx) {
                        self.attachments.push(att);
                        added = true;
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    for path in paths.paths() {
                        let id = self.alloc_attachment_id();
                        if let Some(att) = self.controller.classify_dropped_path(id, path) {
                            self.attachments.push(att);
                            added = true;
                        }
                    }
                }
                ClipboardEntry::String(_) | ClipboardEntry::Image(_) => {}
            }
        }
        if added {
            self.notify_changed(cx);
        }
        added
    }

    pub fn is_mention_popover_open(&self) -> bool {
        self.mention_popover.is_some()
    }

    pub fn mention_candidates(&self) -> &[MentionCandidate] {
        self.mention_popover
            .as_ref()
            .map(|p| p.candidates.as_slice())
            .unwrap_or(&[])
    }

    pub fn selected_mention_index(&self) -> usize {
        self.mention_popover.as_ref().map_or(0, |p| p.selected)
    }

    pub fn sync_mention_trigger(
        &mut self,
        text: &str,
        cursor_byte: usize,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(trigger) = parse_mention_trigger(text, cursor_byte) else {
            return self.close_mention_popover(cx);
        };
        let catalog = self.controller.mention_catalog();
        let candidates = mention_suggestions(&trigger, &catalog);
        let selected = self.mention_popover.as_ref().map_or(0, |prev| {
            prev.selected.min(candidates.len().saturating_sub(1))
        });
        self.mention_popover = Some(MentionPopoverState {
            trigger: Some(trigger),
            candidates,
            selected,
        });
        cx.notify();
        true
    }

    pub fn open_mention_popover(&mut self, cx: &mut Context<Self>) {
        let trigger = MentionTrigger {
            start_byte: 0,
            end_byte: 0,
            raw_query: String::new(),
            kind_prefix: String::new(),
            argument: String::new(),
        };
        let catalog = self.controller.mention_catalog();
        let candidates = mention_suggestions(&trigger, &catalog);
        self.mention_popover = Some(MentionPopoverState {
            trigger: None,
            candidates,
            selected: 0,
        });
        cx.notify();
    }

    pub fn close_mention_popover(&mut self, cx: &mut Context<Self>) -> bool {
        if self.mention_popover.take().is_some() {
            cx.notify();
            true
        } else {
            false
        }
    }

    pub fn move_mention_selection(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(popover) = self.mention_popover.as_mut() else {
            return false;
        };
        if popover.candidates.is_empty() {
            return true;
        }
        let len = popover.candidates.len() as isize;
        let next = (popover.selected as isize + delta).rem_euclid(len) as usize;
        if popover.selected != next {
            popover.selected = next;
            cx.notify();
        }
        true
    }

    pub fn accept_selected_mention(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ContextAttachment> {
        let index = self.mention_popover.as_ref()?.selected;
        self.accept_mention_at(index, window, cx)
    }

    pub fn accept_mention_at(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<ContextAttachment> {
        let popover = self.mention_popover.take()?;
        let candidate = popover.candidates.get(index)?.clone();
        let id = self.alloc_attachment_id();
        let attachment = self.controller.resolve_mention(&candidate, id);
        let already_attached_tab = matches!(
            attachment.payload,
            ContextPayload::Tab { document_id, .. }
                if self
                    .controller
                    .thread()
                    .is_some_and(|t| t.attached.iter().any(|doc| doc.id == document_id))
        );
        let duplicate = already_attached_tab
            || self.attachments.iter().any(|existing| {
                existing.kind == attachment.kind && existing.label == attachment.label
            });
        if !duplicate {
            self.attachments.push(attachment.clone());
        }
        if let Some(trigger) = popover.trigger {
            let current = self.composer.read(cx).value().to_string();
            let stripped = strip_mention_trigger(&current, &trigger);
            let caret = snap_char_boundary_down(&stripped, trigger.start_byte);
            self.composer.update(cx, |composer, cx| {
                composer.set_value(stripped, window, cx);
                composer.set_selected_range(caret..caret, cx);
                composer.focus(window, cx);
            });
        } else {
            self.composer
                .update(cx, |composer, cx| composer.focus(window, cx));
        }
        self.notify_changed(cx);
        Some(attachment)
    }

    pub fn current_budget(&self, cx: &App) -> ContextBudget {
        let thread = self.controller.thread();
        let window_tokens = thread
            .as_ref()
            .map(|t| t.context_window.max(0) as u64)
            .unwrap_or(0);
        let context_tokens = thread
            .as_ref()
            .map(|t| t.context_tokens.max(0) as u64)
            .unwrap_or(0);
        let attached_docs = thread.as_ref().map_or(0, |t| t.attached.len());
        let draft_text = self.composer.read(cx).value();
        compute_context_budget(
            window_tokens,
            context_tokens,
            &self.attachments,
            attached_docs,
            &draft_text,
        )
    }

    fn alloc_attachment_id(&mut self) -> u64 {
        let id = self.next_attachment_id;
        self.next_attachment_id = self.next_attachment_id.saturating_add(1);
        id
    }

    pub(super) fn render_mention_popover(&self, window: &Window, cx: &App) -> Option<AnyElement> {
        let popover = self.mention_popover.as_ref()?;
        let c = ControlColours::active(cx);
        let panel_bounds = self.anchors.panel.get();
        let composer_bounds = self.anchors.composer.get();
        let width = f32::from(composer_bounds.size.width)
            .max(260.0)
            .min((f32::from(panel_bounds.size.width) - 16.0).max(260.0));
        let row_count = popover.candidates.len().clamp(1, MENTION_MAX_VISIBLE);
        let height =
            MENTION_PADDING * 2.0 + MENTION_HEADER_HEIGHT + (row_count as f32) * MENTION_ROW_HEIGHT;
        let rect =
            compute_popup_rect_above(composer_bounds, size(px(width), px(height)), panel_bounds);
        let hover = rgba(c.raised);
        let panel_weak = self.panel.clone();
        let panel_dismiss = self.panel.clone();

        let mut list = div().flex().flex_col().w_full().overflow_hidden();
        if popover.candidates.is_empty() {
            list = list.child(
                padded(flow_row(cx), 8.0, 8.0, cx)
                    .h(px(MENTION_ROW_HEIGHT))
                    .items_center()
                    .text_color(rgba(c.muted))
                    .type_role(TypeRole::SMALL, cx)
                    .child(tr_cx(cx, "agent-mentions-empty")),
            );
        } else {
            let range = mention_window_range(
                popover.candidates.len(),
                popover.selected,
                MENTION_MAX_VISIBLE,
            );
            for (idx, candidate) in popover.candidates[range.clone()]
                .iter()
                .enumerate()
                .map(|(offset, c)| (range.start + offset, c))
            {
                let selected = idx == popover.selected;
                let panel_click = panel_weak.clone();
                let mut token_args = FluentArgs::new();
                token_args.set("tokens", token_text(candidate.estimated_tokens as i64));
                let detail = if !candidate.detail.is_empty() {
                    SharedString::from(candidate.detail.clone())
                } else {
                    tr_cx(cx, mention_kind_detail_id(candidate.kind))
                };
                let mut row = padded(flow_row(cx), 6.0, 6.0, cx)
                    .id(("agentMentionRow", idx))
                    .role(accesskit::Role::ListItem)
                    .relative()
                    .h(px(MENTION_ROW_HEIGHT))
                    .w_full()
                    .items_center()
                    .gap(px(6.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .type_role(TypeRole::SMALL, cx)
                    .child(theme_icon(candidate.kind.icon(), 14.0, true, window, cx))
                    .child(
                        div()
                            .flex_none()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgba(c.text))
                            .child(SharedString::from(candidate.token.clone())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_color(rgba(c.muted))
                            .child(detail),
                    )
                    .child(
                        div()
                            .flex_none()
                            .font_features(tnum())
                            .text_color(rgba(c.muted))
                            .child(tr_fmt_cx(cx, "agent-mention-token-est", &token_args)),
                    )
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_click.update(cx, |panel, cx| {
                            panel.accept_mention_at(idx, window, cx);
                        });
                    });
                row = if selected {
                    row.bg(rgba(c.select))
                } else {
                    row.hover(move |s| s.bg(hover))
                };
                if selected && c.high_contrast {
                    row = row.child(
                        div()
                            .absolute()
                            .inset_0()
                            .rounded(px(ThemeMetrics::RADIUS))
                            .border_1()
                            .border_color(rgba(c.accent)),
                    );
                }
                list = list.child(row);
            }
        }

        let card = list_surface(&c)
            .id("agentMentionPopover")
            .occlude()
            .child(hikari_shell::covers_web_views())
            .w(rect.size.width)
            .p(px(MENTION_PADDING - 1.0))
            .flex()
            .flex_col()
            .text_align_for(program_direction(cx))
            .text_size(px(BODY_TEXT))
            .text_color(rgba(c.text))
            .when(!c.high_contrast, |d| {
                d.shadow(vec![BoxShadow {
                    color: rgba(with_opacity(Colour::from_rgb(0, 0, 0), 0.25)).into(),
                    offset: point(px(0.0), px(2.0)),
                    blur_radius: px(0.0),
                    spread_radius: px(0.0),
                    inset: false,
                }])
            })
            .on_mouse_down_out(move |_: &MouseDownEvent, _, cx| {
                let _ = panel_dismiss.update(cx, |panel, cx| {
                    panel.close_mention_popover(cx);
                });
            })
            .child(
                padded(flow_row(cx), 6.0, 6.0, cx)
                    .h(px(MENTION_HEADER_HEIGHT))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgba(c.line))
                    .type_role(TypeRole::SMALL, cx)
                    .text_color(rgba(c.muted))
                    .child(tr_cx(cx, "agent-mentions-title")),
            )
            .child(list);

        Some(
            deferred(anchored().position(rect.origin).child(card))
                .with_priority(3)
                .into_any_element(),
        )
    }

    fn render_context_chip(
        &self,
        att: &ContextAttachment,
        window: &Window,
        cx: &Context<Self>,
    ) -> AnyElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let att_id = att.id;
        let is_video_fallback = matches!(
            att.payload,
            ContextPayload::VideoClip {
                keyframe_fallback: true,
                ..
            }
        );
        let mut token_args = FluentArgs::new();
        token_args.set("tokens", token_text(att.estimated_tokens as i64));
        let token_tip = tr_fmt_cx(cx, "agent-mention-token-est", &token_args);
        let tooltip = if is_video_fallback {
            let fallback = tr_cx(cx, "agent-mention-video-fallback");
            SharedString::from(format!("{token_tip} · {fallback}"))
        } else {
            let kind_name = tr_cx(cx, mention_kind_label_id(att.kind));
            SharedString::from(format!("{kind_name} · {token_tip}"))
        };
        let border = if is_video_fallback {
            colour_to_rgba(roles.warning())
        } else {
            colour_to_rgba(roles.line())
        };
        let fill = if is_video_fallback {
            colour_to_rgba(theme.tint_fill(roles.warning(), 0.14))
        } else {
            colour_to_rgba(roles.raised())
        };
        let panel = self.panel.clone();
        let chip = padded(
            flow_row(cx)
                .id(("agentContextChip", att_id as usize))
                .role(accesskit::Role::Group)
                .aria_label(SharedString::from(att.label.clone()))
                .flex_none()
                .max_w(px(240.0))
                .min_w_0()
                .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                .items_center()
                .gap(px(4.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(fill)
                .border_1()
                .border_color(border)
                .type_role(TypeRole::SMALL, cx)
                .child(if is_video_fallback {
                    tinted_icon(
                        "notice-warning",
                        13.0,
                        roles.warning(),
                        roles.warning(),
                        window,
                        cx,
                    )
                } else {
                    theme_icon(att.kind.icon(), 13.0, true, window, cx)
                })
                .child(
                    div()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(SharedString::from(att.label.clone())),
                ),
            6.0,
            2.0,
            cx,
        )
        .child(chip_remove_button(&att.label, window, cx).on_click(
            move |_: &ClickEvent, window, cx| {
                let _ = panel.update(cx, |panel, cx| {
                    panel.remove_context_attachment(att_id, window, cx);
                });
            },
        ));
        with_tooltip(chip, Some(tooltip)).into_any_element()
    }

    fn render_budget_bar(
        &self,
        thread: Option<&OpenThreadView>,
        budget: ContextBudget,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if budget.window_tokens == 0 {
            return None;
        }
        let roles = active_theme(cx).roles;
        let percent = (budget.fill_ratio * 100.0).round() as i64;
        let mut summary_args = FluentArgs::new();
        summary_args.set("used", token_text(budget.total_used_tokens as i64));
        summary_args.set("window", token_text(budget.window_tokens as i64));
        summary_args.set("percent", percent);
        let summary = tr_fmt_cx(cx, "agent-budget-summary", &summary_args);

        let mut tip_args = FluentArgs::new();
        tip_args.set("system", token_text(budget.system_tools_tokens as i64));
        tip_args.set(
            "conversation",
            token_text(budget.conversation_tokens as i64),
        );
        tip_args.set("attached", token_text(budget.attached_tokens as i64));
        tip_args.set("remaining", token_text(budget.remaining_tokens as i64));
        let tooltip = tr_fmt_cx(cx, "agent-budget-tooltip", &tip_args);

        let (conv_colour, text_colour) = match budget.level {
            BudgetLevel::Normal => (roles.accent(), roles.muted()),
            BudgetLevel::Warning => (roles.warning(), roles.warning()),
            BudgetLevel::Critical => (roles.danger(), roles.danger()),
        };
        let can_compact = budget.show_compact
            && thread.is_some_and(|t| !t.external && !t.running && !t.compacting);
        let panel_compact = self.panel.clone();

        let segmented_track = flow_row(cx)
            .id("agentBudgetTrack")
            .flex_1()
            .min_w(px(64.0))
            .h(px(5.0))
            .rounded(px(2.5))
            .overflow_hidden()
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .when(budget.system_fraction > 0.001, |d| {
                d.child(
                    div()
                        .h_full()
                        .w(relative(budget.system_fraction))
                        .bg(colour_to_rgba(roles.muted())),
                )
            })
            .when(budget.conversation_fraction > 0.001, |d| {
                d.child(
                    div()
                        .h_full()
                        .w(relative(budget.conversation_fraction))
                        .bg(colour_to_rgba(conv_colour)),
                )
            })
            .when(budget.attached_fraction > 0.001, |d| {
                d.child(
                    div()
                        .h_full()
                        .w(relative(budget.attached_fraction))
                        .bg(colour_to_rgba(roles.warning())),
                )
            });

        let row = flow_row(cx)
            .id("agentContextBudgetBar")
            .w_full()
            .items_center()
            .gap(px(6.0))
            .type_role(TypeRole::SMALL, cx)
            .child(with_tooltip(segmented_track, Some(tooltip.clone())))
            .when(budget.level != BudgetLevel::Normal, |d| {
                let icon_colour = if budget.level == BudgetLevel::Critical {
                    roles.danger()
                } else {
                    roles.warning()
                };
                d.child(tinted_icon(
                    "notice-warning",
                    12.0,
                    icon_colour,
                    icon_colour,
                    window,
                    cx,
                ))
            })
            .child(with_tooltip(
                div()
                    .id("agentBudgetLabel")
                    .flex_none()
                    .font_features(tnum())
                    .whitespace_nowrap()
                    .text_color(colour_to_rgba(text_colour))
                    .child(summary),
                Some(tooltip),
            ))
            .when(can_compact, |d| {
                d.child(with_tooltip(
                    div().id("agentBudgetCompactWrap").child(
                        Button::new("agentBudgetCompact", tr_cx(cx, "agent-budget-compact"))
                            .icon("compact")
                            .flat()
                            .on_click(move |_: &ClickEvent, _, cx| {
                                let _ = panel_compact.update(cx, |panel, cx| {
                                    panel.controller.compact("");
                                    cx.notify();
                                });
                            }),
                    ),
                    Some(tr_cx(cx, "agent-budget-compact-tooltip")),
                ))
            });

        Some(row.into_any_element())
    }

    fn render_queue_strip(
        &self,
        queued: &[QueuedMessage],
        running: bool,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if queued.is_empty() {
            return None;
        }
        let roles = active_theme(cx).roles;
        let mut header_args = FluentArgs::new();
        header_args.set("count", queued.len() as i64);
        let panel_clear = self.panel.clone();

        let mut container = div()
            .id("agentQueueStrip")
            .w_full()
            .mb(px(6.0))
            .p(px(6.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .rounded(px(AGENT_COMPOSER_RADIUS_PX))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .type_role(TypeRole::SMALL, cx)
            .child(
                flow_row(cx)
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .child(
                        flow_row(cx)
                            .items_center()
                            .gap(px(4.0))
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(theme_icon("history", 13.0, true, window, cx))
                            .child(div().font_weight(FontWeight::MEDIUM).child(tr_fmt_cx(
                                cx,
                                "agent-queue-header",
                                &header_args,
                            ))),
                    )
                    .when(queued.len() > 1, |d| {
                        d.child(
                            Button::new("agentQueueClearAll", tr_cx(cx, "agent-queue-clear-all"))
                                .flat()
                                .on_click(move |_: &ClickEvent, _, cx| {
                                    let _ = panel_clear.update(cx, |panel, cx| {
                                        panel.clear_queued_messages(cx);
                                    });
                                }),
                        )
                    }),
            );

        let total = queued.len();
        for (idx, msg) in queued.iter().enumerate() {
            let msg_id = msg.id;
            let panel_steer = self.panel.clone();
            let panel_up = self.panel.clone();
            let panel_down = self.panel.clone();
            let panel_edit = self.panel.clone();
            let panel_remove = self.panel.clone();
            let att_badge = (!msg.attachments.is_empty()).then(|| {
                let mut args = FluentArgs::new();
                args.set("count", msg.attachments.len() as i64);
                div()
                    .flex_none()
                    .px(px(4.0))
                    .h(px(16.0))
                    .flex()
                    .items_center()
                    .rounded(px(3.0))
                    .bg(colour_to_rgba(roles.panel()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(tr_fmt_cx(cx, "agent-queue-attachments", &args))
            });

            let row = flow_row(cx)
                .id(("agentQueueItem", msg_id as usize))
                .w_full()
                .min_h(px(24.0))
                .px(px(6.0))
                .py(px(2.0))
                .items_center()
                .gap(px(4.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.panel()))
                .border_1()
                .border_color(colour_to_rgba(roles.line()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_color(colour_to_rgba(roles.text()))
                        .child(SharedString::from(msg.text.clone())),
                )
                .children(att_badge)
                .child(
                    Button::new(
                        ("agentQueueSteer", msg_id as usize),
                        tr_cx(cx, "agent-steer-now"),
                    )
                    .flat()
                    .disabled(!running)
                    .on_click(move |_: &ClickEvent, _, cx| {
                        let _ = panel_steer.update(cx, |panel, cx| {
                            panel.steer_queued_message(msg_id, cx);
                        });
                    }),
                )
                .child(
                    ToolButton::new(
                        ("agentQueueUp", msg_id as usize),
                        "chevron-up",
                        tr_cx(cx, "agent-queue-move-up"),
                    )
                    .disabled(idx == 0)
                    .on_click(move |_: &ClickEvent, _, cx| {
                        let _ = panel_up.update(cx, |panel, cx| {
                            panel.reorder_queued_message(msg_id, idx.saturating_sub(1), cx);
                        });
                    }),
                )
                .child(
                    ToolButton::new(
                        ("agentQueueDown", msg_id as usize),
                        "chevron-down",
                        tr_cx(cx, "agent-queue-move-down"),
                    )
                    .disabled(idx + 1 >= total)
                    .on_click(move |_: &ClickEvent, _, cx| {
                        let _ = panel_down.update(cx, |panel, cx| {
                            panel.reorder_queued_message(msg_id, idx + 1, cx);
                        });
                    }),
                )
                .child(
                    ToolButton::new(
                        ("agentQueueEdit", msg_id as usize),
                        "edit",
                        tr_cx(cx, "agent-edit"),
                    )
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_edit.update(cx, |panel, cx| {
                            panel.edit_queued_message(msg_id, window, cx);
                        });
                    }),
                )
                .child(
                    ToolButton::new(
                        ("agentQueueRemove", msg_id as usize),
                        "clear",
                        tr_cx(cx, "agent-remove-8cc8aa74"),
                    )
                    .on_click(move |_: &ClickEvent, _, cx| {
                        let _ = panel_remove.update(cx, |panel, cx| {
                            panel.remove_queued_message(msg_id, cx);
                        });
                    }),
                );
            container = container.child(row);
        }
        Some(container.into_any_element())
    }
}

impl Render for ComposerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count.set(self.render_count.get() + 1);
        let roles = active_theme(cx).roles;
        let colours = ControlColours::active(cx);
        let ready = self.controller.ready();
        let open_thread = self.controller.thread();
        let mode = open_thread
            .as_ref()
            .map(|t| t.mode.clone())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "auto".to_owned());
        let workflow_mode = open_thread
            .as_ref()
            .map(|t| t.workflow_mode)
            .unwrap_or(WorkflowMode::Edit);
        let attached = open_thread
            .as_ref()
            .map(|t| t.attached.clone())
            .unwrap_or_default();
        let queued_messages = open_thread
            .as_ref()
            .map(|t| t.queued_messages.clone())
            .unwrap_or_default();
        let (shown_chips, hidden_chips) = visible_file_chips(&attached);

        let active_title = self.controller.active_title();
        let show_chips =
            !active_title.is_empty() || !attached.is_empty() || !self.attachments.is_empty();
        let mut chips_row = flow_row(cx).flex_wrap().gap(px(4.0));
        if !active_title.is_empty() {
            let note = (attached.is_empty() && self.attachments.is_empty())
                .then(|| tr_cx(cx, "agent-active-tab"));
            chips_row = chips_row.child(file_chip(
                "agentActiveTab",
                active_title,
                note,
                true,
                window,
                cx,
            ));
        }
        for chip in shown_chips {
            let doc_id = chip.id;
            let panel = self.panel.clone();
            chips_row = chips_row.child(
                padded(
                    file_chip(
                        ("agentChip", doc_id as usize),
                        chip.title.clone(),
                        None,
                        false,
                        window,
                        cx,
                    ),
                    6.0,
                    2.0,
                    cx,
                )
                .child(chip_remove_button(&chip.title, window, cx).on_click(
                    move |_: &ClickEvent, window, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.detach_document(doc_id, window, cx);
                        });
                    },
                )),
            );
        }
        for att in self.attachments.iter().take(MAX_VISIBLE_CONTEXT_CHIPS) {
            chips_row = chips_row.child(self.render_context_chip(att, window, cx));
        }
        let extra_context_chips = self
            .attachments
            .len()
            .saturating_sub(MAX_VISIBLE_CONTEXT_CHIPS);
        let total_hidden = hidden_chips + extra_context_chips;
        if total_hidden > 0 {
            let mut args = FluentArgs::new();
            args.set("count", total_hidden as i64);
            let panel = self.panel.clone();
            chips_row = chips_row.child(
                flow_row(cx)
                    .id("agentMoreFiles")
                    .role(accesskit::Role::Button)
                    .aria_label(tr_fmt_cx(cx, "agent-more-attached-file-s", &args))
                    .h(px(ThemeMetrics::SMALL_CONTROL_HEIGHT))
                    .px(px(6.0))
                    .items_center()
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .type_role(TypeRole::SMALL, cx)
                    .cursor_pointer()
                    .child(tr_fmt_cx(cx, "agent-more", &args))
                    .on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel.update(cx, |panel, cx| {
                            panel.open_attach_menu(false, window, cx);
                        });
                    }),
            );
        }

        let budget = self.current_budget(cx);
        let budget_bar = ready
            .then(|| self.render_budget_bar(open_thread.as_ref(), budget, window, cx))
            .flatten();

        let composer_focus = self.composer.read(cx).focus_handle(cx);
        let composer_menu = TextMenu::new(&self.composer, window, cx);
        let composer_focused = composer_focus.is_focused(window) && !composer_menu.is_open(cx);
        let composer_border = if composer_focused {
            colour_to_rgba(roles.accent())
        } else {
            colour_to_rgba(colours.field_border())
        };
        let running = open_thread.as_ref().is_some_and(|t| t.running);
        let has_content = ready
            && (!self.composer.read(cx).value().trim().is_empty() || !self.attachments.is_empty());
        let stops = running && !has_content;
        let send_enabled = running || has_content;
        let composer_ink = if ready {
            roles.text()
        } else {
            roles.disabled()
        };
        let effective_placeholder = if ready && running {
            tr_cx(cx, "agent-composer-running-placeholder")
        } else {
            self.placeholder.clone()
        };
        let shows_hint = self.composer.read(cx).value().is_empty();
        let hint = shows_hint.then(|| {
            let ink = if ready {
                roles.muted()
            } else {
                roles.disabled()
            };
            div()
                .px(px(COMPOSER_TEXT_INSET))
                .text_size(px(BODY_TEXT))
                .line_height(COMPOSER_LINE_HEIGHT)
                .text_color(colour_to_rgba(ink))
                .child(effective_placeholder.clone())
        });
        let composer_field = Textarea::new(&self.composer)
            .small()
            .appearance(false)
            .disabled(!ready)
            .aria_label(tr_cx(cx, "agent-message"))
            .aria_description(effective_placeholder)
            .when(shows_hint, |field| field.h(relative(1.0)).items_start())
            .px(px(0.0))
            .py(px(0.0))
            .text_size(px(BODY_TEXT))
            .selection_colors(
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.on_accent()),
            )
            .text_color(colour_to_rgba(composer_ink));

        let panel_send = self.panel.clone();
        let panel_steer = self.panel.clone();
        let send_controls: AnyElement = if running && has_content {
            flow_row(cx)
                .items_center()
                .gap(px(4.0))
                .child(
                    Button::new("agentSteerSend", tr_cx(cx, "agent-steer-send"))
                        .flat()
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let _ = panel_steer.update(cx, |panel, cx| {
                                panel.send_composer_with_mode(QueuedMessageMode::Steer, window, cx);
                            });
                        }),
                )
                .child(
                    ToolButton::new("agentQueueSend", "ai-send", tr_cx(cx, "agent-queue-send"))
                        .fill(ToolFill::Accent)
                        .on_click(move |_: &ClickEvent, window, cx| {
                            let _ = panel_send.update(cx, |panel, cx| {
                                panel.send_composer_with_mode(QueuedMessageMode::Queue, window, cx);
                            });
                        }),
                )
                .into_any_element()
        } else {
            let send = if stops {
                ToolButton::new("agentStop", "media-stop", tr_cx(cx, "agent-stop"))
                    .fill(ToolFill::Raised)
            } else {
                ToolButton::new("agentSend", "ai-send", tr_cx(cx, "agent-send"))
                    .fill(ToolFill::Accent)
            };
            send.disabled(!send_enabled)
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = panel_send.update(cx, |panel, cx| {
                        if stops {
                            panel.controller.stop();
                            cx.notify();
                        } else {
                            panel.send_composer(window, cx);
                        }
                    });
                })
                .into_any_element()
        };

        let mode_ink = if !ready {
            colour_to_rgba(roles.disabled())
        } else if mode == "full" {
            colour_to_rgba(roles.danger())
        } else {
            colour_to_rgba(roles.text())
        };
        let base_model_label = open_thread
            .as_ref()
            .map(|t| t.model_text.clone())
            .filter(|m| !m.is_empty())
            .or_else(|| {
                let default = self.controller.default_model_text();
                (!default.is_empty()).then_some(default)
            });
        let model_label = match base_model_label {
            Some(name) => {
                if let Some(thread) = open_thread.as_ref()
                    && thread.supports_reasoning_effort
                {
                    let mut args = FluentArgs::new();
                    args.set("model", name);
                    args.set(
                        "effort",
                        tr_cx(cx, reasoning_effort_label_id(thread.reasoning_effort)).to_string(),
                    );
                    tr_fmt_cx(cx, "agent-model-with-effort", &args)
                } else {
                    SharedString::from(name)
                }
            }
            None => tr_cx(cx, "agent-choose-a-model"),
        };

        let panel_attach = self.panel.clone();
        let panel_workflow = self.panel.clone();
        let panel_model = self.panel.clone();
        let panel_mode = self.panel.clone();
        let workflow_label = tr_cx(cx, workflow_mode_name_id(workflow_mode));
        let button_row = flow_row(cx)
            .flex_wrap()
            .items_center()
            .gap(px(4.0))
            .child(
                ToolButton::new("agentAttach", "attach", tr_cx(cx, "agent-add-context"))
                    .disabled(!ready)
                    .on_click(move |_: &ClickEvent, _, cx| {
                        let _ = panel_attach.update(cx, |panel, cx| {
                            panel.open_mention_popover(cx);
                        });
                    }),
            )
            .child(
                with_tooltip(
                    chooser_button(
                        "agentWorkflowModeButton",
                        workflow_label.clone(),
                        colour_to_rgba(composer_ink),
                        window,
                        cx,
                    )
                    .aria_label(tr_cx(cx, "agent-workflow-mode"))
                    .aria_description(workflow_label),
                    Some(tr_cx(cx, "agent-workflow-mode")),
                )
                .child(track_bounds(&self.anchors, |a| &a.workflow_mode))
                .when(ready, |d| {
                    d.on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_workflow.update(cx, |panel, cx| {
                            panel.open_workflow_mode_menu(window, cx);
                        });
                    })
                }),
            )
            .child(
                with_tooltip(
                    chooser_button(
                        "agentModelButton",
                        model_label.clone(),
                        colour_to_rgba(composer_ink),
                        window,
                        cx,
                    )
                    .aria_label(tr_cx(cx, "agent-model"))
                    .aria_description(model_label),
                    Some(tr_cx(cx, "agent-model")),
                )
                .child(track_bounds(&self.anchors, |a| &a.model))
                .when(ready, |d| {
                    d.on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_model.update(cx, |panel, cx| {
                            panel.open_model_picker(window, cx);
                        });
                    })
                }),
            )
            .child(
                chooser_button(
                    "agentModeButton",
                    tr_cx(cx, mode_name_id(&mode)),
                    mode_ink,
                    window,
                    cx,
                )
                .child(track_bounds(&self.anchors, |a| &a.mode))
                .when(ready, |d| {
                    d.on_click(move |_: &ClickEvent, window, cx| {
                        let _ = panel_mode.update(cx, |panel, cx| {
                            panel.open_mode_menu(window, cx);
                        });
                    })
                }),
            )
            .child(
                div()
                    .map(|d| {
                        if program_direction(cx).is_rtl() {
                            d.mr_auto()
                        } else {
                            d.ml_auto()
                        }
                    })
                    .child(send_controls),
            );

        let mut composer = div()
            .id("agentComposer")
            .relative()
            .when(running || self.mention_popover.is_some(), |d| {
                d.key_context(hikari_shell::TAKES_ESCAPE_KEY_CONTEXT)
            })
            .children(hint)
            .child(
                div()
                    .when(shows_hint, |field| field.absolute().inset_0())
                    .child(composer_field),
            );
        if ready {
            composer = composer_menu.attach(composer, cx);
        }

        let panel_drop = self.panel.clone();
        let drop_zone = ready.then(|| {
            file_drop_area(window, cx, move |paths, _, cx| {
                let paths = paths.to_vec();
                let _ = panel_drop.update(cx, |panel, cx| {
                    panel.attach_dropped_paths(&paths, cx);
                });
            })
        });

        let queue_strip = ready
            .then(|| self.render_queue_strip(&queued_messages, running, window, cx))
            .flatten();

        let measured = Rc::clone(&self.measured_height);
        let measuring = Rc::clone(&self.measuring);
        div()
            .id("agentComposerWrapper")
            .relative()
            .w_full()
            .flex_none()
            .p(panel_padding_px())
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
            .children(queue_strip)
            .child(
                div()
                    .id("agentComposerBox")
                    .relative()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .p(px(8.0))
                    .rounded(px(AGENT_COMPOSER_RADIUS_PX))
                    .bg(colour_to_rgba(roles.field()))
                    .border_1()
                    .border_color(composer_border)
                    .when(
                        composer_focused && tab_focused(&composer_focus, window, cx),
                        |d| d.child(focus_outline(AGENT_COMPOSER_RADIUS_PX, 1.0, &colours)),
                    )
                    .child(track_bounds(&self.anchors, |a| &a.composer))
                    .when(show_chips, |d| d.child(chips_row))
                    .children(budget_bar)
                    .child(composer)
                    .child(button_row)
                    .children(drop_zone),
            )
    }
}
