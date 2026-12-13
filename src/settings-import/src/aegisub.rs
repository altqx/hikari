use hikari_hotkeys::{HotkeyWindow, hotkey_window_of};
use serde_json::Value;

/// One parsed shortcut entry from Aegisub's `hotkey.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AegisubHotkey {
    pub context: String,
    pub command: String,
    pub keys: String,
}

/// Parsed contents of Aegisub's `hotkey.json` (both 3.2 string arrays and 3.1 `{modifiers, key}` objects).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AegisubHotkeyFile {
    pub hotkeys: Vec<AegisubHotkey>,
    pub old_form: bool,
    pub error: String,
}

/// Mapping from an Aegisub command name to a HikariSub hotkey symbol or a non-import reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AegisubCommand {
    pub command: &'static str,
    pub symbol: &'static str,
    pub reason: &'static str,
}

const NONE: &str = "HikariSub has no such command";
const MENU: &str = "a menu of recent files, not a command";
const MAC: &str = "a macOS window command; the system's shortcut does it";
const TRANSLATION: &str = "HikariSub has no Translation Assistant";
const STYLING: &str = "HikariSub has no Styling Assistant";
const VIEWS: &str = "retired: layout presets and saved layouts replace the View arrangements";
const AUDIO_OPTION: &str = "an audio display switch, set in Settings › Audio here";
const COMMIT_SETTING: &str = "Apply changes goes to the next line or stays as Settings › Audio says, so neither variant has a command";

const fn cmd(command: &'static str, symbol: &'static str, reason: &'static str) -> AegisubCommand {
    AegisubCommand {
        command,
        symbol,
        reason,
    }
}

const COMMANDS: &[AegisubCommand] = &[
    cmd(
        "am/manager",
        "",
        "HikariSub's macros are in the Automation panel, with no manager window",
    ),
    cmd(
        "am/meta",
        "",
        "HikariSub's macros are in the Automation panel, with no manager window",
    ),
    cmd(
        "am/reload",
        "",
        "HikariSub reloads only the autoload scripts: Reload autoload Automation scripts",
    ),
    cmd(
        "am/reload/autoload",
        "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD",
        "",
    ),
    cmd("app/about", "GLOBAL_ABOUT", ""),
    cmd("app/bring_to_front", "", MAC),
    cmd("app/display/audio_subs", "", VIEWS),
    cmd("app/display/full", "", VIEWS),
    cmd("app/display/subs", "", VIEWS),
    cmd("app/display/video_subs", "", VIEWS),
    cmd("app/exit", "GLOBAL_QUIT", ""),
    cmd("app/hide", "", MAC),
    cmd("app/hide_others", "", MAC),
    cmd(
        "app/language",
        "",
        "the language is set in Settings › Appearance",
    ),
    cmd("app/log", "", NONE),
    cmd("app/maximize", "", MAC),
    cmd("app/minimize", "", MAC),
    cmd(
        "app/new_window",
        "",
        "HikariSub opens a window by moving a tab to it",
    ),
    cmd("app/options", "GLOBAL_SETTINGS", ""),
    cmd("app/show_all", "", MAC),
    cmd(
        "app/toggle/global_hotkeys",
        "",
        "set in Settings › Audio › Timing keys work in every panel",
    ),
    cmd("app/toggle/toolbar", "", "HikariSub has no main toolbar"),
    cmd("app/updates", "GLOBAL_CHECK_FOR_UPDATES", ""),
    cmd("audio/close", "GLOBAL_CLOSE_AUDIO", ""),
    cmd("audio/commit", "AUDIO_COMMIT", ""),
    cmd("audio/commit/default", "AUDIO_COMMIT_DEFAULT", ""),
    cmd("audio/commit/next", "", COMMIT_SETTING),
    cmd("audio/commit/stay", "", COMMIT_SETTING),
    cmd("audio/go_to", "AUDIO_GOTO", ""),
    cmd("audio/go_to/end", "AUDIO_GOTO_END", ""),
    cmd("audio/go_to/start", "AUDIO_GOTO_START", ""),
    cmd(
        "audio/karaoke",
        "",
        "karaoke mode is the audio panel's switch",
    ),
    cmd("audio/open", "GLOBAL_OPEN_AUDIO", ""),
    cmd(
        "audio/open/blank",
        "",
        "retired: a dummy video brings its own silent audio",
    ),
    cmd(
        "audio/open/noise",
        "",
        "retired: a dummy video brings its own silent audio",
    ),
    cmd("audio/open/video", "GLOBAL_AUDIO_FROM_VIDEO", ""),
    cmd("audio/opt/autocommit", "", AUDIO_OPTION),
    cmd("audio/opt/autonext", "", AUDIO_OPTION),
    cmd("audio/opt/autoscroll", "", AUDIO_OPTION),
    cmd("audio/opt/spectrum", "", AUDIO_OPTION),
    cmd("audio/opt/vertical_link", "", AUDIO_OPTION),
    cmd("audio/play/current", "AUDIO_PLAY", ""),
    cmd("audio/play/line", "AUDIO_PLAY_LINE", ""),
    cmd("audio/play/selection", "AUDIO_PLAY", ""),
    cmd("audio/play/selection/after", "AUDIO_PLAY_500MS_AFTER", ""),
    cmd("audio/play/selection/before", "AUDIO_PLAY_500MS_BEFORE", ""),
    cmd("audio/play/selection/begin", "AUDIO_PLAY_500MS_FIRST", ""),
    cmd("audio/play/selection/end", "AUDIO_PLAY_500MS_LAST", ""),
    cmd("audio/play/to_end", "AUDIO_PLAY_TO_END", ""),
    cmd("audio/play/toggle", "AUDIO_PLAY", ""),
    cmd("audio/save/clip", "GLOBAL_SAVE_SELECTED_AUDIO", ""),
    // MUST KILL: AUDIO_SCROLL_RIGHT runs scrollLeft
    cmd("audio/scroll/left", "AUDIO_SCROLL_RIGHT", ""),
    cmd("audio/scroll/right", "AUDIO_SCROLL_LEFT", ""),
    cmd("audio/stop", "AUDIO_STOP", ""),
    cmd("audio/view/spectrum", "", AUDIO_OPTION),
    cmd("audio/view/waveform", "", AUDIO_OPTION),
    cmd("edit/clear", "GLOBAL_REMOVE_TEXT", ""),
    cmd("edit/clear/text", "GLOBAL_REMOVE_TEXT_KEEP_TAGS", ""),
    cmd("edit/color/outline", "EDITBOX_CHANGE_COLOR_OUTLINE", ""),
    cmd("edit/color/primary", "EDITBOX_CHANGE_COLOR_PRIMARY", ""),
    cmd("edit/color/secondary", "EDITBOX_CHANGE_COLOR_SECONDARY", ""),
    cmd("edit/color/shadow", "EDITBOX_CHANGE_COLOR_SHADOW", ""),
    cmd("edit/find_replace", "GLOBAL_FIND_REPLACE", ""),
    cmd("edit/font", "EDITBOX_CHANGE_FONT", ""),
    cmd("edit/insert_original", "EDITBOX_INSERT_AS_IT_WAS", ""),
    cmd("edit/line/copy", "GRID_COPY", ""),
    cmd("edit/line/cut", "GRID_CUT", ""),
    cmd("edit/line/delete", "GLOBAL_REMOVE_LINES", ""),
    cmd("edit/line/duplicate", "GRID_DUPLICATE_LINES", ""),
    cmd("edit/line/duplicate/shift", "", NONE),
    cmd("edit/line/duplicate/shift_back", "", NONE),
    cmd("edit/line/join/as_karaoke", "GLOBAL_JOIN_AS_KARAOKE", ""),
    cmd("edit/line/join/concatenate", "GRID_JOIN_LINES", ""),
    cmd("edit/line/join/keep_first", "GRID_JOIN_TO_FIRST_LINE", ""),
    cmd("edit/line/paste", "GRID_PASTE", ""),
    cmd("edit/line/paste/over", "GRID_PASTE_COLUMNS", ""),
    cmd("edit/line/recombine", "", NONE),
    cmd("edit/line/split/after", "", NONE),
    cmd("edit/line/split/before", "", NONE),
    cmd("edit/line/split/by_karaoke", "GLOBAL_SPLIT_BY_KARAOKE", ""),
    cmd(
        "edit/line/split/estimate",
        "EDITBOX_SPLIT_AT_CURSOR_ESTIMATE",
        "",
    ),
    cmd(
        "edit/line/split/preserve",
        "EDITBOX_SPLIT_AT_CURSOR_KEEP",
        "",
    ),
    cmd("edit/line/split/video", "EDITBOX_SPLIT_AT_CURSOR_VIDEO", ""),
    cmd("edit/redo", "GLOBAL_REDO", ""),
    cmd("edit/revert", "EDITBOX_REVERT_LINE", ""),
    cmd("edit/style/bold", "EDITBOX_INSERT_BOLD", ""),
    cmd("edit/style/italic", "EDITBOX_INSERT_ITALIC", ""),
    cmd("edit/style/strikeout", "EDITBOX_CHANGE_STRIKEOUT", ""),
    cmd("edit/style/underline", "EDITBOX_CHANGE_UNDERLINE", ""),
    cmd("edit/undo", "GLOBAL_UNDO", ""),
    cmd("grid/line/next", "GLOBAL_NEXT_LINE", ""),
    cmd("grid/line/next/create", "", NONE),
    cmd("grid/line/prev", "GLOBAL_PREVIOUS_LINE", ""),
    cmd("grid/move/down", "GRID_MOVE_DOWN", ""),
    cmd("grid/move/up", "GRID_MOVE_UP", ""),
    cmd("grid/sort/actor", "GLOBAL_SORT_ALL_BY_ACTOR", ""),
    cmd(
        "grid/sort/actor/selected",
        "GLOBAL_SORT_SELECTED_BY_ACTOR",
        "",
    ),
    cmd("grid/sort/effect", "GLOBAL_SORT_ALL_BY_EFFECT", ""),
    cmd(
        "grid/sort/effect/selected",
        "GLOBAL_SORT_SELECTED_BY_EFFECT",
        "",
    ),
    cmd("grid/sort/end", "GLOBAL_SORT_ALL_BY_END_TIMES", ""),
    cmd(
        "grid/sort/end/selected",
        "GLOBAL_SORT_SELECTED_BY_END_TIMES",
        "",
    ),
    cmd("grid/sort/layer", "GLOBAL_SORT_ALL_BY_LAYER", ""),
    cmd(
        "grid/sort/layer/selected",
        "GLOBAL_SORT_SELECTED_BY_LAYER",
        "",
    ),
    cmd("grid/sort/start", "GLOBAL_SORT_ALL_BY_START_TIMES", ""),
    cmd(
        "grid/sort/start/selected",
        "GLOBAL_SORT_SELECTED_BY_START_TIMES",
        "",
    ),
    cmd("grid/sort/style", "GLOBAL_SORT_ALL_BY_STYLE", ""),
    cmd(
        "grid/sort/style/selected",
        "GLOBAL_SORT_SELECTED_BY_STYLE",
        "",
    ),
    cmd("grid/swap", "GRID_SWAP_LINES", ""),
    cmd("grid/tag/cycle_hiding", "GLOBAL_HIDE_TAGS", ""),
    cmd("grid/tags/hide", "GLOBAL_GRID_TAGS_HIDE", ""),
    cmd("grid/tags/show", "GLOBAL_GRID_TAGS_SHOW", ""),
    cmd("grid/tags/simplify", "GLOBAL_GRID_TAGS_REPLACE", ""),
    cmd("help/bugs", "GLOBAL_ANSI", ""),
    cmd("help/contents", "GLOBAL_HELP", ""),
    cmd("help/irc", "", NONE),
    cmd("help/video", "", NONE),
    cmd("help/website", "", NONE),
    cmd("keyframe/close", "GLOBAL_CLOSE_KEYFRAMES", ""),
    cmd("keyframe/open", "GLOBAL_OPEN_KEYFRAMES", ""),
    cmd("keyframe/save", "GLOBAL_SAVE_KEYFRAMES", ""),
    cmd("recent/audio/", "", MENU),
    cmd("recent/keyframes/", "", MENU),
    cmd("recent/subtitle/", "", MENU),
    cmd("recent/timecodes/", "", MENU),
    cmd("recent/video/", "", MENU),
    cmd("subtitle/attachment", "GLOBAL_OPEN_ATTACHMENTS", ""),
    cmd("subtitle/close", "GLOBAL_CLOSE_PAGE", ""),
    cmd("subtitle/find", "GLOBAL_SEARCH", ""),
    cmd("subtitle/find/next", "GLOBAL_FIND_NEXT", ""),
    cmd("subtitle/insert/after", "GRID_INSERT_AFTER", ""),
    cmd(
        "subtitle/insert/after/videotime",
        "GRID_INSERT_AFTER_VIDEO",
        "",
    ),
    cmd("subtitle/insert/before", "GRID_INSERT_BEFORE", ""),
    cmd(
        "subtitle/insert/before/videotime",
        "GRID_INSERT_BEFORE_VIDEO",
        "",
    ),
    cmd("subtitle/new", "GLOBAL_ADD_PAGE", ""),
    cmd("subtitle/open", "GLOBAL_OPEN_SUBS", ""),
    cmd("subtitle/open/autosave", "GLOBAL_OPEN_AUTO_SAVE", ""),
    cmd(
        "subtitle/open/charset",
        "",
        "HikariSub detects the encoding; files that are not UTF-8 are asked about",
    ),
    cmd("subtitle/open/video", "GRID_SUBS_FROM_MKV", ""),
    cmd("subtitle/properties", "GLOBAL_OPEN_ASS_PROPERTIES", ""),
    cmd("subtitle/save", "GLOBAL_SAVE_SUBS", ""),
    cmd("subtitle/save/as", "GLOBAL_SAVE_SUBS_AS", ""),
    cmd(
        "subtitle/select/all",
        "",
        "Select all is the grid's own Ctrl+A",
    ),
    cmd("subtitle/select/visible", "GRID_SELECT_VISIBLE_LINES", ""),
    cmd("subtitle/spellcheck", "GLOBAL_OPEN_SPELLCHECKER", ""),
    cmd("time/continuous/end", "GRID_MAKE_CONTINOUS_NEXT_LINE", ""),
    cmd(
        "time/continuous/start",
        "GRID_MAKE_CONTINOUS_PREVIOUS_LINE",
        "",
    ),
    cmd(
        "time/frame/current",
        "GLOBAL_SHIFT_FRAMES_TO_VIDEO_START",
        "",
    ),
    cmd("time/lead/both", "", NONE),
    cmd("time/lead/in", "AUDIO_LEAD_IN", ""),
    cmd("time/lead/out", "AUDIO_LEAD_OUT", ""),
    cmd("time/length/decrease", "GLOBAL_END_FRAME_EARLIER", ""),
    cmd(
        "time/length/decrease/shift",
        "GLOBAL_END_EARLIER_SHIFT_FOLLOWING",
        "",
    ),
    cmd("time/length/increase", "GLOBAL_END_FRAME_LATER", ""),
    cmd(
        "time/length/increase/shift",
        "GLOBAL_END_LATER_SHIFT_FOLLOWING",
        "",
    ),
    cmd("time/next", "AUDIO_NEXT", ""),
    cmd("time/prev", "AUDIO_PREVIOUS", ""),
    cmd("time/shift", "GLOBAL_SHOW_SHIFT_TIMES", ""),
    cmd("time/snap/end_video", "GLOBAL_SET_END_TIME", ""),
    cmd("time/snap/scene", "GLOBAL_SNAP_TO_SCENE", ""),
    cmd("time/snap/start_video", "GLOBAL_SET_START_TIME", ""),
    cmd("time/start/decrease", "GLOBAL_START_FRAME_EARLIER", ""),
    cmd("time/start/increase", "GLOBAL_START_FRAME_LATER", ""),
    cmd("timecode/close", "GLOBAL_CLOSE_TIMECODES", ""),
    cmd("timecode/open", "GLOBAL_OPEN_TIMECODES", ""),
    cmd("timecode/save", "GLOBAL_SAVE_TIMECODES", ""),
    cmd("tool/export", "GLOBAL_EXPORT_SUBS_AS", ""),
    cmd("tool/font_collector", "GLOBAL_OPEN_FONT_COLLECTOR", ""),
    cmd("tool/line/select", "GLOBAL_OPEN_SELECT_LINES", ""),
    cmd("tool/resampleres", "GLOBAL_OPEN_SUBS_RESAMPLE", ""),
    cmd("tool/style/assistant", "", STYLING),
    cmd("tool/style/manager", "GLOBAL_OPEN_STYLE_MANAGER", ""),
    cmd("tool/styling_assistant/commit", "", STYLING),
    cmd("tool/styling_assistant/preview", "", STYLING),
    cmd("tool/time/kanji", "GLOBAL_KANJI_TIMER", ""),
    cmd(
        "tool/time/postprocess",
        "GLOBAL_SHOW_TIMING_POSTPROCESSOR",
        "",
    ),
    cmd("tool/translation_assistant", "", TRANSLATION),
    cmd("tool/translation_assistant/commit", "", TRANSLATION),
    cmd(
        "tool/translation_assistant/insert_original",
        "",
        TRANSLATION,
    ),
    cmd("tool/translation_assistant/next", "", TRANSLATION),
    cmd("tool/translation_assistant/prev", "", TRANSLATION),
    cmd("tool/translation_assistant/preview", "", TRANSLATION),
    cmd(
        "video/aspect/cinematic",
        "",
        "the aspect ratio is chosen in Change aspect ratio…",
    ),
    cmd("video/aspect/custom", "VIDEO_ASPECT_RATIO", ""),
    cmd(
        "video/aspect/default",
        "",
        "the aspect ratio is chosen in Change aspect ratio…",
    ),
    cmd(
        "video/aspect/full",
        "",
        "the aspect ratio is chosen in Change aspect ratio…",
    ),
    cmd(
        "video/aspect/wide",
        "",
        "the aspect ratio is chosen in Change aspect ratio…",
    ),
    cmd("video/close", "VIDEO_DELETE_FILE", ""),
    cmd("video/copy_coordinates", "", NONE),
    cmd(
        "video/detach",
        "",
        "HikariSub moves the video panel by its layout",
    ),
    cmd("video/details", "GLOBAL_VIDEO_DETAILS", ""),
    cmd("video/focus_seek", "", NONE),
    cmd(
        "video/frame/copy",
        "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD",
        "",
    ),
    cmd("video/frame/copy/raw", "VIDEO_COPY_FRAME_TO_CLIPBOARD", ""),
    cmd(
        "video/frame/copy/subs",
        "VIDEO_COPY_SUBTITLES_TO_CLIPBOARD",
        "",
    ),
    cmd("video/frame/next", "GLOBAL_NEXT_FRAME", ""),
    cmd(
        "video/frame/next/boundary",
        "GLOBAL_NEXT_SUBTITLE_BOUNDARY",
        "",
    ),
    cmd(
        "video/frame/next/keyframe",
        "GLOBAL_GO_TO_NEXT_KEYFRAME",
        "",
    ),
    cmd("video/frame/next/large", "", NONE),
    cmd("video/frame/prev", "GLOBAL_PREVIOUS_FRAME", ""),
    cmd(
        "video/frame/prev/boundary",
        "GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY",
        "",
    ),
    cmd(
        "video/frame/prev/keyframe",
        "GLOBAL_GO_TO_PREVIOUS_KEYFRAME",
        "",
    ),
    cmd("video/frame/prev/large", "", NONE),
    cmd("video/frame/save", "VIDEO_SAVE_SUBBED_FRAME_TO_PNG", ""),
    cmd("video/frame/save/raw", "VIDEO_SAVE_FRAME_TO_PNG", ""),
    cmd("video/frame/save/subs", "VIDEO_SAVE_SUBTITLES_TO_PNG", ""),
    cmd("video/jump", "GLOBAL_JUMP_TO", ""),
    cmd("video/jump/end", "GLOBAL_SET_VIDEO_AT_END_TIME", ""),
    cmd("video/jump/start", "GLOBAL_SET_VIDEO_AT_START_TIME", ""),
    cmd("video/open", "GLOBAL_OPEN_VIDEO", ""),
    cmd("video/open/dummy", "GLOBAL_OPEN_DUMMY_VIDEO", ""),
    cmd("video/opt/autoscroll", "", NONE),
    cmd("video/play", "GLOBAL_PLAY_PAUSE", ""),
    cmd("video/play/line", "GLOBAL_PLAY_ACTUAL_LINE", ""),
    cmd("video/reset_pan", "GLOBAL_RESET_VIDEO_ZOOM", ""),
    cmd("video/show_overscan", "", NONE),
    cmd("video/stop", "VIDEO_STOP", ""),
    cmd(
        "video/subtitles_provider/cycle",
        "",
        "the renderer is chosen in Settings › Video",
    ),
    cmd("video/tool/clip", "VIDEO_TOOL_RECTANGLE_CLIP", ""),
    cmd("video/tool/cross", "VIDEO_TOOL_CROSSHAIR", ""),
    cmd("video/tool/drag", "VIDEO_TOOL_POSITION", ""),
    cmd("video/tool/rotate/xy", "VIDEO_TOOL_ROTATION_XY", ""),
    cmd("video/tool/rotate/z", "VIDEO_TOOL_ROTATION_Z", ""),
    cmd("video/tool/scale", "VIDEO_TOOL_SCALE", ""),
    cmd("video/tool/vclip/bicubic", "VIDEO_VECTOR_CLIP_BEZIER", ""),
    cmd("video/tool/vclip/convert", "", NONE),
    cmd("video/tool/vclip/drag", "VIDEO_VECTOR_CLIP_DRAG", ""),
    cmd("video/tool/vclip/freehand", "", NONE),
    cmd("video/tool/vclip/freehand_smooth", "", NONE),
    cmd("video/tool/vclip/insert", "", NONE),
    cmd("video/tool/vclip/line", "VIDEO_VECTOR_CLIP_LINE", ""),
    cmd("video/tool/vclip/remove", "VIDEO_VECTOR_CLIP_DELETE", ""),
    cmd("video/tool/vector_clip", "VIDEO_TOOL_VECTOR_CLIP", ""),
    cmd("video/zoom/100", "GLOBAL_VIDEO_ZOOM_100", ""),
    cmd("video/zoom/200", "GLOBAL_VIDEO_ZOOM_200", ""),
    cmd("video/zoom/50", "GLOBAL_VIDEO_ZOOM_50", ""),
    cmd("video/zoom/in", "GLOBAL_VIDEO_ZOOM_IN", ""),
    cmd("video/zoom/out", "GLOBAL_VIDEO_ZOOM_OUT", ""),
];

fn key_of_aegisub_name(name: &str) -> String {
    const NAMES: &[(&str, &str)] = &[
        ("Backspace", "Backspace"),
        ("Tab", "Tab"),
        ("Enter", "Enter"),
        ("Return", "Enter"),
        ("Space", "Space"),
        ("Delete", "Delete"),
        ("Pause", "Pause"),
        ("End", "End"),
        ("Home", "Home"),
        ("Left", "Left"),
        ("Up", "Up"),
        ("Right", "Right"),
        ("Down", "Down"),
        ("Insert", "Insert"),
        ("PageUp", "PgUp"),
        ("PageDown", "PgDn"),
        ("Asterisk", "*"),
        ("Plus", "+"),
        ("Hyphen", "-"),
        ("Period", "."),
        ("Slash", "/"),
        ("KP_Enter", "Num Enter"),
        ("KP_Add", "Num +"),
        ("KP_Subtract", "Num -"),
        ("KP_Multiply", "Num *"),
        ("KP_Divide", "Num /"),
        ("KP_Decimal", "Num ."),
    ];
    for &(from, to) in NAMES {
        if from == name {
            return to.to_owned();
        }
    }
    if let Some(digit) = name.strip_prefix("KP_")
        && digit.len() == 1
        && digit.as_bytes()[0].is_ascii_digit()
    {
        return format!("Num {digit}");
    }
    if let Some(num_str) = name.strip_prefix('F')
        && (1..=2).contains(&num_str.len())
        && num_str.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = num_str.parse::<u32>()
        && (1..=12).contains(&n)
    {
        return name.to_owned();
    }
    if name.len() == 1 {
        let b = name.as_bytes()[0];
        if b > 0x20 && b < 0x7F {
            return (b.to_ascii_uppercase() as char).to_string();
        }
    }
    String::new()
}

/// Parses Aegisub's `hotkey.json` (both 3.2 string lists and 3.1 `{modifiers, key}` objects).
pub fn read_aegisub_hotkey_file(text: &str) -> AegisubHotkeyFile {
    let mut out = AegisubHotkeyFile::default();
    let parsed: Value = match serde_json::from_str(text) {
        Ok(value) => value,
        Err(err) => {
            out.error = format!("not JSON: {err}");
            return out;
        }
    };
    let Some(root) = parsed.as_object() else {
        out.error = "not a hotkey.json: the file is no JSON object".to_owned();
        return out;
    };
    for (context, commands_val) in root {
        let Some(commands) = commands_val.as_object() else {
            continue;
        };
        for (command, keys_val) in commands {
            let Some(keys) = keys_val.as_array() else {
                continue;
            };
            for key in keys {
                if let Some(s) = key.as_str() {
                    out.hotkeys.push(AegisubHotkey {
                        context: context.clone(),
                        command: command.clone(),
                        keys: s.to_owned(),
                    });
                    continue;
                }
                if let Some(obj) = key.as_object()
                    && let Some(mods) = obj.get("modifiers").and_then(Value::as_array)
                    && let Some(name) = obj.get("key").and_then(Value::as_str)
                {
                    let mut combo = String::new();
                    for m in mods {
                        if let Some(ms) = m.as_str() {
                            combo.push_str(ms);
                            combo.push('-');
                        }
                    }
                    combo.push_str(name);
                    out.hotkeys.push(AegisubHotkey {
                        context: context.clone(),
                        command: command.clone(),
                        keys: combo,
                    });
                    out.old_form = true;
                }
            }
        }
    }
    out
}

/// Converts an Aegisub key binding string into HikariSub's legacy accelerator format, or empty when unsupported.
pub fn accel_of_aegisub_keys(mut keys: &str) -> String {
    let mut alt = false;
    let mut ctrl = false;
    let mut shift = false;
    loop {
        if let Some(rest) = keys.strip_prefix("Ctrl-")
            && !rest.is_empty()
        {
            ctrl = true;
            keys = rest;
        } else if let Some(rest) = keys.strip_prefix("Alt-")
            && !rest.is_empty()
        {
            alt = true;
            keys = rest;
        } else if let Some(rest) = keys.strip_prefix("Shift-")
            && !rest.is_empty()
        {
            shift = true;
            keys = rest;
        } else {
            break;
        }
    }
    let key = key_of_aegisub_name(keys);
    if key.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    if alt {
        out.push_str("Alt-");
    }
    if ctrl {
        out.push_str("Ctrl-");
    }
    if shift {
        out.push_str("Shift-");
    }
    out.push_str(&key);
    out
}

/// Returns the complete table of Aegisub commands and their HikariSub mappings or reasons.
pub fn aegisub_commands() -> &'static [AegisubCommand] {
    COMMANDS
}

/// Resolves the HikariSub panel window for an Aegisub `context` and command `id`, or `None` for unsupported contexts.
pub fn aegisub_window(context: &str, id: i32) -> Option<HotkeyWindow> {
    const PANELS: &[&str] = &[
        "Default",
        "Always",
        "Audio",
        "Video",
        "Subtitle Grid",
        "Subtitle Edit Box",
    ];
    if !PANELS.contains(&context) {
        return None;
    }
    let own = hotkey_window_of(id);
    if own == HotkeyWindow::Audio || context == "Always" || context == "Audio" {
        return Some(HotkeyWindow::Audio);
    }
    if context == "Video" {
        return Some(HotkeyWindow::Video);
    }
    if context == "Subtitle Grid" {
        return Some(HotkeyWindow::Grid);
    }
    if context == "Subtitle Edit Box" {
        return Some(if own == HotkeyWindow::Grid {
            HotkeyWindow::Grid
        } else {
            HotkeyWindow::Editor
        });
    }
    Some(own)
}
