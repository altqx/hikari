use gpui::{App, Entity, Global, SharedString, Subscription, WindowAppearance};
use gpui_component::Theme;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandRegistry, DEFAULT_UI_FONT_FAMILY, DEFAULT_UI_FONT_POINTS, I18nEntity, I18nHandle,
    SettingsChanged, SettingsEntity, SettingsHandle, ShellPreferences, ToastHandle, UiFont,
    WorkspaceHandle, hide_status_items, points_to_px, set_active_theme, theme_pair_setting,
};
use hikari_theme::{
    ColourTheme, IconBridge, PluginColourThemes, ResolvedTheme, ThemeType, colour_themes,
    effective_colour_theme, picks_from_settings, resolve,
};

/// Tracks live UI font updates triggered by any write path to `program.font` or `program.fontSize`.
#[derive(Debug, Clone, PartialEq)]
pub struct FontUpdateState {
    pub family: SharedString,
    pub size_px: f32,
    pub generation: u64,
}

impl Default for FontUpdateState {
    fn default() -> Self {
        Self {
            family: SharedString::new_static(DEFAULT_UI_FONT_FAMILY),
            size_px: points_to_px(DEFAULT_UI_FONT_POINTS),
            generation: 0,
        }
    }
}

impl Global for FontUpdateState {}

/// Optional override of the OS color scheme (used by startup tests and system appearance listeners).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemColorScheme(pub Option<ThemeType>);

impl Global for SystemColorScheme {}

const MIN_UI_FONT_POINTS: f32 = 8.0;
const MAX_UI_FONT_POINTS: f32 = 48.0;

/// The theme on screen: the chosen one, or its pair for the system's side while following.
pub(crate) fn shown_theme(
    settings: &SettingsEntity,
    system_scheme: Option<ThemeType>,
    window: WindowId,
    cx: &App,
) -> ColourTheme {
    effective_colour_theme(
        &colour_themes(cx),
        &settings.text(ids::APPEARANCE_THEME, window),
        settings.boolean(ids::APPEARANCE_FOLLOW_SYSTEM, window),
        system_scheme.map(ThemeType::is_dark),
        |side| settings.text(theme_pair_setting(side), window),
    )
}

/// The look title bars get for the theme `shown`; `None` leaves them the system's.
pub fn title_bar_look(follows_system: bool, shown: ThemeType) -> Option<WindowAppearance> {
    if follows_system {
        None
    } else if shown.is_dark() {
        Some(WindowAppearance::Dark)
    } else {
        Some(WindowAppearance::Light)
    }
}

/// Resolves the active theme and user accent/colour picks from `settings`.
pub fn resolve_theme_from_settings(
    settings: &SettingsEntity,
    system_scheme: Option<ThemeType>,
    window: WindowId,
    cx: &App,
) -> (String, ResolvedTheme) {
    let theme = shown_theme(settings, system_scheme, window, cx);
    let accents = settings.list(ids::APPEARANCE_ACCENTS, window);
    let colours = settings.list(ids::APPEARANCE_COLOURS, window);
    let picks = picks_from_settings(&theme.id, &accents, &colours);
    let resolved = resolve(&theme.file, &picks);
    (theme.id, resolved)
}

fn font_from_settings(settings: &SettingsEntity, window: WindowId) -> (SharedString, f32) {
    let family_raw = settings.text(ids::PROGRAM_FONT, window);
    let family = if family_raw.trim().is_empty() {
        SharedString::new_static(DEFAULT_UI_FONT_FAMILY)
    } else {
        SharedString::from(family_raw)
    };
    let size_raw = settings.integer(ids::PROGRAM_FONT_SIZE, window);
    let points = if size_raw <= 0 {
        DEFAULT_UI_FONT_POINTS
    } else {
        (size_raw as f32).clamp(MIN_UI_FONT_POINTS, MAX_UI_FONT_POINTS)
    };
    (family, points)
}

fn apply_settings(
    settings: &Entity<SettingsEntity>,
    i18n: &Entity<I18nEntity>,
    changed: impl Fn(&str) -> bool,
    cx: &mut App,
) {
    let any_changed = |group: &[&str]| group.iter().any(|id| changed(id));
    let window = WindowId(0);

    if any_changed(&THEME_IDS) {
        apply_theme(settings, cx);
    }
    if changed(ids::APPEARANCE_ICON_THEME) {
        let icon_theme = settings.read(cx).text(ids::APPEARANCE_ICON_THEME, window);
        apply_icon_theme_to_gpui(&icon_theme, cx);
    }
    if any_changed(&[ids::PROGRAM_FONT, ids::PROGRAM_FONT_SIZE]) {
        let (family, points) = font_from_settings(settings.read(cx), window);
        apply_font_to_gpui(family, points, cx);
    }
    if changed(ids::PROGRAM_LANGUAGE) {
        let language = settings.read(cx).text(ids::PROGRAM_LANGUAGE, window);
        if i18n.read(cx).language() != language {
            i18n.update(cx, |entity, cx| {
                entity.set_language(&language, cx);
            });
        }
    }
    if changed(ids::AI_OFF) {
        let ai_off = settings.read(cx).boolean(ids::AI_OFF, window);
        apply_ai_off_to_gpui(ai_off, cx);
    }
    if any_changed(&SHELL_PREFERENCE_IDS) {
        apply_shell_preferences(settings, cx);
    }
    if changed(ids::PROGRAM_TAB_TEXT_MAX_CHARS) {
        let max_chars = settings
            .read(cx)
            .integer(ids::PROGRAM_TAB_TEXT_MAX_CHARS, window);
        apply_tab_text_max_chars(max_chars, cx);
    }
    if changed(ids::NOTICES_TOASTS) {
        let enabled = settings.read(cx).boolean(ids::NOTICES_TOASTS, window);
        apply_toasts_enabled(enabled, cx);
    }
    if changed(ids::STATUS_BAR_HIDDEN_ITEMS) {
        let hidden = settings.read(cx).list(ids::STATUS_BAR_HIDDEN_ITEMS, window);
        apply_status_bar_hidden_items(&hidden, cx);
    }
}

fn apply_theme(settings: &Entity<SettingsEntity>, cx: &mut App) {
    let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
    let (theme_id, resolved) =
        resolve_theme_from_settings(settings.read(cx), scheme, WindowId(0), cx);
    set_active_theme(theme_id, resolved, cx);
}

fn apply_icon_theme_to_gpui(icon_theme: &str, cx: &mut App) {
    if let Some(bridge) = IconBridge::try_global(cx) {
        let before = bridge.generation();
        bridge.set_active_icon_theme(Some(icon_theme));
        if bridge.generation() != before {
            cx.refresh_windows();
        }
    }
}

fn apply_ai_off_to_gpui(ai_off: bool, cx: &mut App) {
    if cx.has_global::<CommandRegistry>() {
        let desired = !ai_off;
        if cx.global::<CommandRegistry>().ai_enabled() != desired {
            cx.global_mut::<CommandRegistry>().set_ai_enabled(desired);
            cx.refresh_windows();
        }
    }
}

fn apply_shell_preferences(settings: &Entity<SettingsEntity>, cx: &mut App) {
    let mut prefs = cx
        .try_global::<ShellPreferences>()
        .cloned()
        .unwrap_or_default();
    let changed = prefs.sync_from_settings(settings.read(cx), WindowId(0));
    if changed || !cx.has_global::<ShellPreferences>() {
        cx.set_global(prefs);
        if changed {
            cx.refresh_windows();
        }
    }
}

fn apply_tab_text_max_chars(raw_chars: i64, cx: &mut App) {
    if let Some(handle) = cx.try_global::<WorkspaceHandle>() {
        let workspace = handle.0.clone();
        let changed = workspace.update(cx, |ws, cx| ws.set_tab_text_max_chars(raw_chars, cx));
        if changed {
            cx.refresh_windows();
        }
    }
}

fn apply_toasts_enabled(enabled: bool, cx: &mut App) {
    if let Some(handle) = cx.try_global::<ToastHandle>() {
        let toasts = handle.0.clone();
        toasts.update(cx, |host, cx| {
            host.set_enabled(enabled, cx);
        });
    }
}

fn apply_status_bar_hidden_items(hidden: &[String], cx: &mut App) {
    let items = hidden.iter().filter(|id| !id.is_empty()).cloned().collect();
    hide_status_items(items, cx);
}

fn apply_font_to_gpui(family: SharedString, points: f32, cx: &mut App) {
    let size_px = points_to_px(points);
    let next_gen = cx
        .try_global::<FontUpdateState>()
        .map_or(1, |state| state.generation + 1);
    cx.set_global(FontUpdateState {
        family: family.clone(),
        size_px,
        generation: next_gen,
    });
    UiFont::install(family, points, cx);
    let drawn = cx.global::<UiFont>().family.clone();
    if cx.has_global::<Theme>() {
        Theme::update(cx, |theme| {
            theme.font_family = drawn;
        });
    }
    cx.refresh_windows();
}

const THEME_IDS: [&str; 8] = [
    ids::APPEARANCE_THEME,
    ids::APPEARANCE_FOLLOW_SYSTEM,
    ids::APPEARANCE_LIGHT_THEME,
    ids::APPEARANCE_DARK_THEME,
    ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME,
    ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME,
    ids::APPEARANCE_ACCENTS,
    ids::APPEARANCE_COLOURS,
];

const SHELL_PREFERENCE_IDS: [&str; 4] = [
    ids::EDITOR_ALLOW_NUMPAD_HOTKEYS,
    ids::APPEARANCE_TITLE_BAR,
    ids::APPEARANCE_AI_SIDE_BAR,
    ids::NOTICES_TOASTS,
];

/// Applies startup theme/font/language/shell preferences from [`SettingsHandle`] and subscribes to
/// every future [`SettingsChanged`] event so changes take effect live across all windows (`#1698`).
pub fn install_settings_live_sync(cx: &mut App) -> Subscription {
    let settings = cx.global::<SettingsHandle>().0.clone();
    let i18n = cx.global::<I18nHandle>().0.clone();

    apply_settings(&settings, &i18n, |_| true, cx);

    let shown = settings.clone();
    let on_themes = cx.observe_global::<PluginColourThemes>(move |cx| {
        apply_theme(&shown, cx);
        cx.refresh_windows();
    });
    let on_settings = cx.subscribe(&settings, move |settings, event: &SettingsChanged, cx| {
        let changed = |id: &str| event.full_reload || event.changed_ids.contains(&id);
        apply_settings(&settings, &i18n, changed, cx);
    });
    Subscription::join(on_settings, on_themes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_bars_match_a_fixed_theme_and_leave_a_followed_system_alone() {
        for (theme, look) in [
            (ThemeType::Light, WindowAppearance::Light),
            (ThemeType::Dark, WindowAppearance::Dark),
            (ThemeType::HighContrastLight, WindowAppearance::Light),
            (ThemeType::HighContrastDark, WindowAppearance::Dark),
        ] {
            assert_eq!(title_bar_look(false, theme), Some(look));
            assert_eq!(title_bar_look(true, theme), None);
        }
    }
}
