use gpui::{App, Context, IntoElement, SharedString, Window, div, prelude::*, px};
use hikari_ai::features::AiFeatures;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, theme_icon};
use hikari_shell::{active_theme, colour_to_rgba, panel_padding_px};

use super::timeline::TimelineView;
use crate::direction::flow_row;
use crate::{tr_cx, tr_fmt_cx};

const BYTES_PER_MB: u64 = 1_000_000;

/// How the last download of the AI component ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum ComponentResult {
    #[default]
    None,
    Ready,
    Failed,
}

#[derive(Debug, Default)]
pub(super) struct ComponentDownload {
    pub(super) active: bool,
    pub(super) result: ComponentResult,
}

impl ComponentDownload {
    pub(super) fn new(features: &AiFeatures) -> Self {
        Self {
            active: features.installing(),
            result: ComponentResult::None,
        }
    }

    pub(super) fn follow(&mut self, features: &AiFeatures) {
        let active = features.installing();
        if self.active && !active {
            self.result = if features.component_activity().install_error().is_some() {
                ComponentResult::Failed
            } else if features
                .component_snapshot()
                .is_some_and(|component| component.installed)
            {
                ComponentResult::Ready
            } else {
                ComponentResult::None
            };
        }
        self.active = active;
    }

    pub(super) fn start(&mut self, features: &AiFeatures) {
        self.result = ComponentResult::None;
        self.active = true;
        features.request_install();
    }
}

pub(super) fn progress_text(features: &AiFeatures, cx: &App) -> SharedString {
    let activity = features.component_activity();
    let (received, total) = activity.progress();
    let size = if total > 0 {
        total
    } else {
        activity.install_size()
    };
    let megabytes = |bytes: u64| (bytes + BYTES_PER_MB / 2) / BYTES_PER_MB;
    let mut args = FluentArgs::new();
    args.set("arg1", megabytes(received));
    args.set("arg2", megabytes(size));
    tr_fmt_cx(cx, "agent-getting-the-ai-component-of", &args)
}

impl TimelineView {
    pub(super) fn get_component(&mut self, cx: &mut Context<Self>) {
        self.download.start(self.controller.features());
        cx.notify();
    }

    pub(super) fn render_component_strip(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let features = self.controller.features();
        let active = self.download.active;
        let failed = !active && features.component_activity().install_error().is_some();
        if !active && !failed {
            return None;
        }
        let text = if failed {
            tr_cx(cx, "agent-the-ai-component-didn-t")
        } else {
            progress_text(features, cx)
        };
        let icon = if failed {
            "notice-error"
        } else {
            "notice-info"
        };
        Some(
            notice_strip("agentComponentStrip", icon, text, window, cx).when(failed, |strip| {
                strip.child(
                    Button::new("agentComponentRetry", tr_cx(cx, "agent-retry"))
                        .on_click(cx.listener(|this, _, _, cx| this.get_component(cx))),
                )
            }),
        )
    }
}

pub(super) fn notice_strip(
    id: &'static str,
    icon: &str,
    text: SharedString,
    window: &Window,
    cx: &App,
) -> gpui::Stateful<gpui::Div> {
    flow_row(cx)
        .id(id)
        .flex_none()
        .m(panel_padding_px())
        .items_center()
        .gap(px(8.0))
        .child(theme_icon(icon, 14.0, true, window, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_color(colour_to_rgba(active_theme(cx).roles.muted()))
                .child(text),
        )
}
