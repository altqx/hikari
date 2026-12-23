use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, ClickEvent, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, Transformation, Window, div, percentage, prelude::FluentBuilder as _, px, svg,
};
use hikari_a11y::ControlA11yExt as _;
use serde_json::Value;

use crate::commands::CommandRegistry;
use crate::controls::text_tooltip;
use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _};
use crate::menu_bar::MenuItem;
use crate::menu_hosts::show_context_menu;
use crate::overlays::ContextMenuSpec;
use crate::theme_bridge::{active_theme, colour_to_rgba};

const TURN: Duration = Duration::from_secs(1);

/// An item at the start of the status bar. A click opens `menu`, or runs `command` when that is
/// empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusAction {
    pub icon: Option<&'static str>,
    pub text: SharedString,
    /// The tooltip, and what a screen reader says.
    pub name: SharedString,
    pub is_warning: bool,
    /// Work is under way: the icon turns.
    pub is_busy: bool,
    pub menu: Vec<MenuItem>,
    pub command: &'static str,
}

pub(crate) fn status_action(
    index: usize,
    action: &StatusAction,
    direction: LayoutDirection,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    let colour = colour_to_rgba(if action.is_warning {
        roles.warning()
    } else {
        roles.text()
    });
    let icon = action.icon.map(|icon| {
        let icon = svg()
            .path(format!("hikari/icons/{icon}.svg"))
            .size(px(14.0))
            .text_color(colour);
        if action.is_busy {
            let turn = |icon: gpui::Svg, at: f32| {
                icon.with_transformation(Transformation::rotate(percentage(at)))
            };
            icon.with_animation("turning", Animation::new(TURN).repeat(), turn)
                .into_any_element()
        } else {
            icon.into_any_element()
        }
    });
    let (menu, command) = (action.menu.clone(), action.command);
    let run = move |event: &ClickEvent, window: &mut Window, cx: &mut App| {
        if menu.is_empty() {
            let _ = CommandRegistry::dispatch_global(command, &Value::Null, Some(window), cx);
        } else {
            let spec = ContextMenuSpec::new(event.position(), menu.clone());
            show_context_menu(window, cx, spec);
        }
    };
    div()
        .id(("hikari-status-action", index))
        .a11y_button(action.name.clone())
        .flex()
        .flex_row_for(direction)
        .items_center()
        .gap(px(4.0))
        .cursor_pointer()
        .text_color(colour)
        .children(icon)
        .when(!action.text.is_empty(), |item| {
            item.child(action.text.clone())
        })
        .tooltip(text_tooltip(action.name.clone()))
        .on_click(run)
        .into_any_element()
}
