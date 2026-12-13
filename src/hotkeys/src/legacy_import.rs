use std::io::{self, Read};

use crate::accel::{invalid_hotkey_key, same_chord};
use crate::ids::{
    GLOBAL_CLOSE_WINDOW_ID, GLOBAL_QUIT_ID, HotkeyKey, HotkeyWindow, hotkey_id_of, hotkey_symbol,
    is_retired_hotkey, retired_hotkey_reason,
};
use crate::map::{Hotkey, HotkeyMap, default_hotkey, hotkey_label_number};

/// Upper bound on bytes read from untrusted legacy `Hotkeys.txt` / `AudioHotkeys.txt` files.
pub const MAX_LEGACY_HOTKEY_FILE_BYTES: u64 = 4 * 1024 * 1024;

/// Pre-0.9 legacy hotkey name renames extracted from `qt-final`.
#[rustfmt::skip]
pub const HOTKEY_ALIASES: &[(&str, &str)] = &[
    ("AudioCommitAlt", "AUDIO_COMMIT_ALT"),
    ("AudioPlayAlt", "AUDIO_PLAY_ALT"),
    ("AudioPlayLineAlt", "AUDIO_PLAY_LINE_ALT"),
    ("AudioPreviousAlt", "AUDIO_PREVIOUS_ALT"),
    ("AudioNextAlt", "AUDIO_NEXT_ALT"),
    ("AudioCommit", "AUDIO_COMMIT"),
    ("AudioPlay", "AUDIO_PLAY"),
    ("AudioPlayLine", "AUDIO_PLAY_LINE"),
    ("AudioPrevious", "AUDIO_PREVIOUS"),
    ("AudioNext", "AUDIO_NEXT"),
    ("AudioStop", "AUDIO_STOP"),
    ("AudioPlayBeforeMark", "AUDIO_PLAY_BEFORE_MARK"),
    ("AudioPlayAfterMark", "AUDIO_PLAY_AFTER_MARK"),
    ("AudioPlay500MSBefore", "AUDIO_PLAY_500MS_BEFORE"),
    ("AudioPlay500MSAfter", "AUDIO_PLAY_500MS_AFTER"),
    ("AudioPlay500MSFirst", "AUDIO_PLAY_500MS_FIRST"),
    ("AudioPlay500MSLast", "AUDIO_PLAY_500MS_LAST"),
    ("AudioPlayToEnd", "AUDIO_PLAY_TO_END"),
    ("AudioScrollLeft", "AUDIO_SCROLL_LEFT"),
    ("AudioScrollRight", "AUDIO_SCROLL_RIGHT"),
    ("AudioGoto", "AUDIO_GOTO"),
    ("AudioLeadin", "AUDIO_LEAD_IN"),
    ("AudioLeadout", "AUDIO_LEAD_OUT"),
    ("PlayPause", "VIDEO_PLAY_PAUSE"),
    ("StopPlayback", "VIDEO_STOP"),
    ("Plus5Second", "VIDEO_5_SECONDS_FORWARD"),
    ("Minus5Second", "VIDEO_5_SECONDS_BACKWARD"),
    ("MinusMinute", "VIDEO_MINUTE_BACKWARD"),
    ("PlusMinute", "VIDEO_MINUTE_FORWARD"),
    ("VolumePlus", "VIDEO_VOLUME_PLUS"),
    ("VolumeMinus", "VIDEO_VOLUME_MINUS"),
    ("PreviousVideo", "VIDEO_PREVIOUS_FILE"),
    ("NextVideo", "VIDEO_NEXT_FILE"),
    ("PreviousChapter", "VIDEO_PREVIOUS_CHAPTER"),
    ("NextChapter", "VIDEO_NEXT_CHAPTER"),
    ("FullScreen", "VIDEO_FULL_SCREEN"),
    ("HideProgressBar", "VIDEO_HIDE_PROGRESS_BAR"),
    ("DeleteVideo", "VIDEO_DELETE_FILE"),
    ("AspectRatio", "VIDEO_ASPECT_RATIO"),
    ("CopyCoords", "VIDEO_COPY_COORDS"),
    ("FrameToPNG", "VIDEO_SAVE_FRAME_TO_PNG"),
    ("FrameToClipboard", "VIDEO_COPY_FRAME_TO_CLIPBOARD"),
    ("SubbedFrameToPNG", "VIDEO_SAVE_SUBBED_FRAME_TO_PNG"),
    ("SubbedFrameToClipboard", "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD"),
    ("PutBold", "EDITBOX_INSERT_BOLD"),
    ("PutItalic", "EDITBOX_INSERT_ITALIC"),
    ("SplitLine", "EDITBOX_SPLIT_LINE"),
    ("StartDifference", "EDITBOX_START_DIFFERENCE"),
    ("EndDifference", "EDITBOX_END_DIFFERENCE"),
    ("FindNextDoubtful", "EDITBOX_FIND_NEXT_DOUBTFUL"),
    ("FindNextUntranslated", "EDITBOX_FIND_NEXT_UNTRANSLATED"),
    ("SetDoubtful", "EDITBOX_SET_DOUBTFUL"),
    ("GRID_FILTER_INVERTED", "GRID_FILTER_INVERT"),
    ("InsertBefore", "GRID_INSERT_BEFORE"),
    ("InsertAfter", "GRID_INSERT_AFTER"),
    ("InsertBeforeVideo", "GRID_INSERT_BEFORE_VIDEO"),
    ("InsertAfterVideo", "GRID_INSERT_AFTER_VIDEO"),
    ("InsertBeforeWithVideoFrame", "GRID_INSERT_BEFORE_WITH_VIDEO_FRAME"),
    ("InsertAfterWithVideoFrame", "GRID_INSERT_AFTER_WITH_VIDEO_FRAME"),
    ("Swap", "GRID_SWAP_LINES"),
    ("Duplicate", "GRID_DUPLICATE_LINES"),
    ("Join", "GRID_JOIN_LINES"),
    ("JoinToFirst", "GRID_JOIN_TO_FIRST_LINE"),
    ("JoinToLast", "GRID_JOIN_TO_LAST_LINE"),
    ("Copy", "GRID_COPY"),
    ("Paste", "GRID_PASTE"),
    ("Cut", "GRID_CUT"),
    ("ShowPreview", "GRID_SHOW_PREVIEW"),
    ("HideSelected", "GRID_HIDE_SELECTED"),
    ("FilterByNothing", "GRID_FILTER_BY_NOTHING"),
    ("FilterByStyles", "GRID_FILTER_BY_STYLES"),
    ("FilterBySelections", "GRID_FILTER_BY_SELECTIONS"),
    ("FilterByDialogues", "GRID_FILTER_BY_DIALOGUES"),
    ("FilterByDoubtful", "GRID_FILTER_BY_DOUBTFUL"),
    ("FilterByUntranslated", "GRID_FILTER_BY_UNTRANSLATED"),
    ("PasteTranslation", "GRID_PASTE_TRANSLATION"),
    ("TranslationDialog", "GRID_TRANSLATION_DIALOG"),
    ("SubsFromMKV", "GRID_SUBS_FROM_MKV"),
    ("ContinousPrevious", "GRID_MAKE_CONTINOUS_PREVIOUS_LINE"),
    ("ContinousNext", "GRID_MAKE_CONTINOUS_NEXT_LINE"),
    ("PasteCollumns", "GRID_PASTE_COLUMNS"),
    ("CopyCollumns", "GRID_COPY_COLUMNS"),
    ("FPSFromVideo", "GRID_SET_FPS_FROM_VIDEO"),
    ("NewFPS", "GRID_SET_NEW_FPS"),
    ("SaveSubs", "GLOBAL_SAVE_SUBS"),
    ("SaveAllSubs", "GLOBAL_SAVE_ALL_SUBS"),
    ("SaveSubsAs", "GLOBAL_SAVE_SUBS_AS"),
    ("SaveTranslation", "GLOBAL_SAVE_TRANSLATION"),
    ("RemoveSubs", "GLOBAL_REMOVE_SUBS"),
    ("Search", "GLOBAL_SEARCH"),
    ("SelectLinesDialog", "GLOBAL_OPEN_SELECT_LINES"),
    ("SpellcheckerDialog", "GLOBAL_OPEN_SPELLCHECKER"),
    ("VideoIndexing", "GLOBAL_VIDEO_INDEXING"),
    ("SaveWithVideoName", "GLOBAL_SAVE_WITH_VIDEO_NAME"),
    ("OpenAudio", "GLOBAL_OPEN_AUDIO"),
    ("AudioFromVideo", "GLOBAL_AUDIO_FROM_VIDEO"),
    ("CloseAudio", "GLOBAL_CLOSE_AUDIO"),
    ("ASSProperties", "GLOBAL_OPEN_ASS_PROPERTIES"),
    ("StyleManager", "GLOBAL_OPEN_STYLE_MANAGER"),
    ("SubsResample", "GLOBAL_OPEN_SUBS_RESAMPLE"),
    ("FontCollectorID", "GLOBAL_OPEN_FONT_COLLECTOR"),
    ("ConvertToASS", "GLOBAL_CONVERT_TO_ASS"),
    ("ConvertToSRT", "GLOBAL_CONVERT_TO_SRT"),
    ("ConvertToTMP", "GLOBAL_CONVERT_TO_TMP"),
    ("ConvertToMDVD", "GLOBAL_CONVERT_TO_MDVD"),
    ("ConvertToMPL2", "GLOBAL_CONVERT_TO_MPL2"),
    ("HideTags", "GLOBAL_HIDE_TAGS"),
    ("ChangeTime", "GLOBAL_SHOW_SHIFT_TIMES"),
    ("ViewAll", "GLOBAL_VIEW_ALL"),
    ("ViewAudio", "GLOBAL_VIEW_AUDIO"),
    ("ViewVideo", "GLOBAL_VIEW_VIDEO"),
    ("ViewSubs", "GLOBAL_VIEW_SUBS"),
    ("AutoLoadScript", "GLOBAL_AUTOMATION_LOAD_SCRIPT"),
    ("AutoReloadAutoload", "GLOBAL_AUTOMATION_RELOAD_AUTOLOAD"),
    ("LoadLastScript", "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT"),
    ("AUTOMATION_OPEN_HOTKEYS_WINDOW", "GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW"),
    ("PlayPauseG", "GLOBAL_PLAY_PAUSE"),
    ("PreviousFrame", "GLOBAL_PREVIOUS_FRAME"),
    ("NextFrame", "GLOBAL_NEXT_FRAME"),
    ("VideoZoom", "GLOBAL_VIDEO_ZOOM"),
    ("SetStartTime", "GLOBAL_SET_START_TIME"),
    ("SetEndTime", "GLOBAL_SET_END_TIME"),
    ("SetVideoAtStart", "GLOBAL_SET_VIDEO_AT_START_TIME"),
    ("SetVideoAtEnd", "GLOBAL_SET_VIDEO_AT_END_TIME"),
    ("GoToNextKeyframe", "GLOBAL_GO_TO_NEXT_KEYFRAME"),
    ("GoToPrewKeyframe", "GLOBAL_GO_TO_PREVIOUS_KEYFRAME"),
    ("SetAudioFromVideo", "GLOBAL_SET_AUDIO_FROM_VIDEO"),
    ("SetAudioMarkFromVideo", "GLOBAL_SET_AUDIO_MARK_FROM_VIDEO"),
    ("Redo", "GLOBAL_REDO"),
    ("Undo", "GLOBAL_UNDO"),
    ("UndoToLastSave", "GLOBAL_UNDO_TO_LAST_SAVE"),
    ("History", "GLOBAL_HISTORY"),
    ("OpenSubs", "GLOBAL_OPEN_SUBS"),
    ("OpenVideo", "GLOBAL_OPEN_VIDEO"),
    ("GLOBAL_KEYFRAMES_OPEN", "GLOBAL_OPEN_KEYFRAMES"),
    ("Settings", "GLOBAL_SETTINGS"),
    ("Quit", "GLOBAL_QUIT"),
    ("Editor", "GLOBAL_EDITOR"),
    ("About", "GLOBAL_ABOUT"),
    ("Helpers", "GLOBAL_HELPERS"),
    ("Help", "GLOBAL_HELP"),
    ("ANSI", "GLOBAL_ANSI"),
    ("PreviousLine", "GLOBAL_PREVIOUS_LINE"),
    ("NextLine", "GLOBAL_NEXT_LINE"),
    ("JoinWithPrevious", "GLOBAL_JOIN_WITH_PREVIOUS"),
    ("JoinWithNext", "GLOBAL_JOIN_WITH_NEXT"),
    ("NextTab", "GLOBAL_NEXT_TAB"),
    ("PreviousTab", "GLOBAL_PREVIOUS_TAB"),
    ("Remove", "GLOBAL_REMOVE_LINES"),
    ("RemoveText", "GLOBAL_REMOVE_TEXT"),
    ("SnapWithStart", "GLOBAL_SNAP_WITH_START"),
    ("SnapWithEnd", "GLOBAL_SNAP_WITH_END"),
    ("Plus5SecondG", "GLOBAL_5_SECONDS_FORWARD"),
    ("Minus5SecondG", "GLOBAL_5_SECONDS_BACKWARD"),
    ("SortLines", "GLOBAL_SORT_LINES"),
    ("SortSelected", "GLOBAL_SORT_SELECTED_LINES"),
    ("RecentAudio", "GLOBAL_RECENT_AUDIO"),
    ("RecentVideo", "GLOBAL_RECENT_VIDEO"),
    ("RecentSubs", "GLOBAL_RECENT_SUBS"),
    ("GLOBAL_KEYFRAMES_RECENT", "GLOBAL_RECENT_KEYFRAMES"),
    ("SelectFromVideo", "GLOBAL_SELECT_FROM_VIDEO"),
    ("PlayActualLine", "GLOBAL_PLAY_ACTUAL_LINE"),
];

pub fn hotkey_alias_of(old_name: &str) -> Option<&'static str> {
    HOTKEY_ALIASES
        .iter()
        .find_map(|&(from, to)| (from == old_name).then_some(to))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyRecord {
    pub line: usize,
    pub text: String,
    pub label: String,
    pub window: Option<HotkeyWindow>,
    pub accel: String,
    pub script: bool,
    pub renamed_from: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyFile {
    pub header: String,
    pub version: i32,
    pub semantic_version: bool,
    pub accepted: bool,
    pub converted: bool,
    pub count: usize,
    pub records: Vec<HotkeyRecord>,
}

fn parse_semver(s: &str) -> Option<(u32, u32, u32)> {
    let base = s.split(['-', '+']).next()?;
    let mut parts = base.split('.');
    let major: u32 = parts.next()?.parse().ok()?;
    let minor: u32 = parts.next()?.parse().ok()?;
    let patch: u32 = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some((major, minor, patch))
}

fn char_slice_from(s: &str, char_start: usize) -> &str {
    match s.char_indices().nth(char_start) {
        Some((byte_idx, _)) => &s[byte_idx..],
        None => "",
    }
}

/// Reads and parses a legacy `Hotkeys.txt` / `AudioHotkeys.txt` stream with a strict byte bound.
pub fn read_hotkey_file_from_reader<R: Read>(reader: R, windows: bool) -> io::Result<HotkeyFile> {
    let mut bytes = Vec::new();
    reader
        .take(MAX_LEGACY_HOTKEY_FILE_BYTES)
        .read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    Ok(read_hotkey_file(&text, windows))
}

/// Parses legacy `Hotkeys.txt` / `AudioHotkeys.txt` text using UTF-8 char-boundary-safe slicing.
pub fn read_hotkey_file(text: &str, windows: bool) -> HotkeyFile {
    let mut file = HotkeyFile::default();
    let mut tokens: Vec<(usize, &str)> = Vec::new();
    for (idx, raw_line) in text.split('\n').enumerate() {
        let stripped = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        if !stripped.is_empty() {
            tokens.push((idx + 1, stripped));
        }
    }

    let mut first = 0usize;
    if text.starts_with('[') && !tokens.is_empty() {
        let token = tokens[0].1;
        file.header = token.trim_end().to_owned();
        let before_bracket = token.split(']').next().unwrap_or("");
        let name = char_slice_from(before_bracket, 1);
        let after_v = name.split_once('v').map_or("", |(_, rest)| rest);
        let ver_token = after_v.split(' ').next().unwrap_or("");
        file.semantic_version = parse_semver(ver_token).is_some();

        if let Some(dot_byte) = token.find('.') {
            let dot_chars = token[..dot_byte].chars().count();
            let tail = char_slice_from(token, dot_chars + 5);
            let ver = tail.split(' ').next().unwrap_or("");
            file.version = hotkey_label_number(ver, windows);
            file.accepted = file.version > 487;
            file.converted = file.version < 1141;
        }
        if file.semantic_version {
            file.accepted = true;
            file.converted = false;
        }
        first = 1;
    }

    for &(line, raw) in tokens.iter().skip(first) {
        let mut owned = raw.to_owned();
        let mut renamed_from = String::new();
        if file.converted
            && let Some(space) = owned.find(' ')
        {
            let rest = &owned[space + 1..];
            let mut chars = rest.chars();
            if let (Some(mark_ch), Some('=')) = (chars.next(), chars.next()) {
                let label = &owned[..space];
                if let Some(new_name) = hotkey_alias_of(label) {
                    let mapped_mark = match mark_ch {
                        'N' => 'S',
                        'W' => 'V',
                        other => other,
                    };
                    let after_eq = chars.as_str();
                    renamed_from = label.to_owned();
                    owned = format!("{new_name} {mapped_mark}={after_eq}");
                }
            }
        }

        let t = owned.trim();
        let mut rec = HotkeyRecord {
            line,
            text: t.to_owned(),
            label: String::new(),
            window: None,
            accel: String::new(),
            script: false,
            renamed_from,
        };
        if t.starts_with("Script") {
            rec.script = true;
            if let Some((left, right)) = t.split_once('=') {
                rec.label = left.trim().to_owned();
                rec.accel = right.trim().to_owned();
            } else {
                rec.label = t.to_owned();
            }
            rec.window = Some(HotkeyWindow::Global);
        } else if let Some((left, right)) = t.split_once(' ') {
            rec.label = left.trim().to_owned();
            let values = right.trim();
            let mut chars = values.chars();
            if let Some(first_ch) = chars.next() {
                rec.window = HotkeyWindow::from_letter(first_ch);
                if let Some(second_ch) = chars.next() {
                    let _ = second_ch;
                    rec.accel = chars.as_str().to_owned();
                }
            }
        } else {
            rec.label = t.to_owned();
        }
        if !rec.accel.is_empty() {
            file.count += 1;
        }
        file.records.push(rec);
    }

    file
}

fn is_number_label(label: &str) -> bool {
    let digits = label
        .strip_prefix('-')
        .or_else(|| label.strip_prefix('+'))
        .unwrap_or(label);
    digits.bytes().all(|b| b.is_ascii_digit())
}

/// Resolves the destination command ID for a legacy hotkey record (moving `Exit` on `Alt-F4` to `Close window`).
pub fn imported_action_id(record: &HotkeyRecord, windows: bool) -> i32 {
    let id = if is_number_label(&record.label) {
        hotkey_label_number(&record.label, windows)
    } else {
        hotkey_id_of(&record.label).unwrap_or(0)
    };
    if id == GLOBAL_QUIT_ID && same_chord(&record.accel, "Alt-F4") {
        GLOBAL_CLOSE_WINDOW_ID
    } else {
        id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyImportDisposition {
    Read,
    Change,
    Unchanged,
    Retired,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyImportRow {
    pub id: String,
    pub disposition: HotkeyImportDisposition,
    pub selectable: bool,
    pub proposed_import: bool,
    pub binding: Option<HotkeyKey>,
    pub value: Option<String>,
    pub current: Option<String>,
    pub raw: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotkeyImportPlan {
    pub file: HotkeyFile,
    pub rows: Vec<HotkeyImportRow>,
    pub imported_bindings: HotkeyMap,
}

impl HotkeyImportPlan {
    pub fn row(&self, id: &str) -> Option<&HotkeyImportRow> {
        self.rows.iter().find(|r| r.id == id)
    }
}

/// Builds an import plan from a legacy `Hotkeys.txt` / `AudioHotkeys.txt` file against `current`.
pub fn build_legacy_hotkey_import_plan(
    file_path: &str,
    text: &str,
    current: &HotkeyMap,
    windows: bool,
) -> HotkeyImportPlan {
    let file = read_hotkey_file(text, windows);
    let mut plan = HotkeyImportPlan {
        file: file.clone(),
        rows: Vec::new(),
        imported_bindings: current.clone(),
    };

    if !file.accepted {
        plan.rows.push(HotkeyImportRow {
            id: format!("file:{file_path}"),
            disposition: HotkeyImportDisposition::Unresolved,
            selectable: false,
            proposed_import: false,
            binding: None,
            value: None,
            current: None,
            raw: file.header.clone(),
            reason: "outdated or unrecognized hotkey file header".to_owned(),
        });
        for rec in &file.records {
            plan.rows.push(HotkeyImportRow {
                id: format!("record:{file_path}:{}", rec.line),
                disposition: HotkeyImportDisposition::Unresolved,
                selectable: false,
                proposed_import: false,
                binding: None,
                value: None,
                current: None,
                raw: rec.text.clone(),
                reason: "file header was not accepted".to_owned(),
            });
        }
        return plan;
    }

    let mut file_reasons = vec![format!("{} records", file.count)];
    if file.semantic_version {
        file_reasons.push("O3-hotkeys-semver-header: semantic version header".to_owned());
    }
    if file.converted {
        file_reasons.push("old header: pre-0.9 renames applied".to_owned());
    }
    if file.count <= 10 {
        file_reasons.push("C04-short-file: 10 or fewer records read".to_owned());
    }
    plan.rows.push(HotkeyImportRow {
        id: format!("file:{file_path}"),
        disposition: HotkeyImportDisposition::Read,
        selectable: false,
        proposed_import: false,
        binding: None,
        value: None,
        current: None,
        raw: file.header.clone(),
        reason: file_reasons.join("; "),
    });

    for rec in &file.records {
        if rec.script {
            continue;
        }
        let Some(window) = rec.window else {
            plan.rows.push(HotkeyImportRow {
                id: format!("record:{file_path}:{}", rec.line),
                disposition: HotkeyImportDisposition::Unresolved,
                selectable: false,
                proposed_import: false,
                binding: None,
                value: None,
                current: None,
                raw: rec.text.clone(),
                reason: "no window letter".to_owned(),
            });
            continue;
        };
        if rec.accel.is_empty() {
            plan.rows.push(HotkeyImportRow {
                id: format!("record:{file_path}:{}", rec.line),
                disposition: HotkeyImportDisposition::Unresolved,
                selectable: false,
                proposed_import: false,
                binding: None,
                value: None,
                current: None,
                raw: rec.text.clone(),
                reason: "empty accelerator: no proof of unbinding".to_owned(),
            });
            continue;
        }

        let raw_id = if is_number_label(&rec.label) {
            hotkey_label_number(&rec.label, windows)
        } else {
            hotkey_id_of(&rec.label).unwrap_or(0)
        };
        let dest_id = imported_action_id(rec, windows);
        let Some(symbol) = hotkey_symbol(dest_id) else {
            let reason = if !rec.renamed_from.is_empty() {
                format!(
                    "renamed from {} to {}, which has no action in this version",
                    rec.renamed_from, rec.label
                )
            } else {
                format!("unknown action {}", rec.label)
            };
            plan.rows.push(HotkeyImportRow {
                id: format!("record:{file_path}:{}", rec.line),
                disposition: HotkeyImportDisposition::Unresolved,
                selectable: false,
                proposed_import: false,
                binding: None,
                value: None,
                current: None,
                raw: rec.text.clone(),
                reason,
            });
            continue;
        };

        let key = HotkeyKey {
            id: dest_id,
            window,
        };
        let row_id = format!("shortcut:{symbol}:{}", window.letter());
        if is_retired_hotkey(dest_id) {
            plan.rows.push(HotkeyImportRow {
                id: row_id,
                disposition: HotkeyImportDisposition::Retired,
                selectable: false,
                proposed_import: false,
                binding: Some(key),
                value: Some(rec.accel.clone()),
                current: None,
                raw: rec.text.clone(),
                reason: retired_hotkey_reason(dest_id)
                    .unwrap_or("retired shortcut")
                    .to_owned(),
            });
            continue;
        }

        if let Some(bad_key) = invalid_hotkey_key(&rec.accel) {
            plan.rows.push(HotkeyImportRow {
                id: row_id,
                disposition: HotkeyImportDisposition::Unresolved,
                selectable: false,
                proposed_import: false,
                binding: Some(key),
                value: Some(rec.accel.clone()),
                current: None,
                raw: rec.text.clone(),
                reason: format!("unknown key \"{bad_key}\""),
            });
            continue;
        }

        let mut reasons = Vec::new();
        if !rec.renamed_from.is_empty() {
            reasons.push(format!("renamed from {}", rec.renamed_from));
        }
        if raw_id == GLOBAL_QUIT_ID && dest_id == GLOBAL_CLOSE_WINDOW_ID {
            reasons.push("Exit on Alt+F4 imported as Close window".to_owned());
        }

        let cur_accel = current
            .get(&key)
            .map(|h| h.accel.as_str())
            .unwrap_or_else(|| default_hotkey(key));
        let unchanged = same_chord(cur_accel, &rec.accel);
        let disposition = if unchanged {
            HotkeyImportDisposition::Unchanged
        } else {
            HotkeyImportDisposition::Change
        };
        if !unchanged {
            plan.imported_bindings.insert(
                key,
                Hotkey {
                    name: String::new(),
                    accel: rec.accel.clone(),
                },
            );
        }
        plan.rows.push(HotkeyImportRow {
            id: row_id,
            disposition,
            selectable: !unchanged,
            proposed_import: !unchanged,
            binding: Some(key),
            value: Some(rec.accel.clone()),
            current: Some(cur_accel.to_owned()),
            raw: rec.text.clone(),
            reason: reasons.join("; "),
        });
    }

    plan
}
