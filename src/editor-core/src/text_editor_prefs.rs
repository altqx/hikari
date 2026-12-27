use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};

/// Minimum custom font size accepted for `textEditor.fontSize`.
pub const MIN_TEXT_EDITOR_FONT_SIZE: i32 = 6;

/// Maximum custom font size accepted for `textEditor.fontSize`.
pub const MAX_TEXT_EDITOR_FONT_SIZE: i32 = 72;

/// Resolved text-editor display and typing preferences from `textEditor.*`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TextEditorPreferences {
    pub change_quotes: bool,
    pub font_size: Option<i32>,
    pub hide_status_bar: bool,
}

/// Normalizes a raw `textEditor.fontSize` setting value (`<= 0` means follow the UI font size).
pub fn normalize_text_editor_font_size(raw: i64) -> Option<i32> {
    if raw <= 0 {
        return None;
    }
    let clamped = raw.clamp(
        i64::from(MIN_TEXT_EDITOR_FONT_SIZE),
        i64::from(MAX_TEXT_EDITOR_FONT_SIZE),
    ) as i32;
    Some(clamped)
}

/// Steps the Line editor font size by `delta` points, starting from `fallback_points` when unset.
pub fn step_text_editor_font_size(current: Option<i32>, fallback_points: f32, delta: i32) -> i32 {
    let base = match current {
        Some(points) => points,
        None if fallback_points.is_finite() => fallback_points.round() as i32,
        None => MIN_TEXT_EDITOR_FONT_SIZE,
    }
    .clamp(MIN_TEXT_EDITOR_FONT_SIZE, MAX_TEXT_EDITOR_FONT_SIZE);
    base.saturating_add(delta)
        .clamp(MIN_TEXT_EDITOR_FONT_SIZE, MAX_TEXT_EDITOR_FONT_SIZE)
}

/// Reads `textEditor.{changeQuotes,fontSize,hideStatusBar}` fresh from `settings`.
pub fn text_editor_preferences_from_settings<S: SettingsStorage>(
    settings: &Settings<S>,
) -> TextEditorPreferences {
    TextEditorPreferences {
        change_quotes: settings.boolean(ids::TEXT_EDITOR_CHANGE_QUOTES),
        font_size: normalize_text_editor_font_size(settings.integer(ids::TEXT_EDITOR_FONT_SIZE)),
        hide_status_bar: settings.boolean(ids::TEXT_EDITOR_HIDE_STATUS_BAR),
    }
}

/// Reads `textEditor.{changeQuotes,fontSize,hideStatusBar}` fresh from `hub` for `window`.
pub fn text_editor_preferences_from_hub(hub: &Hub, window: WindowId) -> TextEditorPreferences {
    TextEditorPreferences {
        change_quotes: hub.boolean(ids::TEXT_EDITOR_CHANGE_QUOTES, window),
        font_size: normalize_text_editor_font_size(hub.integer(ids::TEXT_EDITOR_FONT_SIZE, window)),
        hide_status_bar: hub.boolean(ids::TEXT_EDITOR_HIDE_STATUS_BAR, window),
    }
}

/// Converts straight ASCII double quotes outside `{...}` ASS override blocks to typographic
/// quotes when `prefs.change_quotes` is enabled; returns `text` unchanged otherwise.
pub fn apply_smart_quotes(text: &str, prefs: &TextEditorPreferences) -> String {
    if !prefs.change_quotes || !text.contains('"') {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut in_override = false;
    let mut open_quote = true;
    for ch in text.chars() {
        match ch {
            '{' => {
                in_override = true;
                out.push(ch);
            }
            '}' => {
                in_override = false;
                out.push(ch);
            }
            '"' if !in_override => {
                out.push(if open_quote { '“' } else { '”' });
                open_quote = !open_quote;
            }
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};

    use super::{
        MAX_TEXT_EDITOR_FONT_SIZE, MIN_TEXT_EDITOR_FONT_SIZE, TextEditorPreferences,
        apply_smart_quotes, normalize_text_editor_font_size, step_text_editor_font_size,
        text_editor_preferences_from_hub, text_editor_preferences_from_settings,
    };

    #[test]
    fn text_editor_preferences_clamp_font_size_and_transform_quotes_outside_override_blocks() {
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        assert_eq!(
            text_editor_preferences_from_settings(&settings),
            TextEditorPreferences {
                change_quotes: false,
                font_size: None,
                hide_status_bar: false,
            }
        );

        assert_eq!(normalize_text_editor_font_size(0), None);
        assert_eq!(normalize_text_editor_font_size(-5), None);
        assert_eq!(
            normalize_text_editor_font_size(3),
            Some(MIN_TEXT_EDITOR_FONT_SIZE)
        );
        assert_eq!(
            normalize_text_editor_font_size(99),
            Some(MAX_TEXT_EDITOR_FONT_SIZE)
        );
        assert_eq!(step_text_editor_font_size(None, 10.0, 1), 11);
        assert_eq!(step_text_editor_font_size(None, 10.0, -1), 9);
        assert_eq!(step_text_editor_font_size(None, 10.4, 1), 11);
        assert_eq!(
            step_text_editor_font_size(Some(MIN_TEXT_EDITOR_FONT_SIZE), 10.0, -1),
            MIN_TEXT_EDITOR_FONT_SIZE
        );
        assert_eq!(
            step_text_editor_font_size(Some(MAX_TEXT_EDITOR_FONT_SIZE), 10.0, 1),
            MAX_TEXT_EDITOR_FONT_SIZE
        );
        assert_eq!(
            step_text_editor_font_size(Some(MAX_TEXT_EDITOR_FONT_SIZE), 10.0, i32::MAX),
            MAX_TEXT_EDITOR_FONT_SIZE
        );
        assert_eq!(
            step_text_editor_font_size(None, f32::NAN, 0),
            MIN_TEXT_EDITOR_FONT_SIZE
        );

        settings.set(ids::TEXT_EDITOR_CHANGE_QUOTES, true).unwrap();
        settings.set(ids::TEXT_EDITOR_FONT_SIZE, 2_i64).unwrap();
        settings
            .set(ids::TEXT_EDITOR_HIDE_STATUS_BAR, true)
            .unwrap();
        let prefs = text_editor_preferences_from_settings(&settings);
        assert_eq!(prefs.font_size, Some(MIN_TEXT_EDITOR_FONT_SIZE));
        assert!(prefs.change_quotes);
        assert!(prefs.hide_status_bar);

        assert_eq!(
            apply_smart_quotes(r#"{\fn"Arial"}He said "hi" to "me"."#, &prefs),
            "{\\fn\"Arial\"}He said “hi” to “me”."
        );
        assert_eq!(
            apply_smart_quotes(
                r#"He said "hi"."#,
                &TextEditorPreferences {
                    change_quotes: false,
                    ..prefs
                }
            ),
            r#"He said "hi"."#
        );

        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        hub.set(ids::TEXT_EDITOR_FONT_SIZE, 500_i64).unwrap();
        hub.set(ids::TEXT_EDITOR_HIDE_STATUS_BAR, true).unwrap();
        let hub_prefs = text_editor_preferences_from_hub(&hub, window);
        assert_eq!(hub_prefs.font_size, Some(MAX_TEXT_EDITOR_FONT_SIZE));
        assert!(hub_prefs.hide_status_bar);
        assert!(!hub_prefs.change_quotes);
    }
}
