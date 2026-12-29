use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui::{App, BorrowAppContext as _, ClipboardItem, Entity, SharedString, Task, WeakEntity};
use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_grid_core::{
    FilterSettings, FoldConversion, FrameAnimations, FrameTimes, GridColumn, GridTagsMode,
    InsertWhere, JoinKind, LegacyTimebase, OriginalColumns, PasteConversion, SortKey, SplitText,
    TextExtents, TextMeasurePort, can_move_lines, convert_folds_to_groups, copy_rows,
    copy_rows_extradata, default_word_segments, delete_lines, delete_text, delete_text_keep_tags,
    duplicate_lines, filter_by, filter_lines, hide_selected_lines, insert_line,
    insert_with_frame_times, join_lines, make_continuous, make_groups, move_lines, paste_rows,
    set_fps_from_video, sort_lines, split_at_video_time, split_by_karaoke, split_by_text,
    split_into_frames, swap_lines, translation_mode, turn_off_filtering,
};
use hikari_hss::EffectKind;
use hikari_hss_generate::frames_items;
use hikari_hss_session::{
    EffectRefusal, HssBinding, HssEditError, apply_effect, copied_effects, paste_effects,
};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_seams::{TextMeasureStyle, Timecodes};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, DocumentSessionEntity,
    GRID_AI_MENU, GRID_AI_QUICK_ACTIONS, HotkeyWindow, I18nHandle, LogNoticeRequest, LogSeverity,
    MediaSessionHandle, MenuItem, QuickActionsHandle, ServiceRegistryGlobal, SettingsHandle,
    WorkspaceHandle, log_notice, register_panel_menu, show_status_message,
};
use hikari_subtitle::{LineId, LineVisibility, Record, SubtitleFormat};
use hikari_tools::text_commands::{self, TextCommand, TextServices};
use serde_json::{Value, json};

use crate::line_details::show_only_menu;
use crate::made_rows::{BakeFor, asks_to_bake};
use crate::selection_facts::SelectionFact;
use crate::video_commands::{
    select_line_from_video, select_visible_lines, snap_to_keyframe, video_duration_ms,
};
use crate::view::{GridView, PANEL_GRID, has_aegisub_folds};

const EXTRADATA_MIME: &str = "application/x-hikarisub-extradata";
const EFFECTS_MIME: &str = "application/x-hikarisub-effects";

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

const HSS_COLUMN_TOGGLES: [(&str, GridColumn, &str, &str); 2] = [
    (
        "grid.toggle_speaker_column",
        GridColumn::Speaker,
        "grid-speaker",
        "GRID_HIDE_ACTOR",
    ),
    (
        "grid.toggle_status_column",
        GridColumn::Status,
        "grid-status",
        "GRID_HIDE_EFFECT",
    ),
];

const TAGS_MODE_MESSAGE_TIME: Duration = Duration::from_secs(5);

const TOGGLE_FILTER_STYLE: &str = "grid.toggle_filter_style";

fn show_tags_mode(mode: GridTagsMode, cx: &mut App) {
    let message = match mode {
        GridTagsMode::Show => "grid-tags-in-the-grid-show",
        GridTagsMode::ReplaceWithSymbol => "grid-tags-in-the-grid-replace",
        GridTagsMode::Hide => "grid-tags-in-the-grid-hide",
    };
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return;
    };
    let text = i18n.0.read(cx).get(message).into_owned();
    show_status_message(text, TAGS_MODE_MESSAGE_TIME, cx);
}

/// Rows the Grid adds to the top of its panel ⋯ menu, in qt-final order (Main.qml `hostedMenus`, `panelOwnItems`).
fn grid_panel_menu_items(cx: &mut App) -> Vec<MenuItem> {
    let styles = filter_style_choices(cx)
        .into_iter()
        .map(|(name, on)| {
            MenuItem::literal(TOGGLE_FILTER_STYLE, name.replace('&', "&&"))
                .args(json!({ "style": name }))
                .toggle(on)
                .into()
        })
        .collect();
    let mut items = grid_panel_menu(styles, active_is_ass(cx));
    items.splice(1..1, show_only_menu(cx));
    items
}

/// The Grid's panel menu with these rows in "Hide lines with styles".
pub fn grid_panel_menu(styles: Vec<MenuItem>, has_styles: bool) -> Vec<MenuItem> {
    let filtering = vec![
        MenuItem::command("GRID_FILTER", "grid-filter"),
        MenuItem::command("GRID_FILTER_BY_NOTHING", "grid-turn-off-filtering"),
        MenuItem::Separator,
        MenuItem::command(
            "GRID_FILTER_BY_SELECTIONS",
            "grid-filter-hides-selected-lines",
        ),
        MenuItem::command("GRID_FILTER_BY_DIALOGUES", "grid-hide-comments"),
        MenuItem::submenu("grid.filter_styles", "grid-hide-lines-with-styles", styles)
            .submenu_icon("styles")
            .submenu_enabled(has_styles),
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
        MenuItem::submenu("grid.filtering", "grid-filtering", filtering).submenu_icon("filter"),
        MenuItem::submenu("grid.columns", "grid-columns", column_menu_items())
            .submenu_icon("columns"),
        MenuItem::command(
            "GRID_FILTER_IGNORE_IN_ACTIONS",
            "grid-ignore-filtering-in-some-actions",
        ),
        MenuItem::command("grid.toggle_fold_generated", "grid-fold-generated-lines"),
    ]
}

/// Column show/hide rows shared by the panel ⋯ Columns submenu and the header right-click menu.
pub fn column_menu_items() -> Vec<MenuItem> {
    let mut columns: Vec<MenuItem> = Vec::new();
    for (id, _, label, _) in COLUMN_TOGGLES {
        columns.push(MenuItem::command(id, label));
        columns.extend(
            HSS_COLUMN_TOGGLES
                .iter()
                .filter(|(.., after)| *after == id)
                .map(|&(id, _, label, _)| MenuItem::command(id, label)),
        );
    }
    columns.extend([
        MenuItem::Separator,
        MenuItem::command("grid.toggle_hide_empty_columns", "grid-hide-empty-columns"),
        MenuItem::command("grid.reset_column_widths", "grid-reset-column-widths"),
    ]);
    columns
}

fn filter_style_choices(cx: &App) -> Vec<(String, bool)> {
    let Some(session) = active_session(cx) else {
        return Vec::new();
    };
    let held: Vec<String> = active_grid(cx)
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

/// Finds a note about a Line of the active document, shown when the pointer rests on its number.
#[derive(Clone, Copy)]
pub struct RowNotes(pub fn(LineId, &mut App) -> Task<Option<SharedString>>);

impl gpui::Global for RowNotes {}

#[derive(Default)]
struct WindowGrids(HashMap<WindowId, WeakEntity<GridView>>);

impl gpui::Global for WindowGrids {}

pub(crate) fn active_window(cx: &App) -> WindowId {
    cx.try_global::<WorkspaceHandle>()
        .map_or(WindowId(0), |workspace| {
            workspace.0.read(cx).active_window()
        })
}

pub(crate) fn active_grid(cx: &App) -> Option<Entity<GridView>> {
    cx.try_global::<WindowGrids>()?
        .0
        .get(&active_window(cx))?
        .upgrade()
}

pub(crate) fn update_active_grid<R>(
    cx: &mut App,
    f: impl FnOnce(&mut GridView, &mut gpui::Context<GridView>) -> R,
) -> Result<R, CommandError> {
    let grid =
        active_grid(cx).ok_or_else(|| CommandError::Execution("grid panel closed".into()))?;
    Ok(grid.update(cx, f))
}

/// Lines grid actions apply to, qt-final's `shownLines()`; `None` is every line.
pub fn grid_action_lines(cx: &App) -> Option<HashSet<LineId>> {
    active_grid(cx)?.read(cx).action_lines()
}

/// "Ignore filtering in actions", qt-final's `ignoreInActions()`.
pub fn grid_ignores_filter_in_actions(cx: &App) -> bool {
    active_grid(cx).is_some_and(|grid| grid.read(cx).ignore_filtering())
}

pub fn update_grid_original_columns(
    change: impl FnOnce(&mut OriginalColumns, &SubtitleDocument, bool),
    cx: &mut App,
) {
    let grid = active_grid(cx);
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

fn active_has_end_times(cx: &App) -> bool {
    active_session(cx)
        .is_none_or(|s| s.read(cx).session().document().parts().format != SubtitleFormat::TmPlayer)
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

pub(crate) fn active_session(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_session_entity()
}

pub(crate) fn require_session(cx: &App) -> Result<Entity<DocumentSessionEntity>, CommandError> {
    active_session(cx).ok_or_else(|| CommandError::Execution("no active document".into()))
}

fn shown_frame(cx: &App) -> Option<(i64, i64)> {
    let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
    let timeline = media.timeline();
    let frame = timeline.current_frame()?;
    timeline.frame_bounds_ms(frame)
}

pub(crate) fn video_position_ms(cx: &App) -> i64 {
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

pub(crate) fn timebase(cx: &App) -> LegacyTimebase {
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
        } => {
            let fps = if *default_frame_ms > 0.0 {
                1000.0 / *default_frame_ms
            } else {
                0.0
            };
            LegacyTimebase::new(pts_ms.iter().map(|&m| clamp(m)).collect(), fps)
        }
    }
}

fn setting_bool(id: &str, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|s| s.0.read(cx).boolean(id, active_window(cx)))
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

fn run_text_command(command: TextCommand, cx: &mut App) -> Result<Value, CommandError> {
    let mut port = measure(cx);
    let services = TextServices {
        upper: &utf16_upper,
        lower: &utf16_lower,
        line_breaks: &utf16_line_breaks,
    };
    edit(cx, |s, visible| {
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

pub(crate) fn edit(
    cx: &mut App,
    f: impl FnOnce(&mut DocumentSession, Option<&dyn Fn(LineId) -> bool>) -> Result<(), CommandRefusal>,
) -> Result<Value, CommandError> {
    let session = require_session(cx)?;
    let shown = grid_action_lines(cx);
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

fn add_frames_effect(animations: FrameAnimations, cx: &mut App) -> Result<Value, CommandError> {
    let mut refused = None;
    let done = edit(cx, |session, visible| {
        let selected = &session.selection().selected;
        let lines: Vec<LineId> = session
            .document()
            .lines()
            .map(|line| line.id)
            .filter(|id| selected.contains(id) && visible.is_none_or(|shown| shown(*id)))
            .collect();
        let items = frames_items(animations);
        apply_effect(
            session,
            "Splitting lines",
            &lines,
            &EffectKind::Frames,
            &items,
        )
        .map_err(|why| {
            refused = Some(why);
            CommandRefusal::Invalid
        })
    })?;
    let id = match refused {
        None => return Ok(done),
        Some(HssEditError::Edit(EffectRefusal::OtherGenerator(_))) => "hss-effect-other-generator",
        Some(HssEditError::Edit(EffectRefusal::NotALine(_))) => "hss-effect-not-a-line",
        Some(_) => "hss-effect-not-saved",
    };
    let i18n = cx.try_global::<I18nHandle>().map(|h| h.0.read(cx));
    let text = |id: &str| i18n.map_or_else(|| id.to_owned(), |i18n| i18n.get(id).into_owned());
    Err(CommandError::Failed(LogNoticeRequest::new(
        LogSeverity::Warning,
        text("hss-effect-not-split"),
        text(id),
    )))
}

fn selection_fact(fact: SelectionFact, cx: &App) -> bool {
    let work_out = |session: &DocumentSession, visible: Option<&dyn Fn(LineId) -> bool>| match fact
    {
        SelectionFact::CanMoveUp => can_move_lines(session, true, visible),
        SelectionFact::CanMoveDown => can_move_lines(session, false, visible),
        SelectionFact::WrapsAtBreaksOnly => {
            text_commands::selection_wraps_at_breaks_only(session, visible)
        }
    };
    active_session(cx).is_some_and(|session| {
        let session = session.read(cx).session();
        match active_grid(cx) {
            Some(grid) => grid.read(cx).selection_fact(fact, session, work_out),
            None => work_out(session, None),
        }
    })
}

fn available(need: Need, cx: &App) -> CommandAvailability {
    let ok = active_session(cx).is_some_and(|s| match need {
        Need::Session => true,
        Need::Selection => !s.read(cx).selection().selected.is_empty(),
        Need::Video => !s.read(cx).selection().selected.is_empty() && shown_frame(cx).is_some(),
    });
    enabled_if(ok)
}

/// On a generated Line these ask to bake it first.
const CHANGES_CHOSEN_LINES: [&str; 11] = [
    "GRID_CUT",
    "GRID_PASTE",
    "GRID_PASTE_COLUMNS",
    "GRID_DUPLICATE_LINES",
    "GRID_SWAP_LINES",
    "GRID_JOIN_LINES",
    "GRID_JOIN_TO_FIRST_LINE",
    "GRID_JOIN_TO_LAST_LINE",
    "GLOBAL_REMOVE_LINES",
    "GLOBAL_REMOVE_TEXT",
    "GLOBAL_REMOVE_TEXT_KEEP_TAGS",
];

fn register(
    reg: &mut CommandRegistry,
    id: &'static str,
    need: Need,
    run: impl Fn(&mut App) -> Result<Value, CommandError> + Send + Sync + 'static,
) {
    reg.register_handler(id, move |_args, _window, cx| run(cx));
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
    let made =
        active_grid(cx).and_then(|grid| grid.read(cx).copied_made_row(session.read(cx).document()));
    if let Some(made) = made {
        let made = String::from_utf8_lossy(&made).into_owned();
        cx.write_to_clipboard(ClipboardItem::new_string(made));
        return Ok(json!({ "copied": true }));
    }
    let (text, extradata, effects) = {
        let s = session.read(cx).session();
        let selected = &s.selection().selected;
        if selected.is_empty() {
            return Ok(json!({ "copied": false }));
        }
        let effects = copied_effects(s.document(), |line| selected.contains(&line));
        (copy_rows(s), copy_rows_extradata(s), effects)
    };
    let text = String::from_utf8_lossy(&text).into_owned();
    let item = if extradata.is_empty() && effects.is_empty() {
        ClipboardItem::new_string(text)
    } else {
        let extradata = String::from_utf8_lossy(&extradata);
        let mut metadata = format!("{EXTRADATA_MIME}\n{extradata}");
        if !effects.is_empty() {
            metadata = format!("{metadata}\n{EFFECTS_MIME}\n{effects}");
        }
        ClipboardItem::new_string_with_metadata(text, metadata)
    };
    cx.write_to_clipboard(item);
    Ok(json!({ "copied": true }))
}

#[derive(Default)]
struct CopiedRows {
    text: Vec<u8>,
    extradata: Vec<u8>,
    effects: String,
}

fn clipboard_rows(cx: &App) -> CopiedRows {
    let Some(item) = cx.read_from_clipboard() else {
        return CopiedRows::default();
    };
    let text = item.text().unwrap_or_default().into_bytes();
    let metadata = item.metadata().and_then(|m| m.strip_prefix(EXTRADATA_MIME));
    let metadata = metadata.unwrap_or_default();
    let heading = format!("\n{EFFECTS_MIME}\n");
    let (extradata, effects) = metadata.split_once(&heading).unwrap_or((metadata, ""));
    CopiedRows {
        text,
        extradata: extradata.trim_start_matches('\n').as_bytes().to_vec(),
        effects: effects.to_owned(),
    }
}

/// Pastes the Lines and the effects they were copied with as one undo step.
fn paste_copied(
    session: &mut DocumentSession,
    copied: &CopiedRows,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let CopiedRows {
        text,
        extradata,
        effects,
    } = copied;
    let conversion = PasteConversion::default();
    if effects.is_empty() || !session.begin_transaction(b"Pasting lines") {
        return paste_rows(session, text, visible, &conversion, extradata);
    }
    let lines_before = session.document().lines().count();
    let pasted = paste_rows(session, text, visible, &conversion, extradata);
    let added = session.selection().selected.clone();
    if pasted.is_ok() && session.document().lines().count() == lines_before + added.len() {
        let lines: Vec<LineId> = added.iter().copied().collect();
        let revision = session.revision();
        let give = |document: &mut SubtitleDocument| paste_effects(document, &lines, effects);
        let _ = session.run(Command::new(b"Pasting lines", revision, added, true, give));
    }
    session.commit_transaction();
    pasted
}

fn insert(
    where_: InsertWhere,
    video: Option<bool>,
) -> impl Fn(&mut App) -> Result<Value, CommandError> {
    move |cx| {
        let frame = match video {
            None => None,
            Some(_) => match shown_frame(cx) {
                Some(frame) => Some(frame),
                None => return Ok(json!({ "applied": false })),
            },
        };
        edit(cx, |s, _| match (video, frame) {
            (Some(true), Some((start_ms, end_ms))) => {
                insert_with_frame_times(s, where_, FrameTimes { start_ms, end_ms })
            }
            (Some(false), Some((start, _))) => insert_line(s, where_, Some(start)),
            _ => insert_line(s, where_, None),
        })
    }
}

fn split_text(kind: SplitText) -> impl Fn(&mut App) -> Result<Value, CommandError> {
    move |cx| {
        let mut port = measure(cx);
        edit(cx, |s, visible| {
            split_by_text(s, kind, &mut port, &default_word_segments, visible)
        })
    }
}

/// Registers the Grid's `GRID_*`, sort, tag-mode and line commands; they act on the active window's
/// document and Grid.
pub fn register_grid_commands(window: WindowId, grid: WeakEntity<GridView>, cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let grids = &mut cx.default_global::<WindowGrids>().0;
    grids.retain(|_, grid| grid.upgrade().is_some());
    grids.insert(window, grid);
    register_panel_menu(cx, PANEL_GRID, grid_panel_menu_items);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        use Need::{Selection, Session, Video};
        crate::line_details::register(reg);
        for id in CHANGES_CHOSEN_LINES {
            reg.set_ask_first(id, move |window, cx| {
                active_grid(cx)
                    .is_some_and(|grid| asks_to_bake(&grid, BakeFor::Command(id), window, cx))
            });
        }
        register(
            reg,
            "GRID_INSERT_BEFORE",
            Selection,
            insert(InsertWhere::Before, None),
        );
        register(
            reg,
            "GRID_INSERT_AFTER",
            Selection,
            insert(InsertWhere::After, None),
        );
        register(
            reg,
            "GRID_INSERT_BEFORE_VIDEO",
            Video,
            insert(InsertWhere::Before, Some(false)),
        );
        register(
            reg,
            "GRID_INSERT_AFTER_VIDEO",
            Video,
            insert(InsertWhere::After, Some(false)),
        );
        register(
            reg,
            "GRID_INSERT_BEFORE_WITH_VIDEO_FRAME",
            Video,
            insert(InsertWhere::Before, Some(true)),
        );
        register(
            reg,
            "GRID_INSERT_AFTER_WITH_VIDEO_FRAME",
            Video,
            insert(InsertWhere::After, Some(true)),
        );
        register(reg, "GRID_DUPLICATE_LINES", Selection, |cx| {
            let keep = setting_bool(ids::GRID_DUPLICATION_DONT_CHANGE_SELECTION, cx);
            edit(cx, |s, _| duplicate_lines(s, None, keep))
        });
        register(reg, "GRID_COPY", Selection, copy_lines);
        register(reg, "GRID_CUT", Selection, |cx| {
            copy_lines(cx)?;
            edit(cx, |s, _| delete_lines(s))
        });
        register(reg, "GRID_PASTE", Session, |cx| {
            let copied = clipboard_rows(cx);
            edit(cx, |s, visible| paste_copied(s, &copied, visible))
        });
        register(reg, "GLOBAL_REMOVE_LINES", Selection, |cx| {
            edit(cx, |s, _| delete_lines(s))
        });
        register(reg, "GLOBAL_REMOVE_TEXT", Selection, |cx| {
            edit(cx, delete_text)
        });
        register(reg, "GLOBAL_REMOVE_TEXT_KEEP_TAGS", Selection, |cx| {
            edit(cx, delete_text_keep_tags)
        });
        for (id, kind) in [
            ("GRID_JOIN_LINES", JoinKind::Join),
            ("GRID_JOIN_TO_FIRST_LINE", JoinKind::KeepFirst),
            ("GRID_JOIN_TO_LAST_LINE", JoinKind::KeepLast),
            ("GLOBAL_JOIN_AS_KARAOKE", JoinKind::AsKaraoke),
            ("GLOBAL_JOIN_WITH_PREVIOUS", JoinKind::WithPrevious),
            ("GLOBAL_JOIN_WITH_NEXT", JoinKind::WithNext),
        ] {
            register(reg, id, Selection, move |cx| {
                edit(cx, |s, _| join_lines(s, kind, None))
            });
        }
        register(reg, "GRID_SWAP_LINES", Selection, |cx| {
            edit(cx, |s, _| swap_lines(s))
        });
        for (id, up, can_move) in [
            ("GRID_MOVE_UP", true, SelectionFact::CanMoveUp),
            ("GRID_MOVE_DOWN", false, SelectionFact::CanMoveDown),
        ] {
            register(reg, id, Selection, move |cx| {
                edit(cx, |s, visible| move_lines(s, up, visible))
            });
            reg.set_availability(id, move |cx| enabled_if(selection_fact(can_move, cx)));
        }
        register(reg, "GRID_MAKE_CONTINOUS_PREVIOUS_LINE", Selection, |cx| {
            edit(cx, |s, _| make_continuous(s, true, None))
        });
        register(reg, "GRID_MAKE_CONTINOUS_NEXT_LINE", Selection, |cx| {
            edit(cx, |s, _| make_continuous(s, false, None))
        });
        register(reg, "GRID_SPLIT_BY_VIDEO_TIME", Video, |cx| {
            let Some((at, _)) = shown_frame(cx) else {
                return Ok(json!({ "applied": false }));
            };
            let tb = timebase(cx);
            edit(cx, |s, visible| split_at_video_time(s, &tb, at, visible))
        });
        register(reg, "GRID_SPLIT_BY_FRAME", Video, |cx| {
            let tb = timebase(cx);
            let animations = if setting_bool(ids::GRID_SPLIT_FRAMES_BAKE_ANIMATIONS, cx) {
                FrameAnimations::Bake
            } else {
                FrameAnimations::Keep
            };
            if active_session(cx).is_some_and(|s| HssBinding::of(s.read(cx).document()).is_some()) {
                return add_frames_effect(animations, cx);
            }
            edit(cx, |s, visible| {
                split_into_frames(s, &tb, animations, visible)
            })
        });
        register(
            reg,
            "GRID_SPLIT_BY_CHARS",
            Selection,
            split_text(SplitText::Characters),
        );
        register(
            reg,
            "GRID_SPLIT_BY_WORDS",
            Selection,
            split_text(SplitText::Words),
        );
        register(
            reg,
            "GRID_SPLIT_BY_WRAPS",
            Selection,
            split_text(SplitText::Wraps),
        );
        register(
            reg,
            "GRID_SPLIT_AT_TAG_BLOCKS",
            Selection,
            split_text(SplitText::TagBlocks),
        );
        register(reg, "GLOBAL_SPLIT_BY_KARAOKE", Selection, |cx| {
            let mut port = measure(cx);
            let keep_layout = setting_bool(ids::GRID_SPLIT_KARAOKE_KEEP_LAYOUT, cx);
            edit(cx, |s, visible| {
                let layout = keep_layout.then_some(&mut port as &mut dyn TextMeasurePort);
                split_by_karaoke(s, layout, visible)
            })
        });
        register(reg, "GRID_TREE_MAKE", Selection, |cx| {
            edit(cx, |s, visible| make_groups(s, visible))
        });
        register(reg, "GLOBAL_CONVERT_FOLDS_TO_GROUPS", Session, |cx| {
            let mut converted = None;
            let out = edit(cx, |s, _| {
                converted = Some(convert_folds_to_groups(s)?);
                Ok(())
            });
            if let Some(folds) = converted {
                tell_folds_converted(folds, cx);
            }
            out
        });
        reg.set_availability("GLOBAL_CONVERT_FOLDS_TO_GROUPS", |cx| {
            if active_session(cx).is_some_and(|session| !has_aegisub_folds(&session, cx)) {
                CommandAvailability::Disabled(Some("main-window-no-aegisub-folds-in-this"))
            } else {
                available(Session, cx)
            }
        });
        register(reg, "GRID_SET_FPS_FROM_VIDEO", Video, |cx| {
            let Some((at, _)) = shown_frame(cx) else {
                return Ok(json!({ "applied": false }));
            };
            edit(cx, |s, visible| set_fps_from_video(s, at, visible))
        });
        register(reg, "GRID_SELECT_VISIBLE_LINES", Session, |cx| {
            let ignores_filter = active_grid(cx).is_none_or(|g| g.read(cx).ignore_filtering());
            let shown = grid_action_lines(cx).filter(|_| !ignores_filter);
            select_visible_lines(|id| shown.as_ref().is_none_or(|s| s.contains(&id)), cx)
        });
        register(reg, "GLOBAL_SELECT_FROM_VIDEO", Session, |cx| {
            let shown = grid_action_lines(cx);
            select_line_from_video(|id| shown.as_ref().is_none_or(|s| s.contains(&id)), cx)
        });
        reg.set_availability("GLOBAL_SELECT_FROM_VIDEO", |cx| {
            enabled_if(video_duration_ms(cx).is_some() && active_session(cx).is_some())
        });
        for (id, snap_start) in [
            ("GLOBAL_SNAP_WITH_START", true),
            ("GLOBAL_SNAP_WITH_END", false),
        ] {
            register(reg, id, Session, move |cx| {
                snap_to_keyframe(snap_start, grid_action_lines(cx), cx)
            });
        }
        register(reg, "GRID_HIDE_SELECTED", Selection, |cx| {
            edit(cx, hide_selected_lines)
        });
        register(reg, "GRID_FILTER_BY_NOTHING", Session, |cx| {
            edit(cx, |s, _| turn_off_filtering(s))
        });
        register(reg, "GRID_FILTER", Session, |cx| {
            let settings = update_active_grid(cx, |g, _| FilterSettings {
                filter_by: g.filter_by(),
                styles: g
                    .filter_styles()
                    .iter()
                    .map(|s| s.as_bytes().to_vec())
                    .collect(),
                invert: g.filter_inverted(),
                add_to_filter: g.add_to_filter(),
            })?;
            edit(cx, |s, visible| filter_lines(s, &settings, visible, false))
        });
        register(reg, "GRID_FILTER_INVERT", Session, |cx| {
            let on = update_active_grid(cx, |g, cx| {
                let on = !g.filter_inverted();
                g.set_filter_inverted(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        register(reg, "GRID_FILTER_DO_NOT_RESET", Session, |cx| {
            let on = update_active_grid(cx, |g, cx| {
                let on = !g.add_to_filter();
                g.set_add_to_filter(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        register(reg, "GRID_FILTER_AFTER_SUBS_LOAD", Session, |cx| {
            let on = update_active_grid(cx, |g, cx| {
                let on = !g.filter_after_load();
                g.set_filter_after_load(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        reg.set_checked("GRID_FILTER_INVERT", |cx| {
            active_grid(cx).is_some_and(|g| g.read(cx).filter_inverted())
        });
        reg.set_checked("GRID_FILTER_DO_NOT_RESET", |cx| {
            active_grid(cx).is_some_and(|g| g.read(cx).add_to_filter())
        });
        reg.set_checked("GRID_FILTER_AFTER_SUBS_LOAD", |cx| {
            active_grid(cx).is_some_and(|g| g.read(cx).filter_after_load())
        });
        for (id, bit) in FILTER_TOGGLES {
            reg.register_handler(id, move |_args, _window, cx| {
                let on = update_active_grid(cx, |g, cx| {
                    let on = g.filter_by() & bit == 0;
                    g.set_filter_by(bit, on, cx);
                    on
                })?;
                Ok(json!({ "checked": on }))
            });
            reg.set_checked(id, move |cx| {
                active_grid(cx).is_some_and(|g| g.read(cx).filter_by() & bit != 0)
            });
        }
        for (id, bit, _, ass_only) in COLUMN_TOGGLES {
            reg.register_handler(id, move |_args, _window, cx| {
                update_active_grid(cx, |g, cx| g.toggle_column(bit, cx))?;
                Ok(json!({ "toggled": bit }))
            });
            reg.set_checked(id, move |cx| {
                active_grid(cx).is_some_and(|g| g.read(cx).hidden_columns() & bit == 0)
            });
            reg.set_availability(id, move |cx| {
                enabled_if(
                    (!ass_only || active_is_ass(cx))
                        && (id != "GRID_HIDE_END" || active_has_end_times(cx)),
                )
            });
        }
        for (id, column, ..) in HSS_COLUMN_TOGGLES {
            let bit = column.hide_bit();
            reg.register_handler(id, move |_args, _window, cx| {
                update_active_grid(cx, |g, cx| g.toggle_column(bit, cx))?;
                Ok(json!({ "toggled": bit }))
            });
            reg.set_checked(id, move |cx| {
                active_grid(cx).is_some_and(|g| g.read(cx).hidden_columns() & bit == 0)
            });
            reg.set_availability(id, |cx| {
                if active_grid(cx).is_some_and(|g| g.read(cx).model.has_source_rows()) {
                    CommandAvailability::Enabled
                } else {
                    CommandAvailability::Hidden
                }
            });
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
        reg.register_handler(TOGGLE_FILTER_STYLE, move |args, _window, cx| {
            let style = args
                .get("style")
                .and_then(Value::as_str)
                .ok_or_else(|| CommandError::InvalidArgs("style".into()))?
                .to_owned();
            let on = update_active_grid(cx, |g, cx| {
                let on = !g.filter_styles().contains(&style);
                g.set_filter_style(&style, on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        reg.set_availability(TOGGLE_FILTER_STYLE, |cx| enabled_if(active_is_ass(cx)));
        reg.register_handler("grid.toggle_fold_generated", move |_args, _window, cx| {
            let on = update_active_grid(cx, |g, cx| {
                let on = !g.preferences().fold_generated;
                g.set_fold_generated(on, cx);
                on
            })?;
            Ok(json!({ "checked": on }))
        });
        reg.set_checked("grid.toggle_fold_generated", move |cx| {
            active_grid(cx).is_some_and(|g| g.read(cx).preferences().fold_generated)
        });
        for (all, selected, key) in SORT_KEYS {
            for (id, only_selected) in [(all, false), (selected, true)] {
                let need = if only_selected { Selection } else { Session };
                register(reg, id, need, move |cx| {
                    edit(cx, |s, _| {
                        sort_lines(s, key, only_selected, Some(&collated))
                    })
                });
            }
        }
        for (id, mode) in TAG_MODES {
            reg.register_handler(id, move |_args, _window, cx| {
                update_active_grid(cx, |g, cx| g.set_tags_mode_setting(mode, cx))?;
                Ok(json!({ "mode": mode as i64 }))
            });
            reg.set_checked(id, move |cx| {
                active_grid(cx).is_some_and(|g| g.read(cx).preferences().tags_mode == mode)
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
            register(reg, id, Selection, move |cx| run_text_command(command, cx));
        }
        reg.set_checked("GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY", |cx| {
            selection_fact(SelectionFact::WrapsAtBreaksOnly, cx)
        });
        reg.register_handler("grid.reset_column_widths", move |_args, _window, cx| {
            update_active_grid(cx, |g, cx| g.reset_column_widths(cx))?;
            Ok(json!({ "reset": true }))
        });
        reg.set_availability("grid.reset_column_widths", move |cx| {
            enabled_if(active_grid(cx).is_some_and(|g| g.read(cx).has_custom_column_widths()))
        });
        reg.register(CommandDescriptor::custom(GRID_AI_MENU, HotkeyWindow::Grid));
        reg.register_handler(GRID_AI_MENU, |_args, window, cx| {
            if let Some(window) = window {
                update_active_grid(cx, |grid, cx| grid.show_ai_menu(window, cx))?;
            }
            Ok(Value::Null)
        });
        reg.register(CommandDescriptor::custom(
            GRID_AI_QUICK_ACTIONS,
            HotkeyWindow::Grid,
        ));
        reg.set_availability(GRID_AI_QUICK_ACTIONS, |cx| {
            if QuickActionsHandle::when_on(cx).is_some() {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Hidden
            }
        });
        reg.register_handler(GRID_AI_QUICK_ACTIONS, |_args, window, cx| {
            if let Some(window) = window
                && let Some(grid) = active_grid(cx)
                && let Some(host) = QuickActionsHandle::when_on(cx)
            {
                let context = grid.read(cx).build_quick_action_context(cx);
                host.open(context, window, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(
            "grid.toggle_hide_empty_columns",
            move |_args, _window, cx| {
                let on = update_active_grid(cx, |g, cx| g.toggle_auto_hide_columns(cx))?;
                Ok(json!({ "checked": on }))
            },
        );
        reg.set_checked("grid.toggle_hide_empty_columns", move |cx| {
            active_grid(cx).is_some_and(|g| g.read(cx).preferences().auto_hide_columns)
        });
        reg.register_handler("GLOBAL_HIDE_TAGS", move |_args, _window, cx| {
            let mode = update_active_grid(cx, |g, cx| {
                let next = match g.preferences().tags_mode {
                    GridTagsMode::Show => GridTagsMode::ReplaceWithSymbol,
                    GridTagsMode::ReplaceWithSymbol => GridTagsMode::Hide,
                    GridTagsMode::Hide => GridTagsMode::Show,
                };
                g.set_tags_mode_setting(next, cx);
                next
            })?;
            show_tags_mode(mode, cx);
            Ok(json!({ "mode": mode as i64 }))
        });
    });
}
