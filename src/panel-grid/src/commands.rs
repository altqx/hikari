use std::cmp::Ordering;
use std::collections::HashSet;

use gpui::{App, BorrowAppContext as _, ClipboardItem, Entity, WeakEntity};
use hikari_document::{CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_grid_core::{
    FilterSettings, FoldConversion, FrameAnimations, FrameTimes, GridTagsMode, InsertWhere,
    JoinKind, LegacyTimebase, OriginalColumns, PasteConversion, SortKey, SplitText, TextExtents,
    TextMeasurePort, convert_folds_to_groups, copy_rows, copy_rows_extradata,
    default_word_segments, delete_lines, delete_text, delete_text_keep_tags, duplicate_lines,
    filter_by, filter_lines, hide_selected_lines, insert_line, insert_with_frame_times, join_lines,
    make_continuous, make_groups, move_lines, paste_rows, set_fps_from_video, sort_lines,
    split_at_video_time, split_by_karaoke, split_by_text, split_into_frames, swap_lines,
    translation_mode, turn_off_filtering,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_seams::{TextMeasureStyle, Timecodes};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DocumentSessionEntity, I18nHandle,
    LogSeverity, MediaSessionHandle, MenuItem, ServiceRegistryGlobal, SettingsHandle,
    WorkspaceHandle, log_notice,
};
use hikari_subtitle::{LineId, LineVisibility, Record, SubtitleFormat};
use hikari_tools::text_commands::{self, TextCommand, TextServices};
use serde_json::{Value, json};

use crate::view::GridView;

const EXTRADATA_MIME: &str = "application/x-hikarisub-extradata";

const COLUMN_TOGGLES: [(&str, u32, &str, bool); 11] = [
    ("GRID_HIDE_LAYER", 1, "grid-layer", true),
    ("GRID_HIDE_START", 2, "grid-start-time", false),
    ("GRID_HIDE_END", 4, "grid-end-time", false),
    ("GRID_HIDE_ACTOR", 16, "grid-actor", true),
    ("GRID_HIDE_STYLE", 8, "grid-style", true),
    ("GRID_HIDE_MARGINL", 32, "grid-left-margin", true),
    ("GRID_HIDE_MARGINR", 64, "grid-right-margin", true),
    ("GRID_HIDE_MARGINV", 128, "grid-vertical-margin", true),
    ("GRID_HIDE_EFFECT", 256, "grid-effect", true),
    ("GRID_HIDE_CPS", 512, "grid-characters-per-second", false),
    ("GRID_HIDE_WRAPS", 8192, "grid-line-wraps", false),
];

const TOGGLE_FILTER_STYLE: &str = "grid.toggle_filter_style";

/// Rows the Grid adds to the top of its panel ⋯ menu, in qt-final order (Main.qml `hostedMenus`, `panelOwnItems`).
pub fn grid_panel_menu_items() -> Vec<MenuItem> {
    let filtering = vec![
        MenuItem::command("GRID_FILTER", "grid-filter"),
        MenuItem::command("GRID_FILTER_BY_NOTHING", "grid-turn-off-filtering"),
        MenuItem::Separator,
        MenuItem::command(
            "GRID_FILTER_BY_SELECTIONS",
            "grid-filter-hides-selected-lines",
        ),
        MenuItem::command("GRID_FILTER_BY_DIALOGUES", "grid-hide-comments"),
        MenuItem::submenu(
            "grid.filter_styles",
            "grid-hide-lines-with-styles",
            Vec::new(),
        ),
        MenuItem::command("GRID_FILTER_BY_DOUBTFUL", "grid-show-unconfirmed"),
        MenuItem::command("GRID_FILTER_BY_UNTRANSLATED", "grid-show-untranslated"),
        MenuItem::Separator,
        MenuItem::command("GRID_FILTER_INVERT", "grid-reverse-filtering"),
        MenuItem::command(
            "GRID_FILTER_AFTER_SUBS_LOAD",
            "grid-filter-after-loading-subtitles",
        ),
        MenuItem::command(
            "GRID_FILTER_DO_NOT_RESET",
            "grid-do-not-reset-previous-filtering",
        ),
    ];
    vec![
        MenuItem::submenu("grid.filtering", "grid-filtering", filtering),
        MenuItem::submenu("grid.columns", "grid-columns", column_menu_items()),
        MenuItem::command(
            "GRID_FILTER_IGNORE_IN_ACTIONS",
            "grid-ignore-filtering-in-some-actions",
        ),
        MenuItem::command("grid.toggle_fold_generated", "grid-fold-generated-lines"),
    ]
}

/// Column show/hide rows shared by the panel ⋯ Columns submenu and the header right-click menu.
pub fn column_menu_items() -> Vec<MenuItem> {
    let mut columns: Vec<MenuItem> = COLUMN_TOGGLES
        .iter()
        .map(|&(id, _, label, _)| MenuItem::command(id, label))
        .collect();
    columns.extend([
        MenuItem::Separator,
        MenuItem::command("grid.toggle_hide_empty_columns", "grid-hide-empty-columns"),
        MenuItem::command("grid.reset_column_widths", "grid-reset-column-widths"),
    ]);
    columns
}

/// Style names of the active script with whether "Hide lines with styles" holds each; rows run
/// `grid.toggle_filter_style` with `{"style": name}`.
pub fn grid_filter_style_choices(cx: &App) -> Vec<(String, bool)> {
    let Some(session) = active_session(cx) else {
        return Vec::new();
    };
    let held: Vec<String> = cx
        .try_global::<GridMenuGrid>()
        .and_then(|g| g.0.upgrade())
        .map(|g| g.read(cx).filter_styles().to_vec())
        .unwrap_or_default();
    session
        .read(cx)
        .session()
        .document()
        .parts()
        .sections
        .iter()
        .flat_map(|section| section.records.iter())
        .filter_map(|record| match record {
            Record::Style(style) => Some(String::from_utf8_lossy(&style.name).into_owned()),
            _ => None,
        })
        .map(|name| {
            let on = held.contains(&name);
            (name, on)
        })
        .collect()
}

struct GridMenuGrid(WeakEntity<GridView>);

impl gpui::Global for GridMenuGrid {}

/// Lines grid actions apply to, qt-final's `shownLines()`; `None` without a grid.
pub fn grid_action_lines(cx: &App) -> Option<HashSet<LineId>> {
    let grid = cx.try_global::<GridMenuGrid>()?.0.upgrade()?;
    Some(grid.read(cx).action_lines())
}

pub fn update_grid_original_columns(
    change: impl FnOnce(&mut OriginalColumns, &SubtitleDocument, bool),
    cx: &mut App,
) {
    let grid = cx.try_global::<GridMenuGrid>().and_then(|g| g.0.upgrade());
    let document = active_session(cx).map(|s| s.read(cx).document().clone());
    if let (Some(grid), Some(document)) = (grid, document) {
        grid.update(cx, |grid, cx| {
            grid.update_original_columns(&document, change, cx);
        });
    }
}

fn active_is_ass(cx: &App) -> bool {
    active_session(cx)
        .is_some_and(|s| s.read(cx).session().document().parts().format == SubtitleFormat::Ass)
}

fn enabled_if(on: bool) -> CommandAvailability {
    if on {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

const FILTER_TOGGLES: [(&str, u32); 5] = [
    ("GRID_FILTER_BY_STYLES", filter_by::STYLES),
    ("GRID_FILTER_BY_SELECTIONS", filter_by::SELECTIONS),
    ("GRID_FILTER_BY_DIALOGUES", filter_by::COMMENTS),
    ("GRID_FILTER_BY_DOUBTFUL", filter_by::UNCONFIRMED),
    ("GRID_FILTER_BY_UNTRANSLATED", filter_by::UNTRANSLATED),
];

const SORT_KEYS: [(&str, &str, SortKey); 8] = [
    (
        "GLOBAL_SORT_ALL_BY_START_TIMES",
        "GLOBAL_SORT_SELECTED_BY_START_TIMES",
        SortKey::Start,
    ),
    (
        "GLOBAL_SORT_ALL_BY_END_TIMES",
        "GLOBAL_SORT_SELECTED_BY_END_TIMES",
        SortKey::End,
    ),
    (
        "GLOBAL_SORT_ALL_BY_STYLE",
        "GLOBAL_SORT_SELECTED_BY_STYLE",
        SortKey::Style,
    ),
    (
        "GLOBAL_SORT_ALL_BY_ACTOR",
        "GLOBAL_SORT_SELECTED_BY_ACTOR",
        SortKey::Actor,
    ),
    (
        "GLOBAL_SORT_ALL_BY_EFFECT",
        "GLOBAL_SORT_SELECTED_BY_EFFECT",
        SortKey::Effect,
    ),
    (
        "GLOBAL_SORT_ALL_BY_LAYER",
        "GLOBAL_SORT_SELECTED_BY_LAYER",
        SortKey::Layer,
    ),
    (
        "GLOBAL_SORT_ALL_BY_TEXT",
        "GLOBAL_SORT_SELECTED_BY_TEXT",
        SortKey::Text,
    ),
    (
        "GLOBAL_SORT_ALL_BY_TEXT_WITHOUT_TAGS",
        "GLOBAL_SORT_SELECTED_BY_TEXT_WITHOUT_TAGS",
        SortKey::TextWithoutTags,
    ),
];

const TEXT_COMMANDS: [(&str, TextCommand); 12] = [
    (
        "GLOBAL_TEXT_INSERT_BALANCED_BREAK",
        TextCommand::InsertBalancedBreak,
    ),
    ("GLOBAL_TEXT_MOVE_BREAK_LEFT", TextCommand::MoveBreakLeft),
    ("GLOBAL_TEXT_MOVE_BREAK_RIGHT", TextCommand::MoveBreakRight),
    ("GLOBAL_TEXT_REMOVE_BREAKS", TextCommand::RemoveBreaks),
    (
        "GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY",
        TextCommand::ToggleWrapStyle2,
    ),
    ("GLOBAL_TEXT_LOWERCASE", TextCommand::Lowercase),
    ("GLOBAL_TEXT_UPPERCASE", TextCommand::Uppercase),
    ("GLOBAL_TEXT_TITLE_CASE", TextCommand::TitleCase),
    ("GLOBAL_TEXT_SENTENCE_CASE", TextCommand::SentenceCase),
    ("GLOBAL_TEXT_FULL_WIDTH", TextCommand::FullWidth),
    ("GLOBAL_TEXT_HALF_WIDTH", TextCommand::HalfWidth),
    (
        "GLOBAL_SWAP_DIALOGUE_ALTERNATIVES",
        TextCommand::SwapAlternatives,
    ),
];

const TAG_MODES: [(&str, GridTagsMode); 3] = [
    ("GLOBAL_GRID_TAGS_SHOW", GridTagsMode::Show),
    ("GLOBAL_GRID_TAGS_REPLACE", GridTagsMode::ReplaceWithSymbol),
    ("GLOBAL_GRID_TAGS_HIDE", GridTagsMode::Hide),
];

#[derive(Clone, Copy)]
enum Need {
    Session,
    Selection,
    Video,
}

fn active_session(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_entity()
}

fn require_session(cx: &App) -> Result<Entity<DocumentSessionEntity>, CommandError> {
    active_session(cx).ok_or_else(|| CommandError::Execution("no active document".into()))
}

fn shown_frame(cx: &App) -> Option<(i64, i64)> {
    let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
    let timeline = media.timeline();
    let frame = timeline.current_frame()?;
    let start = timeline.ms_at_frame(frame)?;
    let next = timeline.ms_at_frame(frame + 1).unwrap_or(start);
    Some((start, next))
}

fn video_position_ms(cx: &App) -> i64 {
    cx.try_global::<MediaSessionHandle>()
        .and_then(|h| {
            let media = h.0.read(cx);
            media
                .current_frame()
                .and_then(|frame| media.timeline().ms_at_frame(frame))
                .or_else(|| {
                    media
                        .is_playing()
                        .then(|| media.position_ms(std::time::Instant::now()))
                })
        })
        .unwrap_or(0)
}

fn timebase(cx: &App) -> LegacyTimebase {
    let Some(media) = cx.try_global::<MediaSessionHandle>() else {
        return LegacyTimebase::default();
    };
    let tc = media.0.read(cx).timeline().timecodes();
    let clamp = |ms: i64| ms.clamp(0, i64::from(i32::MAX)) as i32;
    match tc {
        Timecodes::None => LegacyTimebase::default(),
        Timecodes::Cfr {
            fps_num,
            fps_den,
            frame_count,
        } => {
            let fps = *fps_num as f64 / (*fps_den).max(1) as f64;
            let count = (*frame_count).clamp(0, 10_000_000);
            let pts = (0..count)
                .map(|f| clamp(tc.ms_at_frame(f).unwrap_or(0)))
                .collect();
            LegacyTimebase::new(pts, fps)
        }
        Timecodes::Vfr {
            pts_ms,
            default_frame_ms,
        } => LegacyTimebase::new(
            pts_ms.iter().map(|&m| clamp(m)).collect(),
            1000.0 / default_frame_ms,
        ),
    }
}

fn setting_bool(id: &str, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|s| s.0.read(cx).boolean(id, WindowId(0)))
}

fn collated(a: &[u8], b: &[u8]) -> Ordering {
    hikari_text_services::collate(&String::from_utf8_lossy(a), &String::from_utf8_lossy(b))
}

struct SeamMeasure(std::sync::Arc<dyn hikari_seams::TextMeasurePort>);

impl TextMeasurePort for SeamMeasure {
    fn measure(&mut self, style_fields: &[String], text: &str) -> Option<TextExtents> {
        let style = TextMeasureStyle::from_ass_style_fields(style_fields);
        self.0.measure(&style, text).map(|e| TextExtents {
            width: e.width,
            height: e.height,
        })
    }
}

impl hikari_tools::perspective::TextMeasurePort for SeamMeasure {
    fn measure(
        &mut self,
        style_fields: &[String],
        text: &str,
    ) -> Option<hikari_tools::perspective::TextExtents> {
        let style = TextMeasureStyle::from_ass_style_fields(style_fields);
        self.0
            .measure(&style, text)
            .map(|e| hikari_tools::perspective::TextExtents {
                width: e.width,
                height: e.height,
                descent: e.descent,
                extlead: e.ext_lead,
            })
    }
}

fn utf16_upper(text: &[u16]) -> Vec<u16> {
    String::from_utf16_lossy(text)
        .to_uppercase()
        .encode_utf16()
        .collect()
}

fn utf16_lower(text: &[u16]) -> Vec<u16> {
    String::from_utf16_lossy(text)
        .to_lowercase()
        .encode_utf16()
        .collect()
}

fn utf16_line_breaks(text: &[u16]) -> Vec<usize> {
    let s = String::from_utf16_lossy(text);
    let breaks = hikari_text_services::TextServices::new().line_breaks(&s);
    let mut out = Vec::with_capacity(breaks.len());
    let mut units = 0;
    let mut next = breaks.iter().peekable();
    for (byte, ch) in s.char_indices() {
        while next.next_if(|&&b| b == byte).is_some() {
            out.push(units);
        }
        units += ch.len_utf16();
    }
    out
}

fn run_text_command(
    c: &GridCommands,
    command: TextCommand,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let mut port = measure(cx);
    let services = TextServices {
        upper: &utf16_upper,
        lower: &utf16_lower,
        line_breaks: &utf16_line_breaks,
    };
    c.edit(cx, |s, visible| {
        text_commands::run(s, command, &services, &mut port, visible)
    })
}

fn measure(cx: &App) -> SeamMeasure {
    let port = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|s| std::sync::Arc::clone(s.0.text_measure()))
        .unwrap_or_else(|| std::sync::Arc::new(hikari_seams::NoopTextMeasurePort));
    SeamMeasure(port)
}

struct GridCommands {
    grid: WeakEntity<GridView>,
}

impl GridCommands {
    fn shown(&self, cx: &App) -> Option<HashSet<LineId>> {
        self.grid.upgrade().map(|g| g.read(cx).action_lines())
    }

    fn edit(
        &self,
        cx: &mut App,
        f: impl FnOnce(
            &mut DocumentSession,
            Option<&dyn Fn(LineId) -> bool>,
        ) -> Result<(), CommandRefusal>,
    ) -> Result<Value, CommandError> {
        let session = require_session(cx)?;
        let shown = self.shown(cx);
        let visible = shown
            .as_ref()
            .map(|set| move |id: LineId| set.contains(&id));
        let result = session.update(cx, |s, cx| {
            s.update_session(cx, |doc| {
                f(doc, visible.as_ref().map(|v| v as &dyn Fn(LineId) -> bool))
            })
        });
        Ok(json!({ "applied": result.is_ok() }))
    }

    fn filter(
        &self,
        cx: &mut App,
        f: impl FnOnce(
            &mut DocumentSession,
            Option<&dyn Fn(LineId) -> bool>,
        ) -> Result<(), CommandRefusal>,
    ) -> Result<Value, CommandError> {
        let session = require_session(cx)?;
        let kept = session.read(cx).selection().clone();
        let out = self.edit(cx, f)?;
        session.update(cx, |s, cx| {
            s.set_selection(kept, cx);
        });
        Ok(out)
    }

    fn grid_update<R>(
        &self,
        cx: &mut App,
        f: impl FnOnce(&mut GridView, &mut gpui::Context<GridView>) -> R,
    ) -> Result<R, CommandError> {
        let grid = self
            .grid
            .upgrade()
            .ok_or_else(|| CommandError::Execution("grid panel closed".into()))?;
        Ok(grid.update(cx, f))
    }
}

fn available(need: Need, cx: &App) -> CommandAvailability {
    let ok = active_session(cx).is_some_and(|s| match need {
        Need::Session => true,
        Need::Selection => !s.read(cx).selection().selected.is_empty(),
        Need::Video => !s.read(cx).selection().selected.is_empty() && shown_frame(cx).is_some(),
    });
    enabled_if(ok)
}

fn register(
    reg: &mut CommandRegistry,
    commands: &std::sync::Arc<GridCommands>,
    id: &'static str,
    need: Need,
    run: impl Fn(&GridCommands, &mut App) -> Result<Value, CommandError> + Send + Sync + 'static,
) {
    let commands = std::sync::Arc::clone(commands);
    reg.register_handler(id, move |_args, _window, cx| run(&commands, cx));
    reg.set_availability(id, move |cx| available(need, cx));
}

fn tell_folds_converted(folds: FoldConversion, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let (title, text) = {
        let i18n = i18n.read(cx);
        let counted = |id: &str, count: usize| {
            let mut args = FluentArgs::new();
            args.set("count", FluentValue::from(count as i64));
            i18n.format(id, &args)
        };
        let mut text = counted("grid-aegisub-folds-became-line-groups", folds.converted);
        if folds.skipped > 0 {
            text.push(' ');
            text.push_str(&counted(
                "grid-folds-were-skipped-they-overlap",
                folds.skipped,
            ));
        }
        let title = i18n.get("grid-convert-aegisub-folds-to-line");
        (title.into_owned(), text)
    };
    log_notice(cx, LogSeverity::Info, title, text);
}

fn copy_lines(cx: &mut App) -> Result<Value, CommandError> {
    let session = require_session(cx)?;
    let (text, extradata) = {
        let s = session.read(cx).session();
        if s.selection().selected.is_empty() {
            return Ok(json!({ "copied": false }));
        }
        (copy_rows(s), copy_rows_extradata(s))
    };
    let text = String::from_utf8_lossy(&text).into_owned();
    let item = if extradata.is_empty() {
        ClipboardItem::new_string(text)
    } else {
        ClipboardItem::new_string_with_metadata(
            text,
            format!("{EXTRADATA_MIME}\n{}", String::from_utf8_lossy(&extradata)),
        )
    };
    cx.write_to_clipboard(item);
    Ok(json!({ "copied": true }))
}

fn clipboard_rows(cx: &App) -> (Vec<u8>, Vec<u8>) {
    let Some(item) = cx.read_from_clipboard() else {
        return (Vec::new(), Vec::new());
    };
    let text = item.text().unwrap_or_default().into_bytes();
    let extradata = item
        .metadata()
        .and_then(|m| m.strip_prefix(EXTRADATA_MIME).map(str::to_owned))
        .map(|m| m.trim_start_matches('\n').as_bytes().to_vec())
        .unwrap_or_default();
    (text, extradata)
}

fn insert(
    where_: InsertWhere,
    video: Option<bool>,
) -> impl Fn(&GridCommands, &mut App) -> Result<Value, CommandError> {
    move |c, cx| {
        let frame = match video {
            None => None,
            Some(_) => match shown_frame(cx) {
                Some(frame) => Some(frame),
                None => return Ok(json!({ "applied": false })),
            },
        };
        c.edit(cx, |s, visible| match (video, frame) {
            (Some(true), Some((start_ms, end_ms))) => {
                insert_with_frame_times(s, where_, FrameTimes { start_ms, end_ms })
            }
            (Some(false), Some((start, _))) => insert_line(s, where_, Some(start), visible),
            _ => insert_line(s, where_, None, visible),
        })
    }
}

fn split_text(kind: SplitText) -> impl Fn(&GridCommands, &mut App) -> Result<Value, CommandError> {
    move |c, cx| {
        let mut port = measure(cx);
        c.filter(cx, |s, visible| {
            split_by_text(s, kind, &mut port, &default_word_segments, visible)
        })
    }
}

/// Registers the Grid's `GRID_*`, sort, tag-mode and line commands against the active document.
pub fn register_grid_commands(grid: WeakEntity<GridView>, cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.set_global(GridMenuGrid(grid.clone()));
    let commands = std::sync::Arc::new(GridCommands { grid });
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        use Need::{Selection, Session, Video};
        let c = &commands;
        register(
            reg,
            c,
            "GRID_INSERT_BEFORE",
            Selection,
            insert(InsertWhere::Before, None),
        );
        register(
            reg,
            c,
            "GRID_INSERT_AFTER",
            Selection,
            insert(InsertWhere::After, None),
        );
        register(
            reg,
            c,
            "GRID_INSERT_BEFORE_VIDEO",
            Video,
            insert(InsertWhere::Before, Some(false)),
        );
        register(
            reg,
            c,
            "GRID_INSERT_AFTER_VIDEO",
            Video,
            insert(InsertWhere::After, Some(false)),
        );
        register(
            reg,
            c,
            "GRID_INSERT_BEFORE_WITH_VIDEO_FRAME",
            Video,
            insert(InsertWhere::Before, Some(true)),
        );
        register(
            reg,
            c,
            "GRID_INSERT_AFTER_WITH_VIDEO_FRAME",
            Video,
            insert(InsertWhere::After, Some(true)),
        );
        register(reg, c, "GRID_DUPLICATE_LINES", Selection, |c, cx| {
            let keep = setting_bool(ids::GRID_DUPLICATION_DONT_CHANGE_SELECTION, cx);
            c.edit(cx, |s, _| duplicate_lines(s, None, keep))
        });
        register(reg, c, "GRID_COPY", Selection, |_, cx| copy_lines(cx));
        register(reg, c, "GRID_CUT", Selection, |c, cx| {
            copy_lines(cx)?;
            c.edit(cx, |s, _| delete_lines(s))
        });
        register(reg, c, "GRID_PASTE", Session, |c, cx| {
            let (text, extradata) = clipboard_rows(cx);
            c.edit(cx, |s, visible| {
                paste_rows(s, &text, visible, &PasteConversion::default(), &extradata)
            })
        });
        register(reg, c, "GLOBAL_REMOVE_LINES", Selection, |c, cx| {
            c.edit(cx, |s, _| delete_lines(s))
        });
        register(reg, c, "GLOBAL_REMOVE_TEXT", Selection, |c, cx| {
            c.edit(cx, delete_text)
        });
        register(
            reg,
            c,
            "GLOBAL_REMOVE_TEXT_KEEP_TAGS",
            Selection,
            |c, cx| c.edit(cx, delete_text_keep_tags),
        );
        for (id, kind) in [
            ("GRID_JOIN_LINES", JoinKind::Join),
            ("GRID_JOIN_TO_FIRST_LINE", JoinKind::KeepFirst),
            ("GRID_JOIN_TO_LAST_LINE", JoinKind::KeepLast),
            ("GLOBAL_JOIN_AS_KARAOKE", JoinKind::AsKaraoke),
            ("GLOBAL_JOIN_WITH_PREVIOUS", JoinKind::WithPrevious),
            ("GLOBAL_JOIN_WITH_NEXT", JoinKind::WithNext),
        ] {
            register(reg, c, id, Selection, move |c, cx| {
                c.edit(cx, |s, _| join_lines(s, kind, None))
            });
        }
        register(reg, c, "GRID_SWAP_LINES", Selection, |c, cx| {
            c.edit(cx, |s, _| swap_lines(s))
        });
        register(reg, c, "GRID_MOVE_UP", Selection, |c, cx| {
            c.edit(cx, |s, visible| move_lines(s, true, visible))
        });
        register(reg, c, "GRID_MOVE_DOWN", Selection, |c, cx| {
            c.edit(cx, |s, visible| move_lines(s, false, visible))
        });
        register(
            reg,
            c,
            "GRID_MAKE_CONTINOUS_PREVIOUS_LINE",
            Selection,
            |c, cx| c.edit(cx, |s, _| make_continuous(s, true, None)),
        );
        register(
            reg,
            c,
            "GRID_MAKE_CONTINOUS_NEXT_LINE",
            Selection,
            |c, cx| c.edit(cx, |s, _| make_continuous(s, false, None)),
        );
        register(reg, c, "GRID_SPLIT_BY_VIDEO_TIME", Video, |c, cx| {
            let Some((at, _)) = shown_frame(cx) else {
                return Ok(json!({ "applied": false }));
            };
            let tb = timebase(cx);
            c.filter(cx, |s, visible| split_at_video_time(s, &tb, at, visible))
        });
        register(reg, c, "GRID_SPLIT_BY_FRAME", Video, |c, cx| {
            let tb = timebase(cx);
            let animations = if setting_bool(ids::GRID_SPLIT_FRAMES_BAKE_ANIMATIONS, cx) {
                FrameAnimations::Bake
            } else {
                FrameAnimations::Keep
            };
            c.filter(cx, |s, visible| {
                split_into_frames(s, &tb, animations, visible)
            })
        });
        register(
            reg,
            c,
            "GRID_SPLIT_BY_CHARS",
            Selection,
            split_text(SplitText::Characters),
        );
        register(
            reg,
            c,
            "GRID_SPLIT_BY_WORDS",
            Selection,
            split_text(SplitText::Words),
        );
        register(
            reg,
            c,
            "GRID_SPLIT_BY_WRAPS",
            Selection,
            split_text(SplitText::Wraps),
        );
        register(
            reg,
            c,
            "GRID_SPLIT_AT_TAG_BLOCKS",
            Selection,
            split_text(SplitText::TagBlocks),
        );
        register(reg, c, "GLOBAL_SPLIT_BY_KARAOKE", Selection, |c, cx| {
            let mut port = measure(cx);
            let keep_layout = setting_bool(ids::GRID_SPLIT_KARAOKE_KEEP_LAYOUT, cx);
            c.filter(cx, |s, visible| {
                let layout = keep_layout.then_some(&mut port as &mut dyn TextMeasurePort);
                split_by_karaoke(s, layout, visible)
            })
        });
        register(reg, c, "GRID_TREE_MAKE", Selection, |c, cx| {
            c.filter(cx, |s, visible| make_groups(s, visible))
        });
        register(
            reg,
            c,
            "GLOBAL_CONVERT_FOLDS_TO_GROUPS",
            Session,
            |c, cx| {
                let mut converted = None;
                let out = c.filter(cx, |s, _| {
                    converted = Some(convert_folds_to_groups(s)?);
                    Ok(())
                });
                if let Some(folds) = converted {
                    tell_folds_converted(folds, cx);
                }
                out
            },
        );
        reg.set_availability("GLOBAL_CONVERT_FOLDS_TO_GROUPS", |cx| {
            if active_session(cx).is_some() && !GridView::active_has_aegisub_folds(cx) {
                CommandAvailability::Disabled(Some("main-window-no-aegisub-folds-in-this"))
            } else {
                available(Session, cx)
            }
        });
        register(reg, c, "GRID_SET_FPS_FROM_VIDEO", Video, |c, cx| {
            let Some((at, _)) = shown_frame(cx) else {
                return Ok(json!({ "applied": false }));
            };
            c.edit(cx, |s, visible| set_fps_from_video(s, at, visible))
        });
        register(reg, c, "GRID_SELECT_VISIBLE_LINES", Session, |c, cx| {
            let session = require_session(cx)?;
            let tell_ms = video_position_ms(cx);
            let grid = c.grid.upgrade();
            let shown = |id: LineId| {
                grid.as_ref().is_none_or(|g| {
                    let g = g.read(cx);
                    g.ignore_filtering() || g.row_of_line(id).is_some()
                })
            };
            let next = {
                let s = session.read(cx);
                let active = s.selection().active;
                let draft = s.draft_record().filter(|d| Some(d.id) == active);
                let ms = |t: &hikari_subtitle::TimeField| t.value.microseconds() / 1_000;
                let found: Vec<LineId> = s
                    .document()
                    .lines()
                    .filter(|l| shown(l.id) && !l.unparsed && !l.comment)
                    .filter(|l| {
                        let line = draft.as_ref().filter(|d| d.id == l.id).unwrap_or(l);
                        tell_ms >= ms(&line.start) - 5 && tell_ms < ms(&line.end) - 5
                    })
                    .map(|l| l.id)
                    .collect();
                let mut next = s.selection().clone();
                next.selected.clear();
                next.selected.extend(found.iter().copied());
                if let Some(&first) = found.first() {
                    next.active = Some(first);
                }
                next
            };
            let applied = session.update(cx, |s, cx| s.set_selection(next, cx));
            Ok(json!({ "applied": applied }))
        });
        register(reg, c, "GRID_HIDE_SELECTED", Selection, |c, cx| {
            c.filter(cx, hide_selected_lines)
        });
        register(reg, c, "GRID_FILTER_BY_NOTHING", Session, |c, cx| {
            c.filter(cx, |s, _| turn_off_filtering(s))
        });
        register(reg, c, "GRID_FILTER", Session, |c, cx| {
            let settings = c.grid_update(cx, |g, _| FilterSettings {
                filter_by: g.filter_by(),
                styles: g
                    .filter_styles()
                    .iter()
                    .map(|s| s.as_bytes().to_vec())
                    .collect(),
                invert: g.filter_inverted(),
                add_to_filter: g.add_to_filter(),
            })?;
            c.filter(cx, |s, visible| filter_lines(s, &settings, visible, false))
        });
        register(reg, c, "GRID_FILTER_INVERT", Session, |c, cx| {
            let on = c.grid_update(cx, |g, cx| {
                let on = !g.filter_inverted();
                g.set_filter_inverted(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        register(reg, c, "GRID_FILTER_DO_NOT_RESET", Session, |c, cx| {
            let on = c.grid_update(cx, |g, cx| {
                let on = !g.add_to_filter();
                g.set_add_to_filter(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        register(reg, c, "GRID_FILTER_AFTER_SUBS_LOAD", Session, |c, cx| {
            let on = c.grid_update(cx, |g, cx| {
                let on = !g.filter_after_load();
                g.set_filter_after_load(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        for (id, bit) in FILTER_TOGGLES {
            let commands = std::sync::Arc::clone(c);
            reg.register_handler(id, move |_args, _window, cx| {
                let on = commands.grid_update(cx, |g, cx| {
                    let on = g.filter_by() & bit == 0;
                    g.set_filter_by(bit, on, cx);
                    on
                })?;
                Ok(json!({ "checked": on }))
            });
            let checked = std::sync::Arc::clone(c);
            reg.set_checked(id, move |cx| {
                checked
                    .grid
                    .upgrade()
                    .is_some_and(|g| g.read(cx).filter_by() & bit != 0)
            });
        }
        for (id, bit, _, ass_only) in COLUMN_TOGGLES {
            let commands = std::sync::Arc::clone(c);
            reg.register_handler(id, move |_args, _window, cx| {
                commands.grid_update(cx, |g, cx| g.toggle_column(bit, cx))?;
                Ok(json!({ "toggled": bit }))
            });
            let checked = std::sync::Arc::clone(c);
            reg.set_checked(id, move |cx| {
                checked
                    .grid
                    .upgrade()
                    .is_some_and(|g| g.read(cx).hidden_columns() & bit == 0)
            });
            reg.set_availability(id, move |cx| enabled_if(!ass_only || active_is_ass(cx)));
        }
        for id in ["GRID_FILTER_BY_DIALOGUES", "GRID_FILTER_AFTER_SUBS_LOAD"] {
            reg.set_availability(id, |cx| enabled_if(active_is_ass(cx)));
        }
        for id in ["GRID_FILTER_BY_DOUBTFUL", "GRID_FILTER_BY_UNTRANSLATED"] {
            reg.set_availability(id, |cx| {
                enabled_if(
                    active_session(cx).is_some_and(|s| translation_mode(s.read(cx).session())),
                )
            });
        }
        reg.set_availability("GRID_FILTER_BY_NOTHING", |cx| {
            enabled_if(active_session(cx).is_some_and(|s| {
                s.read(cx)
                    .session()
                    .document()
                    .lines()
                    .any(|l| l.visibility != LineVisibility::Visible)
            }))
        });
        let styles = std::sync::Arc::clone(c);
        reg.register_handler(TOGGLE_FILTER_STYLE, move |args, _window, cx| {
            let style = args
                .get("style")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::InvalidArgs("style".into()))?
                .to_owned();
            let on = styles.grid_update(cx, |g, cx| {
                let on = !g.filter_styles().contains(&style);
                g.set_filter_style(&style, on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        reg.set_availability(TOGGLE_FILTER_STYLE, |cx| enabled_if(active_is_ass(cx)));
        let fold = std::sync::Arc::clone(c);
        reg.register_handler("grid.toggle_fold_generated", move |_args, _window, cx| {
            let on = fold.grid_update(cx, |g, cx| {
                let on = !g.preferences().fold_generated;
                g.set_fold_generated(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        let fold_checked = std::sync::Arc::clone(c);
        reg.set_checked("grid.toggle_fold_generated", move |cx| {
            fold_checked
                .grid
                .upgrade()
                .is_some_and(|g| g.read(cx).preferences().fold_generated)
        });
        for (all, selected, key) in SORT_KEYS {
            for (id, only_selected) in [(all, false), (selected, true)] {
                let need = if only_selected { Selection } else { Session };
                register(reg, c, id, need, move |c, cx| {
                    c.edit(cx, |s, _| {
                        sort_lines(s, key, only_selected, Some(&collated))
                    })
                });
            }
        }
        for (id, mode) in TAG_MODES {
            let commands = std::sync::Arc::clone(c);
            reg.register_handler(id, move |_args, _window, cx| {
                commands.grid_update(cx, |g, cx| g.set_tags_mode_setting(mode, cx))?;
                Ok(json!({ "mode": mode as i64 }))
            });
            let checked = std::sync::Arc::clone(c);
            reg.set_checked(id, move |cx| {
                checked
                    .grid
                    .upgrade()
                    .is_some_and(|g| g.read(cx).preferences().tags_mode == mode)
            });
        }
        reg.register_handler("GLOBAL_GRID_MARK_CURRENT_FRAME", |_args, _window, cx| {
            let settings = cx
                .try_global::<SettingsHandle>()
                .map(|s| s.0.clone())
                .ok_or_else(|| CommandError::Execution("no settings".into()))?;
            let on = !setting_bool(ids::GRID_MARK_CURRENT_FRAME, cx);
            settings
                .update(cx, |s, cx| s.set(ids::GRID_MARK_CURRENT_FRAME, on, cx))
                .map_err(|e| CommandError::Execution(format!("{e:?}")))?;
            Ok(json!({ "on": on }))
        });
        reg.set_checked("GLOBAL_GRID_MARK_CURRENT_FRAME", |cx| {
            setting_bool(ids::GRID_MARK_CURRENT_FRAME, cx)
        });
        for (id, command) in TEXT_COMMANDS {
            register(reg, c, id, Selection, move |c, cx| {
                run_text_command(c, command, cx)
            });
        }
        let reset = std::sync::Arc::clone(c);
        reg.register_handler("grid.reset_column_widths", move |_args, _window, cx| {
            reset.grid_update(cx, |g, cx| g.reset_column_widths(cx))?;
            Ok(json!({ "reset": true }))
        });
        let widths = std::sync::Arc::clone(c);
        reg.set_availability("grid.reset_column_widths", move |cx| {
            enabled_if(
                widths
                    .grid
                    .upgrade()
                    .is_some_and(|g| g.read(cx).has_custom_column_widths()),
            )
        });
        let auto_hide = std::sync::Arc::clone(c);
        reg.register_handler(
            "grid.toggle_hide_empty_columns",
            move |_args, _window, cx| {
                let on = auto_hide.grid_update(cx, |g, cx| g.toggle_auto_hide_columns(cx))?;
                Ok(json!({ "checked": on }))
            },
        );
        let auto_hide_checked = std::sync::Arc::clone(c);
        reg.set_checked("grid.toggle_hide_empty_columns", move |cx| {
            auto_hide_checked
                .grid
                .upgrade()
                .is_some_and(|g| g.read(cx).preferences().auto_hide_columns)
        });
        let cycle = std::sync::Arc::clone(c);
        reg.register_handler("GLOBAL_HIDE_TAGS", move |_args, _window, cx| {
            let mode = cycle.grid_update(cx, |g, cx| {
                let next = match g.preferences().tags_mode {
                    GridTagsMode::Show => GridTagsMode::ReplaceWithSymbol,
                    GridTagsMode::ReplaceWithSymbol => GridTagsMode::Hide,
                    GridTagsMode::Hide => GridTagsMode::Show,
                };
                g.set_tags_mode_setting(next, cx);
                next
            })?;
            Ok(json!({ "mode": mode as i64 }))
        });
    });
}
