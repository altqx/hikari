use gpui::{App, Div, Global, SharedString, Stateful};

type WithTooltip = fn(Stateful<Div>, SharedString) -> Stateful<Div>;

struct DockTooltip(WithTooltip);

impl Global for DockTooltip {}

/// Sets how the dock gives its icons a tooltip, so they look and behave like the shell's.
pub fn set_dock_tooltip(with_tooltip: WithTooltip, cx: &mut App) {
    cx.set_global(DockTooltip(with_tooltip));
}

pub(crate) fn with_dock_tooltip(
    element: Stateful<Div>,
    text: SharedString,
    cx: &App,
) -> Stateful<Div> {
    match cx.try_global::<DockTooltip>() {
        Some(tooltip) => (tooltip.0)(element, text),
        None => element,
    }
}
