use gpui::{App, Global, Hsla, px};
use gpui_component::{
    ColorTokens, RadiusTokens, SemanticThemeTokens, ShadowTokens, SpacingTokens, Theme, ThemeColor,
    ThemeMode,
};

use crate::colour::Colour;
use crate::icons::IconBridge;
use crate::parse::builtin_resolved;
use crate::tokens::{BuiltinTheme, PortKind, ResolvedTheme, ThemeMetrics, ThemePicks, ThemeType};

/// Active HikariSub theme stored as a GPUI global.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HikariTheme {
    pub id: String,
    pub resolved: ResolvedTheme,
}

impl Global for HikariTheme {}

impl HikariTheme {
    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn try_global(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }
}

/// Accessor for the active [`HikariTheme`] on a GPUI [`App`].
pub trait ActiveHikariTheme {
    fn hikari_theme(&self) -> &HikariTheme;
}

impl ActiveHikariTheme for App {
    #[inline(always)]
    fn hikari_theme(&self) -> &HikariTheme {
        HikariTheme::global(self)
    }
}

/// Maps a HikariSub [`ThemeType`] onto `gpui-component`'s light/dark [`ThemeMode`].
pub const fn to_gpui_component_mode(theme_type: ThemeType) -> ThemeMode {
    if theme_type.is_dark() {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    }
}

fn hovered(base: Colour, resolved: &ResolvedTheme) -> Hsla {
    if resolved.theme_type.is_high_contrast() {
        resolved.roles.select().to_hsla()
    } else {
        resolved.roles.hover().composite(base).to_hsla()
    }
}

fn pressed(base: Colour, resolved: &ResolvedTheme) -> Hsla {
    if resolved.theme_type.is_high_contrast() {
        resolved.roles.focus().to_hsla()
    } else {
        resolved.roles.pressed().composite(base).to_hsla()
    }
}

/// Maps a [`ResolvedTheme`] (dark, light, or high contrast) to `gpui-component`'s [`ThemeColor`].
pub fn to_gpui_component_colors(resolved: &ResolvedTheme) -> ThemeColor {
    let roles = &resolved.roles;
    let content = &resolved.content;
    let is_hc = resolved.theme_type.is_high_contrast();

    let mut c = if resolved.theme_type.is_dark() {
        *ThemeColor::dark()
    } else {
        *ThemeColor::light()
    };

    let bg = roles.background();
    let panel = roles.panel();
    let raised = roles.raised();
    let field = roles.field();
    let text = roles.text();
    let muted_text = roles.muted();
    let line = roles.line();
    let control = roles.control();
    let accent = roles.accent();
    let on_accent = roles.on_accent();
    let select = roles.select();
    let focus = roles.focus();
    let danger = roles.danger();
    let on_danger = Colour::readable_on(danger);
    let warning = roles.warning();
    let on_warning = Colour::readable_on(warning);
    let success = roles.success();
    let on_success = Colour::readable_on(success);

    let hover_surface = hovered(panel, resolved);
    let accent_fg = if is_hc {
        Colour::readable_on(select).to_hsla()
    } else {
        text.to_hsla()
    };

    c.background = bg.to_hsla();
    c.foreground = text.to_hsla();
    c.border = line.to_hsla();
    c.window_border = line.to_hsla();
    c.input = control.to_hsla();
    c.ring = focus.to_hsla();
    c.caret = accent.to_hsla();
    c.selection = select.to_hsla();
    c.overlay = if is_hc {
        bg.with_alpha(0xCC).to_hsla()
    } else {
        Colour::from_rgba(0, 0, 0, 0x66).to_hsla()
    };

    c.primary = accent.to_hsla();
    c.primary_foreground = on_accent.to_hsla();
    c.primary_hover = hovered(accent, resolved);
    c.primary_active = pressed(accent, resolved);

    c.accent = hover_surface;
    c.accent_foreground = accent_fg;

    c.secondary = raised.to_hsla();
    c.secondary_foreground = text.to_hsla();
    c.secondary_hover = hovered(raised, resolved);
    c.secondary_active = pressed(raised, resolved);

    c.muted = panel.to_hsla();
    c.muted_foreground = muted_text.to_hsla();

    c.button = raised.to_hsla();
    c.button_foreground = text.to_hsla();
    c.button_hover = hovered(raised, resolved);
    c.button_active = pressed(raised, resolved);

    c.button_primary = c.primary;
    c.button_primary_foreground = c.primary_foreground;
    c.button_primary_hover = c.primary_hover;
    c.button_primary_active = c.primary_active;

    c.button_secondary = c.secondary;
    c.button_secondary_foreground = c.secondary_foreground;
    c.button_secondary_hover = c.secondary_hover;
    c.button_secondary_active = c.secondary_active;

    c.danger = danger.to_hsla();
    c.danger_foreground = on_danger.to_hsla();
    c.danger_hover = hovered(danger, resolved);
    c.danger_active = pressed(danger, resolved);
    c.button_danger = c.danger;
    c.button_danger_foreground = c.danger_foreground;
    c.button_danger_hover = c.danger_hover;
    c.button_danger_active = c.danger_active;

    c.warning = warning.to_hsla();
    c.warning_foreground = on_warning.to_hsla();
    c.warning_hover = hovered(warning, resolved);
    c.warning_active = pressed(warning, resolved);
    c.button_warning = c.warning;
    c.button_warning_foreground = c.warning_foreground;
    c.button_warning_hover = c.warning_hover;
    c.button_warning_active = c.warning_active;

    c.success = success.to_hsla();
    c.success_foreground = on_success.to_hsla();
    c.success_hover = hovered(success, resolved);
    c.success_active = pressed(success, resolved);
    c.button_success = c.success;
    c.button_success_foreground = c.success_foreground;
    c.button_success_hover = c.success_hover;
    c.button_success_active = c.success_active;

    c.info = accent.to_hsla();
    c.info_foreground = on_accent.to_hsla();
    c.info_hover = c.primary_hover;
    c.info_active = c.primary_active;
    c.button_info = c.info;
    c.button_info_foreground = c.info_foreground;
    c.button_info_hover = c.info_hover;
    c.button_info_active = c.info_active;

    c.link = accent.to_hsla();
    c.link_hover = c.primary_hover;
    c.link_active = c.primary_active;

    c.popover = raised.to_hsla();
    c.popover_foreground = text.to_hsla();
    c.accordion = panel.to_hsla();
    c.group_box = panel.to_hsla();
    c.group_box_foreground = text.to_hsla();
    c.description_list_label = panel.to_hsla();
    c.description_list_label_foreground = muted_text.to_hsla();

    c.title_bar = bg.to_hsla();
    c.title_bar_border = line.to_hsla();
    c.status_bar = panel.to_hsla();
    c.status_bar_border = line.to_hsla();

    c.sidebar = panel.to_hsla();
    c.sidebar_foreground = text.to_hsla();
    c.sidebar_border = line.to_hsla();
    c.sidebar_primary = accent.to_hsla();
    c.sidebar_primary_foreground = on_accent.to_hsla();
    c.sidebar_accent = select.to_hsla();
    c.sidebar_accent_foreground = if is_hc {
        Colour::readable_on(select).to_hsla()
    } else {
        text.to_hsla()
    };

    c.tab_bar = bg.to_hsla();
    c.tab_bar_segmented = panel.to_hsla();
    c.tab = bg.to_hsla();
    c.tab_foreground = muted_text.to_hsla();
    c.tab_active = panel.to_hsla();
    c.tab_active_foreground = text.to_hsla();

    c.drag_border = accent.to_hsla();
    c.drop_target = if is_hc {
        select.to_hsla()
    } else {
        resolved.tint_fill(accent, 0.22).to_hsla()
    };

    c.list = field.to_hsla();
    c.list_even = content.grid.alternate.to_hsla();
    c.list_head = panel.to_hsla();
    c.list_hover = hovered(field, resolved);
    c.list_active = select.to_hsla();
    c.list_active_border = focus.to_hsla();
    c.list_highlight_foreground = accent.to_hsla();

    c.table = field.to_hsla();
    c.table_even = content.grid.alternate.to_hsla();
    c.table_head = panel.to_hsla();
    c.table_head_foreground = text.to_hsla();
    c.table_foot = panel.to_hsla();
    c.table_foot_foreground = muted_text.to_hsla();
    c.table_hover = hovered(field, resolved);
    c.table_active = select.to_hsla();
    c.table_active_border = focus.to_hsla();
    c.table_row_border = line.to_hsla();

    c.scrollbar = bg.with_alpha(0).to_hsla();
    c.scrollbar_thumb = control.to_hsla();
    c.scrollbar_thumb_hover = muted_text.to_hsla();

    c.slider_bar = accent.to_hsla();
    c.slider_thumb = if is_hc {
        text.to_hsla()
    } else {
        on_accent.to_hsla()
    };
    c.switch = control.to_hsla();
    c.switch_thumb = text.to_hsla();
    c.progress_bar = accent.to_hsla();
    c.skeleton = raised.to_hsla();

    c.red = danger.to_hsla();
    c.red_light = resolved.danger_fill().to_hsla();
    c.green = success.to_hsla();
    c.green_light = resolved.success_fill().to_hsla();
    c.yellow = warning.to_hsla();
    c.yellow_light = resolved.tint_fill(warning, 0.18).to_hsla();
    c.blue = content.port(PortKind::Number).to_hsla();
    c.blue_light = resolved
        .tint_fill(content.port(PortKind::Number), 0.18)
        .to_hsla();
    c.magenta = content.port(PortKind::Units).to_hsla();
    c.magenta_light = resolved
        .tint_fill(content.port(PortKind::Units), 0.18)
        .to_hsla();
    c.cyan = content.port(PortKind::Drawing).to_hsla();
    c.cyan_light = resolved
        .tint_fill(content.port(PortKind::Drawing), 0.18)
        .to_hsla();

    c.chart_1 = accent.to_hsla();
    c.chart_2 = content.port(PortKind::Number).to_hsla();
    c.chart_3 = content.port(PortKind::Tags).to_hsla();
    c.chart_4 = content.port(PortKind::Text).to_hsla();
    c.chart_5 = content.port(PortKind::Colour).to_hsla();
    c.chart_bullish = success.to_hsla();
    c.chart_bearish = danger.to_hsla();
    c.chart_grid = line.to_hsla();

    c
}

/// Maps a [`ResolvedTheme`] onto `gpui-component`'s [`SemanticThemeTokens`].
pub fn to_semantic_tokens(resolved: &ResolvedTheme) -> SemanticThemeTokens {
    let roles = &resolved.roles;
    let is_hc = resolved.theme_type.is_high_contrast();

    let mut colors = if resolved.theme_type.is_dark() {
        ColorTokens::dark()
    } else {
        ColorTokens::light()
    };
    colors.background = roles.background().to_hsla();
    colors.foreground = roles.text().to_hsla();
    colors.surface = roles.raised().to_hsla();
    colors.surface_foreground = roles.text().to_hsla();
    colors.primary = roles.accent().to_hsla();
    colors.primary_foreground = roles.on_accent().to_hsla();
    colors.secondary = roles.panel().to_hsla();
    colors.secondary_foreground = roles.text().to_hsla();
    colors.muted = roles.panel().to_hsla();
    colors.muted_foreground = roles.muted().to_hsla();
    colors.accent = hovered(roles.panel(), resolved);
    colors.accent_foreground = if is_hc {
        Colour::readable_on(roles.select()).to_hsla()
    } else {
        roles.text().to_hsla()
    };
    colors.destructive = roles.danger().to_hsla();
    colors.destructive_foreground = Colour::readable_on(roles.danger()).to_hsla();
    colors.border = roles.line().to_hsla();
    colors.input = roles.control().to_hsla();
    colors.ring = roles.focus().to_hsla();
    colors.selection = roles.select().to_hsla();

    let mut radius = RadiusTokens::default();
    radius.none = px(0.0);
    radius.sm = px(ThemeMetrics::RADIUS / 2.0);
    radius.md = px(ThemeMetrics::RADIUS);
    radius.lg = px(ThemeMetrics::POPUP_RADIUS);
    radius.xl = px(ThemeMetrics::RADIUS * 2.0);

    let mut spacing = SpacingTokens::default();
    spacing.xxs = px(2.0);
    spacing.xs = px(ThemeMetrics::SPACING[0]);
    spacing.sm = px(ThemeMetrics::SPACING[1]);
    spacing.md = px(ThemeMetrics::SPACING[2]);
    spacing.lg = px(ThemeMetrics::SPACING[3]);
    spacing.xl = px(ThemeMetrics::SPACING[4]);
    spacing.xxl = px(32.0);

    let shadow = if is_hc {
        ShadowTokens::default()
    } else {
        ShadowTokens::elevations(Colour::from_rgba(0, 0, 0, 0x2E).to_hsla())
    };

    let mut tokens = SemanticThemeTokens::default();
    tokens.colors = colors;
    tokens.radius = radius;
    tokens.spacing = spacing;
    tokens.shadow = shadow;
    tokens
}

/// Installs `resolved` as the active [`HikariTheme`] and projects it onto `gpui-component`
/// (and `gpui-base` via [`Theme::update`]), refreshing all open windows.
pub fn apply_to_gpui(id: impl Into<String>, resolved: ResolvedTheme, cx: &mut App) {
    if !cx.has_global::<Theme>() {
        gpui_component::theme::init(cx);
    }
    if !cx.has_global::<IconBridge>() {
        cx.set_global(IconBridge::with_default_budget());
    }

    let mode = to_gpui_component_mode(resolved.theme_type);
    let colors = to_gpui_component_colors(&resolved);
    let shadow = !resolved.theme_type.is_high_contrast();

    cx.set_global(HikariTheme {
        id: id.into(),
        resolved,
    });

    // gpui-component reloads its default palette when Theme::mode changes inside Theme::update,
    // so switch mode first and apply HikariSub colours in a second update.
    if Theme::global(cx).mode != mode {
        Theme::update(cx, |theme| {
            theme.mode = mode;
        });
    }
    Theme::update(cx, |theme| {
        theme.colors = colors;
        theme.radius = px(ThemeMetrics::RADIUS);
        theme.radius_lg = px(ThemeMetrics::POPUP_RADIUS);
        theme.shadow = shadow;
        theme.focus_ring = true;
    });
}

/// Initializes `gpui-component` theming, [`HikariTheme`], and [`IconBridge`] from a built-in theme.
pub fn init(builtin: BuiltinTheme, picks: &ThemePicks, cx: &mut App) {
    let resolved = builtin_resolved(builtin, picks);
    apply_to_gpui(builtin.id(), resolved, cx);
}
