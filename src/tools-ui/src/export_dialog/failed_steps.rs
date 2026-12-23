use gpui::{Context, FontWeight, IntoElement, Pixels, SharedString, Window, div, prelude::*, px};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_shell::controls::Button;
use hikari_shell::{
    LocaleDirectionExt as _, TypeRole, active_theme, colour_to_rgba, program_direction,
};
use hikari_tools::export_steps::{
    ExportStepOutcome, ExportStepProblem, ExportStepState, KARAOKE_TEMPLATE_STEP,
};

use super::ExportDialogView;
use super::report::titled_panel;
use crate::qt_controls::{icon, mono_font_family, role_px, text_width_at};

const ROW_HEIGHT: f32 = 22.0;
const ICON: f32 = 16.0;
const SCRIPT_ERROR_HEIGHT: f32 = 6.0 * ROW_HEIGHT;

fn with_count(key: &str, step: &ExportStepOutcome, i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(step.name.as_str()));
    args.set("count", FluentValue::from(step.lines as i64));
    i18n.format(key, &args)
}

pub(super) fn ran_name(step: &ExportStepOutcome, i18n: &I18n) -> String {
    match step.id == KARAOKE_TEMPLATE_STEP {
        true => with_count("export-line-s-made-eaeae06a", step, i18n),
        false => step.name.clone(),
    }
}

fn what_happened(step: &ExportStepOutcome, i18n: &I18n) -> String {
    let key = match (step.state, step.problem) {
        (ExportStepState::Done, _) if step.id == KARAOKE_TEMPLATE_STEP => {
            return with_count("export-line-s-made-b0728a30", step, i18n);
        }
        (ExportStepState::Done, _) => return with_count("export-line-s-changed", step, i18n),
        (ExportStepState::Skipped, _) => "export-skipped-its-script-isn-t",
        (ExportStepState::NotRun, _) => "export-didn-t-run",
        (ExportStepState::Stopped, _) => "export-stopped",
        (_, ExportStepProblem::NoTimecodes) => "export-variable-needs-a-video-or",
        (_, ExportStepProblem::BadFrameRate) => "export-enter-frame-rates-above-0",
        (_, ExportStepProblem::Busy) => "export-a-macro-is-running-so",
        (_, ExportStepProblem::NotApplied) => "export-couldn-t-apply-the-script",
        _ if !step.error.is_empty() => return step.error.clone(),
        _ => "export-stopped-with-a-script-error",
    };
    i18n.get(key).into_owned()
}

impl ExportDialogView {
    fn failed_step(&self) -> Option<&ExportStepOutcome> {
        (self.before_export.outcome.iter()).find(|step| step.state == ExportStepState::Failed)
    }

    pub fn turn_off_failed_step_and_retry(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.failed_step().map(|step| step.id.clone()) else {
            return;
        };
        let steps = &self.before_export.steps;
        if let Some(at) = steps.iter().position(|step| step.on && step.id == id) {
            self.before_export.set_on(at, false);
            self.run_export(cx);
        }
    }

    pub(super) fn failed_steps_panel(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let failed = self.failed_step()?;
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let small = role_px(TypeRole::SMALL, cx);
        let (title, turn_off, not_written, unchanged) = crate::with_app_i18n(cx, |i18n| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(failed.name.as_str()));
            (
                i18n.format("export-not-saved-failed", &args),
                i18n.get("export-turn-it-off-and-export").into_owned(),
                i18n.get("export-write-the-file-didn-t").into_owned(),
                i18n.get("export-nothing-was-written-and-the").into_owned(),
            )
        });
        let turn_off = Button::new("beforeExportTurnOff", turn_off)
            .flat()
            .disabled(self.exporting())
            .on_click(cx.listener(|this, _, _, cx| this.turn_off_failed_step_and_retry(cx)));
        let names = (self.before_export.outcome.iter())
            .map(|step| {
                let name = step.name.clone().into();
                text_width_at(&name, FontWeight::NORMAL, small, window, cx)
            })
            .fold(px(0.0), Pixels::max)
            .ceil();
        let row = || {
            div()
                .min_h(px(ROW_HEIGHT))
                .px(px(12.0))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .gap(px(8.0))
                .text_size(small)
        };
        let rows: Vec<_> = (self.before_export.outcome.iter())
            .map(|step| {
                let sign = match step.state {
                    ExportStepState::Done => Some(("karaoke-check", roles.success())),
                    ExportStepState::Failed => Some(("notice-warning", roles.danger())),
                    _ => None,
                };
                let failed = step.state == ExportStepState::Failed;
                let ink = if failed {
                    roles.danger()
                } else {
                    roles.muted()
                };
                let text = crate::with_app_i18n(cx, |i18n| what_happened(step, i18n));
                row()
                    .child(
                        div()
                            .size(px(ICON))
                            .flex_none()
                            .children(sign.map(|(role, ink)| icon(role, ICON, ink))),
                    )
                    .child(div().w(names).flex_none().child(step.name.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "before-export-outcome-{}",
                                step.id
                            )))
                            .flex_1()
                            .min_w_0()
                            .max_h(px(SCRIPT_ERROR_HEIGHT))
                            .overflow_y_scroll()
                            .text_color(colour_to_rgba(ink))
                            .when(failed && !step.error.is_empty(), |text| {
                                text.font_family(mono_font_family(cx))
                            })
                            .child(text),
                    )
            })
            .collect();
        let muted = colour_to_rgba(roles.muted());
        Some(
            titled_panel(
                icon("notice-error", ICON, roles.danger()),
                title,
                turn_off,
                cx,
            )
            .children(rows)
            .child(
                row()
                    .text_color(muted)
                    .child(div().size(px(ICON)).flex_none())
                    .child(not_written),
            )
            .child(
                div()
                    .px(px(12.0))
                    .pt(px(4.0))
                    .pb(px(8.0))
                    .text_size(small)
                    .text_color(muted)
                    .child(unchanged),
            ),
        )
    }
}
