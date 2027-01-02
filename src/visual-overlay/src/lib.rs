#![forbid(unsafe_code)]

mod active_line;
mod all_tags_window;
mod bar;
mod blur_glow_window;
mod chrome;
pub mod commands;
pub mod controller;
mod dialog_kit;
pub mod dialogs;
mod fullscreen_typesetting;
mod grid_lines;
mod guide;
mod host;
mod interpolate_window;
mod line_box;
mod motion_window;
pub mod overlay;
pub mod paint;
mod preset_lists;
mod rail;
mod read_lines;
mod shapes_window;
mod style_picker;
mod tiered_editor;
mod tracking_file;
mod tracking_window;
mod typeset_commands;
mod value_fields;
mod video_analysis;
pub mod views;
mod widgets;
mod window_tools;

pub use bar::VisualSubBar;
pub use chrome::{
    VisualPointerReadout, VisualStageOverlay, close_stage_popover, has_stage_popover,
    show_stage_popover,
};
pub use commands::register_commands;
pub use controller::{
    VisualToolsChanged, VisualToolsController, activate_family, dispatch_visual_key_press,
    dispatch_visual_key_release, family_tool_id,
};
pub use dialogs::{
    AllTagsEditorState, PerspectiveTrackingDialogState, VisualToolGuideState, family_guide_id,
};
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
    VisualToolRailLayout, entry_text, family_hint, family_hint_ftl, family_short_ftl,
    family_tooltip_ftl, group_label_text, notice_text, option_tooltip_text, translate,
    translate_count, warning_text,
};
pub use window_tools::{
    flush_list_files, set_user_list_files, tools_in, visual_tools, windows_with_tools,
};

use std::sync::Arc;

use gpui::{App, BorrowAppContext as _};
use hikari_settings::WindowId;
use hikari_shell::VideoOverlayRegistry;
use hikari_workspace::list_files::ListFile;

/// Sets the list files of the project `shell` works in, or clears them outside a project.
///
/// Closes the Shapes and Tags editors first: they hold the lists of the project they opened in.
pub fn set_project_list_files(
    shell: WindowId,
    shapes: Option<Arc<ListFile>>,
    tags: Option<Arc<ListFile>>,
    cx: &mut App,
) {
    shapes_window::close_shapes_editor(shell, cx);
    all_tags_window::close_all_tags_editor(shell, cx);
    fullscreen_typesetting::clear_tool(shell, cx);
    visual_tools(shell, cx).update(cx, |tools, cx| {
        tools.set_project_list_files(shapes, tags, cx)
    });
}

/// Puts the visual tools on every video stage, binds all `VIDEO_TOOL_*`, `VIDEO_VECTOR_CLIP_*`, and
/// `VIDEO_COPY_COORDS` commands, and installs the [`hikari_shell::VideoToolChromeFactory`] the
/// Video panel mounts.
pub fn register(cx: &mut App) {
    if cx.has_global::<VideoOverlayRegistry>() {
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            reg.register_tool(Box::new(VisualToolAdapter::default()));
            reg.set_active_tool(Some(VisualToolAdapter::ID), cx);
        });
    }
    register_commands(cx);
    chrome::install_chrome_factory(cx);
}

#[cfg(test)]
fn open_test_shell(cx: &mut App) -> gpui::Entity<hikari_shell::WorkspaceEntity> {
    use gpui::AppContext as _;
    use hikari_shell::{
        MediaSessionEntity, MediaSessionHandle, WorkspaceEntity, WorkspaceHandle,
        install_shell_globals,
    };

    install_shell_globals(cx);
    let workspace = cx.new(|_| WorkspaceEntity::new());
    cx.set_global(WorkspaceHandle(workspace.clone()));
    let media = cx.new(|_| MediaSessionEntity::new());
    cx.set_global(MediaSessionHandle(media));
    register(cx);
    workspace
}
