use std::rc::Rc;

use gpui::{App, Entity, Hsla, Pixels, SharedString, Window, px};
use gpui_component::{
    ActiveTheme as _,
    dock::{DockArea, DockSkin},
};
use hikari_theme::{Colour, HikariTheme, ThemeMetrics};

/// Resolved Quiet visual tokens used by HikariSub's docking chrome, floating headers, and side bars.
#[derive(Clone, Copy, Debug)]
pub struct DockPalette {
    pub background: Hsla,
    pub panel: Hsla,
    pub raised: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub accent: Hsla,
    pub select: Hsla,
    pub hover: Hsla,
    pub focus: Hsla,
    pub drop_fill: Hsla,
    pub separator_thickness: Pixels,
    pub header_height: Pixels,
    pub sidebar_strip_height: Pixels,
    pub radius: Pixels,
}

impl DockPalette {
    /// Reads the active [`HikariTheme`] roles, falling back to `gpui-component`'s theme when absent.
    pub fn from_app(cx: &App) -> Self {
        if let Some(hikari) = HikariTheme::try_global(cx) {
            let roles = &hikari.resolved.roles;
            let accent = roles.accent();
            return Self {
                background: roles.background().to_hsla(),
                panel: roles.panel().to_hsla(),
                raised: roles.raised().to_hsla(),
                text: roles.text().to_hsla(),
                muted: roles.muted().to_hsla(),
                line: roles.line().to_hsla(),
                accent: accent.to_hsla(),
                select: roles.select().to_hsla(),
                hover: roles.hover().composite(roles.panel()).to_hsla(),
                focus: roles.focus().to_hsla(),
                drop_fill: accent.with_alpha(0x4D).to_hsla(),
                separator_thickness: px(1.0),
                header_height: px(32.0),
                sidebar_strip_height: px(35.0),
                radius: px(ThemeMetrics::RADIUS),
            };
        }

        let theme = cx.theme();
        let accent_colour = Colour::from_rgb(0x4C, 0x8B, 0xF5);
        Self {
            background: theme.background,
            panel: theme.background,
            raised: theme.secondary,
            text: theme.foreground,
            muted: theme.muted_foreground,
            line: theme.border,
            accent: theme.primary,
            select: theme.selection,
            hover: theme.accent,
            focus: theme.ring,
            drop_fill: accent_colour.with_alpha(0x4D).to_hsla(),
            separator_thickness: px(1.0),
            header_height: px(32.0),
            sidebar_strip_height: px(35.0),
            radius: px(ThemeMetrics::RADIUS),
        }
    }
}

/// Caller-supplied localized labels for chrome rendered by `hikari-dock`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DockLabels {
    pub dock_back: SharedString,
    pub float_panel: SharedString,
    pub empty_sidebar: SharedString,
    pub floating_window_prefix: SharedString,
}

impl Default for DockLabels {
    fn default() -> Self {
        Self {
            dock_back: "Dock".into(),
            float_panel: "Float".into(),
            empty_sidebar: "Drag a panel here".into(),
            floating_window_prefix: "HikariSub".into(),
        }
    }
}

/// Builds a [`DockArea`] with `gpui-component`'s [`DockSkin`] configured for HikariSub defaults.
pub fn create_dock_area(
    id: impl Into<SharedString>,
    version: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) -> (Entity<DockArea>, Rc<DockSkin>) {
    let (area, skin) = DockSkin::dock_area(id, version, window, cx);
    skin.set_toggle_button_visible(true, cx);
    skin.set_split_divider_line_visible(true, cx);
    (area, skin)
}
