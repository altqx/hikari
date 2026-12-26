use hikari_hss::{EffectKind, HssBlock};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    GRID_AI_QUICK_ACTIONS, GRID_AI_SUBMENU, LiteralMenuItem, MenuItem, TOGGLE_GENERATED_IN_PICTURE,
};
use hikari_subtitle::LineId;

use crate::line_details::{DetailsTicks, details_menu};

pub const TURN_INTO_NOTE: &str = "qc_notes.turn_into_note";
pub const LINE_HISTORY: &str = "source_control.line_history";
pub const KEEP_AI_CHANGE: &str = "GLOBAL_KEEP_AI_CHANGE";
pub const OPEN_REVIEW_THREAD: &str = "source_control.open_review_thread";
pub const OPEN_INCLUDE: &str = "app.hss.open_include";
pub const BAKE_GENERATED: &str = "GRID_BAKE_GENERATED_LINES";
pub const REROLL_GENERATED: &str = "GRID_REROLL_GENERATED_LINES";
pub const REROLL_WITH_PREVIEWS: &str = "GRID_REROLL_WITH_PREVIEWS";
pub const REMOVE_EFFECT: &str = "GRID_REMOVE_LINE_EFFECT";
pub const EDIT_EFFECT: &str = "GRID_EDIT_LINE_EFFECT";
pub const TEMPLATE_GALLERY: &str = "GRID_TEMPLATE_GALLERY";
pub const COPY_EFFECT: &str = "GRID_COPY_LINE_EFFECT";
pub const PASTE_EFFECT: &str = "GRID_PASTE_LINE_EFFECT";
pub const UNDO_GENERATED_CHANGES: &str = "hss.generated.undo_changes";
pub const TOGGLE_SETTING: &str = "grid.menu.toggleSetting";
pub const SET_SETTING: &str = "grid.menu.setSetting";
pub const GROUP_SELECT: &str = "grid.menu.group.select";
pub const GROUP_ADD_LINES: &str = "grid.menu.group.addLines";
pub const GROUP_COPY: &str = "grid.menu.group.copy";
pub const GROUP_RENAME: &str = "grid.menu.group.rename";
pub const GROUP_MOVE_TOGETHER: &str = "grid.menu.group.moveTogether";
pub const GROUP_UNGROUP: &str = "grid.menu.group.ungroup";

/// The kinds of block that make Lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GeneratorKind {
    Gradient,
    Layers,
    Frames,
    Motion,
    Template,
    Graph,
}

impl GeneratorKind {
    pub fn of(block: &HssBlock) -> Option<Self> {
        match block {
            HssBlock::Effect(effect) => match effect.kind {
                EffectKind::Gradient => Some(Self::Gradient),
                EffectKind::Layers => Some(Self::Layers),
                EffectKind::Frames => Some(Self::Frames),
                EffectKind::Other(_) => None,
            },
            HssBlock::Motion(_) => Some(Self::Motion),
            HssBlock::Template(_) => Some(Self::Template),
            HssBlock::Graph(_) => Some(Self::Graph),
            _ => None,
        }
    }

    const fn edit_label(self) -> Option<&'static str> {
        match self {
            Self::Gradient => Some("hss-edit-gradient"),
            Self::Layers => Some("hss-edit-layers"),
            Self::Motion => Some("hss-edit-motion"),
            Self::Graph => Some("hss-edit-graph"),
            Self::Template => Some("hss-edit-template"),
            Self::Frames => None,
        }
    }

    const fn remove_label(self) -> Option<&'static str> {
        match self {
            Self::Gradient => Some("hss-remove-gradient"),
            Self::Layers => Some("hss-remove-layers"),
            Self::Frames => Some("hss-remove-frames"),
            Self::Motion => Some("hss-remove-motion"),
            Self::Template | Self::Graph => None,
        }
    }
}

/// What makes Lines from the active Line of a `.hss`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneratedMenu {
    /// `None` when the block is in an included file.
    pub kind: Option<GeneratorKind>,
    pub uses_chance: bool,
    /// The user changed one of the Lines it makes.
    pub has_changes: bool,
    pub source: LineId,
    /// Whether its generated Lines are left out of the picture. `None` while it has none to show.
    pub is_hidden: Option<bool>,
}

impl GeneratedMenu {
    fn rows(self, can_paste: bool, i18n: &I18n) -> Vec<MenuItem> {
        let undo = i18n.get("hss-undo-its-changes");
        let undo = LiteralMenuItem::new(UNDO_GENERATED_CHANGES, undo.into_owned());
        let edit = self.kind.and_then(GeneratorKind::edit_label);
        let remove = self.kind.and_then(GeneratorKind::remove_label);
        let hide = self.is_hidden.map(|is_hidden| {
            let label = i18n.get("hss-hide-in-the-preview").into_owned();
            LiteralMenuItem::new(TOGGLE_GENERATED_IN_PICTURE, label)
                .args(serde_json::json!({ "line": self.source.0, "only": false }))
                .enabled(true)
                .checked(is_hidden)
        });
        let rows = [
            edit.map(|label| MenuItem::command(EDIT_EFFECT, label)),
            (self.uses_chance).then(|| MenuItem::command(REROLL_GENERATED, "hss-generated-reroll")),
            (self.uses_chance)
                .then(|| MenuItem::command(REROLL_WITH_PREVIEWS, "hss-reroll-previews")),
            Some(MenuItem::command(BAKE_GENERATED, "hss-generated-bake")),
            hide.map(MenuItem::from),
            (self.has_changes).then(|| undo.into()),
            remove.map(|label| MenuItem::command(REMOVE_EFFECT, label)),
            Some(MenuItem::command(COPY_EFFECT, "hss-copy-effect")),
            can_paste.then(paste_effect_row),
        ];
        rows.into_iter().flatten().collect()
    }
}

fn paste_effect_row() -> MenuItem {
    MenuItem::command(PASTE_EFFECT, "hss-paste-effect")
}

pub fn open_include_row(i18n: &I18n, file: &str, line: LineId) -> MenuItem {
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    let mut args = FluentArgs::new();
    args.set("file", name);
    LiteralMenuItem::new(
        OPEN_INCLUDE,
        i18n.format("script-properties-open-file", &args),
    )
    .icon("open-subtitles")
    .args(serde_json::json!({ "line": line.0 }))
    .enabled(true)
    .into()
}

/// Document state and settings the row menu's conditional, check and radio rows read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GridMenuToggles {
    pub bake_animations: bool,
    pub keep_layout: bool,
    pub align_to_video_frame: bool,
    pub has_aegisub_folds: bool,
    pub has_history: bool,
    pub has_review_thread: bool,
    pub line_details: Option<DetailsTicks>,
    pub has_ai_change: bool,
    /// The Document is a `.hss`, whose notes are not only QC notes.
    pub has_all_notes: bool,
    /// The active Line is a comment of a `.hss`.
    pub can_turn_into_note: bool,
    pub generated: Option<GeneratedMenu>,
    /// The active Line is karaoke of the open `.hss` itself.
    pub is_hss_karaoke: bool,
    pub can_paste_effect: bool,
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
    let mut items = Vec::new();
    if toggles.has_ai_change {
        items.extend([
            M::command(KEEP_AI_CHANGE, "review-keep-ai-change"),
            M::command("GLOBAL_UNDO_AI_CHANGE", "review-undo-ai-change"),
            M::command("GLOBAL_NEXT_AI_CHANGE", "review-next-ai-change"),
            M::command("GLOBAL_SHOW_AI_REVIEW", "review-show-in-review-panel"),
            M::Separator,
        ]);
    }
    let can_paste = toggles.can_paste_effect;
    let mut makers = match toggles.generated {
        Some(generated) => generated.rows(can_paste, i18n),
        None => can_paste.then(paste_effect_row).into_iter().collect(),
    };
    if toggles.is_hss_karaoke {
        makers.push(M::command(TEMPLATE_GALLERY, "hss-gallery-open"));
    }
    if !makers.is_empty() {
        items.extend(makers);
        items.push(M::Separator);
    }
    items.extend([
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
        LiteralMenuItem::new("GRID_CUT", i18n.get("grid-cut").into_owned())
            .shortcut("Ctrl+X")
            .into(),
        LiteralMenuItem::new("GRID_COPY", i18n.get("grid-copy").into_owned())
            .shortcut("Ctrl+C")
            .into(),
        LiteralMenuItem::new("GRID_PASTE", i18n.get("grid-paste").into_owned())
            .shortcut("Ctrl+V")
            .into(),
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
    ]);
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
                M::heading("position-relative-to"),
                align_radio("options-active-line", false),
                align_radio("position-video-frame", true),
                M::Separator,
                M::heading("position-align"),
                M::command("GLOBAL_ALIGN_LEFT_EDGES", "position-left-edges"),
                M::command("GLOBAL_ALIGN_CENTRES", "position-centres"),
                M::command("GLOBAL_ALIGN_RIGHT_EDGES", "position-right-edges"),
                M::Separator,
                M::command("GLOBAL_ALIGN_TOP_EDGES", "position-top-edges"),
                M::command("GLOBAL_ALIGN_MIDDLES", "position-middles"),
                M::command("GLOBAL_ALIGN_BOTTOM_EDGES", "position-bottom-edges"),
                M::Separator,
                M::heading("position-distribute"),
                M::command("GLOBAL_DISTRIBUTE_HORIZONTALLY", "position-horizontally"),
                M::command("GLOBAL_DISTRIBUTE_VERTICALLY", "position-vertically"),
            ],
        ),
        M::Separator,
        M::command(GRID_AI_QUICK_ACTIONS, "grid-ask-ai-about-selection"),
        M::submenu(
            GRID_AI_SUBMENU,
            "inline-ai-ai-actions",
            vec![M::command("GLOBAL_AI_ACTIONS", "inline-ai-ai-actions")],
        ),
        M::Separator,
        M::command(
            "GRID_SELECT_VISIBLE_LINES",
            "grid-select-lines-visible-on-video",
        ),
        M::command("GRID_SHOW_PREVIEW", "grid-show-subtitles-preview"),
        M::command("GRID_TRANSLATION_DIALOG", "grid-translation-matching"),
    ]);
    items.extend(toggles.line_details.map(|ticks| details_menu(i18n, ticks)));
    items.push(M::command(
        "GLOBAL_ADD_QC_NOTE",
        if toggles.has_all_notes {
            "qc-notes-add-a-note"
        } else {
            "qc-notes-add-qc-note"
        },
    ));
    if toggles.can_turn_into_note {
        items.push(M::command(TURN_INTO_NOTE, "qc-notes-turn-into-a-note"));
    }
    if toggles.has_history {
        items.push(M::command(LINE_HISTORY, "source-control-line-history"));
    }
    if toggles.has_review_thread {
        items.push(M::command(
            OPEN_REVIEW_THREAD,
            "source-control-open-review-thread",
        ));
    }
    items.extend([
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

/// The `qt-final` line group menu, shown for a right-click on a group's description row.
pub fn grid_group_menu(
    i18n: &I18n,
    selected: usize,
    has_aegisub_folds: bool,
    is_split: bool,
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
        row(
            GROUP_RENAME,
            i18n.get("grid-change-description").into_owned(),
            "edit",
        ),
    ];
    if is_split {
        items.push(row(
            GROUP_MOVE_TOGETHER,
            i18n.get("hss-move-together").into_owned(),
            "tree-add-lines",
        ));
    }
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
