use gpui::{App, Entity, Global, SharedString, Subscription, px};
use gpui_component::Theme;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    I18nEntity, I18nHandle, SettingsChanged, SettingsEntity, SettingsHandle, set_active_theme,
};
use hikari_theme::{BuiltinTheme, ResolvedTheme, ThemeType, builtin_resolved, picks_from_settings};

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
            size_px: 13.0,
            generation: 0,
        }
    }
}

impl Global for FontUpdateState {}

/// Optional override of the OS color scheme (used by startup tests and system appearance listeners).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemColorScheme(pub Option<ThemeType>);

impl Global for SystemColorScheme {}

const DEFAULT_UI_FONT_FAMILY: &str = "Noto Sans";
const MIN_UI_FONT_PX: f32 = 8.0;
const MAX_UI_FONT_PX: f32 = 48.0;
const DEFAULT_UI_FONT_PX: f32 = 13.0;

fn builtin_from_id(id: &str) -> Option<BuiltinTheme> {
    match id {
        "dark" => Some(BuiltinTheme::Dark),
        "light" => Some(BuiltinTheme::Light),
        "highContrastBlack" => Some(BuiltinTheme::HighContrastBlack),
        "highContrastWhite" => Some(BuiltinTheme::HighContrastWhite),
        _ => None,
    }
}

/// Resolves the active built-in theme and user accent/colour picks from `settings`.
pub fn resolve_theme_from_settings(
    settings: &SettingsEntity,
    system_scheme: Option<ThemeType>,
    window: WindowId,
) -> (String, ResolvedTheme) {
    let follow_system = settings.boolean(ids::APPEARANCE_FOLLOW_SYSTEM, window);
    let chosen_id = if follow_system {
        match system_scheme {
            Some(ThemeType::Light) => settings.text(ids::APPEARANCE_LIGHT_THEME, window),
            Some(ThemeType::HighContrastLight) => {
                settings.text(ids::APPEARANCE_HIGH_CONTRAST_LIGHT_THEME, window)
            }
            Some(ThemeType::HighContrastDark) => {
                settings.text(ids::APPEARANCE_HIGH_CONTRAST_DARK_THEME, window)
            }
            Some(ThemeType::Dark) | None => settings.text(ids::APPEARANCE_DARK_THEME, window),
        }
    } else {
        settings.text(ids::APPEARANCE_THEME, window)
    };

    let builtin = builtin_from_id(&chosen_id).unwrap_or(match system_scheme {
        Some(ThemeType::Light) => BuiltinTheme::Light,
        Some(ThemeType::HighContrastLight) => BuiltinTheme::HighContrastWhite,
        Some(ThemeType::HighContrastDark) => BuiltinTheme::HighContrastBlack,
        Some(ThemeType::Dark) | None => BuiltinTheme::Dark,
    });

    let accents = settings.list(ids::APPEARANCE_ACCENTS, window);
    let colours = settings.list(ids::APPEARANCE_COLOURS, window);
    let picks = picks_from_settings(builtin.id(), &accents, &colours);
    let resolved = builtin_resolved(builtin, &picks);
    (builtin.id().to_owned(), resolved)
}

fn font_from_settings(settings: &SettingsEntity, window: WindowId) -> (SharedString, f32) {
    let family_raw = settings.text(ids::PROGRAM_FONT, window);
    let family = if family_raw.trim().is_empty() {
        SharedString::new_static(DEFAULT_UI_FONT_FAMILY)
    } else {
        SharedString::from(family_raw)
    };
    let size_raw = settings.integer(ids::PROGRAM_FONT_SIZE, window);
    let size_px = if size_raw <= 0 {
        DEFAULT_UI_FONT_PX
    } else {
        (size_raw as f32).clamp(MIN_UI_FONT_PX, MAX_UI_FONT_PX)
    };
    (family, size_px)
}

/// Applies the theme, UI font, and interface language stored in `settings` onto GPUI globals.
pub fn apply_settings_to_app(
    settings: &Entity<SettingsEntity>,
    i18n: &Entity<I18nEntity>,
    system_scheme: Option<ThemeType>,
    cx: &mut App,
) {
    let (theme_id, resolved, font_family, font_size, language) = {
        let s = settings.read(cx);
        let (id, resolved) = resolve_theme_from_settings(s, system_scheme, WindowId(0));
        let (family, size_px) = font_from_settings(s, WindowId(0));
        let lang = s.text(ids::PROGRAM_LANGUAGE, WindowId(0));
        (id, resolved, family, size_px, lang)
    };

    set_active_theme(theme_id, resolved, cx);
    apply_font_to_gpui(font_family, font_size, false, cx);

    if i18n.read(cx).language() != language {
        i18n.update(cx, |entity, cx| {
            entity.set_language(&language, cx);
        });
    }
}

fn apply_font_to_gpui(family: SharedString, size_px: f32, force_bump: bool, cx: &mut App) {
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
    if cx.has_global::<Theme>() {
        Theme::update(cx, |theme| {
            theme.font_family = family;
            theme.font_size = px(size_px);
        });
    }
    cx.refresh_windows();
}

fn is_appearance_id(id: &str) -> bool {
    id.starts_with("appearance.")
}

fn is_font_id(id: &str) -> bool {
    id == ids::PROGRAM_FONT || id == ids::PROGRAM_FONT_SIZE
}

fn is_language_id(id: &str) -> bool {
    id == ids::PROGRAM_LANGUAGE
}

/// Applies startup theme/font/language from [`SettingsHandle`] and subscribes to every future
/// [`SettingsChanged`] event so changes take effect live across all windows and dialogs (`#1698`).
pub fn install_settings_live_sync(cx: &mut App) -> Subscription {
    let settings = cx.global::<SettingsHandle>().0.clone();
    let i18n = cx.global::<I18nHandle>().0.clone();
    let system_scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);

    apply_settings_to_app(&settings, &i18n, system_scheme, cx);

    cx.subscribe(&settings, move |settings, event: &SettingsChanged, cx| {
        let scheme = cx.try_global::<SystemColorScheme>().and_then(|s| s.0);
        let appearance_changed =
            event.full_reload || event.changed_ids.iter().any(|id| is_appearance_id(id));
        let font_changed = event.full_reload || event.changed_ids.iter().any(|id| is_font_id(id));
        let language_changed =
            event.full_reload || event.changed_ids.iter().any(|id| is_language_id(id));

        if appearance_changed {
            let (theme_id, resolved) =
                resolve_theme_from_settings(settings.read(cx), scheme, WindowId(0));
            set_active_theme(theme_id, resolved, cx);
        }
        if font_changed {
            let (family, size_px) = font_from_settings(settings.read(cx), WindowId(0));
            apply_font_to_gpui(family, size_px, true, cx);
        }
        if language_changed {
            let lang = settings.read(cx).text(ids::PROGRAM_LANGUAGE, WindowId(0));
            if i18n.read(cx).language() != lang {
                i18n.update(cx, |entity, cx| {
                    entity.set_language(&lang, cx);
                });
            }
        }
    })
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
            if id == "trust.folders" {
                let kept = entity.list(id, WindowId(0));
                if let SettingValue::List(list) = value {
                    let filtered: Vec<String> = list
                        .iter()
                        .filter(|folder| kept.contains(folder))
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
