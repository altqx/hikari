use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AsyncApp, Context, Div, Entity, FocusHandle, FontWeight, ScrollHandle,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{Textarea, TextareaState};
use hikari_automation::{
    AutomationReset, AutomationResetOutcome, ReinstallPlan, ResetDate, automation_reset_due,
    reset_automation_folder,
};
use hikari_automation_ui::{AutomationRuntime, AutomationRuntimeHandle, PackageState};
use hikari_settings::UserFolder;
use hikari_shell::controls::{Button, FooterRole, ScrollBar};
use hikari_shell::{
    DialogContent, DialogWindowSpec, I18nHandle, LocaleDirectionExt as _, Modality, hotkey_id_of,
    hotkey_label, program_direction,
};
use hikari_theme::UiFont;

use super::dialog_window::{
    accept, body_text, default_button, footer, icon, icon_text_button, open_hosted, palette,
    spoken_text, tr, tr_args, tr_count,
};
use super::star_prompt::something_open;

const ID: &str = "automationReset";
const TEXT_WIDTH: f32 = 440.0;
const SCRIPTS_MAX_HEIGHT: f32 = 240.0;
const TEXT_AREA_INSET: f32 = 4.0;
const IDLE_CHECK: Duration = Duration::from_millis(250);
const RESET_ENV: &str = "HIKARISUB_AUTOMATION_RESET";

/// Resets the automation folder once if the release that built in the karaoke templater is the
/// first to start on it. Source builds leave it alone unless `HIKARISUB_AUTOMATION_RESET` is 1.
pub(crate) fn reset(folder: &UserFolder, version: &str) -> AutomationReset {
    let asked = std::env::var(RESET_ENV).is_ok_and(|value| value == "1");
    if !automation_reset_due(asked || !cfg!(debug_assertions), version) {
        return AutomationReset::default();
    }
    reset_automation_folder(folder.root(), ResetDate::today())
}

/// Tells the user about `reset` once nothing else is open.
pub(super) fn show_when_idle(reset: AutomationReset, cx: &mut App) {
    if !matches!(
        reset.outcome,
        AutomationResetOutcome::Moved | AutomationResetOutcome::Failed
    ) {
        return;
    }
    cx.spawn(async move |cx: &mut AsyncApp| {
        while cx.update(|cx| something_open(cx)) {
            cx.background_executor().timer(IDLE_CHECK).await;
        }
        cx.update(|cx| show(reset, cx));
    })
    .detach();
}

struct ResetNotice {
    reset: AutomationReset,
    plan: ReinstallPlan,
    runtime: Entity<AutomationRuntime>,
    reinstalling: bool,
    backup: Entity<TextareaState>,
    default: FocusHandle,
    scripts: ScrollHandle,
    _runtime: Subscription,
}

fn show(reset: AutomationReset, cx: &mut App) {
    let Some(runtime) = cx.try_global::<AutomationRuntimeHandle>() else {
        return;
    };
    let runtime = runtime.0.clone();
    let moved = reset.outcome == AutomationResetOutcome::Moved;
    let title = tr(
        cx,
        if moved {
            "automation-automation-folder-reset"
        } else {
            "automation-automation-folder-not-reset"
        },
    );
    open_hosted(ID, cx, move |window, cx| {
        let default = cx.focus_handle().tab_stop(true);
        let mut spec = DialogWindowSpec::new(ID, title);
        spec.modality = Modality::Window;
        spec.default_button = Some(default.clone());
        spec.on_enter = Some(Rc::new(|_, cx| accept(ID, cx)));
        let plan = if moved {
            runtime.read(cx).reinstall_plan(&reset.backup)
        } else {
            ReinstallPlan::default()
        };
        let path = reset.backup.display().to_string();
        let backup = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .default_value(path)
        });
        let view = cx.new(|cx| ResetNotice {
            _runtime: cx.observe(&runtime, |_, _, cx| cx.notify()),
            reset,
            plan,
            runtime,
            reinstalling: false,
            backup,
            default,
            scripts: ScrollHandle::new(),
        });
        (view, spec)
    });
}

fn heading(id: &str, cx: &App) -> Div {
    div().font_weight(FontWeight::BOLD).child(tr(cx, id))
}

fn command_name(symbol: &str, cx: &App) -> SharedString {
    let i18n = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.read(cx));
    let label = i18n.and_then(|i18n| hotkey_label(hotkey_id_of(symbol)?, i18n.runtime()));
    label.map_or_else(|| symbol.to_owned().into(), |name| name.into_owned().into())
}

impl ResetNotice {
    fn moved(&self) -> bool {
        self.reset.outcome == AutomationResetOutcome::Moved
    }

    fn reinstall(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.reinstalling, true) {
            return;
        }
        let scripts = self.plan.queued.clone();
        self.runtime
            .update(cx, |runtime, cx| runtime.reinstall_packages(scripts, cx));
        cx.notify();
    }

    fn render_script(
        &self,
        index: usize,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let p = palette(cx);
        let script = &self.plan.queued[index];
        let packages = self.runtime.read(cx).packages();
        let state = packages.state(&script.namespace);
        let failed = state == PackageState::Failed;
        let (glyph, colour, accent) = match state {
            PackageState::Installed | PackageState::Manual => {
                ("run-applied", p.raw_text, p.raw_accent)
            }
            PackageState::Failed => ("notice-error", p.raw_danger, p.raw_danger),
            _ => ("run-busy", p.raw_text, p.raw_accent),
        };
        let name = script.name.clone();
        let text = match (state, packages.failure(&script.namespace)) {
            (PackageState::Failed, Some(failure)) => tr_args(
                cx,
                "automation-text-5b9e02a8",
                &[("arg1", name), ("arg2", failure.reason.clone())],
            ),
            (PackageState::Installed | PackageState::Manual, _) => {
                tr_args(cx, "automation-is-installed", &[("arg1", name)])
            }
            _ => name.into(),
        };
        let namespace = script.namespace.clone();
        let runtime = self.runtime.clone();
        div()
            .flex_none()
            .mt(px(2.0))
            .flex()
            .flex_row_for(program_direction(cx))
            .items_start()
            .gap(px(6.0))
            .children(
                icon(glyph, 14.0, colour, accent, window, cx)
                    .map(|glyph| div().flex_none().mt(px(2.0)).child(glyph)),
            )
            .child(div().flex_1().min_w_0().child(text))
            .when(failed, |row| {
                row.child(
                    Button::new(
                        ("automationResetRetry", index),
                        tr(cx, "automation-try-again"),
                    )
                    .icon("refresh")
                    .on_click(move |_, _, cx| {
                        runtime.update(cx, |runtime, cx| runtime.install_package(&namespace, cx));
                    }),
                )
            })
    }

    fn script_list(&self, scripts: Vec<AnyElement>, cx: &App) -> Div {
        let overflows = self.scripts.max_offset().y > px(0.5);
        let rows = div()
            .id("automationResetScripts")
            .max_h(px(SCRIPTS_MAX_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.scripts)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .when(overflows, |rows| {
                rows.pe_for(program_direction(cx), px(14.0))
            })
            .children(scripts);
        div().relative().child(rows).when(overflows, |list| {
            list.child(
                ScrollBar::vertical("automationResetScriptsBar", &self.scripts)
                    .always_on()
                    .at_edge(),
            )
        })
    }

    fn render_moved(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let p = palette(cx);
        let backup = Textarea::new(&self.backup)
            .appearance(false)
            .bordered(false)
            .readonly(true)
            .xsmall()
            .mx(px(-TEXT_AREA_INSET))
            .text_size(UiFont::current(cx).size)
            .text_color(p.text)
            .aria_label(tr(cx, "automation-backup"));
        let built_in = self.plan.built_in.iter().map(|script| {
            let command = command_name(script.command, cx).to_string();
            tr_args(
                cx,
                "automation-use",
                &[("arg1", script.namespace.to_owned()), ("arg2", command)],
            )
        });
        let built_in: Vec<SharedString> = built_in.collect();
        let moved = self.reset.moved.iter();
        let moved = moved.map(|entry| div().truncate().text_align_by(entry).child(entry.clone()));
        let shown = if self.reinstalling {
            self.plan.queued.len()
        } else {
            0
        };
        let scripts: Vec<_> = (0..shown)
            .map(|index| self.render_script(index, window, cx).into_any_element())
            .collect();
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(heading("automation-moved", cx))
            .child(div().children(moved))
            .child(heading("automation-backup", cx).mt(px(6.0)))
            .child(backup)
            .when(!built_in.is_empty(), |list| {
                list.child(heading("automation-now-built-in", cx).mt(px(6.0)))
                    .children(built_in)
            })
            .when(shown > 0, |list| list.child(self.script_list(scripts, cx)))
            .child(
                div()
                    .mt(px(6.0))
                    .child(tr(cx, "automation-scripts-you-copied-in-by")),
            )
    }
}

impl Render for ResetNotice {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let why = if self.moved() {
            tr(cx, "automation-the-karaoke-templater-and-several")
        } else {
            tr_args(
                cx,
                "automation-your-automation-folder-wasn-t",
                &[("arg1", self.reset.reason.clone())],
            )
        };
        let moved = self.moved().then(|| self.render_moved(window, cx));
        body_text(
            div()
                .w(px(TEXT_WIDTH))
                .text_align_for(program_direction(cx))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(spoken_text("automation-reset-why", why))
                .children(moved),
        )
    }
}

fn open_folder(folder: &Path, cx: &App) {
    if folder.is_dir() {
        cx.open_with_system(folder);
    }
}

impl DialogContent for ResetNotice {
    fn leading_actions(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        if !self.moved() {
            return Vec::new();
        }
        let mut actions = Vec::new();
        let count = self.plan.queued.len();
        if count > 0 && !self.reinstalling {
            let view = cx.entity();
            let label = tr_count(cx, "automation-reinstall-script-s", count as i64, &[]);
            let reinstall = icon_text_button(
                "automationResetReinstall",
                "reinstall-scripts",
                label,
                true,
                window,
                cx,
                move |_, _, cx| view.update(cx, |view, cx| view.reinstall(cx)),
            );
            actions.push(reinstall.into_any_element());
        }
        let folder = self.reset.backup.clone();
        let open = icon_text_button(
            "automationResetOpenBackup",
            "show-in-folder",
            tr(cx, "automation-open-backup-folder"),
            true,
            window,
            cx,
            move |_, _, cx| open_folder(&folder, cx),
        );
        actions.push(open.into_any_element());
        actions
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let ok = default_button(
            "automationResetOk",
            tr(cx, "automation-ok"),
            &self.default,
            |_, _, cx| accept(ID, cx),
        );
        footer(vec![(FooterRole::Accept, ok.into_any_element())])
    }
}
