#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod all_tags;
pub mod all_tags_data;
pub mod clip;
pub mod clipper;
pub mod crosshair;
pub mod drawing;
pub mod format;
pub mod frame_bake;
pub mod gradient;
pub mod gradient_geometry;
pub mod layer_builders;
pub mod override_blocks;
pub mod perspective;
pub mod perspective_tracking;
pub mod position;
pub mod position_commands;
pub mod rotation;
pub mod scale;
pub mod script;
pub mod script_resolution;
pub mod shape_presets;
pub mod shift;
pub mod style;
pub mod tag_lerp;
pub mod text_on_path;
pub mod tiers;
pub mod timebase;
pub mod tools;
pub mod transform;
pub mod vector;
pub mod view;
pub mod visual_gradient;
pub mod visual_text_on_path;

pub use all_tags::{
    AllTagsChange, AllTagsSetPreview, AllTagsSlider, AllTagsTool, all_tags_set_preview,
    key_matches_accelerator,
};
pub use all_tags_data::{
    ALL_TAGS_MAX_DIGITS, ALL_TAGS_NUMBER_LIMIT, AllTagsCheck, AllTagsEdition, AllTagsNumber,
    AllTagsSetting, AllTagsStep, NumberField, all_tags_change_options,
    all_tags_change_options_help, all_tags_kind, all_tags_names, all_tags_paste_mode,
    all_tags_sections, all_tags_set_text, all_tags_value_names, default_all_tags,
    default_all_tags_text, num_ctrl_text, parse_all_tags, write_all_tags,
};
pub use clip::{RectangleClipTool, VectorClipTool};
pub use clipper::HikariShapeClipper;
pub use crosshair::{
    CrossCoefficients, CrosshairTool, copy_coordinates_text, cross_coefficients, cross_script_point,
};
pub use drawing::DrawingTool;
pub use format::{append_float_text, float_text, formatted_2dp, time_text};
pub use frame_bake::{BakeFrame, RetimeWindow, bake_animations, retime_animations};
pub use layer_builders::{
    BuiltLayers, CoveredLine, GlowLayer, LayerOptions, LayerPart, LayerPlan, LayerProblem,
    LayerSource, MAX_BUILT_LINES, MAX_GLOWS, MAX_SHADOW_STEPS, RepeatLayerError, UnderBorder,
    apply_layer_plan, build_layer_stacks, build_layers, plan_layers,
    repeat_layer_builders_from_settings,
};
pub use perspective::{
    BoxRect as PerspectiveBox, LineState as PerspectiveLineState, OrgMode, PLANE_KEY,
    PerspectiveTool, Quad, Reader as PerspectiveReader, StyleCache as PerspectiveStyleCache,
    TextMeasure as PerspectiveTextMeasure, Transform as PerspectiveTransform,
};
pub use perspective_tracking::{
    LineVisible, PowerPin, PowerPinFailure, PowerPinProblem, TrackedFrames, TrackingCheck,
    TrackingOptions, TrackingProblem, apply_tracking, check_tracking, derive_power_pin_track,
    parse_power_pin, tracked_frames, write_power_pin,
};
pub use position::{MoveTool, PositionData, PositionTool, position_alignment_keys};
pub use rotation::{RotationXYTool, RotationZTool, XYProjection, draw_xy_grid, project_xy};
pub use scale::ScaleTool;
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
pub use shape_presets::{
    ShapeNameCheck, ShapePreset, ShapesEdition, ShapesStep, default_shape_presets,
    default_shape_presets_text, parse_shape_presets, shape_list_choices, write_shape_presets,
};
pub use shift::{PositionShifterTool, ShiftElement, shift_kind};
pub use style::{Colour, StyleValues, decode_colour, decode_style, decode_styles, style_tag_value};
pub use tiers::{
    ClashAction, ClashChoice, EditHistory, Renamed, Renames, Tier, TierMark, TieredItem,
    combine_tiers, items_in, landing_name_by, mark_hidden, other_tier, other_tier_clash,
    same_name_ignoring_case, send_to_other_tier, tier_end, visible_items,
};
pub use timebase::LegacyTimebase;
pub use tools::{
    BatchPicker, FAMILY_COUNT, Family, FamilyInfo, Gesture, HandleColours, Key,
    LEGACY_FAMILY_COUNT, LastChange, LineWarning, NamedHandle, Overlay, OverlayCircle, OverlayLine,
    OverlayPolygon, OverlayText, Pointer, PointerButton, PointerKind, PointerShape, PreviewLines,
    Replacement, Segment, SegmentEdit, ToolNotice, ToolOption, ToolOptionKind, ToolValue,
    VALUE_LIMIT, ValueEdit, VisualHost, VisualTool, edge_pointer_shape, families, family_info,
    family_of_hotkey, is_arrow_key, keys, line_warning, named_handle_at, nudge_direction,
    parse_value, rail_order, translation_mode, unit_of, vector_clip_option_of_hotkey,
};
pub use vector::{
    CLIP_POINT_FORMAT, DEFAULT_SMOOTHING, VectorCallbacks, VectorEditor, VectorFrame, VectorPoint,
    dashed_lines, fit_stroke, flatten_curve, freehand_option, freehand_tolerance, freehand_values,
    parse_vector_points, point_circle, point_square, serialize_vector_points, smoothing_of,
};
pub use view::{
    AspectPair, EdgeRect, IntRect, PointD, PointF, RectD, ScrollAction, SourceGeometry, VideoView,
    ZoomModel, source_aspect, source_aspect_ratio, wheel_zoom_percent,
};
pub use visual_gradient::{
    GradientChange, GradientLineIn, GradientMaskShape, GradientMode, GradientProblem,
    GradientRefusal, GradientSource, GradientSpec, GradientTag, GradientTagStops, GradientTool,
    KeptGradient, gradient_change, gradient_changes, gradient_is_between_lines,
    gradient_problem_id, gradient_problem_text, gradient_shares_a_block, gradient_tags,
};
pub use visual_text_on_path::{TextOnPathProblem, TextOnPathTool, text_on_path_problem_text};

/// Instantiates a visual tool for `family`, returning `None` for families not yet ported.
pub fn make_visual_tool(family: Family) -> Option<Box<dyn VisualTool>> {
    match family {
        Family::Crosshair => Some(Box::new(CrosshairTool::new())),
        Family::Position => Some(Box::new(PositionTool::new())),
        Family::Move => Some(Box::new(MoveTool::new())),
        Family::Scale => Some(Box::new(ScaleTool::new())),
        Family::RotationZ => Some(Box::new(RotationZTool::new())),
        Family::RotationXY => Some(Box::new(RotationXYTool::new())),
        Family::Perspective => Some(Box::new(PerspectiveTool::new())),
        Family::RectangleClip => Some(Box::new(RectangleClipTool::new())),
        Family::VectorClip => Some(Box::new(VectorClipTool::new())),
        Family::Drawing => Some(Box::new(DrawingTool::new())),
        Family::PositionShifter => Some(Box::new(PositionShifterTool::new())),
        Family::Hydra => Some(Box::new(AllTagsTool::new())),
        Family::Gradient => Some(Box::new(GradientTool::new())),
        Family::TextOnPath => Some(Box::new(TextOnPathTool::new())),
    }
}
