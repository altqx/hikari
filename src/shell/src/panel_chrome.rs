use gpui::{
    AnyElement, App, ElementId, FontWeight, IntoElement, Pixels, RenderOnce, SharedString, Window,
    div, prelude::*, px,
};
use hikari_theme::{ThemeMetrics, TypeRole, UiFontStyled, bundled_icon_svg};

use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};
use crate::theme_bridge::{active_theme, colour_to_rgba};
use crate::widgets::icon_shape;

/// Standard inner content padding shared by dockable panel bodies (#1663).
pub const PANEL_CONTENT_PADDING: f32 = ThemeMetrics::SPACING[2];

/// Standard empty-state SVG icon size in logical pixels (#1663, #1579).
pub const EMPTY_STATE_ICON_SIZE: f32 = 32.0;

const EMPTY_STATE_ICON_BADGE_SIZE: f32 = 56.0;
const EMPTY_STATE_ICON_BADGE_RADIUS: f32 = 12.0;
const EMPTY_STATE_MAX_WIDTH: f32 = 360.0;
const EMPTY_STATE_TITLE_ROLE: TypeRole = TypeRole::new(14.0, FontWeight::SEMIBOLD);

pub fn panel_padding_px() -> Pixels {
    px(PANEL_CONTENT_PADDING)
}

/// The icon role `icon` names, by itself or as a bundled path, if HikariSub has it.
fn empty_state_icon_role(icon: &str) -> Option<&str> {
    let icon = icon.trim();
    let role = icon
        .strip_prefix("hikari/icons/")
        .or_else(|| icon.strip_prefix("icons/"))
        .unwrap_or(icon);
    let role = role.strip_suffix(".svg").unwrap_or(role);
    bundled_icon_svg(role).map(|_| role)
}

/// The centred, muted text of a panel that has nothing to show, with what the user can do about it (#1663).
#[derive(IntoElement)]
pub struct EmptyStateView {
    title: SharedString,
    details: Vec<SharedString>,
    icon: Option<SharedString>,
    actions: Vec<AnyElement>,
}

impl EmptyStateView {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            details: Vec::new(),
            icon: None,
            actions: Vec::new(),
        }
    }

    /// Adds a paragraph under the title.
    pub fn with_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.details.push(detail.into());
        self
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Adds a button, or another control, to the row under the text.
    pub fn with_button(mut self, button: impl IntoElement) -> Self {
        self.actions.push(button.into_any_element());
        self
    }
}

impl RenderOnce for EmptyStateView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let icon_ink = if theme.theme_type.is_high_contrast() {
            roles.text()
        } else {
            roles.muted()
        };
        let icon = self
            .icon
            .as_deref()
            .and_then(empty_state_icon_role)
            .map(|role| {
                div()
                    .mb(px(ThemeMetrics::SPACING[0]))
                    .size(px(EMPTY_STATE_ICON_BADGE_SIZE))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(EMPTY_STATE_ICON_BADGE_RADIUS))
                    .bg(colour_to_rgba(roles.raised()))
                    .border_1()
                    .border_color(colour_to_rgba(roles.line()))
                    .child(
                        icon_shape(role, EMPTY_STATE_ICON_SIZE, cx)
                            .text_color(colour_to_rgba(icon_ink)),
                    )
            });
        let has_actions = !self.actions.is_empty();
        let actions = div()
            .w_full()
            .mt(px(ThemeMetrics::SPACING[1]))
            .flex()
            .flex_row_for(program_direction(cx))
            .flex_wrap()
            .items_center()
            .justify_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .children(self.actions);
        let copy = div()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w_full()
                    .type_role(EMPTY_STATE_TITLE_ROLE, cx)
                    .text_color(colour_to_rgba(roles.text()))
                    .child(self.title.clone()),
            )
            .children(self.details.into_iter().map(|detail| {
                div()
                    .w_full()
                    .type_role(TypeRole::BODY, cx)
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(detail)
            }));
        let id = ElementId::Name(self.title);
        let column = div()
            .my_auto()
            .flex_none()
            .w_full()
            .max_w(px(EMPTY_STATE_MAX_WIDTH))
            .flex()
            .flex_col()
            .items_center()
            .text_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .children(icon)
            .child(copy)
            .when(has_actions, |column| column.child(actions));

        div()
            .id(id)
            .size_full()
            .overflow_y_scroll()
            .p(panel_padding_px())
            .flex()
            .flex_col()
            .items_center()
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.muted()))
            .child(column)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_panel_tokens_and_empty_state_icon_resolution() {
        assert_eq!(PANEL_CONTENT_PADDING, ThemeMetrics::SPACING[2]);
        assert_eq!(panel_padding_px(), px(ThemeMetrics::SPACING[2]));
        assert_eq!(EMPTY_STATE_ICON_SIZE, 32.0);
        for (icon, role) in [
            ("qc-notes", Some("qc-notes")),
            ("hikari/icons/reference.svg", Some("reference")),
            ("icons/automation.svg", Some("automation")),
            ("nonexistent-icon-role", None),
            ("", None),
        ] {
            assert_eq!(empty_state_icon_role(icon), role);
        }
    }
}
