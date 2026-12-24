#![forbid(unsafe_code)]

pub mod a11y;
mod added_words;
pub mod cache;
pub mod clipboard;
pub mod colors;
pub mod commands;
pub mod comparison_source;
pub mod context_menu;
mod folds;
pub mod geometry;
mod group_description;
mod hss_rows;
mod karaoke_strip;
mod line_details;
pub mod made_rows;
pub mod minimap;
mod run_marks;
mod selection_facts;
pub mod settings;
mod tab_scroll;
mod video_commands;
pub mod view;
mod wheel;

pub use a11y::{GridTableSource, format_grid_panel_description};
pub use cache::{DEFAULT_SHAPE_CACHE_CAPACITY, ShapeCache, ShapeKey};
pub use clipboard::{
    PASTE_COLUMN_BITS, PASTE_COLUMN_COUNT, PasteColumnsState, copy_selected_lines,
    cut_selected_lines, paste_columns, paste_lines,
};
pub use colors::{
    GridPalette, collect_gutter_row_marks, colour_to_hsla, colour_to_rgb, colour_to_rgba,
    comparison_background, number_label_ink, rgb_to_colour, rgb_to_hsla, spell_marks_adapter,
};
pub use commands::{
    RowNotes, column_menu_items, grid_action_lines, grid_ignores_filter_in_actions,
    grid_panel_menu, register_grid_commands, update_grid_original_columns,
};
pub use comparison_source::{GridComparisonTables, grid_comparison, set_grid_comparison};
pub use folds::GridToggleRequested;
pub use geometry::{
    ColumnLayout, GridGeometry, MIN_COLUMN_WIDTH, MIN_TEXT_COLUMN_WIDTH, MINIMAP_MIN_PANEL_HEIGHT,
    MINIMAP_MIN_PANEL_WIDTH, MINIMAP_WIDTH, QC_GUTTER_EXTRA, ROW_MARKS_GUTTER_EXTRA,
    SCROLLBAR_ROOM, default_column_width, grid_row_height,
};
pub use made_rows::{ASK_BAKE, CHANGE_MADE_LINE};
pub use minimap::{MinimapState, ScrollbarMode};
pub use settings::{
    DEFAULT_SPLIT_EVERY_COUNT, GridFilterChanged, GridPreferences, MAX_SAVED_COLUMN_WIDTH,
    MAX_SPLIT_EVERY_COUNT, SplitEveryPreference, column_width_key, filter_opened_file,
    format_column_widths, format_split_every, grid_tags_mode_from_i64, parse_column_tag_names,
    parse_column_widths, parse_split_every,
};
pub use tab_scroll::{GridTopRow, grid_scroll_position, record_grid_scroll_position};
pub use view::{
    GridActiveLineEvent, GridClickEvent, GridMinBodySizeChanged, GridPanelRegistration,
    GridPanelView, GridView, PANEL_GRID, column_header_ftl, column_tooltip_ftl,
};
