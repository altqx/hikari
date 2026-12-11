use std::sync::Arc;

use gpui::{
    Context, Entity, EventEmitter, MouseButton, MouseDownEvent, Render, SharedString, Window,
    accesskit, div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_document::{LoadHandle, LoadPhase, LoadProgress};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_theme::ThemeMetrics;

use crate::adapters::I18nEntity;
use crate::theme_bridge::{active_theme, colour_to_rgba};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusAlignment {
    Left,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusSegment {
    pub id: String,
    pub text: SharedString,
    pub tooltip: Option<SharedString>,
    pub alignment: StatusAlignment,
}

pub type CancelCallback = Arc<dyn Fn() + Send + Sync>;

/// Active progress item displayed in the status bar's progress/cancel slot.
pub struct ProgressSlot {
    pub id: u64,
    pub label: SharedString,
    pub fraction: Option<f32>,
    pub cancellable: bool,
    pub cancelled: bool,
    on_cancel: Option<CancelCallback>,
    load_handle: Option<LoadHandle>,
}

impl ProgressSlot {
    pub fn new(
        id: u64,
        label: impl Into<SharedString>,
        fraction: Option<f32>,
        on_cancel: Option<CancelCallback>,
    ) -> Self {
        Self {
            id,
            label: label.into(),
            fraction: fraction.map(|f| f.clamp(0.0, 1.0)),
            cancellable: on_cancel.is_some(),
            cancelled: false,
            on_cancel,
            load_handle: None,
        }
    }

    /// Creates a progress/cancel slot directly wired to a `hikari-document` [`LoadHandle`].
    pub fn from_load_handle(id: u64, label: impl Into<SharedString>, handle: LoadHandle) -> Self {
        let cancel_handle = handle.clone();
        let progress = handle.progress();
        Self {
            id,
            label: label.into(),
            fraction: progress_fraction(progress),
            cancellable: true,
            cancelled: handle.is_cancelled(),
            on_cancel: Some(Arc::new(move || cancel_handle.cancel())),
            load_handle: Some(handle),
        }
    }

    pub fn cancel(&mut self) -> bool {
        if !self.cancellable || self.cancelled {
            return false;
        }
        self.cancelled = true;
        if let Some(cb) = &self.on_cancel {
            cb();
        }
        true
    }

    /// Polls the attached [`LoadHandle`] and returns true if the fraction or terminal phase changed.
    pub fn sync_load_handle(&mut self) -> Option<LoadPhase> {
        let handle = self.load_handle.as_ref()?;
        let prog = handle.progress();
        self.fraction = progress_fraction(prog);
        self.cancelled = handle.is_cancelled();
        Some(prog.phase)
    }
}

fn progress_fraction(progress: LoadProgress) -> Option<f32> {
    if progress.total_bytes == 0 && !matches!(progress.phase, LoadPhase::Done) {
        None
    } else {
        Some(progress.fraction().clamp(0.0, 1.0))
    }
}

/// Formats localized selection count using `status-bar.ftl` message IDs.
pub fn format_selection_status(i18n: &I18n, selected: usize, hidden: usize) -> String {
    if selected == 0 {
        return String::new();
    }
    let mut out = if selected == 1 {
        i18n.get("status-bar-1-line-selected").into_owned()
    } else {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(selected as i64));
        i18n.format("status-bar-lines-selected", &args)
    };
    if hidden > 0 {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(hidden as i64));
        out.push(' ');
        out.push_str(&i18n.format("status-bar-hidden", &args));
    }
    out
}

pub fn format_plugins_busy(i18n: &I18n, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", FluentValue::from(count as i64));
    i18n.format("status-bar-plugin-s-working", &args)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusBarEvent {
    ProgressCancelled(u64),
}

/// Bottom status bar host with left/right segments and a cancellable progress slot.
pub struct StatusBarHost {
    i18n: Entity<I18nEntity>,
    segments: Vec<StatusSegment>,
    progress: Option<ProgressSlot>,
    next_progress_id: u64,
    cached_i18n_gen: u64,
    cached_stop_label: SharedString,
}

impl EventEmitter<StatusBarEvent> for StatusBarHost {}

impl StatusBarHost {
    pub fn new(i18n: Entity<I18nEntity>) -> Self {
        Self {
            i18n,
            segments: Vec::new(),
            progress: None,
            next_progress_id: 1,
            cached_i18n_gen: 0,
            cached_stop_label: SharedString::default(),
        }
    }

    pub fn segments(&self) -> &[StatusSegment] {
        &self.segments
    }

    pub fn set_segment(
        &mut self,
        id: impl Into<String>,
        text: impl Into<SharedString>,
        tooltip: Option<SharedString>,
        alignment: StatusAlignment,
        cx: &mut Context<Self>,
    ) {
        let id = id.into();
        let text = text.into();
        if let Some(existing) = self.segments.iter_mut().find(|s| s.id == id) {
            if existing.text == text
                && existing.tooltip == tooltip
                && existing.alignment == alignment
            {
                return;
            }
            existing.text = text;
            existing.tooltip = tooltip;
            existing.alignment = alignment;
        } else {
            self.segments.push(StatusSegment {
                id,
                text,
                tooltip,
                alignment,
            });
        }
        cx.notify();
    }

    pub fn remove_segment(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        let before = self.segments.len();
        self.segments.retain(|s| s.id != id);
        let removed = self.segments.len() != before;
        if removed {
            cx.notify();
        }
        removed
    }

    pub fn start_progress(
        &mut self,
        label: impl Into<SharedString>,
        fraction: Option<f32>,
        on_cancel: Option<CancelCallback>,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_progress_id;
        self.next_progress_id += 1;
        self.progress = Some(ProgressSlot::new(id, label, fraction, on_cancel));
        cx.notify();
        id
    }

    pub fn attach_load_progress(
        &mut self,
        label: impl Into<SharedString>,
        handle: LoadHandle,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.next_progress_id;
        self.next_progress_id += 1;
        self.progress = Some(ProgressSlot::from_load_handle(id, label, handle));
        cx.notify();
        id
    }

    pub fn update_progress(
        &mut self,
        id: u64,
        fraction: Option<f32>,
        label: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.progress.as_mut() else {
            return;
        };
        if slot.id != id {
            return;
        }
        slot.fraction = fraction.map(|f| f.clamp(0.0, 1.0));
        if let Some(lbl) = label {
            slot.label = lbl;
        }
        cx.notify();
    }

    pub fn sync_load_progress(&mut self, cx: &mut Context<Self>) {
        let clear = if let Some(slot) = self.progress.as_mut() {
            match slot.sync_load_handle() {
                Some(LoadPhase::Done | LoadPhase::Cancelled | LoadPhase::Failed) => true,
                Some(_) => {
                    cx.notify();
                    false
                }
                None => false,
            }
        } else {
            false
        };
        if clear {
            self.progress = None;
            cx.notify();
        }
    }

    pub fn clear_progress(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.progress.as_ref().is_some_and(|p| p.id == id) {
            self.progress = None;
            cx.notify();
        }
    }

    pub fn progress(&self) -> Option<&ProgressSlot> {
        self.progress.as_ref()
    }

    pub fn cancel_active_progress(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(slot) = self.progress.as_mut() else {
            return false;
        };
        let id = slot.id;
        if slot.cancel() {
            cx.emit(StatusBarEvent::ProgressCancelled(id));
            cx.notify();
            true
        } else {
            false
        }
    }
}

impl Render for StatusBarHost {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let control = colour_to_rgba(roles.control());
        let hover_bg = colour_to_rgba(roles.hover());
        let radius = px(ThemeMetrics::RADIUS);

        let mut left = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[2]));
        let mut right = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(ThemeMetrics::SPACING[2]));

        for (idx, seg) in self.segments.iter().enumerate() {
            let item = div()
                .id(("hikari-status-seg", idx))
                .a11y_static_text(seg.text.clone())
                .text_color(muted)
                .child(seg.text.clone());
            match seg.alignment {
                StatusAlignment::Left => left = left.child(item),
                StatusAlignment::Right => right = right.child(item),
            }
        }

        if let Some(slot) = &self.progress {
            let i18n_gen = self.i18n.read(cx).generation();
            if self.cached_i18n_gen != i18n_gen {
                self.cached_stop_label =
                    SharedString::from(self.i18n.read(cx).get("status-bar-stop").into_owned());
                self.cached_i18n_gen = i18n_gen;
            }
            let stop_label = self.cached_stop_label.clone();
            let fill_px = px(slot.fraction.unwrap_or(0.35) * 96.0);
            let mut bar_track = div()
                .id("hikari-status-progress")
                .role(accesskit::Role::ProgressIndicator)
                .aria_label(slot.label.clone())
                .aria_min_numeric_value(0.0)
                .aria_max_numeric_value(1.0)
                .w(px(96.0))
                .h(px(6.0))
                .rounded(px(3.0))
                .bg(control)
                .overflow_hidden()
                .child(div().h_full().w(fill_px).bg(accent));
            if let Some(frac) = slot.fraction {
                bar_track = bar_track.aria_numeric_value(f64::from(frac));
            }
            let mut progress_box = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(ThemeMetrics::SPACING[1]))
                .child(div().text_color(text).child(slot.label.clone()))
                .child(bar_track);
            if slot.cancellable && !slot.cancelled {
                progress_box = progress_box.child(
                    div()
                        .id("hikari-status-stop")
                        .a11y_button(stop_label.clone())
                        .px(px(ThemeMetrics::SPACING[1]))
                        .rounded(radius)
                        .border_1()
                        .border_color(border)
                        .text_color(text)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover_bg))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                this.cancel_active_progress(cx);
                            }),
                        )
                        .child(stop_label),
                );
            }
            left = left.child(progress_box);
        }

        div()
            .id("hikari-status-bar")
            .role(accesskit::Role::Status)
            .aria_label("Status bar")
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .h(px(ThemeMetrics::STATUS_BAR_HEIGHT))
            .w_full()
            .px(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .border_t_1()
            .border_color(border)
            .text_color(text)
            .child(left)
            .child(right)
    }
}
