use gpui::{
    App, Context, Entity, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div,
    px, relative,
};
use hikari_ai::inline_controller::{InlineAiController, InlineNotice, InlineProgress};
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{Button, ToolButton};
use hikari_shell::{
    I18nHandle, LocaleChanged, LogSeverity, active_theme, colour_to_rgba, log_line, show_panel,
};
use hikari_theme::ThemeMetrics;

use crate::inline_ui::{InlineAiLayer, InlineRunState, format_inline_notice, open_ai_settings};
use crate::widgets::{ICON_PX, icon};
use crate::{tr_cx, tr_fmt_cx};

const SMALL_TEXT: f32 = 12.0;
const RUN_LINE_HEIGHT: f32 = 2.0;
const LOG_PANEL: &str = "Log";

fn ended_translation(run: &InlineRunState) -> Option<&InlineNotice> {
    let InlineRunState {
        progress, notice, ..
    } = run;
    (progress.action == "translate" && !progress.running && !notice.is_empty()).then_some(notice)
}

fn has_failed(notice: &InlineNotice) -> bool {
    !notice.failed.is_empty() || notice.end == "noModel" || notice.end == "dailyCap"
}

fn failure_text(notice: &InlineNotice, cx: &App) -> String {
    format!(
        "{} {}",
        tr_cx(cx, "translation-ai-translation-stopped"),
        format_inline_notice(notice, cx)
    )
}

/// Tells the Log once about each AI translation that failed.
#[derive(Default)]
pub(crate) struct TranslationFailures {
    is_told: bool,
}

impl TranslationFailures {
    pub(crate) fn follow(&mut self, run: &InlineRunState, cx: &mut App) {
        let failed = ended_translation(run).filter(|notice| has_failed(notice));
        let was_told = std::mem::replace(&mut self.is_told, failed.is_some());
        if let Some(notice) = failed.filter(|_| !was_told) {
            let title = tr_cx(cx, "translation-ai-translation");
            let text = failure_text(notice, cx);
            log_line(cx, LogSeverity::Warning, title, text);
        }
    }
}

/// An AI translation's progress and result over the original text, as `TranslationRunState.qml`.
pub(crate) struct TranslationRunView {
    controller: InlineAiController,
    layer: Entity<InlineAiLayer>,
    _subs: Vec<Subscription>,
}

impl TranslationRunView {
    pub(crate) fn new(layer: Entity<InlineAiLayer>, cx: &mut Context<Self>) -> Self {
        let mut subs = Vec::new();
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            subs.push(cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        }
        subs.push(cx.observe(&layer, |_, _, cx| cx.notify()));
        Self {
            controller: layer.read(cx).controller().clone(),
            layer,
            _subs: subs,
        }
    }

    fn render_running(&self, progress: &InlineProgress, cx: &App) -> gpui::Div {
        let roles = active_theme(cx).roles;
        let mut args = FluentArgs::new();
        args.set("count", progress.total as i64);
        args.set("arg1", progress.done as i64);
        let fraction = (progress.done as f32 / progress.total.max(1) as f32).clamp(0.0, 1.0);
        let controller = self.controller.clone();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(ThemeMetrics::HEADER_HEIGHT))
                    .mx(px(8.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(SMALL_TEXT))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(tr_fmt_cx(cx, "translation-ai-translation-of-line-s", &args)),
                    )
                    .child(
                        Button::new("translationRunStop", tr_cx(cx, "inline-ai-stop"))
                            .flat()
                            .on_click(move |_, _, _| controller.stop()),
                    ),
            )
            .child(
                div()
                    .mb(px(4.0))
                    .h(px(RUN_LINE_HEIGHT))
                    .bg(colour_to_rgba(roles.line()))
                    .child(
                        div()
                            .h_full()
                            .w(relative(fraction))
                            .bg(colour_to_rgba(roles.accent())),
                    ),
            )
    }

    fn render_ended(&self, notice: &InlineNotice, window: &Window, cx: &App) -> gpui::Div {
        let roles = active_theme(cx).roles;
        let failed = has_failed(notice);
        let (role, ink) = if failed {
            ("notice-error", roles.danger())
        } else if notice.warns() {
            ("notice-warning", roles.warning())
        } else {
            ("notice-info", roles.muted())
        };
        let text = if failed {
            failure_text(notice, cx)
        } else {
            format_inline_notice(notice, cx)
        };
        let controller = self.controller.clone();
        let mut row = div()
            .mx(px(8.0))
            .my(px(4.0))
            .flex()
            .items_start()
            .gap(px(8.0))
            .child(
                div()
                    .mt(px(4.0))
                    .child(icon(role, ICON_PX, ink, ink, window, cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .self_center()
                    .child(SharedString::from(text)),
            );
        if failed {
            row = row
                .child(
                    Button::new(
                        "translationRunProviders",
                        tr_cx(cx, "translation-providers"),
                    )
                    .flat()
                    .on_click(|_, window, cx| open_ai_settings(Some(window), cx)),
                )
                .child(
                    Button::new("translationRunDetails", tr_cx(cx, "translation-details"))
                        .flat()
                        .on_click(|_, _, cx| {
                            show_panel(LOG_PANEL, cx);
                        }),
                );
        }
        row.child(
            ToolButton::new(
                "translationRunDismiss",
                "window-close",
                tr_cx(cx, "translation-dismiss"),
            )
            .on_click(move |_, _, _| controller.dismiss()),
        )
    }
}

impl Render for TranslationRunView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let run = self.layer.read(cx).run();
        let progress = &run.progress;
        let root = div().id("translationRunState").w_full().flex_none();
        if !self.controller.on() {
            root
        } else if progress.running && progress.action == "translate" {
            root.child(self.render_running(progress, cx))
        } else {
            root.children(
                ended_translation(&run).map(|notice| self.render_ended(notice, window, cx)),
            )
        }
    }
}
