use std::sync::Arc;

use gpui::{
    App, IntoElement, MouseButton, MouseDownEvent, Pixels, RenderOnce, SharedString, Window, div,
    prelude::*, px, svg,
};
use hikari_a11y::ControlA11yExt;
use hikari_theme::{IconManifest, ThemeMetrics, TypeRole, UiFontStyled, bundled_icon_svg};

use crate::controls::Button;
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Standard inner content padding shared by dockable panel bodies (#1663).
pub const PANEL_CONTENT_PADDING: f32 = ThemeMetrics::SPACING[2];

/// Standard empty-state SVG icon size in logical pixels (#1663, #1579).
pub const EMPTY_STATE_ICON_SIZE: f32 = 32.0;

pub fn panel_padding_px() -> Pixels {
    px(PANEL_CONTENT_PADDING)
}

/// Resolves an icon role or bundled icon path to its `HikariAssets` SVG path when bundled.
pub fn empty_state_icon_asset_path(icon: &str) -> Option<String> {
    let trimmed = icon.trim();
    if trimmed.is_empty() {
        return None;
    }
    let role = trimmed
        .strip_prefix("hikari/icons/")
        .or_else(|| trimmed.strip_prefix("icons/"))
        .unwrap_or(trimmed);
    let role = role.strip_suffix(".svg").unwrap_or(role);
    let role = IconManifest::global().drawing(role, EMPTY_STATE_ICON_SIZE);
    bundled_icon_svg(role).map(|_| format!("hikari/icons/{role}.svg"))
}

pub type EmptyStateAction = Arc<dyn Fn(&mut App) + Send + Sync>;

/// Reusable centred empty-state view with muted typography and optional action button (#1663).
#[derive(IntoElement)]
pub struct EmptyStateView {
    title: SharedString,
    detail: Option<SharedString>,
    icon: Option<SharedString>,
    action_label: Option<SharedString>,
    action: Option<EmptyStateAction>,
    button: Option<Button>,
}

impl EmptyStateView {
    pub fn new(title: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            detail: None,
            icon: None,
            action_label: None,
            action: None,
            button: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<SharedString>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn with_icon(mut self, icon: impl Into<SharedString>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn with_action(
        mut self,
        label: impl Into<SharedString>,
        action: impl Fn(&mut App) + Send + Sync + 'static,
    ) -> Self {
        self.action_label = Some(label.into());
        self.action = Some(Arc::new(action));
        self
    }

    pub fn with_button(mut self, button: Button) -> Self {
        self.button = Some(button);
        self
    }

    pub fn title(&self) -> &SharedString {
        &self.title
    }

    pub fn detail(&self) -> Option<&SharedString> {
        self.detail.as_ref()
    }

    pub fn icon(&self) -> Option<&SharedString> {
        self.icon.as_ref()
    }
}

impl RenderOnce for EmptyStateView {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let mut column = div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .text_center()
            .gap(px(ThemeMetrics::SPACING[1]))
            .w_full()
            .max_w(px(360.0))
            .type_role(TypeRole::BODY, cx);

        if let Some(icon) = self.icon {
            if let Some(asset_path) = empty_state_icon_asset_path(icon.as_ref()) {
                column = column.child(
                    svg()
                        .path(asset_path)
                        .size(px(EMPTY_STATE_ICON_SIZE))
                        .text_color(muted),
                );
            } else {
                column = column.child(div().text_color(muted).child(icon));
            }
        }

        column = column.child(div().max_w_full().text_color(text).child(self.title));

        if let Some(detail) = self.detail {
            column = column.child(div().max_w_full().text_color(muted).child(detail));
        }

        if let (Some(label), Some(callback)) = (self.action_label, self.action) {
            column = column.child(
                div()
                    .id("hikari-empty-state-action")
                    .a11y_button(label.clone())
                    .mt(px(ThemeMetrics::SPACING[1]))
                    .h(px(ThemeMetrics::CONTROL_HEIGHT))
                    .px(px(ThemeMetrics::SPACING[2]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(accent)
                    .text_color(on_accent)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _window, cx| {
                        callback(cx);
                    })
                    .child(label),
            );
        }

        if let Some(button) = self.button {
            column = column.child(div().mt(px(ThemeMetrics::SPACING[1])).child(button));
        }

        div()
            .size_full()
            .p(panel_padding_px())
            .flex()
            .items_center()
            .justify_center()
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
        assert_eq!(
            empty_state_icon_asset_path("qc-notes").as_deref(),
            Some("hikari/icons/32/qc-notes.svg")
        );
        assert_eq!(
            empty_state_icon_asset_path("hikari/icons/reference.svg").as_deref(),
            Some("hikari/icons/32/reference.svg")
        );
        assert_eq!(
            empty_state_icon_asset_path("icons/automation.svg").as_deref(),
            Some("hikari/icons/32/automation.svg")
        );
        assert_eq!(
            empty_state_icon_asset_path("undo").as_deref(),
            Some("hikari/icons/undo.svg")
        );
        assert_eq!(empty_state_icon_asset_path("nonexistent-icon-role"), None);
        assert_eq!(empty_state_icon_asset_path(""), None);
    }
}
