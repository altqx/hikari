use gpui::{App, Global};

use crate::parse::builtin_file;
use crate::tokens::{BuiltinTheme, ThemeFile, ThemeType};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThemeName {
    BuiltIn(BuiltinTheme),
    Plugin { title: String, plugin: String },
}

/// A colour theme the user can choose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColourTheme {
    pub id: String,
    pub name: ThemeName,
    pub file: ThemeFile,
}

impl From<BuiltinTheme> for ColourTheme {
    fn from(theme: BuiltinTheme) -> Self {
        Self {
            id: theme.id().to_owned(),
            name: ThemeName::BuiltIn(theme),
            file: builtin_file(theme),
        }
    }
}

/// The colour themes of the plugins that are on.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PluginColourThemes(pub Vec<ColourTheme>);

impl Global for PluginColourThemes {}

/// Every colour theme the user can choose, the built-in ones first.
pub fn colour_themes(cx: &App) -> Vec<ColourTheme> {
    let from_plugins = cx.try_global::<PluginColourThemes>();
    BuiltinTheme::ALL
        .into_iter()
        .map(ColourTheme::from)
        .chain(from_plugins.into_iter().flat_map(|themes| themes.0.clone()))
        .collect()
}

/// The theme painted for `chosen`, switching to the `pair` theme of the system's side when
/// following a known system scheme. A theme that isn't in `themes` gives way to a built-in one.
pub fn effective_colour_theme(
    themes: &[ColourTheme],
    chosen: &str,
    follow_system: bool,
    system_dark: Option<bool>,
    pair: impl Fn(ThemeType) -> String,
) -> ColourTheme {
    let find = |id: &str| themes.iter().find(|theme| theme.id == id).cloned();
    let chosen = find(chosen).unwrap_or_else(|| BuiltinTheme::default().into());
    let Some(dark) = system_dark.filter(|_| follow_system) else {
        return chosen;
    };
    let side = match (chosen.file.theme_type.is_high_contrast(), dark) {
        (true, true) => ThemeType::HighContrastDark,
        (true, false) => ThemeType::HighContrastLight,
        (false, true) => ThemeType::Dark,
        (false, false) => ThemeType::Light,
    };
    find(&pair(side))
        .filter(|paired| paired.file.theme_type == side)
        .unwrap_or_else(|| BuiltinTheme::of_type(side).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shown_theme_follows_the_system_side() {
        let nord = ColourTheme {
            id: "plugin:org.example.pack/nord".to_owned(),
            name: ThemeName::Plugin {
                title: "Nord".to_owned(),
                plugin: "Pack".to_owned(),
            },
            file: builtin_file(BuiltinTheme::Dark),
        };
        let mut themes: Vec<ColourTheme> = BuiltinTheme::ALL.map(ColourTheme::from).into();
        themes.push(nord.clone());
        let pairs = |side: ThemeType| match side {
            ThemeType::Light => "highContrastBlack".to_owned(),
            ThemeType::Dark => nord.id.clone(),
            ThemeType::HighContrastLight => "highContrastWhite".to_owned(),
            ThemeType::HighContrastDark => "dark".to_owned(),
        };
        let cases = [
            ("light", false, Some(true), "light"),
            ("light", true, None, "light"),
            ("dark", true, Some(false), "light"),
            ("light", true, Some(true), nord.id.as_str()),
            (nord.id.as_str(), false, Some(false), nord.id.as_str()),
            ("highContrastBlack", true, Some(false), "highContrastWhite"),
            ("highContrastWhite", true, Some(true), "highContrastBlack"),
            ("plugin:org.example.gone/nord", false, None, "dark"),
        ];
        for (chosen, follow, system_dark, expected) in cases {
            let shown = effective_colour_theme(&themes, chosen, follow, system_dark, pairs);
            assert_eq!(
                shown.id, expected,
                "{chosen} follow={follow} system_dark={system_dark:?}"
            );
        }
    }
}
