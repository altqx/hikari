use gpui::{
    AnyElement, App, Entity, Font, FontWeight, Pixels, TextRun, Window, div, font, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_automation::{AutomationRunLine, AutomationRuns, RunLineLevel};
use hikari_shell::{
    LocaleDirectionExt as _, PanelAction, VideoFullscreenControl, VideoFullscreenRequest,
    active_theme, colour_to_rgba, panel_window, program_direction, request_panel_in,
};
use hikari_theme::UiFont;

use crate::panel::PANEL_AUTOMATION;
use crate::runtime::AutomationRuntime;
use crate::script_dialog::tr;
use crate::widgets::icon;

const LEVEL_NAMES: [&str; 6] = [
    "automation-fatal",
    "automation-error",
    "automation-warning",
    "automation-hint",
    "automation-debug",
    "automation-trace",
];
const LEVEL_ICON: f32 = 14.0;

fn level_name(level: RunLineLevel) -> String {
    let id = match level {
        RunLineLevel::Debug(level) => usize::try_from(level)
            .ok()
            .and_then(|level| LEVEL_NAMES.get(level).copied()),
        _ => None,
    };
    id.map_or_else(|| AutomationRuns::level_name(level), tr)
}

fn level_names_width(size: Pixels, window: &Window) -> Pixels {
    let mono = Font {
        fallbacks: Some(UiFont::default_fallbacks()),
        ..font(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
    };
    let width = |id: &&str| {
        let name = tr(id);
        let run = TextRun {
            len: name.len(),
            font: mono.clone(),
            ..TextRun::default()
        };
        let line = window
            .text_system()
            .shape_line(name.into(), size, &[run], None);
        line.width.ceil()
    };
    LEVEL_NAMES.iter().map(width).fold(px(0.0), Pixels::max)
}

/// Shows a run's log in the Automation panel of the main window that `window` belongs to.
pub(crate) fn open_run(
    run: i32,
    runtime: &Entity<AutomationRuntime>,
    window: &mut Window,
    cx: &mut App,
) {
    let shell = panel_window(window, cx);
    VideoFullscreenControl::request(VideoFullscreenRequest::Leave, Some(window), cx);
    runtime.update(cx, |rt, cx| rt.ask_run(shell, run, cx));
    request_panel_in(shell, PANEL_AUTOMATION, PanelAction::Show, cx);
}

/// qt-final's `RunLogLine`: the time if asked for, the level or the app's own icon, and the text.
pub(crate) fn run_log_line(
    index: usize,
    line: &AutomationRunLine,
    size: Pixels,
    times: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    let muted = colour_to_rgba(roles.muted());
    let mono = || {
        div()
            .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
            .text_size(size)
            .line_height(UiFont::current(cx).mono_text_line_height(size, cx))
            .font_weight(FontWeight::NORMAL)
    };
    let small = (size - px(1.0)).max(px(9.0));
    let level_name = level_name(line.level);
    let hosts_own = match line.level {
        RunLineLevel::HostError => Some(("notice-error", roles.danger())),
        RunLineLevel::HostInfo => Some(("notice-info", roles.text())),
        _ => None,
    };
    let level_colour = match line.level {
        RunLineLevel::Debug(0 | 1) => colour_to_rgba(roles.danger()),
        RunLineLevel::Debug(2) => colour_to_rgba(roles.warning()),
        _ => muted,
    };
    let level = div()
        .flex_shrink_0()
        .w(level_names_width(small, window) + px(4.0))
        .child(match hosts_own {
            Some((role, colour)) => icon(role, LEVEL_ICON, colour, window, cx),
            None => mono()
                .text_size(small)
                .text_color(level_colour)
                .child(level_name.clone())
                .into_any_element(),
        });
    let text = if hosts_own.is_some() {
        div()
            .text_size(size)
            .line_height(UiFont::current(cx).text_line_height(size, cx))
    } else {
        mono()
    };
    let spoken = [level_name.as_str(), line.text.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(": ");
    div()
        .id(("run-log-line", index))
        .a11y_static_text(spoken)
        .w_full()
        .flex()
        .flex_row_for(program_direction(cx))
        .text_align_by(&line.text)
        .items_start()
        .gap(px(8.0))
        .when(times, |row| {
            row.child(
                mono()
                    .flex_shrink_0()
                    .text_color(muted)
                    .child(AutomationRuns::elapsed_text(line.elapsed_ms)),
            )
        })
        .child(level)
        .child(text.flex_1().min_w_0().child(line.text.clone()))
        .into_any_element()
}
