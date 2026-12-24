use gpui::{App, Entity, Global, SharedString, Subscription, WindowAppearance};
use gpui_component::Theme;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandRegistry, DEFAULT_UI_FONT_FAMILY, DEFAULT_UI_FONT_POINTS, DialogMemoryStore,
    FontRegistry, I18nEntity, I18nHandle, SettingsChanged, SettingsEntity, SettingsHandle,
    ShellPreferences, ToastHandle, UiFont, WorkspaceHandle, hide_status_items, points_to_px,
    set_active_theme, theme_pair_setting,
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

/// Applies the theme, UI font, interface language, and live shell preferences stored in `settings`
/// onto GPUI globals and active shell entities.
pub fn apply_settings_to_app(
    settings: &Entity<SettingsEntity>,
    i18n: &Entity<I18nEntity>,
    system_scheme: Option<ThemeType>,
    cx: &mut App,
) {
    let (
        theme_id,
        resolved,
        font_family,
        font_size,
        language,
        icon_theme,
        ai_off,
        tab_max,
        toasts_on,
        fill_answers,
        dialog_answers,
        hidden_status_items,
    ) = {
        let s = settings.read(cx);
        let (id, resolved) = resolve_theme_from_settings(s, system_scheme, WindowId(0), cx);
        let (family, points) = font_from_settings(s, WindowId(0));
        let lang = s.text(ids::PROGRAM_LANGUAGE, WindowId(0));
        let icon_theme = s.text(ids::APPEARANCE_ICON_THEME, WindowId(0));
        let ai_off = s.boolean(ids::AI_OFF, WindowId(0));
        let tab_max = s.integer(ids::PROGRAM_TAB_TEXT_MAX_CHARS, WindowId(0));
        let toasts_on = s.boolean(ids::NOTICES_TOASTS, WindowId(0));
        let fill_answers = s.boolean(ids::AUTOMATION_FILL_LAST_ANSWERS, WindowId(0));
        let dialog_answers = s.list(ids::AUTOMATION_DIALOG_ANSWERS, WindowId(0));
        let hidden_status_items = s.list(ids::STATUS_BAR_HIDDEN_ITEMS, WindowId(0));
        (
            id,
            resolved,
            family,
            points,
            lang,
            icon_theme,
            ai_off,
            tab_max,
            toasts_on,
            fill_answers,
            dialog_answers,
            hidden_status_items,
        )
    };

    set_active_theme(theme_id, resolved, cx);
    apply_icon_theme_to_gpui(&icon_theme, cx);
    apply_font_to_gpui(font_family, font_size, false, cx);
    apply_ai_off_to_gpui(ai_off, cx);
    apply_shell_preferences(settings, cx);
    apply_tab_text_max_chars(tab_max, cx);
    apply_toasts_enabled(toasts_on, cx);
    apply_dialog_memory(fill_answers, Some(&dialog_answers), cx);
    apply_status_bar_hidden_items(&hidden_status_items, cx);

    if i18n.read(cx).language() != language {
        i18n.update(cx, |entity, cx| {
            entity.set_language(&language, cx);
        });
    }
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
        workspace.update(cx, |ws, cx| {
            let _ = ws.set_tab_text_max_chars(raw_chars, cx);
        });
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

fn apply_dialog_memory(fill_last_answers: bool, rows: Option<&[String]>, cx: &mut App) {
    if !cx.has_global::<DialogMemoryStore>() {
        cx.set_global(DialogMemoryStore::new());
    }
    let store = cx.global_mut::<DialogMemoryStore>();
    store.set_fill_last_answers(fill_last_answers);
    if let Some(rows) = rows {
        store.load_setting_rows(rows);
    }
}

fn apply_font_to_gpui(family: SharedString, points: f32, force_bump: bool, cx: &mut App) {
    let size_px = points_to_px(points);
    let should_update = cx
        .try_global::<FontUpdateState>()
        .is_none_or(|state| force_bump || state.family != family || state.size_px != size_px);
    if !should_update {
        return;
    }

    let next_gen = cx
        .try_global::<FontUpdateState>()
        .map_or(1, |state| state.generation + 1);
    cx.set_global(FontUpdateState {
        family: family.clone(),
        size_px,
        generation: next_gen,
    });
    UiFont::install(family, points, cx);
    let UiFont {
        family: drawn,
        mono_family: mono,
        ..
    } = cx.global::<UiFont>().clone();
    if cx.has_global::<FontRegistry>() {
        let registry = cx.global_mut::<FontRegistry>();
        registry.set_ui_family(Some(drawn.to_string()));
        registry.set_mono_family(Some(mono.to_string()));
    }
    if cx.has_global::<Theme>() {
        Theme::update(cx, |theme| {
            theme.font_family = drawn;
        });
    }
    cx.refresh_windows();
}

fn is_appearance_theme_id(id: &str) -> bool {
    matches!(
        id,
        ids::APPEARANCE_THEME
            | ids::APPEARANCE_FOLLOW_SYSTEM
            | ids::APPEARANCE_LIGHT_THEME
            | ids::APPEARANCE_DARK_THEME
            | ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME
            | ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME
            | ids::APPEARANCE_ACCENTS
            | ids::APPEARANCE_COLOURS
    )
}

fn is_shell_preference_id(id: &str) -> bool {
    matches!(
        id,
        ids::EDITOR_ALLOW_NUMPAD_HOTKEYS
            | ids::APPEARANCE_TITLE_BAR
            | ids::APPEARANCE_AI_SIDE_BAR
            | ids::VIDEO_FIT_PANEL_TO_VIDEO
            | ids::AUTOMATION_FILL_LAST_ANSWERS
            | ids::NOTICES_HIDDEN_QUESTIONS
            | ids::STATUS_BAR_HIDDEN_ITEMS
            | ids::PROGRAM_TAB_TEXT_MAX_CHARS
            | ids::NOTICES_TOASTS
    )
}

fn is_font_id(id: &str) -> bool {
    id == ids::PROGRAM_FONT || id == ids::PROGRAM_FONT_SIZE
}

fn is_language_id(id: &str) -> bool {
    id == ids::PROGRAM_LANGUAGE
}

/// Applies startup theme/font/language/shell preferences from [`SettingsHandle`] and subscribes to
/// every future [`SettingsChanged`] event so changes take effect live across all windows (`#1698`).
pub fn install_settings_live_sync(cx: &mut App) -> Subscription {
    let settings = cx.global::<SettingsHandle>().0.clone();
    let i18n = cx.global::<I18nHandle>().0.clone();
    let system_scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);

    apply_settings_to_app(&settings, &i18n, system_scheme, cx);

    let shown = settings.clone();
    let on_themes = cx.observe_global::<PluginColourThemes>(move |cx| {
        let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
        let (theme_id, resolved) =
            resolve_theme_from_settings(shown.read(cx), scheme, WindowId(0), cx);
        set_active_theme(theme_id, resolved, cx);
        cx.refresh_windows();
    });
    let on_settings = cx.subscribe(&settings, move |settings, event: &SettingsChanged, cx| {
        let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
        let appearance_changed = event.full_reload
            || event
                .changed_ids
                .iter()
                .any(|id| is_appearance_theme_id(id));
        let icon_theme_changed =
            event.full_reload || event.changed_ids.contains(&ids::APPEARANCE_ICON_THEME);
        let font_changed = event.full_reload || event.changed_ids.iter().any(|id| is_font_id(id));
        let language_changed =
            event.full_reload || event.changed_ids.iter().any(|id| is_language_id(id));
        let ai_off_changed = event.full_reload || event.changed_ids.contains(&ids::AI_OFF);
        let shell_pref_changed = event.full_reload
            || event
                .changed_ids
                .iter()
                .any(|id| is_shell_preference_id(id));
        let tab_max_changed =
            event.full_reload || event.changed_ids.contains(&ids::PROGRAM_TAB_TEXT_MAX_CHARS);
        let toasts_changed = event.full_reload || event.changed_ids.contains(&ids::NOTICES_TOASTS);
        let fill_answers_changed = event.full_reload
            || event
                .changed_ids
                .contains(&ids::AUTOMATION_FILL_LAST_ANSWERS);
        let dialog_answers_changed =
            event.full_reload || event.changed_ids.contains(&ids::AUTOMATION_DIALOG_ANSWERS);
        let status_bar_hidden_changed =
            event.full_reload || event.changed_ids.contains(&ids::STATUS_BAR_HIDDEN_ITEMS);

        if appearance_changed {
            let (theme_id, resolved) =
                resolve_theme_from_settings(settings.read(cx), scheme, WindowId(0), cx);
            set_active_theme(theme_id, resolved, cx);
        }
        if icon_theme_changed {
            let icon_theme = settings
                .read(cx)
                .text(ids::APPEARANCE_ICON_THEME, WindowId(0));
            apply_icon_theme_to_gpui(&icon_theme, cx);
        }
        if font_changed {
            let (family, points) = font_from_settings(settings.read(cx), WindowId(0));
            apply_font_to_gpui(family, points, true, cx);
        }
        if language_changed {
            let lang = settings.read(cx).text(ids::PROGRAM_LANGUAGE, WindowId(0));
            if i18n.read(cx).language() != lang {
                i18n.update(cx, |entity, cx| {
                    entity.set_language(&lang, cx);
                });
            }
        }
        if ai_off_changed {
            let ai_off = settings.read(cx).boolean(ids::AI_OFF, WindowId(0));
            apply_ai_off_to_gpui(ai_off, cx);
        }
        if shell_pref_changed {
            apply_shell_preferences(&settings, cx);
        }
        if tab_max_changed {
            let raw = settings
                .read(cx)
                .integer(ids::PROGRAM_TAB_TEXT_MAX_CHARS, WindowId(0));
            apply_tab_text_max_chars(raw, cx);
        }
        if toasts_changed {
            let enabled = settings.read(cx).boolean(ids::NOTICES_TOASTS, WindowId(0));
            apply_toasts_enabled(enabled, cx);
        }
        if fill_answers_changed || dialog_answers_changed {
            let fill = settings
                .read(cx)
                .boolean(ids::AUTOMATION_FILL_LAST_ANSWERS, WindowId(0));
            let rows = dialog_answers_changed.then(|| {
                settings
                    .read(cx)
                    .list(ids::AUTOMATION_DIALOG_ANSWERS, WindowId(0))
            });
            apply_dialog_memory(fill, rows.as_deref(), cx);
        }
        if status_bar_hidden_changed {
            let hidden = settings
                .read(cx)
                .list(ids::STATUS_BAR_HIDDEN_ITEMS, WindowId(0));
            apply_status_bar_hidden_items(&hidden, cx);
        }
    });
    Subscription::join(on_settings, on_themes)
}

/// Convenience helper for applying a batch of setting values on [`SettingsEntity`] with full
/// validation and live notification.
pub fn apply_validated_settings(
    settings: &Entity<SettingsEntity>,
    values: &std::collections::BTreeMap<String, SettingValue>,
    reset_all: bool,
    cx: &mut App,
) -> Vec<&'static str> {
    let mut written = Vec::new();
    settings.update(cx, |entity, cx| {
        if reset_all {
            entity.reset_all(cx);
        }
        let mut batch: Vec<(String, SettingValue)> = Vec::new();
        for (id, value) in values {
            if hikari_settings::APPEARANCE_SETTINGS.contains(&id.as_str())
                && !hikari_settings::valid_appearance_value(id, value)
            {
                continue;
            }
            if hikari_settings::GIVEN_HERE_ONLY.contains(&id.as_str()) {
                let kept = entity.list(id, WindowId(0));
                if let SettingValue::List(list) = value {
                    let filtered: Vec<String> = list
                        .iter()
                        .filter(|trusted| kept.contains(trusted))
                        .cloned()
                        .collect();
                    if filtered != kept {
                        batch.push((id.clone(), SettingValue::List(filtered)));
                    }
                }
                continue;
            }
            if id == "automation.dialogAnswers" {
                if let SettingValue::List(list) = value
                    && list.is_empty()
                    && !entity.list(id, WindowId(0)).is_empty()
                {
                    batch.push((id.clone(), SettingValue::List(Vec::new())));
                }
                continue;
            }
            if entity.value(id, WindowId(0)) != *value {
                batch.push((id.clone(), value.clone()));
            }
        }
        for (id, _) in &batch {
            if let Some(def) = hikari_settings::find_setting(id) {
                written.push(def.id);
            }
        }
        let _ = entity.apply_batch(batch, cx);
    });
    written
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
