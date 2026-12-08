#include "hikari/application/settings.h"

#include "hikari/application/position_commands.h"
#include "hikari/application/update_check.h"

#include <algorithm>
#include <cctype>
#include <charconv>

namespace hikari::application {

namespace {

std::string cycleDefaults(position::CycleTag tag)
{
    std::string out;
    for (const auto &v : position::defaultCycleValues(tag))
        out += (out.empty() ? "" : ", ") + std::string(v.begin(), v.end());
    return out;
}

using enum SettingType;
using enum SettingScope;
using enum SettingDisposition;

std::string utf8(std::u8string_view s)
{
    return {reinterpret_cast<const char *>(s.data()), s.size()};
}

// Ids, or prefixes ending in ".", that a Project may set (ADR 0030).
constexpr std::string_view kProjectable[] = {
    "editor.dictionaryLanguage",     "editor.spellchecker",          "grammar.",
    "scriptProperties.title",        "scriptProperties.titleOn",     "scriptProperties.script",
    "scriptProperties.scriptOn",     "scriptProperties.translation", "scriptProperties.translationOn",
    "scriptProperties.editing",      "scriptProperties.editingOn",   "scriptProperties.timing",
    "scriptProperties.timingOn",     "scriptProperties.update",      "scriptProperties.updateOn",
    "scriptProperties.askForChange", "translation.autoMoveTagsFromOriginal", "translation.glossary",
    "translation.translator",        "translation.reviewer",         "ai.exclude",
    "translation.sourceLanguage",    "translation.targetLanguage",   "export.format",
    "explorer.exclude",              "privacy.discordProject",       "privacy.discordShow",
    "privacy.discordDetails",        "privacy.discordState",         "new.styleCatalog",
};
// Projectable ids whose Project value waits for trust.
constexpr std::string_view kWidening[] = {"translation.translator", "translation.reviewer", "privacy.discordShow",
                                          "privacy.discordDetails", "privacy.discordState"};

bool listed(std::span<const std::string_view> rules, std::string_view id)
{
    return std::ranges::any_of(rules, [id](std::string_view rule) {
        return rule.ends_with('.') ? id.starts_with(rule) : id == rule;
    });
}

std::vector<SettingDefinition> withProjectFlags(std::vector<SettingDefinition> table)
{
    for (auto &setting : table) {
        setting.projectable = listed(kProjectable, setting.id);
        setting.widens = listed(kWidening, setting.id);
    }
    return table;
}

std::vector<SettingDefinition> &definitions()
{
    static std::vector<SettingDefinition> table = withProjectFlags({
        {"audio.autoCommit", "AUDIO_AUTO_COMMIT", Bool, Profile, Mapped, true, true},
        {"audio.autoFocus", "AUDIO_AUTO_FOCUS", Bool, Profile, Mapped, true, true},
        {"audio.autoScroll", "AUDIO_AUTO_SCROLL", Bool, Profile, Mapped, true, true},
        {"audio.cacheFilesLimit", "AUDIO_CACHE_FILES_LIMIT", Int, Profile, Mapped, true, std::int64_t{10}},
        {"audio.delay", "AUDIO_DELAY", Int, Profile, Mapped, true, std::int64_t{0}},
        {"audio.dontPlayWhenLineChanges", "AUDIO_DONT_PLAY_WHEN_LINE_CHANGES", Bool, Profile, Mapped, true, false},
        {"audio.drawKeyframes", "AUDIO_DRAW_KEYFRAMES", Bool, Profile, Mapped, true, true},
        {"audio.drawSecondaryLines", "AUDIO_DRAW_SECONDARY_LINES", Bool, Profile, Mapped, true, true},
        {"audio.drawSelectionBackground", "AUDIO_DRAW_SELECTION_BACKGROUND", Bool, Profile, Mapped, true, true},
        {"audio.drawTimeCursor", "AUDIO_DRAW_TIME_CURSOR", Bool, Profile, Unresolved, true, true},
        {"audio.drawVideoPosition", "AUDIO_DRAW_VIDEO_POSITION", Bool, Profile, Mapped, true, true},
        {"audio.grabTimesOnSelect", "AUDIO_GRAB_TIMES_ON_SELECT", Bool, Profile, Mapped, true, true},
        {"audio.horizontalZoom", "AUDIO_HORIZONTAL_ZOOM", Int, Profile, Mapped, true, std::int64_t{50}},
        {"audio.inactiveLinesDisplayMode", "AUDIO_INACTIVE_LINES_DISPLAY_MODE", Int, Profile, Mapped, true, std::int64_t{1}},
        {"audio.karaoke", "AUDIO_KARAOKE", Bool, Profile, Mapped, true, false},
        {"audio.karaokeMoveOnClick", "AUDIO_KARAOKE_MOVE_ON_CLICK", Bool, Profile, Mapped, true, false},
        {"audio.karaokeSplitMode", "AUDIO_KARAOKE_SPLIT_MODE", Bool, Profile, Mapped, true, true},
        {"audio.leadInValue", "AUDIO_LEAD_IN_VALUE", Int, Profile, Mapped, true, std::int64_t{200}},
        {"audio.leadOutValue", "AUDIO_LEAD_OUT_VALUE", Int, Profile, Mapped, true, std::int64_t{300}},
        {"audio.lineBoundariesThickness", "AUDIO_LINE_BOUNDARIES_THICKNESS", Int, Profile, Mapped, true, std::int64_t{2}},
        {"audio.link", "AUDIO_LINK", Bool, Profile, Mapped, true, false},
        {"audio.lockScrollOnCursor", "AUDIO_LOCK_SCROLL_ON_CURSOR", Bool, Profile, Mapped, true, true},
        {"audio.markPlayTime", "AUDIO_MARK_PLAY_TIME", Int, Profile, Mapped, true, std::int64_t{1000}},
        {"audio.mergeEveryNWithSyllable", "AUDIO_MERGE_EVERY_N_WITH_SYLLABLE", Bool, Profile, Mapped, true, false},
        {"audio.nextLineOnCommit", "AUDIO_NEXT_LINE_ON_COMMIT", Bool, Profile, Mapped, true, true},
        {"audio.ramCache", "AUDIO_RAM_CACHE", Bool, Profile, Mapped, true, false},
        {"audio.snapToKeyframes", "AUDIO_SNAP_TO_KEYFRAMES", Bool, Profile, Mapped, true, false},
        {"audio.snapToOtherLines", "AUDIO_SNAP_TO_OTHER_LINES", Bool, Profile, Mapped, true, false},
        {"audio.spectrumOn", "AUDIO_SPECTRUM_ON", Bool, Profile, Mapped, true, false},
        {"audio.spectrumCurve", "AUDIO_SPECTRUM_NON_LINEAR_ON", Int, Profile, Mapped, true, std::int64_t{0}},
        {"audio.startDragSensitivity", "AUDIO_START_DRAG_SENSITIVITY", Int, Profile, Mapped, true, std::int64_t{6}},
        {"audio.verticalZoom", "AUDIO_VERTICAL_ZOOM", Int, Profile, Mapped, true, std::int64_t{50}},
        {"audio.volume", "AUDIO_VOLUME", Int, Profile, Mapped, true, std::int64_t{50}},
        {"audio.wheelDefaultToZoom", "AUDIO_WHEEL_DEFAULT_TO_ZOOM", Bool, Profile, Mapped, true, false},
        {"video.acceptedAudioStream", "ACCEPTED_AUDIO_STREAM", String, Profile, Mapped, false, std::string()},
        {"workspace.audioBoxHeight", "AUDIO_BOX_HEIGHT", Int, Workspace, Mapped, false, std::int64_t{170}},
        {"scriptProperties.title", "ASS_PROPERTIES_TITLE", String, Profile, Mapped, false, std::string()},
        {"scriptProperties.script", "ASS_PROPERTIES_SCRIPT", String, Profile, Mapped, false, std::string()},
        {"scriptProperties.translation", "ASS_PROPERTIES_TRANSLATION", String, Profile, Mapped, false, std::string()},
        {"scriptProperties.editing", "ASS_PROPERTIES_EDITING", String, Profile, Mapped, false, std::string()},
        {"scriptProperties.timing", "ASS_PROPERTIES_TIMING", String, Profile, Mapped, false, std::string()},
        {"scriptProperties.update", "ASS_PROPERTIES_UPDATE", String, Profile, Mapped, false, std::string()},
        {"scriptProperties.titleOn", "ASS_PROPERTIES_TITLE_ON", Bool, Profile, Mapped, false, false},
        {"scriptProperties.scriptOn", "ASS_PROPERTIES_SCRIPT_ON", Bool, Profile, Mapped, false, false},
        {"scriptProperties.translationOn", "ASS_PROPERTIES_TRANSLATION_ON", Bool, Profile, Mapped, false, false},
        {"scriptProperties.editingOn", "ASS_PROPERTIES_EDITING_ON", Bool, Profile, Mapped, false, false},
        {"scriptProperties.timingOn", "ASS_PROPERTIES_TIMING_ON", Bool, Profile, Mapped, false, false},
        {"scriptProperties.updateOn", "ASS_PROPERTIES_UPDATE_ON", Bool, Profile, Mapped, false, false},
        {"scriptProperties.askForChange", "ASS_PROPERTIES_ASK_FOR_CHANGE", Bool, Profile, Mapped, false, false},
        {"recent.audio", "AUDIO_RECENT_FILES", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"recent.commands", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"automation.loadingMethod", "AUTOMATION_LOADING_METHOD", Int, Profile, Mapped, false, std::int64_t{0}},
        {"automation.oldScriptsCompatibility", "AUTOMATION_OLD_SCRIPTS_COMPATIBILITY", Bool, Profile, Mapped, false, false},
        {"automation.lastScript", "AUTOMATION_RECENT_FILES", String, Profile, Mapped, false, std::string()},
        {"automation.scriptEditor", "AUTOMATION_SCRIPT_EDITOR", String, Profile, Mapped, false, std::string()},
        {"automation.traceLevel", "AUTOMATION_TRACE_LEVEL", Int, Profile, Mapped, false, std::int64_t{3}},
        {"translation.autoMoveTagsFromOriginal", "AUTO_MOVE_TAGS_FROM_ORIGINAL", Bool, Profile, Mapped, false, true},
        {"autosave.maxFiles", "AUTOSAVE_MAX_FILES", Int, Profile, Mapped, false, std::int64_t{3}},
        {"grid.autoSelectLinesFromLastTab", "AUTO_SELECT_LINES_FROM_LAST_TAB", Bool, Profile, Mapped, false, false},
        {"grid.calcSpacesAndPunctuationForWraps", "CALC_SPACES_AND_PUNCTATION_FOR_WRAPS", Bool, Profile, Mapped, false, false},
        {"grid.calcSpacesAndPunctuationForCps", "CALC_SPACES_AND_PUNCTATION_FOR_CPS", Bool, Profile, Mapped, false, false},
        {"colourPicker.recentColours", "COLORPICKER_RECENT_COLORS", String, Profile, Unresolved, false, std::string()},
        {"colourPicker.switchClicks", "COLORPICKER_SWITCH_CLICKS", Bool, Profile, Mapped, false, false},
        {"convert.assTagsToInsertInLine", "CONVERT_ASS_TAGS_TO_INSERT_IN_LINE", String, Profile, Mapped, false, std::string()},
        {"convert.fps", "CONVERT_FPS", String, Profile, Mapped, false, std::string("23.976")},
        {"convert.fpsFromVideo", "CONVERT_FPS_FROM_VIDEO", Bool, Profile, Mapped, false, false},
        {"convert.newEndTimes", "CONVERT_NEW_END_TIMES", Bool, Profile, Mapped, false, false},
        {"convert.resolutionWidth", "CONVERT_RESOLUTION_WIDTH", String, Profile, Mapped, false, std::string("1280")},
        {"convert.resolutionHeight", "CONVERT_RESOLUTION_HEIGHT", String, Profile, Mapped, false, std::string("720")},
        {"convert.showSettings", "CONVERT_SHOW_SETTINGS", Bool, Profile, Mapped, false, false},
        {"convert.style", "CONVERT_STYLE", String, Profile, Mapped, false, std::string("Default")},
        {"convert.styleCatalog", "CONVERT_STYLE_CATALOG", String, Profile, Mapped, false, std::string("Default")},
        {"new.styleCatalog", "", String, Profile, Mapped, false, std::string()},
        {"convert.timePerCharacter", "CONVERT_TIME_PER_CHARACTER", Int, Profile, Mapped, false, std::int64_t{110}},
        {"grid.copyColumns", "COPY_COLLUMS_SELECTIONS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"editor.dictionaryLanguage", "DICTIONARY_LANGUAGE", String, Profile, Mapped, false, std::string("en_US")},
        {"video.disableLiveEditing", "DISABLE_LIVE_VIDEO_EDITING", Bool, Profile, Mapped, false, false},
        {"video.dontAskForBadResolution", "DONT_ASK_FOR_BAD_RESOLUTION", Bool, Profile, Mapped, false, false},
        {"editor.suggestionsOnDoubleClick", "EDITBOX_SUGGESTIONS_ON_DOUBLE_CLICK", Bool, Profile, Mapped, false, false},
        {"editor.timesToFramesSwitch", "EDITBOX_TIMES_TO_FRAMES_SWITCH", Bool, Profile, Mapped, false, false},
        {"findInSubs.recentFilters", "FIND_IN_SUBS_FILTERS_RECENT", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"findInSubs.recentPaths", "FIND_IN_SUBS_PATHS_RECENT", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"find.styles", "FIND_REPLACE_STYLES", String, Profile, Mapped, false, std::string()},
        {"find.recentFinds", "FIND_RECENT_FINDS", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"find.options", "FIND_REPLACE_OPTIONS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"fontCollector.action", "FONT_COLLECTOR_ACTION", Int, Profile, Mapped, false, std::int64_t{0}},
        {"fontCollector.directory", "FONT_COLLECTOR_DIRECTORY", String, Profile, Mapped, false, std::string()},
        {"fontCollector.fromMkv", "FONT_COLLECTOR_FROM_MKV", Bool, Profile, Mapped, false, false},
        {"fontCollector.useSubsDirectory", "FONT_COLLECTOR_USE_SUBS_DIRECTORY", Bool, Profile, Mapped, false, false},
        {"fonts.externalDirectory", "EXTERNAL_FONTS_DIRECTORY", String, Profile, Mapped, false, std::string()},
        {"video.ffms2Seeking", "FFMS2_VIDEO_SEEKING", Int, Profile, Unresolved, false, std::int64_t{2}},
        {"grid.changeActiveOnSelection", "GRID_CHANGE_ACTIVE_ON_SELECTION", Bool, Profile, Mapped, false, true},
        {"grid.font", "GRID_FONT", String, Profile, Mapped, false, std::string("Tahoma")},
        {"grid.fontSize", "GRID_FONT_SIZE", Int, Profile, Mapped, false, std::int64_t{10}},
        {"grid.addToFilter", "GRID_ADD_TO_FILTER", Bool, Profile, Mapped, false, false},
        {"grid.filterAfterLoad", "GRID_FILTER_AFTER_LOAD", Bool, Profile, Mapped, false, false},
        {"grid.filterBy", "GRID_FILTER_BY", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.filterInverted", "GRID_FILTER_INVERTED", Bool, Profile, Mapped, false, false},
        {"grid.filterStyles", "GRID_FILTER_STYLES", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"grid.hideColumns", "GRID_HIDE_COLUMNS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.tagsMode", "GRID_HIDE_TAGS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.ignoreFiltering", "GRID_IGNORE_FILTERING", Bool, Profile, Mapped, false, false},
        {"grid.loadSortedSubs", "GRID_LOAD_SORTED_SUBS", Bool, Profile, Mapped, false, false},
        {"editor.saveAfterCharacterCount", "GRID_SAVE_AFTER_CHARACTER_COUNT", Int, Profile, Mapped, false, std::int64_t{1}},
        {"grid.tagsSwapCharacter", "GRID_TAGS_SWAP_CHARACTER", String, Profile, Mapped, false, utf8(u8"☀")},
        {"grid.insertEndOffset", "GRID_INSERT_END_OFFSET", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.insertStartOffset", "GRID_INSERT_START_OFFSET", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.duplicationDontChangeSelection", "GRID_DUPLICATION_DONT_CHANGE_SELECTION", Bool, Profile, Mapped, false, false},
        {"grid.dontCenterActiveLine", "GRID_DONT_CENTER_ACTIVE_LINE", Bool, Profile, Mapped, false, false},
        {"recent.keyframes", "KEYFRAMES_RECENT", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"session.restore", "LAST_SESSION_CONFIG", Int, Profile, Mapped, false, std::int64_t{0}},
        {"shiftTimes.byTime", "SHIFT_TIMES_BY_TIME", Bool, Profile, Unresolved, false, false},
        {"shiftTimes.changeValuesWithTab", "SHIFT_TIMES_CHANGE_VALUES_WITH_TAB", Bool, Profile, Mapped, false, false},
        {"shiftTimes.correctEndTimes", "SHIFT_TIMES_CORRECT_END_TIMES", Int, Profile, Mapped, false, std::int64_t{0}},
        {"shiftTimes.moveForward", "SHIFT_TIMES_MOVE_FORWARD", Bool, Profile, Unresolved, false, true},
        {"shiftTimes.displayFrames", "SHIFT_TIMES_DISPLAY_FRAMES", Int, Profile, Mapped, false, std::int64_t{0}},
        {"workspace.shiftTimesOn", "SHIFT_TIMES_ON", Bool, Profile, Mapped, false, true},
        {"shiftTimes.options", "SHIFT_TIMES_OPTIONS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"shiftTimes.whichLines", "SHIFT_TIMES_WHICH_LINES", Int, Profile, Mapped, false, std::int64_t{0}},
        {"shiftTimes.whichTimes", "SHIFT_TIMES_WHICH_TIMES", Int, Profile, Mapped, false, std::int64_t{0}},
        {"shiftTimes.styles", "SHIFT_TIMES_STYLES", String, Profile, Mapped, false, std::string()},
        {"shiftTimes.time", "SHIFT_TIMES_TIME", Int, Profile, Mapped, false, std::int64_t{2000}},
        {"video.moveToActiveLine", "MOVE_VIDEO_TO_ACTIVE_LINE", Int, Profile, Mapped, false, std::int64_t{0}},
        {"editor.dontGoToNextLineOnTimesEdit", "EDITBOX_DONT_GO_TO_NEXT_LINE_ON_TIMES_EDIT", Bool, Profile, Mapped, false, false},
        {"subtitles.openInNewTab", "OPEN_SUBS_IN_NEW_TAB", Bool, Profile, Mapped, false, false},
        {"video.openAtActiveLine", "OPEN_VIDEO_AT_ACTIVE_LINE", Bool, Profile, Mapped, false, false},
        {"grid.pasteColumns", "PASTE_COLUMNS_SELECTION", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.playAfterSelection", "VIDEO_PLAY_AFTER_SELECTION", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.on", "POSTPROCESSOR_ON", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.keyframeBeforeStart", "POSTPROCESSOR_KEYFRAME_BEFORE_START", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.keyframeAfterStart", "POSTPROCESSOR_KEYFRAME_AFTER_START", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.keyframeBeforeEnd", "POSTPROCESSOR_KEYFRAME_BEFORE_END", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.keyframeAfterEnd", "POSTPROCESSOR_KEYFRAME_AFTER_END", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.leadIn", "POSTPROCESSOR_LEAD_IN", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.leadOut", "POSTPROCESSOR_LEAD_OUT", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.thresholdStart", "POSTPROCESSOR_THRESHOLD_START", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.thresholdEnd", "POSTPROCESSOR_THRESHOLD_END", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.maxOverlap", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"styles.previewText", "STYLE_PREVIEW_TEXT", String, Profile, Mapped, false, utf8(u8"光 Hikari 日本")},
        {"program.font", "PROGRAM_FONT", String, Profile, Mapped, false, std::string("Tahoma")},
        {"program.fontSize", "PROGRAM_FONT_SIZE", Int, Profile, Mapped, false, std::int64_t{10}},
        {"program.language", "PROGRAM_LANGUAGE", String, Profile, Mapped, false, std::string()},
        {"program.theme", "PROGRAM_THEME", String, Profile, Excluded, false, std::string("DarkSentro")},
        {"find.recentReplacements", "REPLACE_RECENT_REPLACEMENTS", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"selectLines.recentSelections", "SELECT_LINES_RECENT_SELECTIONS", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"selectLines.options", "SELECT_LINES_OPTIONS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.setVisibleLineAfterFullScreen", "GRID_SET_VISIBLE_LINE_AFTER_FULL_SCREEN", Bool, Profile, Mapped, false, false},
        {"shiftTimes.profiles", "SHIFT_TIMES_PROFILES", StringList, Profile, Unresolved, false, std::vector<std::string>()},
        {"editor.spellchecker", "SPELLCHECKER_ON", Bool, Profile, Mapped, false, true},
        {"styles.editFilterText", "STYLE_EDIT_FILTER_TEXT", String, Profile, Mapped, false, utf8(u8"ĄĆĘŁŃÓŚŹŻąćęłńóśźż")},
        {"styles.editFilterTextOn", "STYLE_EDIT_FILTER_TEXT_ON", Bool, Profile, Mapped, false, false},
        {"workspace.styleManagerPosition", "STYLE_MANAGER_POSITION", String, Workspace, Mapped, false, std::string()},
        {"workspace.styleManagerDetachEditWindow", "STYLE_MANAGER_DETACH_EDIT_WINDOW", Bool, Workspace, Mapped, false, false},
        {"subtitles.saveWithVideoName", "SUBS_AUTONAMING", Bool, Profile, Mapped, false, false},
        {"comparison.type", "SUBS_COMPARISON_TYPE", Int, Profile, Mapped, false, std::int64_t{0}},
        {"comparison.styles", "SUBS_COMPARISON_STYLES", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"recent.subtitles", "SUBS_RECENT_FILES", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"program.tabTextMaxChars", "TAB_TEXT_MAX_CHARS", Int, Workspace, Mapped, false, std::int64_t{0}},
        {"textEditor.fontSize", "TEXT_EDITOR_FONT_SIZE", Int, Profile, Mapped, false, std::int64_t{0}},
        {"textEditor.hideStatusBar", "TEXT_EDITOR_HIDE_STATUS_BAR", Bool, Profile, Mapped, false, false},
        {"textEditor.changeQuotes", "TEXT_EDITOR_CHANGE_QUOTES", Bool, Profile, Mapped, false, false},
        {"textEditor.tagListOptions", "TEXT_EDITOR_TAG_LIST_OPTIONS", Int, Profile, Mapped, false, std::int64_t{0}},
        {"editor.allowNumpadHotkeys", "TEXT_FIELD_ALLOW_NUMPAD_HOTKEYS", Bool, Profile, Mapped, false, false},
        {"translation.showOriginal", "TL_MODE_SHOW_ORIGINAL", Bool, Profile, Mapped, false, false},
        {"translation.hideOriginalOnVideo", "TL_MODE_HIDE_ORIGINAL_ON_VIDEO", Bool, Profile, Mapped, false, false},
        {"toolbar.actions", "TOOLBAR_IDS", StringList, Workspace, Mapped, false, std::vector<std::string>()},
        {"toolbar.alignment", "TOOLBAR_ALIGNMENT", Int, Workspace, Mapped, false, std::int64_t{0}},
        {"updater.autoCheck", "UPDATER_AUTO_CHECK", Bool, Profile, Mapped, false, false},
        {"updater.checkForStable", "UPDATER_CHECK_FOR_STABLE", Bool, Profile, Mapped, false, true},
        {"updater.nextCheck", "UPDATER_NEXT_CHECK", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.fullScreenOnStart", "VIDEO_FULL_SCREEN_ON_START", Bool, Profile, Mapped, false, false},
        {"video.gpuConversion", "VIDEO_GPU_CONVERSION", Bool, Profile, Unresolved, false, true},
        {"video.index", "VIDEO_INDEX", Bool, Profile, Mapped, false, true},
        {"video.pauseOnClick", "VIDEO_PAUSE_ON_CLICK", Bool, Profile, Mapped, false, false},
        {"video.progressBar", "VIDEO_PROGRESS_BAR", Bool, Profile, Mapped, false, true},
        {"recent.video", "VIDEO_RECENT_FILES", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"video.volume", "VIDEO_VOLUME", Int, Profile, Mapped, false, std::int64_t{0}},
        {"workspace.videoWindowSize", "VIDEO_WINDOW_SIZE", String, Workspace, Mapped, false, std::string("500,350")},
        {"video.visualWarningsOff", "VIDEO_VISUAL_WARNINGS_OFF", Bool, Profile, Mapped, false, false},
        {"video.zoomPercent", "VIDEO_ZOOM_PERCENT", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.subtitleProvider", "VSFILTER_INSTANCE", String, Profile, Unresolved, false, std::string()},
        {"workspace.windowMaximized", "WINDOW_MAXIMIZED", Bool, Workspace, Mapped, false, false},
        {"workspace.windowPosition", "WINDOW_POSITION", String, Workspace, Mapped, false, std::string()},
        {"workspace.windowSize", "WINDOW_SIZE", String, Workspace, Mapped, false, std::string("1000,700")},
        {"workspace.monitorPosition", "MONITOR_POSITION", String, Workspace, Mapped, false, std::string()},
        {"workspace.monitorSize", "MONITOR_SIZE", String, Workspace, Mapped, false, std::string()},
        {"program.dontShowCrashInfo", "DONT_SHOW_CRASH_INFO", String, Profile, Unresolved, false, std::string()},
        {"scriptProperties.linkResolutions", "LINK_RESOLUTIONS", Bool, Profile, Mapped, false, false},
        {"editor.tagButtons", "EDITBOX_TAG_BUTTONS", Int, Collection, Mapped, false, std::int64_t{0}},
        {"editor.tagButton1", "EDITBOX_TAG_BUTTON_VALUE1", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton2", "EDITBOX_TAG_BUTTON_VALUE2", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton3", "EDITBOX_TAG_BUTTON_VALUE3", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton4", "EDITBOX_TAG_BUTTON_VALUE4", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton5", "EDITBOX_TAG_BUTTON_VALUE5", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton6", "EDITBOX_TAG_BUTTON_VALUE6", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton7", "EDITBOX_TAG_BUTTON_VALUE7", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton8", "EDITBOX_TAG_BUTTON_VALUE8", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton9", "EDITBOX_TAG_BUTTON_VALUE9", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton10", "EDITBOX_TAG_BUTTON_VALUE10", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton11", "EDITBOX_TAG_BUTTON_VALUE11", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton12", "EDITBOX_TAG_BUTTON_VALUE12", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton13", "EDITBOX_TAG_BUTTON_VALUE13", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton14", "EDITBOX_TAG_BUTTON_VALUE14", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton15", "EDITBOX_TAG_BUTTON_VALUE15", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton16", "EDITBOX_TAG_BUTTON_VALUE16", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton17", "EDITBOX_TAG_BUTTON_VALUE17", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton18", "EDITBOX_TAG_BUTTON_VALUE18", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton19", "EDITBOX_TAG_BUTTON_VALUE19", String, Collection, Mapped, false, std::string()},
        {"editor.tagButton20", "EDITBOX_TAG_BUTTON_VALUE20", String, Collection, Mapped, false, std::string()},
        // One "name\tkeys\tmacro\tsha256" row per automation hotkey.
        {kAutomationHotkeysSetting, "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // Hotkeys.txt / AudioHotkeys.txt lines; unset: the defaults.
        {kHotkeysSetting, "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {kAudioHotkeysSetting, "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // A theme id: "light", "dark", "highContrastWhite", "highContrastBlack" or "plugin:<plugin id>/<theme id>".
        {"appearance.theme", "", String, Profile, Mapped, false, std::string("dark")},
        {"appearance.followSystem", "", Bool, Profile, Mapped, false, true},
        {"appearance.lightTheme", "", String, Profile, Mapped, false, std::string("light")},
        {"appearance.darkTheme", "", String, Profile, Mapped, false, std::string("dark")},
        {"appearance.highContrastLightTheme", "", String, Profile, Mapped, false, std::string("highContrastWhite")},
        {"appearance.highContrastDarkTheme", "", String, Profile, Mapped, false, std::string("highContrastBlack")},
        // "hikarisub" or "plugin:<plugin id>/<icon theme id>".
        {"appearance.iconTheme", "", String, Profile, Mapped, false, std::string("hikarisub")},
        // "<theme id>=<accent choice id>" rows.
        {"appearance.accents", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // "<theme id>/<role>=#RRGGBB" rows.
        {"appearance.colours", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // "system", "custom" or "auto" (the system's on tiling window managers).
        {"appearance.titleBar", "", String, Profile, Mapped, false, std::string("auto")},
        // "start" or "end": the first side bar's edge in reading order (ADR 0032).
        {"appearance.aiSideBar", "", String, Profile, Mapped, false, std::string("start")},
        // One "<id>\t<x>,<y>,<width>,<height>" row per dialog.
        {"workspace.dialogGeometry", "", StringList, Workspace, Mapped, false, std::vector<std::string>()},
        // One "<picker>\t<folder URL>" row per picker.
        {"workspace.pickerFolders", "", StringList, Workspace, Mapped, false, std::vector<std::string>()},
        {"statusBar.hiddenItems", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // One "<list>\t<project|mine>" row per tiered list: where New and Save as save.
        {"workspace.saveTiers", "", StringList, Workspace, Mapped, false, std::vector<std::string>()},
        {"workspace.settingsPage", "", String, Workspace, Mapped, false, std::string("general")},
        // "due" until Getting started is closed, then "done"; empty: a profile older than it.
        {"workspace.gettingStarted", "", String, Workspace, Mapped, false, std::string()},
        // The side bars changed last (side_bars.h JSON); empty: a profile older than them.
        {"workspace.sideBars", "", String, Workspace, Mapped, false, std::string()},
        {"home.recentTab", "", String, Workspace, Mapped, false, std::string("files")},
        {"home.whatsNewClosed", "", String, Profile, Mapped, false, std::string()},
        {"home.aiCardClosed", "", Bool, Profile, Mapped, false, false},
        {"notices.toasts", "", Bool, Profile, Mapped, false, true},
        {"notices.hiddenQuestions", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"styles.lastCatalog", "", String, Profile, Mapped, false, std::string()},
        // Windows only: 0 WASAPI, 1 DirectSound.
        {"audio.outputHostApi", "", Int, Profile, Mapped, false, std::int64_t{0}},
        // QAudioDevice::id (endpoint id on Windows, sink name on Linux); empty: the
        // system default. The name finds the device in PortAudio's list.
        {"audio.outputDevice", "", String, Profile, Mapped, false, std::string()},
        {"audio.outputDeviceName", "", String, Profile, Mapped, false, std::string()},
        {"audio.syncVideo", "", Bool, Profile, Mapped, false, true},
        // PortAudio output only: general playback keeps the file's channels.
        {"audio.playMono", "", Bool, Profile, Mapped, false, false},
        {"audio.defaultDuration", "", Int, Profile, Mapped, false, std::int64_t{5000}},
        {"audio.timingKeysEverywhere", "", Int, Profile, Mapped, false, std::int64_t{1}},
        // An AUDIO_HOTKEY symbol.
        {"audio.playAround", "", String, Profile, Mapped, false, std::string("AUDIO_PLAY_500MS_BEFORE")},
        // Controls the row shows: "playAround", the plays, "autoCommit", "nextCommit",
        // "goto", "sliders".
        {"audio.panelControls", "", StringList, Profile, Mapped, false, std::vector<std::string>{"playAround"}},
        {"explorer.exclude", "", StringList, Profile, Mapped, false, std::vector<std::string>{"*.lwi", "*.ffindex"}},
        {"explorer.allFiles", "", Bool, Profile, Mapped, false, false},
        {"explorer.groupByName", "", Bool, Profile, Mapped, false, false},
        // On: so|ma|t|ta; off: so|mat|ta.
        {"audio.karaokeDoubleConsonantApart", "", Bool, Profile, Mapped, false, false},
        // On: กิ|น; off: a Thai word is one syllable.
        {"audio.karaokeThaiClusters", "", Bool, Profile, Mapped, false, true},
        // Centiseconds.
        {"audio.karaokeKfThreshold", "", Int, Profile, Mapped, false, std::int64_t{100}},
        // speedPercent: 25, 33, 50, 75 or 100; tapLatency in ms.
        {"audio.speedPercent", "", Int, Profile, Mapped, false, std::int64_t{100}},
        {"audio.tapHold", "", Bool, Profile, Mapped, false, true},
        {"audio.tapLatency", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"audio.onsetSnap", "", Bool, Profile, Mapped, false, false},
        {"audio.kanjiTimerSuggest", "", Bool, Profile, Mapped, false, true},
        {"editor.softLineBreak", "", Bool, Profile, Mapped, false, false},
        {"editor.showAsItWas", "", Bool, Profile, Mapped, false, false},
        {"grid.splitFramesBakeAnimations", "", Bool, Profile, Mapped, false, true},
        {"grid.splitKaraokeKeepLayout", "", Bool, Profile, Mapped, false, false},
        {"grid.alignToVideoFrame", "", Bool, Profile, Mapped, false, false},
        // core::column Tags bits, kept apart from the legacy column choices.
        {"grid.copyColumnTags", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.pasteColumnTags", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"grid.columnTagNames", "", String, Profile, Mapped, false, std::string()},
        {"editing.cycleValues.blur", "", String, Profile, Mapped, false, cycleDefaults(position::CycleTag::Blur)},
        {"editing.cycleValues.bord", "", String, Profile, Mapped, false, cycleDefaults(position::CycleTag::Bord)},
        {"editing.cycleValues.shad", "", String, Profile, Mapped, false, cycleDefaults(position::CycleTag::Shad)},
        {"editing.cycleValues.alpha", "", String, Profile, Mapped, false, cycleDefaults(position::CycleTag::Alpha)},
        {"editing.cycleValues.an", "", String, Profile, Mapped, false, cycleDefaults(position::CycleTag::An)},
        {"editing.cycleValues.fsp", "", String, Profile, Mapped, false, cycleDefaults(position::CycleTag::Fsp)},
        // usageDataId: random, made at the first send, cleared when usage data is turned off.
        {"privacy.usageData", "", Bool, Profile, Mapped, false, true},
        {"privacy.usageDataId", "", String, Profile, Mapped, false, std::string()},
        {"privacy.alwaysSendCrashReports", "", Bool, Profile, Mapped, false, false},
        {"privacy.discordPresence", "", Bool, Profile, Mapped, false, false},
        {"privacy.discordFileName", "", Bool, Profile, Mapped, false, false},
        {"privacy.discordMode", "", Bool, Profile, Mapped, false, true},
        {"privacy.discordModeIcon", "", Bool, Profile, Mapped, false, true},
        {"privacy.discordProjectName", "", Bool, Profile, Mapped, false, false},
        {"privacy.discordActivities", "", StringList, Profile, Mapped, false,
         std::vector<std::string>{"watching", "effects", "styling", "spelling", "reviewing", "exporting"}},
        {"privacy.discordText", "", String, Profile, Mapped, false, std::string("standard")},
        {"privacy.discordDetails", "", String, Profile, Mapped, false, std::string()},
        {"privacy.discordState", "", String, Profile, Mapped, false, std::string()},
        {"privacy.discordPlugin", "", String, Profile, Mapped, false, std::string()},
        {"privacy.discordTime", "", String, Profile, Mapped, false, std::string("started")},
        {"privacy.discordIdle", "", String, Profile, Mapped, false, std::string("idle")},
        {"privacy.discordIdleMinutes", "", Int, Profile, Mapped, false, std::int64_t{10}},
        {"privacy.discordIdleBackground", "", Bool, Profile, Mapped, false, false},
        {"privacy.discordGetButton", "", Bool, Profile, Mapped, false, true},
        {"privacy.discordLink", "", Bool, Profile, Mapped, false, false},
        {"privacy.discordLinkLabel", "", String, Profile, Mapped, false, std::string()},
        {"privacy.discordLinkUrl", "", String, Profile, Mapped, false, std::string()},
        {"privacy.discordProject", "", String, Profile, Mapped, false, std::string("yours")},
        {"privacy.discordShow", "", String, Profile, Mapped, false, std::string()},
        // The star prompt's counters: lastDay is an ISO date, snoozedUntil seconds since the epoch.
        {"starPrompt.days", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"starPrompt.lastDay", "", String, Profile, Mapped, false, std::string()},
        {"starPrompt.editingSeconds", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"starPrompt.shown", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"starPrompt.snoozedUntil", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"starPrompt.starred", "", Bool, Profile, Mapped, false, false},
        {"audio.kanjiTimerMulti", "", Bool, Profile, Mapped, false, false},
        {"audio.kanjiTimerFurigana", "", Bool, Profile, Mapped, false, false},
        // Windows only: 0 the built-in player, 1 the DirectShow adapter; never a fallback.
        {"video.playbackPlayer", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.alignTolerance", "", Int, Profile, Mapped, false, std::int64_t{20}},
        // "<ms since the epoch> <path>" per entry of recent.subtitles.
        {"recent.subtitlesOpened", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"recent.projects", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // "<ms since the epoch> <path>" per entry of recent.projects.
        {"recent.projectsOpened", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"recent.timecodes", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"updater.autoInstall", "", Bool, Profile, Mapped, false, true},
        {"plugins.checkUpdates", "", Bool, Profile, Mapped, false, true},
        {"plugins.autoUpdate", "", Bool, Profile, Mapped, false, true},
        // Without a "v"; empty: none.
        {"updater.skippedVersion", "", String, Profile, Mapped, false, std::string()},
        {"shiftTimes.presets", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"shiftTimes.preset", "", String, Profile, Mapped, false, std::string()},
        {"postprocessor.presets", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"postprocessor.preset", "", String, Profile, Mapped, false, std::string()},
        {"postprocessor.timingPreset", "", String, Profile, Mapped, false, std::string()},
        {"export.recipes", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"postprocessor.whichLines", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"postprocessor.styles", "", String, Profile, Mapped, false, std::string()},
        {"qcNotes.hideDone", "", Bool, Profile, Mapped, false, false},
        {"qcNotes.lastSection", "", String, Profile, Mapped, false, std::string("General")},
        {"tracking.motionOptions", "", String, Profile, Mapped, false, std::string()},
        {"tracking.extendOptions", "", String, Profile, Mapped, false, std::string()},
        {"typesetting.layerOptions", "", String, Profile, Mapped, false, std::string()},
        // JSON: {"gapOn", "gap", "lastLine"}, the Import lyrics end-time choices.
        {"lyrics.importOptions", "", String, Profile, Mapped, false, std::string()},
        {"textImport.options", "", String, Profile, Mapped, false, std::string()},
        {"tags.removeOptions", "", String, Profile, Mapped, false, std::string()},
        {"grid.splitEvery", "", String, Profile, Mapped, false, std::string()},
        {"automation.scriptResolutionFromVideo", "", Bool, Profile, Mapped, false, false},
        {"automation.runLogTimes", "", Bool, Profile, Mapped, false, false},
        {"automation.disabledAutoload", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"grid.autoHideColumns", "", Bool, Profile, Mapped, false, true},
        {"grid.columnWidths", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"grid.foldGenerated", "", Bool, Profile, Mapped, false, false},
        {"grid.markCurrentFrame", "", Bool, Profile, Mapped, false, true},
        {"grid.cpsWarning", "", Int, Profile, Mapped, false, std::int64_t{15}},
        {"grid.cpsError", "", Int, Profile, Mapped, false, std::int64_t{30}},
        {"grid.lineLength", "", Int, Profile, Mapped, false, std::int64_t{43}},
        {"grid.maxLines", "", Int, Profile, Mapped, false, std::int64_t{2}},
        {"problems.reading", "", Bool, Profile, Mapped, false, true},
        // Setting ids the Karaoke layout turned on and nobody changed since.
        {"workspace.karaokeTurnedOn", "", StringList, Workspace, Mapped, false, std::vector<std::string>()},
        {"editor.hideTags", "", Bool, Profile, Mapped, false, false},
        // 0 Auto, 1 Always, 2 Never.
        {"video.fullscreenBar", "", Int, Profile, Mapped, false, std::int64_t{0}},
        // 0 below the picture (letterbox), 1 over it.
        {"video.fullscreenBarPosition", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.fullscreenHidePointer", "", Bool, Profile, Mapped, false, true},
        {"video.fullscreenOverlays", "", Bool, Profile, Mapped, false, true},
        // 0 Simple, 1 Typesetting.
        {"video.fullscreenOpensIn", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"subtitles.layoutInFile", "", Bool, Profile, Mapped, false, true},
        {"video.renderCost", "", Bool, Profile, Mapped, false, false},
        // visual::ZoomModel and visual::ScrollAction values.
        {"video.zoomModel", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.scrollAction", "", Int, Profile, Mapped, false, std::int64_t{4}},
        {"video.ctrlScrollAction", "", Int, Profile, Mapped, false, std::int64_t{0}},
        {"video.shiftScrollAction", "", Int, Profile, Mapped, false, std::int64_t{2}},
        // 0 video resolution, 1 screen size (libass only).
        {"video.previewSubtitlesAt", "", Int, Profile, Mapped, false, std::int64_t{0}},
        // dialogAnswers: one "<key>\t<JSON>" row per dialog, last used first, at most 200.
        {"automation.fillLastAnswers", "", Bool, Profile, Mapped, false, false},
        {"automation.dialogAnswers", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"automation.dialogPresets", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // "karaOK" or "stock" (Aegisub 3.2.2): the format "Export as template lines" last wrote.
        {"nodeEffects.exportFormat", "", String, Profile, Mapped, false, std::string("karaOK")},
        // 0 off, 1 English (US), 2 (UK), 3 (Canada), 4 (Australia).
        {"grammar.language", "", Int, Profile, Mapped, false, std::int64_t{0}},
        // Native absolute folders whose scripts and Projects HikariSub trusts, subfolders included.
        {"trust.folders", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"ai.mcp.server", "", Bool, Profile, Mapped, false, false},
        {"ai.mcp.http", "", Bool, Profile, Mapped, false, false},
        {"ai.mcp.skills", "", Bool, Profile, Mapped, false, false},
        // servers: one McpServerEntry JSON object per row; their secrets are in the keychain.
        {"ai.mcp.servers", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // pluginServers: the plugin servers the user turned on, one {id, plugin, trusted, approved} object per row.
        {"ai.mcp.pluginServers", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"ai.exclude", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"ai.off", "", Bool, Profile, Mapped, false, true},
        {"ai.autoUpdate", "", Bool, Profile, Mapped, false, true},
        {"ai.promptCaching", "", Bool, Profile, Mapped, false, true},
        {"ai.webSearch", "", Bool, Profile, Mapped, false, true},
        {"ai.searchService", "", String, Profile, Mapped, false, std::string()},
        {"ai.agent.mode", "", String, Profile, Mapped, false, std::string("auto")},
        {"ai.agent.threadCapCents", "", Int, Profile, Mapped, false, std::int64_t{200}},
        {"ai.agent.dailyCapCents", "", Int, Profile, Mapped, false, std::int64_t{1000}},
        {"ai.agent.costMeter", "", Bool, Profile, Mapped, false, true},
        {"ai.agent.autoCompact", "", Bool, Profile, Mapped, false, true},
        {"ai.agent.fullAccessWarned", "", Bool, Profile, Mapped, false, false},
        {"ai.agent.models", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"ai.models.recent", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        // actions: one {"name", "instruction", "role", "ask"} JSON object per row.
        {"ai.agents.custom", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"ai.inline.actions", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"ai.inline.translateTo", "", String, Profile, Mapped, false, std::string("English")},
        {"translation.glossary", "", String, Profile, Mapped, false, std::string()},
        {"translation.translator", "", String, Profile, Mapped, false, std::string()},
        {"translation.reviewer", "", String, Profile, Mapped, false, std::string()},
        {"translation.sourceLanguage", "", String, Profile, Mapped, false, std::string()},
        {"translation.targetLanguage", "", String, Profile, Mapped, false, std::string()},
        {"ai.inline.contextLines", "", Int, Profile, Mapped, false, std::int64_t{2}},
        {"ai.inline.recentInstructions", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"plugins.network", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.properNouns", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.initialisms", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.closedCompounds", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.phraseCorrections", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.capitalizationAndCase", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.punctuationAndSpacing", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.numbersAndUnits", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.pronounsAndPossession", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.compoundsAndHyphenation", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.spellingAndOrthography", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.styleAndRedundancy", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.grammarAndAgreement", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.wordChoiceAndUsage", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.regionalismsAndDialect", "", Bool, Profile, Mapped, false, true},
        {"grammar.group.miscellaneous", "", Bool, Profile, Mapped, false, true},
        // One "<document file>\t<JSON>" row per document, last used first, at most 100; "" holds the last export.
        {"export.choices", "", StringList, Profile, Mapped, false, std::vector<std::string>()},
        {"export.format", "", String, Profile, Mapped, false, std::string()},
        // Percent of HikariSub legacy's size.
        {"video.handleSize", "", Int, Profile, Mapped, false, std::int64_t{100}},
        // The Freehand mode's Smoothing, 0 to 100.
        {"video.vectorClipSmoothing", "", Int, Profile, Mapped, false, std::int64_t{45}},
        {"video.drawingSmoothing", "", Int, Profile, Mapped, false, std::int64_t{45}},
        // application::VideoPropertyAction values.
        {"video.missingMatrix", "", Int, Profile, Mapped, false, std::int64_t{1}},
        {"video.matrixMismatch", "", Int, Profile, Mapped, false, std::int64_t{1}},
        {"video.missingLayoutRes", "", Int, Profile, Mapped, false, std::int64_t{1}},
        // application::LayoutResMismatch values.
        {"video.layoutResMismatch", "", Int, Profile, Mapped, false, std::int64_t{1}},
        {"video.untaggedMatrixWarning", "", Bool, Profile, Mapped, false, true},
        {"video.hdrWarning", "", Bool, Profile, Mapped, false, true},
        {"autosave.intervalSeconds", "", Int, Profile, Mapped, false, std::int64_t{20}},
        {"autosave.savedCopies", "", Int, Profile, Mapped, false, std::int64_t{3}},
    });
    return table;
}

std::optional<std::int64_t> parseInteger(std::string_view text)
{
    while (!text.empty() && (text.front() == ' ' || text.front() == '\t'))
        text.remove_prefix(1);
    while (!text.empty() && (text.back() == ' ' || text.back() == '\t'))
        text.remove_suffix(1);
    if (!text.empty() && text.front() == '+')
        text.remove_prefix(1);
    std::int64_t out = 0;
    const auto [end, error] = std::from_chars(text.data(), text.data() + text.size(), out);
    if (error != std::errc() || end != text.data() + text.size())
        return std::nullopt;
    return out;
}

}

std::optional<std::uint32_t> parseSettingColour(std::string_view text)
{
    if ((text.size() != 7 && text.size() != 9) || text.front() != '#')
        return std::nullopt;
    std::uint32_t rgba = 0;
    for (const char c : text.substr(1)) {
        int digit = 0;
        if (c >= '0' && c <= '9')
            digit = c - '0';
        else if (c >= 'a' && c <= 'f')
            digit = c - 'a' + 10;
        else if (c >= 'A' && c <= 'F')
            digit = c - 'A' + 10;
        else
            return std::nullopt;
        rgba = rgba << 4 | std::uint32_t(digit);
    }
    if (text.size() == 7)
        return 0xFF000000u | rgba;
    return (rgba & 0xFFu) << 24 | rgba >> 8; // #RRGGBBAA
}

std::span<const RenamedSetting> renamedSettings()
{
    static constexpr RenamedSetting renamed[] = {{"automation.trustedFolders", "trust.folders"}};
    return renamed;
}

std::span<const FoldedSetting> foldedSettings()
{
    static constexpr FoldedSetting folded[] = {
        {"appearance.lightAccent", "appearance.accents", "light"},
        {"appearance.darkAccent", "appearance.accents", "dark"},
        {"appearance.highContrastWhite.accent", "appearance.colours", "highContrastWhite/accent"},
        {"appearance.highContrastWhite.text", "appearance.colours", "highContrastWhite/text"},
        {"appearance.highContrastWhite.border", "appearance.colours", "highContrastWhite/line"},
        {"appearance.highContrastBlack.accent", "appearance.colours", "highContrastBlack/accent"},
        {"appearance.highContrastBlack.text", "appearance.colours", "highContrastBlack/text"},
        {"appearance.highContrastBlack.border", "appearance.colours", "highContrastBlack/line"},
    };
    return folded;
}

std::vector<std::string> foldInto(std::vector<std::string> list, const FoldedSetting &folded, std::string_view value)
{
    const std::string key = std::string(folded.entryKey) + '=';
    if (!value.empty() && std::ranges::none_of(list, [&key](const std::string &e) { return e.starts_with(key); }))
        list.push_back(key + std::string(value));
    return list;
}

std::span<const std::string_view> retiredSettings()
{
    static const std::string_view ids[] = {
        "audio.spectrumBackground", "audio.spectrumEcho", "audio.spectrumInner",
        "icons.light.normal", "icons.light.accent", "icons.light.active", "icons.light.disabled",
        "icons.dark.normal", "icons.dark.accent", "icons.dark.active", "icons.dark.disabled",
        "icons.highContrast.normal", "icons.highContrast.accent", "icons.highContrast.active",
        "icons.highContrast.disabled", "workspace.editorOn"};
    return ids;
}

std::span<const std::string_view> unreadSettings()
{
    static const std::string_view ids[] = {
        "audio.grabTimesOnSelect", "workspace.audioBoxHeight", "automation.loadingMethod",
        "automation.oldScriptsCompatibility", "grid.autoSelectLinesFromLastTab", "convert.showSettings", "grid.font",
        "grid.fontSize", "grid.loadSortedSubs", "grid.dontCenterActiveLine", "shiftTimes.changeValuesWithTab",
        "workspace.shiftTimesOn", "workspace.styleManagerPosition", "workspace.styleManagerDetachEditWindow",
        "textEditor.fontSize", "textEditor.hideStatusBar", "textEditor.changeQuotes", "toolbar.actions",
        "toolbar.alignment", "video.index", "workspace.videoWindowSize", "workspace.windowMaximized",
        "workspace.windowPosition", "workspace.windowSize", "workspace.monitorPosition", "workspace.monitorSize"};
    return ids;
}

GridTagsMode gridTagsModeOfHideTags(bool hideTags, const std::optional<std::string> &swapCharacter)
{
    if (!hideTags)
        return GridTagsMode::Show;
    return swapCharacter && swapCharacter->empty() ? GridTagsMode::Hide : GridTagsMode::ReplaceWithSymbol;
}

void setInstalledVersion(std::string_view version)
{
    auto &all = definitions();
    std::ranges::find(all, "updater.checkForStable", &SettingDefinition::id)->defaultValue = !isPrereleaseTag(version);
}

std::span<const SettingDefinition> settingDefinitions()
{
    return definitions();
}

const SettingDefinition *findSetting(std::string_view id)
{
    const auto &all = definitions();
    const auto it = std::ranges::find(all, id, &SettingDefinition::id);
    return it == all.end() ? nullptr : &*it;
}

const SettingDefinition *findLegacySetting(std::string_view legacyKey)
{
    if (legacyKey.empty())
        return nullptr;
    const auto &all = definitions();
    const auto it = std::ranges::find(all, legacyKey, &SettingDefinition::legacyKey);
    return it == all.end() ? nullptr : &*it;
}

std::string_view scopeName(SettingScope scope)
{
    switch (scope) {
    case Profile:
        return "profile";
    case Collection:
        return "collections";
    case Workspace:
        return "workspace";
    }
    return "profile";
}

SettingValue convertSetting(const SettingValue &value, SettingType type)
{
    return std::visit(
        [type](const auto &v) -> SettingValue {
            using T = std::decay_t<decltype(v)>;
            switch (type) {
            case Bool:
                if constexpr (std::is_same_v<T, bool>)
                    return v;
                else if constexpr (std::is_same_v<T, std::int64_t>)
                    return v != 0;
                else if constexpr (std::is_same_v<T, std::string>) {
                    // as QVariant::toBool: anything but "", "0" and "false"
                    std::string lower = v;
                    std::ranges::transform(lower, lower.begin(), [](unsigned char c) { return char(std::tolower(c)); });
                    return !(lower.empty() || lower == "0" || lower == "false");
                } else
                    return v.size() == 1 && std::get<bool>(convertSetting(v.front(), Bool));
            case Int:
                if constexpr (std::is_same_v<T, bool>)
                    return std::int64_t(v ? 1 : 0);
                else if constexpr (std::is_same_v<T, std::int64_t>)
                    return v;
                else if constexpr (std::is_same_v<T, std::string>)
                    return parseInteger(v).value_or(0);
                else
                    return v.size() == 1 ? parseInteger(v.front()).value_or(0) : std::int64_t(0);
            case String:
                if constexpr (std::is_same_v<T, bool>)
                    return std::string(v ? "true" : "false");
                else if constexpr (std::is_same_v<T, std::int64_t>)
                    return std::to_string(v);
                else if constexpr (std::is_same_v<T, std::string>)
                    return v;
                else {
                    // as QVariant::toString: a list of one gives it, else empty
                    return v.size() == 1 ? v.front() : std::string();
                }
            case StringList:
                if constexpr (std::is_same_v<T, std::vector<std::string>>)
                    return v;
                else if constexpr (std::is_same_v<T, std::string>)
                    return std::vector<std::string>{v};
                else if constexpr (std::is_same_v<T, bool>)
                    return std::vector<std::string>{v ? "true" : "false"};
                else
                    return std::vector<std::string>{std::to_string(v)};
            }
            return v;
        },
        value);
}

bool projectMaySet(const SettingDefinition &setting, bool trusted)
{
    return setting.projectable && (trusted || !setting.widens);
}

void LayeredSettingsStorage::setProject(std::shared_ptr<const SettingsStorage> project, bool trusted)
{
    m_project = std::move(project);
    m_trusted = trusted;
}

bool LayeredSettingsStorage::fromProject(const SettingDefinition &setting) const
{
    return m_project && projectMaySet(setting, m_trusted) && m_project->read(setting).has_value();
}

bool LayeredSettingsStorage::waitsForTrust(const SettingDefinition &setting) const
{
    return m_project && setting.projectable && !projectMaySet(setting, m_trusted) && m_project->read(setting).has_value();
}

std::optional<SettingValue> LayeredSettingsStorage::read(const SettingDefinition &setting) const
{
    if (m_project && projectMaySet(setting, m_trusted))
        if (auto value = m_project->read(setting))
            return value;
    return m_user.read(setting);
}

void LayeredSettingsStorage::write(const SettingDefinition &setting, const SettingValue &value)
{
    m_user.write(setting, value);
}

void LayeredSettingsStorage::remove(const SettingDefinition &setting)
{
    m_user.remove(setting);
}

std::optional<SettingValue> MemorySettingsStorage::read(const SettingDefinition &setting) const
{
    const auto it = m_values.find(setting.id);
    if (it == m_values.end())
        return std::nullopt;
    return convertSetting(it->second, setting.type);
}

void MemorySettingsStorage::write(const SettingDefinition &setting, const SettingValue &value)
{
    m_values.insert_or_assign(std::string(setting.id), value);
}

void MemorySettingsStorage::remove(const SettingDefinition &setting)
{
    if (const auto it = m_values.find(setting.id); it != m_values.end())
        m_values.erase(it);
}

SettingValue storedValue(const SettingDefinition &setting, SettingValue value)
{
    // HikariSub legacy's old default (Polish "preview").
    if (setting.id == "styles.previewText" && value == SettingValue(utf8(u8"Podgląd")))
        return setting.defaultValue;
    return value;
}

SettingValue Settings::value(std::string_view id) const
{
    const auto *setting = findSetting(id);
    if (!setting)
        return false;
    if (setting->disposition != Excluded)
        if (auto stored = m_storage.read(*setting))
            return storedValue(*setting, convertSetting(*stored, setting->type));
    return setting->defaultValue;
}

bool Settings::boolean(std::string_view id) const
{
    return std::get<bool>(convertSetting(value(id), Bool));
}

std::int64_t Settings::integer(std::string_view id) const
{
    return std::get<std::int64_t>(convertSetting(value(id), Int));
}

std::string Settings::text(std::string_view id) const
{
    return std::get<std::string>(convertSetting(value(id), String));
}

std::vector<std::string> Settings::list(std::string_view id) const
{
    return std::get<std::vector<std::string>>(convertSetting(value(id), StringList));
}

bool Settings::isSet(std::string_view id) const
{
    const auto *setting = findSetting(id);
    return setting && setting->disposition != Excluded && m_storage.read(*setting).has_value();
}

bool Settings::set(std::string_view id, const SettingValue &value)
{
    const auto *setting = findSetting(id);
    if (!setting || setting->disposition == Excluded)
        return false;
    const SettingValue typed = convertSetting(value, setting->type);
    const SettingValue before = this->value(id);
    m_storage.write(*setting, typed);
    if (before != typed && m_observer)
        m_observer(*setting);
    return true;
}

void Settings::reset(std::string_view id)
{
    const auto *setting = findSetting(id);
    if (!setting || setting->disposition == Excluded)
        return;
    const SettingValue before = value(id);
    m_storage.remove(*setting);
    if (before != setting->defaultValue && m_observer)
        m_observer(*setting);
}

void Settings::resetAll()
{
    for (const auto &setting : definitions())
        reset(setting.id);
}

std::span<const InterimKey> interimKeys()
{
    static constexpr InterimKey keys[] = {
        {"SelectLines/Options", "selectLines.options"},
        {"SelectLines/Recent", "selectLines.recentSelections"},
        {"Subtitles/SaveWithVideoName", "subtitles.saveWithVideoName"},
        {"Video/DontAskForBadResolution", "video.dontAskForBadResolution"},
        {"Convert/fps", "convert.fps"},
        {"Convert/fpsFromVideo", "convert.fpsFromVideo"},
        {"Convert/style", "convert.style"},
        {"Convert/styleCatalog", "convert.styleCatalog"},
        {"Convert/newEndTimes", "convert.newEndTimes"},
        {"Convert/timePerCharacter", "convert.timePerCharacter"},
        {"Convert/prefix", "convert.assTagsToInsertInLine"},
        {"Convert/resolutionWidth", "convert.resolutionWidth"},
        {"Convert/resolutionHeight", "convert.resolutionHeight"},
        {"Updates/AutoCheck", "updater.autoCheck"},
        {"Updates/StableOnly", "updater.checkForStable"},
        {"Updates/NextCheck", "updater.nextCheck"},
        {"ShiftTimes/timeMs", "shiftTimes.time"},
        {"ShiftTimes/frames", "shiftTimes.displayFrames"},
        {"ShiftTimes/whichLines", "shiftTimes.whichLines"},
        {"ShiftTimes/whichTimes", "shiftTimes.whichTimes"},
        {"ShiftTimes/correctEndTimes", "shiftTimes.correctEndTimes"},
        {"ShiftTimes/styles", "shiftTimes.styles"},
        {"ShiftTimes/postprocessor", "postprocessor.on"},
        {"ShiftTimes/leadIn", "postprocessor.leadIn"},
        {"ShiftTimes/leadOut", "postprocessor.leadOut"},
        {"ShiftTimes/thresholdStart", "postprocessor.thresholdStart"},
        {"ShiftTimes/thresholdEnd", "postprocessor.thresholdEnd"},
        {"ShiftTimes/keyframeBeforeStart", "postprocessor.keyframeBeforeStart"},
        {"ShiftTimes/keyframeAfterStart", "postprocessor.keyframeAfterStart"},
        {"ShiftTimes/keyframeBeforeEnd", "postprocessor.keyframeBeforeEnd"},
        {"ShiftTimes/keyframeAfterEnd", "postprocessor.keyframeAfterEnd"},
        {"ShiftTimes/Profiles", "shiftTimes.profiles"},
        {"ColorPicker/Recent", "colourPicker.recentColours"},
        {"ScriptInfo/LinkResolutions", "scriptProperties.linkResolutions"},
        {"Grid/FilterBy", "grid.filterBy"},
        {"Grid/FilterStyles", "grid.filterStyles"},
        {"Grid/FilterInverted", "grid.filterInverted"},
        {"Grid/AddToFilter", "grid.addToFilter"},
        {"Grid/FilterAfterLoad", "grid.filterAfterLoad"},
        {"Grid/IgnoreFiltering", "grid.ignoreFiltering"},
        {"Grid/HiddenColumns", "grid.hideColumns"},
        {"Grid/CopyColumns", "grid.copyColumns"},
        {"Grid/PasteColumns", "grid.pasteColumns"},
        {"Editor/TagButtons", "editor.tagButtons"},
        {"Editor/TagButton1", "editor.tagButton1"},
        {"Editor/TagButton2", "editor.tagButton2"},
        {"Editor/TagButton3", "editor.tagButton3"},
        {"Editor/TagButton4", "editor.tagButton4"},
        {"Editor/TagButton5", "editor.tagButton5"},
        {"Editor/TagButton6", "editor.tagButton6"},
        {"Editor/TagButton7", "editor.tagButton7"},
        {"Editor/TagButton8", "editor.tagButton8"},
        {"Editor/TagButton9", "editor.tagButton9"},
        {"Editor/TagButton10", "editor.tagButton10"},
        {"Editor/TagButton11", "editor.tagButton11"},
        {"Editor/TagButton12", "editor.tagButton12"},
        {"Editor/TagButton13", "editor.tagButton13"},
        {"Editor/TagButton14", "editor.tagButton14"},
        {"Editor/TagButton15", "editor.tagButton15"},
        {"Editor/TagButton16", "editor.tagButton16"},
        {"Editor/TagButton17", "editor.tagButton17"},
        {"Editor/TagButton18", "editor.tagButton18"},
        {"Editor/TagButton19", "editor.tagButton19"},
        {"Editor/TagButton20", "editor.tagButton20"},
        {"Recent/Subtitles", "recent.subtitles"},
        {"Recovery/Capacity", "autosave.maxFiles"},
    };
    return keys;
}

std::span<const InterimBit> interimShiftOptionBits()
{
    static constexpr InterimBit bits[] = {
        {"ShiftTimes/forward", 1},          {"ShiftTimes/fromStartTime", 2}, {"ShiftTimes/moveToVideoTime", 4},
        {"ShiftTimes/moveToAudioTime", 8}, {"ShiftTimes/byFrames", 16},    {"ShiftTimes/tagTimes", 32},
    };
    return bits;
}

}
