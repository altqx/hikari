use std::rc::Rc;

use gpui::{App, Global, Pixels, Point, Window};
use hikari_grid_core::GridColumn;
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{LiteralMenuItem, MenuItem};
use hikari_subtitle::LineId;

pub const TOGGLE_COLUMN: &str = "grid.menu.toggleColumn";
pub const TOGGLE_AUTO_HIDE: &str = "grid.menu.toggleAutoHide";
pub const RESET_COLUMN_WIDTHS: &str = "grid.menu.resetColumnWidths";
pub const TOGGLE_SETTING: &str = "grid.menu.toggleSetting";
pub const SET_SETTING: &str = "grid.menu.setSetting";
pub const GROUP_SELECT: &str = "grid.menu.group.select";
pub const GROUP_ADD_LINES: &str = "grid.menu.group.addLines";
pub const GROUP_COPY: &str = "grid.menu.group.copy";
pub const GROUP_RENAME: &str = "grid.menu.group.rename";
pub const GROUP_UNGROUP: &str = "grid.menu.group.ungroup";

/// Opens an in-place editor for a line group's description at a window point. The text-field
/// owner registers it with `cx.set_global`; until then the group menu's "Change description…"
/// row is disabled.
pub type EditGroupDescription = dyn Fn(LineId, Point<Pixels>, &mut Window, &mut App);

#[derive(Clone)]
pub struct GroupDescriptionEditor(pub Rc<EditGroupDescription>);

impl Global for GroupDescriptionEditor {}

/// Document state and settings the row menu's conditional, check and radio rows read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridMenuToggles {
    pub bake_animations: bool,
    pub keep_layout: bool,
    pub align_to_video_frame: bool,
    pub has_aegisub_folds: bool,
}

fn counted(i18n: &I18n, id: &str, count: usize) -> String {
    let mut args = FluentArgs::new();
    args.set("count", count);
    i18n.format(id, &args)
}

fn anchored_row(i18n: &I18n, command: &'static str, ftl: &str, an: u8) -> MenuItem {
    let mut args = FluentArgs::new();
    args.set("arg1", format!("\\an{an}"));
    LiteralMenuItem::new(command, i18n.format(ftl, &args)).into()
}

fn setting_check(i18n: &I18n, ftl: &str, setting: &str, on: bool) -> MenuItem {
    LiteralMenuItem::new(TOGGLE_SETTING, i18n.get(ftl).into_owned())
        .args(serde_json::json!({ "id": setting }))
        .enabled(true)
        .checked(on)
        .into()
}

/// The `qt-final` Grid row menu (`tests/ui/context_menus.txt`, section "Grid").
pub fn grid_row_menu(i18n: &I18n, selected: usize, toggles: GridMenuToggles) -> Vec<MenuItem> {
    use MenuItem as M;
    let align_radio = |ftl: &str, video: bool| -> MenuItem {
        LiteralMenuItem::new(SET_SETTING, i18n.get(ftl).into_owned())
            .args(serde_json::json!({ "id": "grid.alignToVideoFrame", "value": video }))
            .enabled(true)
            .radio(toggles.align_to_video_frame == video)
            .into()
    };
    let convert_folds = toggles
        .has_aegisub_folds
        .then(|| {
            M::command(
                "GLOBAL_CONVERT_FOLDS_TO_GROUPS",
                "grid-convert-aegisub-folds-to-line",
            )
        })
        .into_iter();
    let mut items = vec![
        M::submenu(
            "grid-insert",
            "grid-insert",
            vec![
                M::command("GRID_INSERT_BEFORE", "grid-before"),
                M::command("GRID_INSERT_AFTER", "grid-after"),
                M::Separator,
                M::command("GRID_INSERT_BEFORE_VIDEO", "grid-before-at-video-time"),
                M::command("GRID_INSERT_AFTER_VIDEO", "grid-after-at-video-time"),
                M::command(
                    "GRID_INSERT_BEFORE_WITH_VIDEO_FRAME",
                    "grid-before-at-video-frame-time",
                ),
                M::command(
                    "GRID_INSERT_AFTER_WITH_VIDEO_FRAME",
                    "grid-after-at-video-frame-time",
                ),
            ],
        ),
        LiteralMenuItem::new(
            "GRID_DUPLICATE_LINES",
            counted(i18n, "grid-duplicate-line-s", selected),
        )
        .into(),
        M::command("GRID_CUT", "grid-cut"),
        M::command("GRID_COPY", "grid-copy"),
        M::command("GRID_PASTE", "grid-paste"),
        M::submenu(
            "grid-paste-special",
            "grid-paste-special",
            vec![
                M::command("GRID_COPY_COLUMNS", "grid-copy-columns"),
                M::command("GRID_PASTE_COLUMNS", "grid-paste-columns"),
                M::Separator,
                M::command(
                    "GRID_PASTE_TRANSLATION",
                    "grid-paste-translation-from-a-file",
                ),
            ],
        ),
        M::Separator,
        M::submenu(
            "grid-join",
            "grid-join",
            vec![
                M::command("GRID_JOIN_LINES", "grid-join"),
                M::command("GRID_JOIN_TO_FIRST_LINE", "grid-keep-first"),
                M::command("GRID_JOIN_TO_LAST_LINE", "grid-keep-last"),
                M::command("GLOBAL_JOIN_AS_KARAOKE", "grid-as-karaoke"),
            ],
        ),
        M::submenu(
            "grid-split",
            "grid-split",
            vec![
                M::command("GRID_SPLIT_BY_VIDEO_TIME", "grid-at-video-time"),
                M::command("GRID_SPLIT_BY_FRAME", "grid-into-frames"),
                setting_check(
                    i18n,
                    "grid-bake-animations",
                    "grid.splitFramesBakeAnimations",
                    toggles.bake_animations,
                ),
                M::Separator,
                M::command("GRID_SPLIT_BY_CHARS", "grid-into-characters"),
                M::command("GRID_SPLIT_BY_WORDS", "grid-into-words"),
                M::command("GRID_SPLIT_BY_WRAPS", "grid-by-wraps"),
                M::command("GRID_SPLIT_AT_TAG_BLOCKS", "grid-at-tag-blocks"),
                M::command("GLOBAL_SPLIT_BY_KARAOKE", "grid-by-karaoke-syllables"),
                setting_check(
                    i18n,
                    "grid-keep-layout",
                    "grid.splitKaraokeKeepLayout",
                    toggles.keep_layout,
                ),
                M::Separator,
                M::command("GRID_SPLIT_EVERY_N", "grid-every-n-frames-or-seconds"),
            ],
        ),
        M::command("GRID_SWAP_LINES", "grid-swap-lines"),
        M::command("GRID_MOVE_UP", "grid-move-lines-up"),
        M::command("GRID_MOVE_DOWN", "grid-move-lines-down"),
        M::submenu(
            "grid-make-times-continuous",
            "grid-make-times-continuous",
            vec![
                M::command(
                    "GRID_MAKE_CONTINOUS_PREVIOUS_LINE",
                    "grid-with-the-previous-line",
                ),
                M::command("GRID_MAKE_CONTINOUS_NEXT_LINE", "grid-with-the-next-line"),
            ],
        ),
        M::command("GLOBAL_SNAP_TO_SCENE", "grid-snap-to-the-scene"),
        M::command(
            "GLOBAL_SAVE_SELECTED_AUDIO",
            "grid-save-audio-of-selected-lines",
        ),
        M::command("GRID_TREE_MAKE", "grid-make-line-group"),
    ];
    items.extend(convert_folds);
    items.extend([
        M::Separator,
        M::submenu(
            "text-line-breaks",
            "text-line-breaks",
            vec![
                M::command(
                    "GLOBAL_TEXT_INSERT_BALANCED_BREAK",
                    "hotkeys-insert-balanced-break",
                ),
                M::command("GLOBAL_TEXT_MOVE_BREAK_LEFT", "hotkeys-move-break-left"),
                M::command("GLOBAL_TEXT_MOVE_BREAK_RIGHT", "hotkeys-move-break-right"),
                M::command("GLOBAL_TEXT_REMOVE_BREAKS", "hotkeys-remove-breaks"),
                M::Separator,
                M::command(
                    "GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY",
                    "hotkeys-wrap-only-at-n-q2",
                ),
            ],
        ),
        M::submenu(
            "text-change-case",
            "text-change-case",
            vec![
                M::command("GLOBAL_TEXT_LOWERCASE", "text-lowercase"),
                M::command("GLOBAL_TEXT_UPPERCASE", "text-uppercase"),
                M::command("GLOBAL_TEXT_TITLE_CASE", "text-title-case"),
                M::command("GLOBAL_TEXT_SENTENCE_CASE", "text-sentence-case"),
                M::Separator,
                M::command("GLOBAL_TEXT_FULL_WIDTH", "text-full-width"),
                M::command("GLOBAL_TEXT_HALF_WIDTH", "text-half-width"),
            ],
        ),
        M::command(
            "GLOBAL_SWAP_DIALOGUE_ALTERNATIVES",
            "hotkeys-swap-dialogue-alternatives",
        ),
        M::command("GLOBAL_REMOVE_TAGS", "hotkeys-remove-tags"),
        M::Separator,
        M::submenu(
            "grid-typesetting",
            "grid-typesetting",
            vec![
                M::command(
                    "GLOBAL_BLUR_AND_GLOW_LAYERS",
                    "main-window-blur-and-glow-layers",
                ),
                M::command(
                    "GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT",
                    "hotkeys-build-layers-with-the-last",
                ),
                M::command("GLOBAL_TYPESETTING_GRAPH", "hotkeys-typesetting-graph"),
                M::Separator,
                M::command("GLOBAL_INTERPOLATE_LINES", "grid-interpolate-across-lines"),
                M::Separator,
                M::command("GLOBAL_POSITION_TO_MARGINS", "position-position-to-margins"),
                M::command("GLOBAL_MARGINS_TO_POSITION", "position-margins-to-position"),
            ],
        ),
        M::submenu(
            "position-change-alignment-keep-position",
            "position-change-alignment-keep-position",
            vec![
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN7",
                    "position-top-left",
                    7,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN8",
                    "position-top-centre",
                    8,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN9",
                    "position-top-right",
                    9,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN4",
                    "position-middle-left",
                    4,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN5",
                    "position-middle-centre",
                    5,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN6",
                    "position-middle-right",
                    6,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN1",
                    "position-bottom-left",
                    1,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN2",
                    "position-bottom-centre",
                    2,
                ),
                anchored_row(
                    i18n,
                    "GLOBAL_ALIGNMENT_KEEP_POSITION_AN3",
                    "position-bottom-right",
                    3,
                ),
            ],
        ),
        M::submenu(
            "position-align-and-distribute",
            "position-align-and-distribute",
            vec![
                align_radio("options-active-line", false),
                align_radio("position-video-frame", true),
                M::Separator,
                M::command("GLOBAL_ALIGN_LEFT_EDGES", "position-left-edges"),
                M::command("GLOBAL_ALIGN_CENTRES", "position-centres"),
                M::command("GLOBAL_ALIGN_RIGHT_EDGES", "position-right-edges"),
                M::Separator,
                M::command("GLOBAL_ALIGN_TOP_EDGES", "position-top-edges"),
                M::command("GLOBAL_ALIGN_MIDDLES", "position-middles"),
                M::command("GLOBAL_ALIGN_BOTTOM_EDGES", "position-bottom-edges"),
                M::Separator,
                M::command("GLOBAL_DISTRIBUTE_HORIZONTALLY", "position-horizontally"),
                M::command("GLOBAL_DISTRIBUTE_VERTICALLY", "position-vertically"),
            ],
        ),
        M::Separator,
        M::command(
            "GRID_SELECT_VISIBLE_LINES",
            "grid-select-lines-visible-on-video",
        ),
        M::command("GRID_SHOW_PREVIEW", "grid-show-subtitles-preview"),
        M::command("GRID_TRANSLATION_DIALOG", "grid-translation-matching"),
        M::command("GLOBAL_ADD_QC_NOTE", "qc-notes-add-qc-note"),
        M::Separator,
        M::command("GLOBAL_REMOVE_TEXT", "grid-delete-text"),
        M::command("GLOBAL_REMOVE_TEXT_KEEP_TAGS", "grid-delete-text-keep-tags"),
        LiteralMenuItem::new(
            "GLOBAL_REMOVE_LINES",
            counted(i18n, "grid-delete-line-s", selected),
        )
        .into(),
    ]);
    items
}

const HEADER_COLUMNS: [(GridColumn, &str); 11] = [
    (GridColumn::Layer, "grid-layer"),
    (GridColumn::Start, "grid-start-time"),
    (GridColumn::End, "grid-end-time"),
    (GridColumn::Actor, "grid-actor"),
    (GridColumn::Style, "grid-style"),
    (GridColumn::MarginLeft, "grid-left-margin"),
    (GridColumn::MarginRight, "grid-right-margin"),
    (GridColumn::MarginVertical, "grid-vertical-margin"),
    (GridColumn::Effect, "grid-effect"),
    (GridColumn::Cps, "grid-characters-per-second"),
    (GridColumn::Wraps, "grid-line-wraps"),
];

/// The `qt-final` Grid header menu: ticked columns are shown.
pub fn grid_header_menu(i18n: &I18n, hidden_mask: u32, auto_hide: bool) -> Vec<MenuItem> {
    let mut items: Vec<MenuItem> = HEADER_COLUMNS
        .iter()
        .map(|&(column, ftl)| {
            let bit = column.hide_bit();
            LiteralMenuItem::new(TOGGLE_COLUMN, i18n.get(ftl).into_owned())
                .args(serde_json::json!({ "bit": bit }))
                .enabled(true)
                .checked(hidden_mask & bit == 0)
                .into()
        })
        .collect();
    items.push(MenuItem::Separator);
    items.push(
        LiteralMenuItem::new(
            TOGGLE_AUTO_HIDE,
            i18n.get("grid-hide-empty-columns").into_owned(),
        )
        .enabled(true)
        .checked(auto_hide)
        .into(),
    );
    items.push(
        LiteralMenuItem::new(
            RESET_COLUMN_WIDTHS,
            i18n.get("grid-reset-column-widths").into_owned(),
        )
        .enabled(true)
        .icon("restore-default")
        .into(),
    );
    items
}

/// The `qt-final` line group menu, shown for a right-click on a group's description row.
pub fn grid_group_menu(
    i18n: &I18n,
    selected: usize,
    has_aegisub_folds: bool,
    can_rename: bool,
) -> Vec<MenuItem> {
    let row = |id: &'static str, label: String, icon: &str| -> MenuItem {
        LiteralMenuItem::new(id, label)
            .icon(icon)
            .enabled(true)
            .into()
    };
    let mut items = vec![
        row(
            GROUP_SELECT,
            i18n.get("grid-select-the-group-s-lines").into_owned(),
            "tree-select",
        ),
        row(
            GROUP_ADD_LINES,
            counted(i18n, "grid-add-selected-line-s", selected.max(1)),
            "tree-add-lines",
        ),
        row(
            GROUP_COPY,
            i18n.get("grid-copy-line-group").into_owned(),
            "edit-copy",
        ),
        LiteralMenuItem::new(
            GROUP_RENAME,
            i18n.get("grid-change-description").into_owned(),
        )
        .icon("edit")
        .enabled(can_rename)
        .into(),
    ];
    if has_aegisub_folds {
        items.push(MenuItem::command(
            "GLOBAL_CONVERT_FOLDS_TO_GROUPS",
            "grid-convert-aegisub-folds-to-line",
        ));
    }
    items.push(MenuItem::Separator);
    items.push(row(
        GROUP_UNGROUP,
        i18n.get("grid-ungroup").into_owned(),
        "remove",
    ));
    items
}
