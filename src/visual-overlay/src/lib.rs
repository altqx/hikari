#![forbid(unsafe_code)]

mod all_tags_window;
mod bar;
mod blur_glow_window;
mod chrome;
pub mod commands;
pub mod controller;
mod dialog_kit;
pub mod dialogs;
pub mod fullscreen;
mod fullscreen_typesetting;
mod grid_lines;
mod guide;
mod host;
mod interpolate_window;
mod motion_window;
pub mod overlay;
pub mod paint;
mod preset_lists;
mod rail;
mod shapes_window;
mod tracking_file;
mod tracking_window;
mod typeset_commands;
mod video_analysis;
pub mod views;
mod widgets;

pub use bar::VisualSubBar;
pub use chrome::{
    VisualPointerReadout, VisualStageOverlay, close_stage_popover, show_stage_popover,
};
pub use commands::register_commands;
pub use controller::{
    VisualKeyContext, VisualKeyOutcome, VisualToolsChanged, VisualToolsController,
    VisualToolsHandle, activate_family, dispatch_visual_key_press, dispatch_visual_key_release,
    family_tool_id, toggle_family,
};
pub use dialogs::{
    AllTagsEditorState, PerspectiveTrackingDialogState, ShapesEditorState, VisualToolGuideState,
    family_guide_id,
};
pub use fullscreen::{FullscreenVisualHost, FullscreenVisualMode};
pub use grid_lines::GridFilterSource;
pub use hikari_visual_tools::HikariShapeClipper;
pub use motion_window::{
    ExtendTrackingWindow, MotionDataWindow, open_extend_tracking, open_motion_data,
};
pub use overlay::VisualToolAdapter;
pub use paint::{argb_to_rgba, paint_overlay, pointer_shape_to_cursor, sync_video_view};
pub use rail::{VisualToolRail, family_icon_role};
pub use tracking_window::{PerspectiveTrackingWindow, open_perspective_tracking};
pub use typeset_commands::open_align_to_video;
pub use video_analysis::{AnalysisDecoders, open_find_fade, open_track_colour};
pub use views::{
    InspectorSegment, VisualInspectorLayout, VisualInspectorState, VisualToolRailLayout,
    batch_pick_tooltip, batch_target_text, entry_text, family_hint, family_hint_ftl,
    family_short_ftl, family_tooltip, family_tooltip_ftl, group_label_text, notice_text,
    option_tooltip_text, translate, translate_count, warning_text,
};

use std::sync::Arc;

use gpui::{App, AppContext as _, BorrowAppContext as _, Entity};
use hikari_shell::{SettingsHandle, VideoOverlayRegistry};
use hikari_visual_tools::{Family, rail_order};
use hikari_workspace::list_files::ListFile;

/// Sets the list files of the project being worked in, or clears them outside a project.
///
/// Closes the Shapes and Tags editors first: they hold the lists of the project they opened in.
pub fn set_project_list_files(
    shapes: Option<Arc<ListFile>>,
    tags: Option<Arc<ListFile>>,
    cx: &mut App,
) {
    let tools = visual_tools(cx);
    shapes_window::close_shapes_editor(cx);
    all_tags_window::close_all_tags_editor(cx);
    fullscreen_typesetting::clear_tool(cx);
    tools.update(cx, |tools, cx| {
        tools.set_project_list_files(shapes, tags, cx)
    });
}

/// The app's visual tools, created on first use.
pub fn visual_tools(cx: &mut App) -> Entity<VisualToolsController> {
    if let Some(handle) = cx.try_global::<VisualToolsHandle>() {
        return handle.0.clone();
    }
    let controller = cx.new(|cx| {
        let mut ctrl = VisualToolsController::new();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            ctrl.attach_settings(settings, cx);
        }
        ctrl
    });
    cx.set_global(VisualToolsHandle(controller.clone()));
    controller
}

/// Installs [`VisualToolsHandle`], registers all 14 visual tools in [`VideoOverlayRegistry`],
/// binds all `VIDEO_TOOL_*`, `VIDEO_VECTOR_CLIP_*`, and `VIDEO_COPY_COORDS` commands, and
/// installs the [`hikari_shell::VideoToolChromeFactory`] the Video panel mounts.
pub fn register(cx: &mut App) {
    visual_tools(cx);
    if cx.has_global::<VideoOverlayRegistry>() {
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            for &family in rail_order() {
                reg.register_tool(Box::new(VisualToolAdapter::new(family)));
            }
            if reg.active_tool_id().is_none() {
                reg.set_active_tool(Some(family_tool_id(Family::Crosshair)), cx);
            }
        });
    }
    register_commands(cx);
    chrome::install_chrome_factory(cx);
}
