use crate::colour::Colour;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ThemeType {
    Light,
    #[default]
    Dark,
    HighContrastLight,
    HighContrastDark,
}

impl ThemeType {
    pub const ALL: [Self; 4] = [
        Self::Light,
        Self::Dark,
        Self::HighContrastLight,
        Self::HighContrastDark,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::HighContrastLight => "highContrastLight",
            Self::HighContrastDark => "highContrastDark",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.name() == name)
    }

    pub const fn is_dark(self) -> bool {
        matches!(self, Self::Dark | Self::HighContrastDark)
    }

    pub const fn is_high_contrast(self) -> bool {
        matches!(self, Self::HighContrastLight | Self::HighContrastDark)
    }
}

/// Built-in HikariSub themes shipped in `assets/themes/*.json`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum BuiltinTheme {
    Light,
    #[default]
    Dark,
    HighContrastWhite,
    HighContrastBlack,
}

impl BuiltinTheme {
    pub const ALL: [Self; 4] = [
        Self::Light,
        Self::Dark,
        Self::HighContrastWhite,
        Self::HighContrastBlack,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
            Self::HighContrastWhite => "highContrastWhite",
            Self::HighContrastBlack => "highContrastBlack",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|b| b.id() == id)
    }

    pub const fn of_type(theme_type: ThemeType) -> Self {
        match theme_type {
            ThemeType::Light => Self::Light,
            ThemeType::Dark => Self::Dark,
            ThemeType::HighContrastLight => Self::HighContrastWhite,
            ThemeType::HighContrastDark => Self::HighContrastBlack,
        }
    }

    /// The built-in theme painted for `chosen`, switching to the `pair` theme of the
    /// system's side when following a known system scheme.
    pub fn effective(
        chosen: &str,
        follow_system: bool,
        system_dark: Option<bool>,
        pair: impl Fn(ThemeType) -> String,
    ) -> Self {
        let chosen = Self::from_id(chosen).unwrap_or_default();
        let Some(dark) = system_dark.filter(|_| follow_system) else {
            return chosen;
        };
        let side = match (chosen.theme_type().is_high_contrast(), dark) {
            (true, true) => ThemeType::HighContrastDark,
            (true, false) => ThemeType::HighContrastLight,
            (false, true) => ThemeType::Dark,
            (false, false) => ThemeType::Light,
        };
        Self::from_id(&pair(side))
            .filter(|paired| paired.theme_type() == side)
            .unwrap_or(Self::of_type(side))
    }

    pub const fn theme_type(self) -> ThemeType {
        match self {
            Self::Light => ThemeType::Light,
            Self::Dark => ThemeType::Dark,
            Self::HighContrastWhite => ThemeType::HighContrastLight,
            Self::HighContrastBlack => ThemeType::HighContrastDark,
        }
    }
}

pub const ROLE_COUNT: usize = 18;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(usize)]
pub enum ThemeRole {
    Background = 0,
    Panel = 1,
    Raised = 2,
    Field = 3,
    Text = 4,
    Muted = 5,
    Line = 6,
    Control = 7,
    Disabled = 8,
    Accent = 9,
    OnAccent = 10,
    Select = 11,
    Hover = 12,
    Pressed = 13,
    Focus = 14,
    Danger = 15,
    Warning = 16,
    Success = 17,
}

pub const ROLE_NAMES: [&str; ROLE_COUNT] = [
    "background",
    "panel",
    "raised",
    "field",
    "text",
    "muted",
    "line",
    "control",
    "disabled",
    "accent",
    "onAccent",
    "select",
    "hover",
    "pressed",
    "focus",
    "danger",
    "warning",
    "success",
];

impl ThemeRole {
    pub const ALL: [Self; ROLE_COUNT] = [
        Self::Background,
        Self::Panel,
        Self::Raised,
        Self::Field,
        Self::Text,
        Self::Muted,
        Self::Line,
        Self::Control,
        Self::Disabled,
        Self::Accent,
        Self::OnAccent,
        Self::Select,
        Self::Hover,
        Self::Pressed,
        Self::Focus,
        Self::Danger,
        Self::Warning,
        Self::Success,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        ROLE_NAMES[self as usize]
    }

    pub fn from_name(name: &str) -> Option<Self> {
        ROLE_NAMES
            .iter()
            .position(|&n| n == name)
            .map(|idx| Self::ALL[idx])
    }

    pub const fn allows_alpha(self) -> bool {
        matches!(self, Self::Hover | Self::Pressed)
    }

    pub const fn is_user_colour_allowed(self) -> bool {
        !matches!(
            self,
            Self::OnAccent | Self::Hover | Self::Pressed | Self::Focus
        )
    }
}

/// Resolved interface role colours.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Roles {
    values: [Colour; ROLE_COUNT],
}

impl Roles {
    pub const fn from_array(values: [Colour; ROLE_COUNT]) -> Self {
        Self { values }
    }

    pub const fn as_array(&self) -> &[Colour; ROLE_COUNT] {
        &self.values
    }

    pub const fn get(&self, role: ThemeRole) -> Colour {
        self.values[role.index()]
    }

    pub fn set(&mut self, role: ThemeRole, colour: Colour) {
        self.values[role.index()] = colour;
    }

    pub const fn background(&self) -> Colour {
        self.get(ThemeRole::Background)
    }

    pub const fn panel(&self) -> Colour {
        self.get(ThemeRole::Panel)
    }

    pub const fn raised(&self) -> Colour {
        self.get(ThemeRole::Raised)
    }

    pub const fn field(&self) -> Colour {
        self.get(ThemeRole::Field)
    }

    pub const fn text(&self) -> Colour {
        self.get(ThemeRole::Text)
    }

    pub const fn muted(&self) -> Colour {
        self.get(ThemeRole::Muted)
    }

    pub const fn line(&self) -> Colour {
        self.get(ThemeRole::Line)
    }

    pub const fn control(&self) -> Colour {
        self.get(ThemeRole::Control)
    }

    pub const fn disabled(&self) -> Colour {
        self.get(ThemeRole::Disabled)
    }

    pub const fn accent(&self) -> Colour {
        self.get(ThemeRole::Accent)
    }

    pub const fn on_accent(&self) -> Colour {
        self.get(ThemeRole::OnAccent)
    }

    pub const fn select(&self) -> Colour {
        self.get(ThemeRole::Select)
    }

    pub const fn hover(&self) -> Colour {
        self.get(ThemeRole::Hover)
    }

    pub const fn pressed(&self) -> Colour {
        self.get(ThemeRole::Pressed)
    }

    pub const fn focus(&self) -> Colour {
        self.get(ThemeRole::Focus)
    }

    pub const fn danger(&self) -> Colour {
        self.get(ThemeRole::Danger)
    }

    pub const fn warning(&self) -> Colour {
        self.get(ThemeRole::Warning)
    }

    pub const fn success(&self) -> Colour {
        self.get(ThemeRole::Success)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccentChoice {
    pub id: String,
    pub title: String,
    pub accent: Colour,
    pub on_accent: Option<Colour>,
    pub select: Colour,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum GridLabel {
    Normal = 0,
    Modified = 1,
    Saved = 2,
    Doubtful = 3,
}

pub const GRID_LABEL_NAMES: [&str; 4] = ["normal", "modified", "saved", "doubtful"];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridColours {
    pub alternate: Colour,
    pub warning: Colour,
    pub comment: Colour,
    pub comparison: [Colour; 5],
    pub comparison_selection: Option<Colour>,
    pub labels: [Colour; 4],
}

pub const SYNTAX_ROLE_COUNT: usize = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum SyntaxRole {
    Default = 0,
    CurlyBraces = 1,
    Operators = 2,
    Names = 3,
    Values = 4,
    SplitAndDrawings = 5,
    TemplateVariables = 6,
    TemplateCodeMarks = 7,
    TemplateFunctions = 8,
    TemplateKeywords = 9,
    TemplateStrings = 10,
    DrawingX = 11,
    DrawingY = 12,
}

pub const SYNTAX_ROLE_NAMES: [&str; SYNTAX_ROLE_COUNT] = [
    "default",
    "curlyBraces",
    "operators",
    "names",
    "values",
    "splitAndDrawings",
    "templateVariables",
    "templateCodeMarks",
    "templateFunctions",
    "templateKeywords",
    "templateStrings",
    "drawingX",
    "drawingY",
];

pub const PORT_KIND_COUNT: usize = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum PortKind {
    Units = 0,
    Tags = 1,
    Number = 2,
    Text = 3,
    Colour = 4,
    Point = 5,
    Bool = 6,
    Drawing = 7,
    Texture = 8,
}

pub const PORT_KIND_NAMES: [&str; PORT_KIND_COUNT] = [
    "units", "tags", "number", "text", "colour", "point", "bool", "drawing", "texture",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioColours {
    pub background: Colour,
    pub line_start: Colour,
    pub line_end: Colour,
    pub inactive_boundary: Colour,
    pub cursor: Colour,
    pub second_boundaries: Colour,
    pub keyframe: Colour,
    pub selection_background: Option<Colour>,
    pub selection_modified: Option<Colour>,
    pub inactive_background: Colour,
    pub waveform: Colour,
    pub waveform_inactive: Colour,
    pub waveform_modified: Colour,
    pub waveform_selected: Option<Colour>,
    pub timescale_background: Colour,
    pub timescale_text: Colour,
    pub spectrum_background: Colour,
    pub spectrum_echo: Colour,
    pub spectrum_inner: Colour,
    pub line_boundary_mark: Colour,
    pub syllable_boundaries: Colour,
    pub syllable_text: Colour,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VisualToolColours {
    pub handle: Colour,
    pub handle_selected: Colour,
    pub handle_border: Colour,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ContentColours {
    pub spellcheck: Colour,
    pub grammar: Colour,
    pub grid: GridColours,
    pub syntax: [Option<Colour>; SYNTAX_ROLE_COUNT],
    pub ports: [Colour; PORT_KIND_COUNT],
    pub audio: AudioColours,
    pub visual_tools: VisualToolColours,
}

impl ContentColours {
    pub const fn port(&self, kind: PortKind) -> Colour {
        self.ports[kind as usize]
    }

    pub const fn syntax_colour(&self, role: SyntaxRole) -> Option<Colour> {
        self.syntax[role as usize]
    }
}

/// A parsed theme JSON file; omitted optional keys are `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemeFile {
    pub theme_type: ThemeType,
    pub roles: [Option<Colour>; ROLE_COUNT],
    pub accents: Vec<AccentChoice>,
    pub user_colours: Vec<ThemeRole>,
    pub content: ContentColours,
}

/// Every colour resolved for painting, including derived defaults and user picks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResolvedTheme {
    pub theme_type: ThemeType,
    pub roles: Roles,
    pub content: ContentColours,
}

impl ResolvedTheme {
    pub fn tint_fill(&self, ink: Colour, alpha: f32) -> Colour {
        if self.theme_type.is_high_contrast() {
            return self.roles.panel();
        }
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        ink.with_alpha(a)
    }

    pub fn danger_fill(&self) -> Colour {
        self.tint_fill(self.roles.danger(), 0.18)
    }

    pub fn success_fill(&self) -> Colour {
        self.tint_fill(self.roles.success(), 0.14)
    }
}

/// User overrides layered on top of a theme file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThemePicks {
    pub accent: String,
    pub colours: BTreeMap<ThemeRole, Colour>,
}

/// Schema or contrast check failure on a theme file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeProblem {
    pub path: String,
    pub message: String,
}

/// Shared interface geometry metrics from HikariSub's visual language.
pub struct ThemeMetrics;

impl ThemeMetrics {
    pub const RADIUS: f32 = 4.0;
    pub const POPUP_RADIUS: f32 = 6.0;
    pub const CONTROL_HEIGHT: f32 = 24.0;
    pub const SMALL_CONTROL_HEIGHT: f32 = 22.0;
    pub const HEADER_HEIGHT: f32 = 30.0;
    pub const TITLE_BAR_HEIGHT: f32 = 36.0;
    pub const DIALOG_TITLE_BAR_HEIGHT: f32 = 32.0;
    pub const STATUS_BAR_HEIGHT: f32 = 24.0;
    pub const GRID_ROW_HEIGHT: f32 = 22.0;
    pub const GRID_HEADER_HEIGHT: f32 = 24.0;
    pub const SPACING: [f32; 5] = [4.0, 8.0, 12.0, 16.0, 24.0];
}

#[cfg(test)]
mod tests {
    use super::{BuiltinTheme, ThemeType};

    #[test]
    fn effective_theme_follows_the_system_side_like_qt() {
        let pairs = |side: ThemeType| match side {
            ThemeType::Light => "light".to_owned(),
            ThemeType::Dark => "highContrastBlack".to_owned(),
            ThemeType::HighContrastLight => "highContrastWhite".to_owned(),
            ThemeType::HighContrastDark => "dark".to_owned(),
        };
        let cases = [
            ("light", false, Some(true), BuiltinTheme::Light),
            ("light", true, None, BuiltinTheme::Light),
            ("dark", true, Some(false), BuiltinTheme::Light),
            ("light", true, Some(true), BuiltinTheme::Dark),
            (
                "highContrastBlack",
                true,
                Some(false),
                BuiltinTheme::HighContrastWhite,
            ),
            (
                "highContrastWhite",
                true,
                Some(true),
                BuiltinTheme::HighContrastBlack,
            ),
            ("plugin.missing", false, None, BuiltinTheme::Dark),
        ];
        for (chosen, follow, system_dark, expected) in cases {
            assert_eq!(
                BuiltinTheme::effective(chosen, follow, system_dark, pairs),
                expected,
                "{chosen} follow={follow} system_dark={system_dark:?}"
            );
        }
    }
}
