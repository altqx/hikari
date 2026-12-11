use gpui::{
    App, Context, MouseButton, MouseDownEvent, Render, SharedString, Window, div, prelude::*, px,
};
use hikari_i18n::I18n;
use hikari_shell::{GuideSurface, UserGuideRouter, active_theme, colour_to_rgba, has_guide_page};
use hikari_theme::ThemeMetrics;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserGuideMenuAction {
    pub label: String,
    pub tooltip: String,
}

/// Builds the localized `Help -> User &guide` menu action descriptor from `main-window.ftl`.
pub fn user_guide_menu_action(i18n: &I18n) -> UserGuideMenuAction {
    UserGuideMenuAction {
        label: i18n.get("main-window-user-guide").into_owned(),
        tooltip: i18n.get("main-window-opens-the-user-guide-in").into_owned(),
    }
}

/// Dialog title-bar help button state (`Help`, `icon_role = "help"`, non-focusable, hidden when unmapped).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogTitleBarHelp {
    pub window_id: String,
    pub visible: bool,
    pub text: SharedString,
    pub icon_role: &'static str,
    pub focusable: bool,
}

pub fn dialog_help_button(
    i18n: &I18n,
    window_id: &str,
    drawn_bar_visible: bool,
) -> DialogTitleBarHelp {
    let has_page = has_guide_page(GuideSurface::Window, window_id);
    DialogTitleBarHelp {
        window_id: window_id.to_owned(),
        visible: drawn_bar_visible && has_page,
        text: SharedString::from(i18n.get("main-window-help-6d7d018d").into_owned()),
        icon_role: "help",
        focusable: false,
    }
}

/// Thin L3 view controller for dispatching F1, Help menu triggers, and dialog title-bar Help clicks.
pub struct UserGuideController {
    help: DialogTitleBarHelp,
}

impl UserGuideController {
    pub fn for_dialog(i18n: &I18n, window_id: &str, drawn_bar_visible: bool) -> Self {
        Self {
            help: dialog_help_button(i18n, window_id, drawn_bar_visible),
        }
    }

    pub fn help_button(&self) -> &DialogTitleBarHelp {
        &self.help
    }

    pub fn trigger_window_f1(&self, cx: &App) -> String {
        cx.global::<UserGuideRouter>()
            .open_surface(GuideSurface::Window, &self.help.window_id)
    }

    pub fn trigger_help_click(&self, cx: &App) -> Option<String> {
        if !self.help.visible {
            return None;
        }
        Some(
            cx.global::<UserGuideRouter>()
                .open_surface(GuideSurface::Window, &self.help.window_id),
        )
    }

    pub fn trigger_focused_panel_f1(cx: &App) -> String {
        cx.global::<UserGuideRouter>().open_focused_panel()
    }

    pub fn trigger_menu_action(cx: &App) -> String {
        cx.global::<UserGuideRouter>().open_focused_panel()
    }
}

impl Render for UserGuideController {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.help.visible {
            return div().into_any_element();
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let text = colour_to_rgba(roles.text());
        let hover = colour_to_rgba(roles.hover());
        let window_id = self.help.window_id.clone();

        div()
            .id("dialog-title-bar-help")
            .px(px(ThemeMetrics::SPACING[1]))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(text)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .on_mouse_down(MouseButton::Left, move |_: &MouseDownEvent, _w, cx| {
                if let Some(router) = cx.try_global::<UserGuideRouter>() {
                    router.open_surface(GuideSurface::Window, &window_id);
                }
            })
            .child(self.help.text.clone())
            .into_any_element()
    }
}
