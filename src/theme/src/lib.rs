#![forbid(unsafe_code)]

pub mod colour;
pub mod parse;
pub mod tokens;

pub use colour::Colour;
pub use parse::{
    accent_from_setting_list, builtin_file, builtin_json, builtin_resolved, check_contrast,
    default_accent, load, parse, picks_from_settings, resolve, user_colours_from_setting_list,
};
pub use tokens::{
    AccentChoice, AudioColours, BuiltinTheme, ContentColours, GRID_LABEL_NAMES, GridColours,
    GridLabel, PORT_KIND_COUNT, PORT_KIND_NAMES, PortKind, ROLE_COUNT, ROLE_NAMES, ResolvedTheme,
    Roles, SYNTAX_ROLE_COUNT, SYNTAX_ROLE_NAMES, SyntaxRole, ThemeFile, ThemeMetrics, ThemePicks,
    ThemeProblem, ThemeRole, ThemeType, VisualToolColours,
};
