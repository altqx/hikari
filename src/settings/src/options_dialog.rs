use crate::convert::convert;
use crate::settings::Settings;
use crate::storage::SettingsStorage;
use crate::value::{SettingType, SettingValue};
use std::collections::BTreeMap;

/// Kind of UI control backing an [`OptionsBinding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionsControl {
    Check,
    Number,
    Text,
    ZoomText,
    IndexChoice,
    Language,
    Dictionary,
    Catalog,
    Style,
    ComboText,
    Font,
    Renderer,
    OutputDevice,
}

/// Settings page owning an [`OptionsBinding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OptionsPage {
    General,
    Appearance,
    LineEditor,
    Spelling,
    Grid,
    Video,
    Audio,
    Conversion,
    SubtitleProperties,
    Automation,
    Updates,
    Ai,
    Editing,
}

/// Static binding between a setting ID and its Options dialog control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionsBinding {
    pub setting: &'static str,
    pub control: OptionsControl,
    pub page: OptionsPage,
    pub min: i64,
    pub max: i64,
    pub entries: usize,
    pub size_setting: &'static str,
}

impl OptionsBinding {
    const fn simple(setting: &'static str, control: OptionsControl, page: OptionsPage) -> Self {
        Self {
            setting,
            control,
            page,
            min: 0,
            max: 0,
            entries: 0,
            size_setting: "",
        }
    }

    const fn number(setting: &'static str, page: OptionsPage, min: i64, max: i64) -> Self {
        Self {
            setting,
            control: OptionsControl::Number,
            page,
            min,
            max,
            entries: 0,
            size_setting: "",
        }
    }

    const fn choice(setting: &'static str, page: OptionsPage, entries: usize) -> Self {
        Self {
            setting,
            control: OptionsControl::IndexChoice,
            page,
            min: 0,
            max: 0,
            entries,
            size_setting: "",
        }
    }

    const fn font(setting: &'static str, page: OptionsPage, size_setting: &'static str) -> Self {
        Self {
            setting,
            control: OptionsControl::Font,
            page,
            min: 0,
            max: 0,
            entries: 0,
            size_setting,
        }
    }
}

use OptionsControl::{
    Catalog, Check, ComboText, Dictionary, Language, OutputDevice, Renderer, Style, Text, ZoomText,
};
use OptionsPage::{
    Ai, Appearance, Audio, Automation, Conversion, Editing, General, Grid, LineEditor, Spelling,
    SubtitleProperties, Updates, Video,
};

const BINDINGS: &[OptionsBinding] = &[
    OptionsBinding::simple("scriptProperties.title", Text, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.titleOn", Check, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.script", Text, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.scriptOn", Check, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.translation", Text, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.translationOn", Check, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.editing", Text, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.editingOn", Check, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.timing", Text, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.timingOn", Check, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.update", Text, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.updateOn", Check, SubtitleProperties),
    OptionsBinding::simple("scriptProperties.askForChange", Check, SubtitleProperties),
    OptionsBinding::simple("program.language", Language, General),
    OptionsBinding::simple("editor.dictionaryLanguage", Dictionary, Spelling),
    OptionsBinding::simple("grid.loadSortedSubs", Check, General),
    OptionsBinding::simple("editor.spellchecker", Check, Spelling),
    OptionsBinding::simple("grid.autoSelectLinesFromLastTab", Check, Grid),
    OptionsBinding::simple("editor.suggestionsOnDoubleClick", Check, Spelling),
    OptionsBinding::simple("subtitles.openInNewTab", Check, General),
    OptionsBinding::simple("editor.dontGoToNextLineOnTimesEdit", Check, LineEditor),
    OptionsBinding::simple("video.disableLiveEditing", Check, Video),
    OptionsBinding::simple("grid.setVisibleLineAfterFullScreen", Check, Grid),
    OptionsBinding::simple("grid.changeActiveOnSelection", Check, Grid),
    OptionsBinding::simple("translation.showOriginal", Check, LineEditor),
    OptionsBinding::simple("translation.hideOriginalOnVideo", Check, LineEditor),
    OptionsBinding::simple("grid.duplicationDontChangeSelection", Check, Grid),
    OptionsBinding::simple("grid.dontCenterActiveLine", Check, Grid),
    OptionsBinding::simple("editor.allowNumpadHotkeys", Check, LineEditor),
    OptionsBinding::simple("video.visualWarningsOff", Check, Video),
    OptionsBinding::simple("video.dontAskForBadResolution", Check, Video),
    OptionsBinding::simple("automation.oldScriptsCompatibility", Check, Automation),
    OptionsBinding::number("editor.saveAfterCharacterCount", General, 0, 10_000),
    OptionsBinding::number("autosave.maxFiles", General, 2, 1_000_000),
    OptionsBinding::number("automation.traceLevel", Automation, 0, 5),
    OptionsBinding::number("program.tabTextMaxChars", General, 20, 150),
    OptionsBinding::number("grid.insertStartOffset", Grid, -100_000, 100_000),
    OptionsBinding::number("grid.insertEndOffset", Grid, -100_000, 100_000),
    OptionsBinding::simple("grid.tagsSwapCharacter", Text, Grid),
    OptionsBinding::font("grid.font", Grid, "grid.fontSize"),
    OptionsBinding::font("program.font", Appearance, "program.fontSize"),
    OptionsBinding::simple("grid.calcSpacesAndPunctuationForWraps", Check, Grid),
    OptionsBinding::simple("grid.calcSpacesAndPunctuationForCps", Check, Grid),
    OptionsBinding::choice("automation.loadingMethod", Automation, 4),
    OptionsBinding::simple("fonts.externalDirectory", Text, General),
    OptionsBinding::simple("convert.styleCatalog", Catalog, Conversion),
    OptionsBinding::simple("convert.style", Style, Conversion),
    OptionsBinding::simple("convert.fps", ComboText, Conversion),
    OptionsBinding::simple("convert.fpsFromVideo", Check, Conversion),
    OptionsBinding::simple("convert.newEndTimes", Check, Conversion),
    OptionsBinding::simple("convert.showSettings", Check, Conversion),
    OptionsBinding::number("convert.timePerCharacter", Conversion, 30, 1000),
    OptionsBinding::number("convert.resolutionWidth", Conversion, 1, 3000),
    OptionsBinding::number("convert.resolutionHeight", Conversion, 1, 3000),
    OptionsBinding::simple("convert.assTagsToInsertInLine", Text, Conversion),
    OptionsBinding::simple("video.fullScreenOnStart", Check, Video),
    OptionsBinding::simple("video.pauseOnClick", Check, Video),
    OptionsBinding::simple("video.openAtActiveLine", Check, Video),
    OptionsBinding::simple("video.gpuConversion", Check, Video),
    OptionsBinding::simple("video.acceptedAudioStream", Text, Video),
    OptionsBinding::choice("video.ffms2Seeking", Video, 4),
    OptionsBinding::simple("video.zoomPercent", ZoomText, Video),
    OptionsBinding::simple("audio.drawTimeCursor", Check, Audio),
    OptionsBinding::simple("audio.drawSecondaryLines", Check, Audio),
    OptionsBinding::simple("audio.drawSelectionBackground", Check, Audio),
    OptionsBinding::simple("audio.drawVideoPosition", Check, Audio),
    OptionsBinding::simple("audio.drawKeyframes", Check, Audio),
    OptionsBinding::simple("audio.lockScrollOnCursor", Check, Audio),
    OptionsBinding::simple("audio.autoFocus", Check, Audio),
    OptionsBinding::simple("audio.snapToKeyframes", Check, Audio),
    OptionsBinding::simple("audio.snapToOtherLines", Check, Audio),
    OptionsBinding::simple("audio.dontPlayWhenLineChanges", Check, Audio),
    OptionsBinding::simple("audio.mergeEveryNWithSyllable", Check, Audio),
    OptionsBinding::simple("audio.karaokeMoveOnClick", Check, Audio),
    OptionsBinding::simple("audio.ramCache", Check, Audio),
    OptionsBinding::number("audio.delay", Audio, -50_000_000, 50_000_000),
    OptionsBinding::number("audio.markPlayTime", Audio, 400, 5000),
    OptionsBinding::number("audio.lineBoundariesThickness", Audio, 1, 5),
    OptionsBinding::choice("audio.inactiveLinesDisplayMode", Audio, 3),
    OptionsBinding::number("audio.cacheFilesLimit", Audio, 0, 10_000),
    OptionsBinding::number("audio.leadInValue", Audio, 0, 10_000),
    OptionsBinding::number("audio.leadOutValue", Audio, 0, 10_000),
    OptionsBinding::simple("automation.scriptResolutionFromVideo", Check, Video),
    OptionsBinding::simple("grid.autoHideColumns", Check, Grid),
    OptionsBinding::simple("audio.outputDevice", OutputDevice, Audio),
    OptionsBinding::simple("editor.timesToFramesSwitch", Check, LineEditor),
    OptionsBinding::simple("editor.hideTags", Check, LineEditor),
    OptionsBinding::simple("subtitles.layoutInFile", Check, SubtitleProperties),
    OptionsBinding::choice("video.moveToActiveLine", Video, 6),
    OptionsBinding::choice("video.playAfterSelection", Video, 4),
    OptionsBinding::simple("audio.karaokeDoubleConsonantApart", Check, Audio),
    OptionsBinding::number("audio.karaokeKfThreshold", Audio, 10, 10_000),
    OptionsBinding::simple("notices.toasts", Check, General),
    OptionsBinding::simple("updater.autoCheck", Check, Updates),
    OptionsBinding::simple("updater.checkForStable", Check, Updates),
    OptionsBinding::simple("updater.autoInstall", Check, Updates),
    OptionsBinding::simple("updater.skippedVersion", Text, Updates),
    OptionsBinding::simple("automation.fillLastAnswers", Check, Automation),
    OptionsBinding::choice("video.previewSubtitlesAt", Video, 2),
    OptionsBinding::simple("styles.previewText", Text, Appearance),
    OptionsBinding::choice("grammar.language", Spelling, 5),
    OptionsBinding::simple("grammar.group.properNouns", Check, Spelling),
    OptionsBinding::simple("grammar.group.initialisms", Check, Spelling),
    OptionsBinding::simple("grammar.group.closedCompounds", Check, Spelling),
    OptionsBinding::simple("grammar.group.phraseCorrections", Check, Spelling),
    OptionsBinding::simple("grammar.group.capitalizationAndCase", Check, Spelling),
    OptionsBinding::simple("grammar.group.punctuationAndSpacing", Check, Spelling),
    OptionsBinding::simple("grammar.group.numbersAndUnits", Check, Spelling),
    OptionsBinding::simple("grammar.group.pronounsAndPossession", Check, Spelling),
    OptionsBinding::simple("grammar.group.compoundsAndHyphenation", Check, Spelling),
    OptionsBinding::simple("grammar.group.spellingAndOrthography", Check, Spelling),
    OptionsBinding::simple("grammar.group.styleAndRedundancy", Check, Spelling),
    OptionsBinding::simple("grammar.group.grammarAndAgreement", Check, Spelling),
    OptionsBinding::simple("grammar.group.wordChoiceAndUsage", Check, Spelling),
    OptionsBinding::simple("grammar.group.regionalismsAndDialect", Check, Spelling),
    OptionsBinding::simple("grammar.group.miscellaneous", Check, Spelling),
    OptionsBinding::simple("privacy.usageData", Check, Updates),
    OptionsBinding::simple("privacy.alwaysSendCrashReports", Check, Updates),
    OptionsBinding::simple("privacy.discordPresence", Check, Updates),
    OptionsBinding::simple("privacy.discordFileName", Check, Updates),
    OptionsBinding::choice("video.zoomModel", Video, 2),
    OptionsBinding::choice("video.scrollAction", Video, 7),
    OptionsBinding::choice("video.ctrlScrollAction", Video, 7),
    OptionsBinding::choice("video.shiftScrollAction", Video, 7),
    OptionsBinding::simple("editor.softLineBreak", Check, LineEditor),
    OptionsBinding::simple("grid.splitFramesBakeAnimations", Check, Grid),
    OptionsBinding::simple("ai.off", Check, Ai),
    OptionsBinding::simple("ai.autoUpdate", Check, Ai),
    OptionsBinding::simple("ai.promptCaching", Check, Ai),
    OptionsBinding::number("video.handleSize", Video, 50, 400),
    OptionsBinding::choice("video.missingMatrix", Video, 3),
    OptionsBinding::choice("video.matrixMismatch", Video, 4),
    OptionsBinding::choice("video.missingLayoutRes", Video, 4),
    OptionsBinding::choice("video.layoutResMismatch", Video, 3),
    OptionsBinding::simple("video.untaggedMatrixWarning", Check, Video),
    OptionsBinding::simple("video.hdrWarning", Check, Video),
    OptionsBinding::simple("audio.playMono", Check, Audio),
    OptionsBinding::number("audio.defaultDuration", Audio, 100, 60_000),
    OptionsBinding::simple("plugins.network", Check, Updates),
    OptionsBinding::simple("ai.webSearch", Check, Ai),
    OptionsBinding::simple("ai.searchService", Text, Ai),
    OptionsBinding::simple("ai.mcp.server", Check, Ai),
    OptionsBinding::simple("ai.mcp.http", Check, Ai),
    OptionsBinding::simple("ai.mcp.skills", Check, Ai),
    OptionsBinding::simple("audio.karaokeThaiClusters", Check, Audio),
    OptionsBinding::simple("ai.agent.mode", Text, Ai),
    OptionsBinding::number("ai.agent.threadCapCents", Ai, 0, 100_000),
    OptionsBinding::number("ai.agent.dailyCapCents", Ai, 0, 1_000_000),
    OptionsBinding::simple("ai.agent.costMeter", Check, Ai),
    OptionsBinding::simple("ai.agent.autoCompact", Check, Ai),
    OptionsBinding::simple("ai.inline.translateTo", Text, Ai),
    OptionsBinding::number("ai.inline.contextLines", Ai, 0, 5),
    OptionsBinding::simple("editing.cycleValues.blur", Text, Editing),
    OptionsBinding::simple("editing.cycleValues.bord", Text, Editing),
    OptionsBinding::simple("editing.cycleValues.shad", Text, Editing),
    OptionsBinding::simple("editing.cycleValues.alpha", Text, Editing),
    OptionsBinding::simple("editing.cycleValues.an", Text, Editing),
    OptionsBinding::simple("editing.cycleValues.fsp", Text, Editing),
    OptionsBinding::simple("privacy.discordMode", Check, Updates),
    OptionsBinding::simple("privacy.discordModeIcon", Check, Updates),
    OptionsBinding::simple("privacy.discordProjectName", Check, Updates),
    OptionsBinding::simple("privacy.discordText", Text, Updates),
    OptionsBinding::simple("privacy.discordDetails", Text, Updates),
    OptionsBinding::simple("privacy.discordState", Text, Updates),
    OptionsBinding::simple("privacy.discordPlugin", Check, Updates),
    OptionsBinding::simple("privacy.discordTime", Check, Updates),
    OptionsBinding::simple("privacy.discordIdle", Check, Updates),
    OptionsBinding::number("privacy.discordIdleMinutes", Updates, 1, 120),
    OptionsBinding::simple("privacy.discordIdleBackground", Check, Updates),
    OptionsBinding::simple("privacy.discordGetButton", Check, Updates),
    OptionsBinding::simple("privacy.discordLink", Check, Updates),
    OptionsBinding::simple("privacy.discordLinkLabel", Text, Updates),
    OptionsBinding::simple("privacy.discordLinkUrl", Text, Updates),
    OptionsBinding::choice("audio.spectrumCurve", Audio, 3),
    OptionsBinding::choice("audio.timingKeysEverywhere", Audio, 3),
    OptionsBinding::number("autosave.intervalSeconds", General, 5, 3600),
    OptionsBinding::choice("video.fullscreenBarPosition", Video, 2),
    OptionsBinding::choice("video.fullscreenBar", Video, 3),
    OptionsBinding::simple("video.fullscreenHidePointer", Check, Video),
    OptionsBinding::simple("video.fullscreenOverlays", Check, Video),
    OptionsBinding::choice("video.fullscreenOpensIn", Video, 2),
    OptionsBinding::number("grid.cpsWarning", Grid, 1, 100),
    OptionsBinding::number("grid.cpsError", Grid, 1, 100),
    OptionsBinding::number("grid.lineLength", Grid, 1, 1000),
    OptionsBinding::number("grid.maxLines", Grid, 1, 20),
    OptionsBinding::simple("problems.reading", Check, Grid),
    OptionsBinding::number("autosave.savedCopies", General, 0, 100),
    OptionsBinding::choice("documents.newFormat", General, 2),
    OptionsBinding::simple("documents.alsoWriteAss", Check, General),
    OptionsBinding::choice("documents.generatedLines", General, 2),
    OptionsBinding::number("mux.jobsAtOnce", Conversion, 1, 4),
    OptionsBinding::choice("grid.tagsMode", Grid, 3),
    OptionsBinding::simple("grid.markCurrentFrame", Check, Grid),
    OptionsBinding::number("video.vectorClipSmoothing", Video, 0, 100),
    OptionsBinding::number("video.drawingSmoothing", Video, 0, 100),
    OptionsBinding::simple("grid.splitKaraokeKeepLayout", Check, Grid),
    OptionsBinding::simple("editor.showAsItWas", Check, LineEditor),
    OptionsBinding::number("textEditor.fontSize", LineEditor, 0, 72),
];

const PAGE_IDS: &[(OptionsPage, &str)] = &[
    (General, "general"),
    (Appearance, "appearance"),
    (LineEditor, "lineEditor"),
    (Spelling, "spelling"),
    (Grid, "grid"),
    (Video, "video"),
    (Audio, "audio"),
    (Conversion, "conversion"),
    (SubtitleProperties, "subtitleProperties"),
    (Automation, "automation"),
    (Updates, "updates"),
    (Ai, "ai"),
    (Editing, "editing"),
];

const CONVERSION_FPS: &[&str] = &["23.976", "24", "25", "29.97", "30", "60"];

const NOT_SHOWN: &[&str] = &[
    "grid.loadSortedSubs",
    "grid.autoSelectLinesFromLastTab",
    "grid.dontCenterActiveLine",
    "grid.font",
    "editor.saveAfterCharacterCount",
    "automation.loadingMethod",
    "automation.oldScriptsCompatibility",
    "convert.showSettings",
    "video.ffms2Seeking",
    "video.gpuConversion",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum OutputDeviceKind {
    #[default]
    SystemDefault,
    Device,
    Missing,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputDeviceChoice {
    pub kind: OutputDeviceKind,
    pub id: String,
    pub name: String,
}

type LanguageLookup = Box<dyn Fn(&str) -> String>;
type CaseInsensitiveEq = Box<dyn Fn(&str, &str) -> bool>;

/// Choice lists and locale callbacks supplied when opening, committing, or refreshing the Options dialog.
pub struct OptionsLists {
    pub language_tags: Vec<String>,
    pub language_names: Vec<String>,
    pub dictionary_symbols: Vec<String>,
    pub dictionary_names: Vec<String>,
    pub catalogs: Vec<String>,
    pub styles: Vec<String>,
    pub current_catalog: String,
    pub renderers: Vec<String>,
    pub output_devices: Vec<OutputDeviceChoice>,
    pub find_language: Option<LanguageLookup>,
    pub same_ignoring_case: Option<CaseInsensitiveEq>,
    pub path_separator: char,
    pub slashes_for_backslashes: bool,
}

impl Default for OptionsLists {
    fn default() -> Self {
        Self {
            language_tags: Vec::new(),
            language_names: Vec::new(),
            dictionary_symbols: Vec::new(),
            dictionary_names: Vec::new(),
            catalogs: Vec::new(),
            styles: Vec::new(),
            current_catalog: String::new(),
            renderers: Vec::new(),
            output_devices: Vec::new(),
            find_language: None,
            same_ignoring_case: None,
            path_separator: '/',
            slashes_for_backslashes: true,
        }
    }
}

pub type OptionsState = BTreeMap<String, SettingValue>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OptionsOpening {
    pub state: OptionsState,
    pub catalog_missing: bool,
    pub style_missing: bool,
}

pub fn options_bindings() -> &'static [OptionsBinding] {
    BINDINGS
}

pub fn find_options_binding(setting: &str) -> Option<&'static OptionsBinding> {
    BINDINGS.iter().find(|b| b.setting == setting)
}

pub fn options_binding_shown(setting: &str) -> bool {
    !NOT_SHOWN.contains(&setting)
}

pub fn options_conversion_fps() -> &'static [&'static str] {
    CONVERSION_FPS
}

pub fn options_page_id(page: OptionsPage) -> &'static str {
    PAGE_IDS
        .iter()
        .find(|(p, _)| *p == page)
        .map_or("", |(_, id)| *id)
}

pub fn options_page_of_id(id: &str) -> Option<OptionsPage> {
    PAGE_IDS.iter().find(|(_, s)| *s == id).map(|(p, _)| *p)
}

/// Parses leading ASCII whitespace, optional sign, and digits saturated to `i32`; 0 otherwise.
pub fn legacy_atoi(text: &str) -> i64 {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() && (bytes[i] == b' ' || (bytes[i] >= b'\t' && bytes[i] <= b'\r')) {
        i += 1;
    }
    let mut negative = false;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        negative = bytes[i] == b'-';
        i += 1;
    }
    let limit = i64::from(i32::MAX);
    let mut out = 0i64;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        out = (out * 10 + i64::from(bytes[i] - b'0')).min(limit + 1);
        i += 1;
    }
    let signed = if negative { -out } else { out };
    signed.clamp(i64::from(i32::MIN), limit)
}

/// Parses a numeric control string (comma accepted as decimal point), truncates, and clamps to `[min, max]`.
pub fn num_ctrl_value(text: &str, min: i64, max: i64) -> i64 {
    let normalized = text.replace(',', ".");
    let value = match normalized.parse::<f64>() {
        Ok(parsed) if parsed.is_finite() => parsed,
        _ => 0.0,
    };
    value.clamp(min as f64, max as f64) as i64
}

fn same_ignoring_case(lists: &OptionsLists, a: &str, b: &str) -> bool {
    if let Some(cmp) = &lists.same_ignoring_case {
        return cmp(a, b);
    }
    a.eq_ignore_ascii_case(b)
}

fn find_string(lists: &OptionsLists, list: &[String], text: &str) -> i64 {
    if text.is_empty() {
        return -1;
    }
    list.iter()
        .position(|entry| same_ignoring_case(lists, entry, text))
        .map_or(-1, |idx| idx as i64)
}

fn select(before: SettingValue, sel: i64, count: usize) -> SettingValue {
    if sel >= count as i64 {
        before
    } else {
        SettingValue::Int(sel)
    }
}

fn dictionary_index(lists: &OptionsLists, symbol: &str) -> i64 {
    find_string(lists, &lists.dictionary_symbols, symbol)
}

fn int_of(state: &OptionsState, id: &str) -> i64 {
    match state.get(id) {
        Some(value) => match convert(value, SettingType::Int) {
            SettingValue::Int(i) => i,
            _ => 0,
        },
        None => 0,
    }
}

fn text_of(state: &OptionsState, id: &str) -> String {
    match state.get(id) {
        Some(value) => match convert(value, SettingType::String) {
            SettingValue::Text(s) => s,
            _ => String::new(),
        },
        None => String::new(),
    }
}

fn zoom_text<S: SettingsStorage>(settings: &Settings<S>, id: &str) -> String {
    if settings.is_set(id) {
        settings.text(id)
    } else {
        String::new()
    }
}

fn choice_list(lists: &OptionsLists, control: OptionsControl) -> &[String] {
    match control {
        Language => &lists.language_names,
        Catalog => &lists.catalogs,
        Renderer => &lists.renderers,
        _ => &lists.styles,
    }
}

fn external_fonts_path(mut path: String, lists: &OptionsLists) -> String {
    if lists.slashes_for_backslashes {
        path = path.replace('\\', "/");
    }
    if !path.is_empty() && !path.ends_with(lists.path_separator) {
        path.push(lists.path_separator);
    }
    path
}

/// Returns the configured style catalog name when it exists in `lists.catalogs` and differs from `current_catalog`.
pub fn options_catalog_to_load<S: SettingsStorage>(
    settings: &Settings<S>,
    lists: &OptionsLists,
) -> Option<String> {
    let option = settings.text("convert.styleCatalog");
    let sel = find_string(lists, &lists.catalogs, &option);
    if sel >= 0 && lists.current_catalog != option {
        return lists.catalogs.get(sel as usize).cloned();
    }
    None
}

/// Builds the initial control state when opening the Options dialog.
pub fn open_options_dialog<S: SettingsStorage>(
    settings: &mut Settings<S>,
    lists: &OptionsLists,
) -> OptionsOpening {
    let mut out = OptionsOpening::default();
    let state = &mut out.state;
    for b in BINDINGS {
        let id = b.setting;
        match b.control {
            Check => {
                state.insert(id.to_owned(), SettingValue::Bool(settings.boolean(id)));
            }
            OptionsControl::Number => {
                let value = if id == "program.tabTextMaxChars" {
                    let mut n = legacy_atoi(&settings.text(id));
                    if n == 0 {
                        n = 40;
                    }
                    num_ctrl_value(&n.to_string(), b.min, b.max)
                } else {
                    num_ctrl_value(&settings.text(id), b.min, b.max)
                };
                state.insert(id.to_owned(), SettingValue::Int(value));
            }
            Text => {
                state.insert(id.to_owned(), SettingValue::Text(settings.text(id)));
            }
            ZoomText => {
                let mut percent = legacy_atoi(&settings.text(id));
                if !(100..=1100).contains(&percent) {
                    percent = 200;
                }
                state.insert(id.to_owned(), SettingValue::Text(percent.to_string()));
            }
            OptionsControl::IndexChoice => {
                let mut sel = legacy_atoi(&settings.text(id));
                if id == "video.ffms2Seeking" && !(0..=3).contains(&sel) {
                    sel = 2;
                    // MUST KILL: opening the dialog writes a setting
                    let _ = settings.set(id, sel);
                }
                state.insert(id.to_owned(), select(SettingValue::Int(-1), sel, b.entries));
            }
            Language => {
                let stored = settings.text(id);
                let display = lists
                    .find_language
                    .as_ref()
                    .map_or_else(|| stored.clone(), |lookup| lookup(&stored));
                let sel = find_string(lists, &lists.language_names, &display).max(0);
                state.insert(
                    id.to_owned(),
                    select(SettingValue::Int(-1), sel, lists.language_names.len()),
                );
            }
            Dictionary => {
                state.insert(
                    id.to_owned(),
                    SettingValue::Int(dictionary_index(lists, &settings.text(id))),
                );
            }
            Catalog => {
                let mut sel = find_string(lists, &lists.catalogs, &settings.text(id));
                if sel < 0 {
                    sel = find_string(lists, &lists.catalogs, &lists.current_catalog).max(0);
                    out.catalog_missing = true;
                }
                state.insert(
                    id.to_owned(),
                    select(SettingValue::Int(-1), sel, lists.catalogs.len()),
                );
            }
            Style => {
                let mut sel = find_string(lists, &lists.styles, &settings.text(id));
                if sel < 0 {
                    sel = 0;
                    out.style_missing = true;
                }
                state.insert(
                    id.to_owned(),
                    select(SettingValue::Int(-1), sel, lists.styles.len()),
                );
            }
            OutputDevice => {
                if lists.output_devices.is_empty() {
                    continue;
                }
                let stored = settings.text(id);
                let sel = lists
                    .output_devices
                    .iter()
                    .position(|d| d.id == stored)
                    .map_or(0, |idx| idx as i64);
                state.insert(id.to_owned(), SettingValue::Int(sel));
            }
            Renderer => {
                if lists.renderers.len() < 2 {
                    continue;
                }
                let name = settings.text(id);
                let pos = if name.is_empty() {
                    None
                } else {
                    lists.renderers.iter().position(|r| r == &name)
                }
                .or_else(|| lists.renderers.iter().position(|r| r == "libass"))
                .unwrap_or(0) as i64;
                state.insert(
                    id.to_owned(),
                    select(SettingValue::Int(-1), pos, lists.renderers.len()),
                );
            }
            ComboText => {
                let text = settings.text(id);
                let matched = CONVERSION_FPS
                    .iter()
                    .find(|&&fps| !text.is_empty() && same_ignoring_case(lists, fps, &text))
                    .map(|&fps| fps.to_owned())
                    .unwrap_or(text);
                state.insert(id.to_owned(), SettingValue::Text(matched));
            }
            OptionsControl::Font => {
                state.insert(id.to_owned(), SettingValue::Text(settings.text(id)));
                state.insert(
                    b.size_setting.to_owned(),
                    SettingValue::Int(legacy_atoi(&settings.text(b.size_setting))),
                );
            }
        }
    }
    out
}

fn write_setting<S: SettingsStorage>(
    settings: &mut Settings<S>,
    written: &mut Vec<String>,
    id: &str,
    value: SettingValue,
) {
    let _ = settings.set(id, value);
    written.push(id.to_owned());
}

/// Writes each bound control in `state` that differs from `settings`, returning the setting IDs written.
pub fn commit_options_dialog<S: SettingsStorage>(
    settings: &mut Settings<S>,
    lists: &OptionsLists,
    state: &OptionsState,
) -> Vec<String> {
    let mut written = Vec::new();
    for b in BINDINGS {
        let id = b.setting;
        if !state.contains_key(id)
            && !(b.control == OptionsControl::Font && state.contains_key(b.size_setting))
        {
            continue;
        }
        match b.control {
            Check => {
                let value = matches!(
                    convert(&state[id], SettingType::Bool),
                    SettingValue::Bool(true)
                );
                if settings.boolean(id) != value {
                    write_setting(settings, &mut written, id, SettingValue::Bool(value));
                }
            }
            OptionsControl::Font => {
                if state.contains_key(id) {
                    let face = text_of(state, id);
                    if settings.text(id) != face {
                        write_setting(settings, &mut written, id, SettingValue::Text(face));
                    }
                }
                if state.contains_key(b.size_setting) {
                    let size = int_of(state, b.size_setting);
                    if legacy_atoi(&settings.text(b.size_setting)) != size {
                        write_setting(
                            settings,
                            &mut written,
                            b.size_setting,
                            SettingValue::Int(size),
                        );
                    }
                }
            }
            ComboText => {
                let text = text_of(state, id);
                if settings.text(id) != text {
                    write_setting(settings, &mut written, id, SettingValue::Text(text));
                }
            }
            Language | Dictionary => {
                let values = if b.control == Language {
                    &lists.language_tags
                } else {
                    &lists.dictionary_symbols
                };
                let sel = int_of(state, id);
                if sel >= 0
                    && let Some(chosen) = values.get(sel as usize)
                    && settings.text(id) != *chosen
                {
                    write_setting(
                        settings,
                        &mut written,
                        id,
                        SettingValue::Text(chosen.clone()),
                    );
                }
            }
            OutputDevice => {
                let sel = int_of(state, id);
                if sel >= 0
                    && let Some(choice) = lists.output_devices.get(sel as usize)
                    && settings.text(id) != choice.id
                {
                    write_setting(
                        settings,
                        &mut written,
                        id,
                        SettingValue::Text(choice.id.clone()),
                    );
                    write_setting(
                        settings,
                        &mut written,
                        "audio.outputDeviceName",
                        SettingValue::Text(choice.name.clone()),
                    );
                }
            }
            Catalog | Style | Renderer => {
                let values = choice_list(lists, b.control);
                let sel = int_of(state, id);
                let option = if sel >= 0 {
                    values.get(sel as usize).cloned().unwrap_or_default()
                } else {
                    String::new()
                };
                if settings.text(id) != option {
                    write_setting(settings, &mut written, id, SettingValue::Text(option));
                }
            }
            OptionsControl::IndexChoice => {
                let sel = int_of(state, id);
                if legacy_atoi(&settings.text(id)) != sel {
                    write_setting(settings, &mut written, id, SettingValue::Int(sel));
                }
            }
            Text => {
                let mut text = text_of(state, id);
                if settings.text(id) != text {
                    if id == "fonts.externalDirectory" {
                        text = external_fonts_path(text, lists);
                    }
                    write_setting(settings, &mut written, id, SettingValue::Text(text));
                }
            }
            ZoomText => {
                let text = text_of(state, id);
                if zoom_text(settings, id) != text {
                    if text.is_empty() {
                        settings.reset(id);
                        written.push(id.to_owned());
                    } else {
                        write_setting(
                            settings,
                            &mut written,
                            id,
                            SettingValue::Int(legacy_atoi(&text)),
                        );
                    }
                }
            }
            OptionsControl::Number => {
                let n = int_of(state, id).clamp(b.min, b.max);
                if legacy_atoi(&settings.text(id)) != n {
                    write_setting(settings, &mut written, id, SettingValue::Int(n));
                }
            }
        }
    }
    written
}

/// Refreshes control state after a reset, optionally restricted to a single [`OptionsPage`].
pub fn refresh_options_dialog_after_reset<S: SettingsStorage>(
    settings: &Settings<S>,
    lists: &OptionsLists,
    mut state: OptionsState,
    page: Option<OptionsPage>,
) -> OptionsState {
    for b in BINDINGS {
        if let Some(target_page) = page
            && b.page != target_page
        {
            continue;
        }
        let id = b.setting;
        match b.control {
            Check => {
                state.insert(id.to_owned(), SettingValue::Bool(settings.boolean(id)));
            }
            ComboText | Text => {
                state.insert(id.to_owned(), SettingValue::Text(settings.text(id)));
            }
            ZoomText => {
                state.insert(id.to_owned(), SettingValue::Text(zoom_text(settings, id)));
            }
            OutputDevice => {
                if !state.contains_key(id) {
                    continue;
                }
                let stored = settings.text(id);
                let sel = lists
                    .output_devices
                    .iter()
                    .position(|d| d.id == stored)
                    .map_or(0, |idx| idx as i64);
                state.insert(id.to_owned(), SettingValue::Int(sel));
            }
            Dictionary => {
                state.insert(
                    id.to_owned(),
                    SettingValue::Int(dictionary_index(lists, &settings.text(id))),
                );
            }
            Renderer => {
                if !state.contains_key(id) {
                    continue;
                }
                if settings.text(id).is_empty()
                    && let Some(pos) = lists.renderers.iter().position(|r| r == "libass")
                {
                    state.insert(id.to_owned(), SettingValue::Int(pos as i64));
                    continue;
                }
                let before = state.get(id).cloned().unwrap_or(SettingValue::Int(-1));
                state.insert(
                    id.to_owned(),
                    select(
                        before,
                        legacy_atoi(&settings.text(id)),
                        lists.renderers.len(),
                    ),
                );
            }
            Language | Catalog | Style => {
                // MUST KILL: reset selects the entry at the atoi of the stored text
                let before = state.get(id).cloned().unwrap_or(SettingValue::Int(-1));
                state.insert(
                    id.to_owned(),
                    select(
                        before,
                        legacy_atoi(&settings.text(id)),
                        choice_list(lists, b.control).len(),
                    ),
                );
            }
            OptionsControl::IndexChoice => {
                // MUST KILL: reset shows -1 for index choices, so OK writes -1
                let value = if id == "video.moveToActiveLine" || id == "video.playAfterSelection" {
                    settings.integer(id)
                } else {
                    -1
                };
                state.insert(id.to_owned(), SettingValue::Int(value));
            }
            OptionsControl::Font => {
                state.insert(id.to_owned(), SettingValue::Text(settings.text(id)));
                state.insert(
                    b.size_setting.to_owned(),
                    SettingValue::Int(legacy_atoi(&settings.text(b.size_setting))),
                );
            }
            OptionsControl::Number => {
                let n = legacy_atoi(&settings.text(id)).clamp(b.min, b.max);
                state.insert(id.to_owned(), SettingValue::Int(n));
            }
        }
    }
    state
}

/// Updates the catalog choice and moves the style selection to index 0 when the new catalog has styles.
pub fn choose_options_dialog_catalog(lists: &OptionsLists, state: &mut OptionsState, catalog: i64) {
    state.insert(
        "convert.styleCatalog".to_owned(),
        SettingValue::Int(catalog),
    );
    if !lists.styles.is_empty() {
        state.insert("convert.style".to_owned(), SettingValue::Int(0));
    }
}
