#![forbid(unsafe_code)]

pub mod clipper;
pub mod crosshair;
pub mod format;
pub mod position;
pub mod position_commands;
pub mod script;
pub mod script_resolution;
pub mod style;
pub mod timebase;
pub mod tools;
pub mod view;

pub use clipper::HikariShapeClipper;
pub use crosshair::{
    CrossCoefficients, CrosshairTool, copy_coordinates_text, cross_coefficients, cross_script_point,
};
pub use format::{append_float_text, float_text, formatted_2dp, time_text};
pub use position::{MoveTool, PositionData, PositionTool, position_alignment_keys};
pub use script::{
    HELPER_COLOUR, LinePosition, MoveTable, ScriptState, TextSize, additional_position,
    calc_move_position, change_text, default_position, draw_arrow, draw_circle, draw_cross,
    draw_dashed_line, draw_helper_line, draw_rect, drawing_size, edits_translation, end_ms,
    line_position, line_style, line_text, move_interval, move_times, posn_scale, replace_tag,
    script_line, start_ms, text_size, zeroit,
};
pub use script_resolution::{
    Resolution, SCRIPT_RESOLUTION_STEP, lacks_script_resolution, layout_resolution,
    legacy_script_resolution, players_script_resolution, script_resolution, set_script_resolution,
    stamp_script_resolution, suggested_script_resolution, written_script_resolution,
};
pub use style::{Colour, StyleValues, decode_colour, decode_style, decode_styles};
pub use timebase::LegacyTimebase;
pub use tools::{
    BatchPicker, FAMILY_COUNT, Family, FamilyInfo, Gesture, HandleColours, Key,
    LEGACY_FAMILY_COUNT, LastChange, LineWarning, NamedHandle, Overlay, OverlayCircle, OverlayLine,
    OverlayPolygon, OverlayText, Pointer, PointerButton, PointerKind, PointerShape, Replacement,
    Segment, SegmentEdit, ToolNotice, ToolOption, ToolOptionKind, ToolValue, VALUE_LIMIT,
    ValueEdit, VisualHost, VisualTool, edge_pointer_shape, families, family_info, family_of_hotkey,
    is_arrow_key, keys, line_warning, named_handle_at, nudge_direction, parse_value, rail_order,
    translation_mode, unit_of, vector_clip_option_of_hotkey,
};
pub use view::{
    AspectPair, EdgeRect, IntRect, PointD, PointF, RectD, ScrollAction, SourceGeometry, VideoView,
    ZoomModel, source_aspect, source_aspect_ratio, wheel_zoom_percent,
};

/// Instantiates a visual tool for `family`, returning `None` for families not yet ported.
pub fn make_visual_tool(family: Family) -> Option<Box<dyn VisualTool>> {
    match family {
        Family::Crosshair => Some(Box::new(CrosshairTool::new())),
        Family::Position => Some(Box::new(PositionTool::new())),
        Family::Move => Some(Box::new(MoveTool::new())),
        _ => None,
    }
}
