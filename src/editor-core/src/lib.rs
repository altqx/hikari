#![forbid(unsafe_code)]

pub mod colour;
pub mod measures {
    pub use hikari_line_measures::{LineMeasures, MeasureOptions, legacy_cps, measure_line};
}
pub mod screen_sampler;
pub mod syntax;
pub mod tag_buttons;

pub use colour::{
    Channels, ColourPickerState, MAX_RECENT_COLOURS, TagColour, ass_colour_text, clip_colour_value,
    colour_to_html, hsl_to_hsv, hsl_to_rgb, hsv_to_hsl, hsv_to_rgb, html_to_colour,
    parse_ass_colour, rgb_to_hsl, rgb_to_hsv,
};
pub use hikari_line_measures::{LineMeasures, MeasureOptions, legacy_cps, measure_line};
pub use screen_sampler::{
    PointerButton, PointerButtons, PointerEvent, PointerEventKind, PortalEvent, PortalFailure,
    REGRAB_INTERVAL_MS, REGRAB_MAX_TRIES, SAMPLE_GRID_SIZE, SAMPLE_MAGNIFICATION, ScreenPoint,
    ScreenRect, ScreenSamplerBackend, ScreenSamplerRoute, ScreenSamplerState,
    ScreenSamplerUnavailableReason, ScreenSize, move_to_pointer_origin, route_for,
};
pub use syntax::{
    SYNTAX_ROLE_COUNT, SyntaxRole, SyntaxRun, TextState, colour_runs, colour_runs_into, text_state,
};
pub use tag_buttons::{
    MAX_TAG_BUTTONS, TAG_BUTTON_ICON_ROLES, TagButton, TagButtonProblem, TagButtonType,
    TagButtonsStore, is_known_tag_button_icon, validate_tag_button,
};
