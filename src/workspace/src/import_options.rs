use hikari_ass::TextImportOptions;
use hikari_ass::lyrics_import::LyricsOptions;
use hikari_settings::{Hub, SetError, Settings, SettingsStorage, WindowId, ids};
use serde_json::{Value, json};

/// Maximum duration in milliseconds accepted for lyrics import gap and last-line timing.
pub const MAX_LYRICS_OPTION_MS: i64 = 3_600_000;

/// Maximum UTF-8 scalar count accepted for `actorSeparator` and `commentStarter`.
pub const MAX_TEXT_IMPORT_OPTION_CHARS: usize = 16;

/// Persisted preferences stored in `lyrics.importOptions`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LyricsImportPreferences {
    pub gap: i64,
    pub gap_on: bool,
    pub last_line: i64,
}

impl Default for LyricsImportPreferences {
    fn default() -> Self {
        let defaults = LyricsOptions::default();
        Self {
            gap: 0,
            gap_on: false,
            last_line: defaults.last_line,
        }
    }
}

impl LyricsImportPreferences {
    /// Converts stored preferences into [`LyricsOptions`] for `hikari_ass::lyrics_import::read_lyrics`.
    pub fn to_lyrics_options(self) -> LyricsOptions {
        let gap = self.gap.clamp(0, MAX_LYRICS_OPTION_MS);
        let last_line = self.last_line.clamp(0, MAX_LYRICS_OPTION_MS);
        LyricsOptions {
            gap: self.gap_on.then_some(gap),
            last_line,
        }
    }
}

fn parse_lyrics_import_json(raw: &str) -> LyricsImportPreferences {
    let mut prefs = LyricsImportPreferences::default();
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
        return prefs;
    };
    if let Some(gap) = map.get("gap").and_then(Value::as_i64) {
        prefs.gap = gap.clamp(0, MAX_LYRICS_OPTION_MS);
    }
    if let Some(gap_on) = map.get("gapOn").and_then(Value::as_bool) {
        prefs.gap_on = gap_on;
    }
    if let Some(last_line) = map.get("lastLine").and_then(Value::as_i64) {
        prefs.last_line = last_line.clamp(0, MAX_LYRICS_OPTION_MS);
    }
    prefs
}

fn encode_lyrics_import_json(prefs: LyricsImportPreferences) -> String {
    json!({
        "gap": prefs.gap.clamp(0, MAX_LYRICS_OPTION_MS),
        "gapOn": prefs.gap_on,
        "lastLine": prefs.last_line.clamp(0, MAX_LYRICS_OPTION_MS),
    })
    .to_string()
}

/// Reads `lyrics.importOptions` fresh from `settings`, falling back to defaults on invalid JSON.
pub fn load_lyrics_import_preferences<S: SettingsStorage>(
    settings: &Settings<S>,
) -> LyricsImportPreferences {
    parse_lyrics_import_json(&settings.text(ids::LYRICS_IMPORT_OPTIONS))
}

/// Reads `lyrics.importOptions` fresh from `hub` for `window`.
pub fn load_lyrics_import_preferences_for_window(
    hub: &Hub,
    window: WindowId,
) -> LyricsImportPreferences {
    parse_lyrics_import_json(&hub.text(ids::LYRICS_IMPORT_OPTIONS, window))
}

/// Persists `lyrics.importOptions` into `settings`.
pub fn save_lyrics_import_preferences<S: SettingsStorage>(
    settings: &mut Settings<S>,
    prefs: LyricsImportPreferences,
) -> Result<(), SetError> {
    settings.set(ids::LYRICS_IMPORT_OPTIONS, encode_lyrics_import_json(prefs))
}

/// Persists `lyrics.importOptions` into `hub`.
pub fn save_lyrics_import_preferences_for_hub(
    hub: &mut Hub,
    prefs: LyricsImportPreferences,
) -> Result<(), SetError> {
    hub.set(ids::LYRICS_IMPORT_OPTIONS, encode_lyrics_import_json(prefs))
}

fn clamp_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

fn parse_text_import_json(raw: &str) -> TextImportOptions {
    let mut opts = TextImportOptions::default();
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) else {
        return opts;
    };
    if let Some(sep) = map.get("actorSeparator").and_then(Value::as_str) {
        opts.actor_separator = clamp_chars(sep, MAX_TEXT_IMPORT_OPTION_CHARS);
    }
    if let Some(starter) = map.get("commentStarter").and_then(Value::as_str) {
        opts.comment_starter = clamp_chars(starter, MAX_TEXT_IMPORT_OPTION_CHARS);
    }
    if let Some(keep) = map.get("keepBlankLines").and_then(Value::as_bool) {
        opts.keep_blank_lines = keep;
    }
    if let Some(carry) = map.get("namesCarryOver").and_then(Value::as_bool) {
        opts.names_carry_over = carry;
    }
    opts
}

fn encode_text_import_json(opts: &TextImportOptions) -> String {
    json!({
        "actorSeparator": clamp_chars(&opts.actor_separator, MAX_TEXT_IMPORT_OPTION_CHARS),
        "commentStarter": clamp_chars(&opts.comment_starter, MAX_TEXT_IMPORT_OPTION_CHARS),
        "keepBlankLines": opts.keep_blank_lines,
        "namesCarryOver": opts.names_carry_over,
    })
    .to_string()
}

/// Reads `textImport.options` fresh from `settings`, falling back to defaults on invalid JSON.
pub fn load_text_import_options<S: SettingsStorage>(settings: &Settings<S>) -> TextImportOptions {
    parse_text_import_json(&settings.text(ids::TEXT_IMPORT_OPTIONS))
}

/// Reads `textImport.options` fresh from `hub` for `window`.
pub fn load_text_import_options_for_window(hub: &Hub, window: WindowId) -> TextImportOptions {
    parse_text_import_json(&hub.text(ids::TEXT_IMPORT_OPTIONS, window))
}

/// Persists `textImport.options` into `settings`.
pub fn save_text_import_options<S: SettingsStorage>(
    settings: &mut Settings<S>,
    opts: &TextImportOptions,
) -> Result<(), SetError> {
    settings.set(ids::TEXT_IMPORT_OPTIONS, encode_text_import_json(opts))
}

/// Persists `textImport.options` into `hub`.
pub fn save_text_import_options_for_hub(
    hub: &mut Hub,
    opts: &TextImportOptions,
) -> Result<(), SetError> {
    hub.set(ids::TEXT_IMPORT_OPTIONS, encode_text_import_json(opts))
}

#[cfg(test)]
mod tests {
    use hikari_ass::TextImportOptions;
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};

    use super::{
        LyricsImportPreferences, MAX_LYRICS_OPTION_MS, load_lyrics_import_preferences,
        load_lyrics_import_preferences_for_window, load_text_import_options,
        load_text_import_options_for_window, save_lyrics_import_preferences,
        save_lyrics_import_preferences_for_hub, save_text_import_options,
        save_text_import_options_for_hub,
    };

    #[test]
    fn import_options_roundtrip_clamp_and_recover_from_malformed_json() {
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());

        settings.set(ids::LYRICS_IMPORT_OPTIONS, "{broken").unwrap();
        settings.set(ids::TEXT_IMPORT_OPTIONS, "[1, 2]").unwrap();
        assert_eq!(
            load_lyrics_import_preferences(&settings),
            LyricsImportPreferences::default()
        );
        assert_eq!(
            load_text_import_options(&settings),
            TextImportOptions::default()
        );

        let lyrics_in = LyricsImportPreferences {
            gap: 9_999_999,
            gap_on: true,
            last_line: -50,
        };
        save_lyrics_import_preferences(&mut settings, lyrics_in).unwrap();
        let lyrics_out = load_lyrics_import_preferences(&settings);
        assert_eq!(lyrics_out.gap, MAX_LYRICS_OPTION_MS);
        assert!(lyrics_out.gap_on);
        assert_eq!(lyrics_out.last_line, 0);
        assert_eq!(
            lyrics_out.to_lyrics_options().gap,
            Some(MAX_LYRICS_OPTION_MS)
        );

        let text_in = TextImportOptions {
            actor_separator: " -> separator-too-long".to_owned(),
            comment_starter: "//".to_owned(),
            keep_blank_lines: true,
            names_carry_over: false,
        };
        save_text_import_options(&mut settings, &text_in).unwrap();
        let text_out = load_text_import_options(&settings);
        assert_eq!(text_out.actor_separator.chars().count(), 16);
        assert_eq!(text_out.comment_starter, "//");
        assert!(text_out.keep_blank_lines);
        assert!(!text_out.names_carry_over);

        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        save_lyrics_import_preferences_for_hub(
            &mut hub,
            LyricsImportPreferences {
                gap: 250,
                gap_on: true,
                last_line: 4000,
            },
        )
        .unwrap();
        assert_eq!(
            load_lyrics_import_preferences_for_window(&hub, window),
            LyricsImportPreferences {
                gap: 250,
                gap_on: true,
                last_line: 4000,
            }
        );
        save_text_import_options_for_hub(&mut hub, &text_out).unwrap();
        assert_eq!(load_text_import_options_for_window(&hub, window), text_out);
    }
}
