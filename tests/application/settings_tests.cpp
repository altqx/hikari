#include "hikari/application/settings.h"
#include "hikari/application/update_check.h"

#include <gtest/gtest.h>

#include <cctype>
#include <map>
#include <set>
#include <string>
#include <vector>

using namespace hikari::application;

namespace {

const char *const kLegacyOrder[] = {
    "AUDIO_AUTO_COMMIT", "AUDIO_AUTO_FOCUS", "AUDIO_AUTO_SCROLL", "AUDIO_CACHE_FILES_LIMIT", "AUDIO_DELAY",
    "AUDIO_DONT_PLAY_WHEN_LINE_CHANGES", "AUDIO_DRAW_KEYFRAMES", "AUDIO_DRAW_SECONDARY_LINES",
    "AUDIO_DRAW_SELECTION_BACKGROUND", "AUDIO_DRAW_TIME_CURSOR", "AUDIO_DRAW_VIDEO_POSITION",
    "AUDIO_GRAB_TIMES_ON_SELECT", "AUDIO_HORIZONTAL_ZOOM", "AUDIO_INACTIVE_LINES_DISPLAY_MODE", "AUDIO_KARAOKE",
    "AUDIO_KARAOKE_MOVE_ON_CLICK", "AUDIO_KARAOKE_SPLIT_MODE", "AUDIO_LEAD_IN_VALUE", "AUDIO_LEAD_OUT_VALUE",
    "AUDIO_LINE_BOUNDARIES_THICKNESS", "AUDIO_LINK", "AUDIO_LOCK_SCROLL_ON_CURSOR", "AUDIO_MARK_PLAY_TIME",
    "AUDIO_MERGE_EVERY_N_WITH_SYLLABLE", "AUDIO_NEXT_LINE_ON_COMMIT", "AUDIO_RAM_CACHE", "AUDIO_SNAP_TO_KEYFRAMES",
    "AUDIO_SNAP_TO_OTHER_LINES", "AUDIO_SPECTRUM_ON", "AUDIO_SPECTRUM_NON_LINEAR_ON", "AUDIO_START_DRAG_SENSITIVITY",
    "AUDIO_VERTICAL_ZOOM", "AUDIO_VOLUME", "AUDIO_WHEEL_DEFAULT_TO_ZOOM",
};

const std::map<std::string, SettingValue> kExplicitDefaults{
    {"AUDIO_BOX_HEIGHT", std::int64_t{170}},
    {"SHIFT_TIMES_TIME", std::int64_t{2000}},
    {"SHIFT_TIMES_WHICH_LINES", std::int64_t{0}},
    {"CONVERT_RESOLUTION_WIDTH", std::string("1280")},
    {"CONVERT_RESOLUTION_HEIGHT", std::string("720")},
    {"CONVERT_FPS", std::string("23.976")},
    {"CONVERT_STYLE", std::string("Default")},
    {"CONVERT_STYLE_CATALOG", std::string("Default")},
    {"DICTIONARY_LANGUAGE", std::string("en_US")},
    {"SPELLCHECKER_ON", true},
    {"STYLE_EDIT_FILTER_TEXT", std::string(reinterpret_cast<const char *>(u8"ĄĆĘŁŃÓŚŹŻąćęłńóśźż"))},
    {"FFMS2_VIDEO_SEEKING", std::int64_t{2}},
    {"SHIFT_TIMES_BY_TIME", false},
    {"GRID_FONT", std::string("Tahoma")},
    {"GRID_FONT_SIZE", std::int64_t{10}},
    {"PROGRAM_FONT", std::string("Tahoma")},
    {"PROGRAM_FONT_SIZE", std::int64_t{10}},
    {"GRID_SAVE_AFTER_CHARACTER_COUNT", std::int64_t{1}},
    {"GRID_TAGS_SWAP_CHARACTER", std::string(reinterpret_cast<const char *>(u8"☀"))},
    {"SHIFT_TIMES_MOVE_FORWARD", true},
    {"CONVERT_NEW_END_TIMES", false},
    {"GRID_INSERT_START_OFFSET", std::int64_t{0}},
    {"GRID_INSERT_END_OFFSET", std::int64_t{0}},
    {"VIDEO_PLAY_AFTER_SELECTION", std::int64_t{0}},
    {"STYLE_PREVIEW_TEXT", std::string(reinterpret_cast<const char *>(u8"Podgląd"))},
    {"PROGRAM_THEME", std::string("DarkSentro")},
    {"EDITOR_ON", true},
    {"CONVERT_SHOW_SETTINGS", false},
    {"SHIFT_TIMES_ON", true},
    {"SHIFT_TIMES_WHICH_TIMES", std::int64_t{0}},
    {"SHIFT_TIMES_STYLES", std::string()},
    {"CONVERT_TIME_PER_CHARACTER", std::int64_t{110}},
    {"VIDEO_INDEX", true},
    {"VIDEO_GPU_CONVERSION", true},
    {"VIDEO_PROGRESS_BAR", true},
    {"VIDEO_WINDOW_SIZE", std::string("500,350")},
    {"WINDOW_SIZE", std::string("1000,700")},
    {"AUTOMATION_TRACE_LEVEL", std::int64_t{3}},
    {"AUTOSAVE_MAX_FILES", std::int64_t{3}},
    {"GRID_CHANGE_ACTIVE_ON_SELECTION", true},
    {"UPDATER_CHECK_FOR_STABLE", true},
    {"AUDIO_AUTO_COMMIT", true},
    {"AUDIO_AUTO_FOCUS", true},
    {"AUDIO_AUTO_SCROLL", true},
    {"AUDIO_CACHE_FILES_LIMIT", std::int64_t{10}},
    {"AUDIO_DELAY", std::int64_t{0}},
    {"AUDIO_DRAW_TIME_CURSOR", true},
    {"AUDIO_DRAW_KEYFRAMES", true},
    {"AUDIO_DRAW_SECONDARY_LINES", true},
    {"AUDIO_DRAW_SELECTION_BACKGROUND", true},
    {"AUDIO_DRAW_VIDEO_POSITION", true},
    {"AUDIO_GRAB_TIMES_ON_SELECT", true},
    {"AUDIO_HORIZONTAL_ZOOM", std::int64_t{50}},
    {"AUDIO_INACTIVE_LINES_DISPLAY_MODE", std::int64_t{1}},
    {"AUDIO_KARAOKE", false},
    {"AUDIO_KARAOKE_SPLIT_MODE", true},
    {"AUDIO_LEAD_IN_VALUE", std::int64_t{200}},
    {"AUDIO_LEAD_OUT_VALUE", std::int64_t{300}},
    {"AUDIO_LINE_BOUNDARIES_THICKNESS", std::int64_t{2}},
    {"AUDIO_LINK", false},
    {"AUDIO_LOCK_SCROLL_ON_CURSOR", false},
    {"AUDIO_MARK_PLAY_TIME", std::int64_t{1000}},
    {"AUDIO_NEXT_LINE_ON_COMMIT", true},
    {"AUDIO_RAM_CACHE", false},
    {"AUDIO_SNAP_TO_KEYFRAMES", false},
    {"AUDIO_SNAP_TO_OTHER_LINES", false},
    {"AUDIO_SPECTRUM_ON", false},
    {"AUDIO_START_DRAG_SENSITIVITY", std::int64_t{6}},
    {"AUDIO_VERTICAL_ZOOM", std::int64_t{50}},
    {"AUDIO_VOLUME", std::int64_t{50}},
    {"AUDIO_WHEEL_DEFAULT_TO_ZOOM", false},
};

SettingValue emptyOf(SettingType type)
{
    switch (type) {
    case SettingType::Bool:
        return false;
    case SettingType::Int:
        return std::int64_t{0};
    case SettingType::String:
        return std::string();
    case SettingType::StringList:
        return std::vector<std::string>();
    }
    return false;
}

SettingValue sampleFor(const SettingDefinition &setting)
{
    switch (setting.type) {
    case SettingType::Bool:
        return !std::get<bool>(setting.defaultValue);
    case SettingType::Int:
        return std::get<std::int64_t>(setting.defaultValue) + 7;
    case SettingType::String:
        return std::get<std::string>(setting.defaultValue) + reinterpret_cast<const char *>(u8"ż;x");
    case SettingType::StringList:
        return std::vector<std::string>{"a, b", "", "c"};
    }
    return false;
}

}

TEST(SettingsRegistry, EveryLegacyOptionHasAStableId)
{
    std::set<std::string_view> ids, legacy;
    std::size_t legacyCount = 0;
    for (const auto &s : settingDefinitions()) {
        EXPECT_TRUE(ids.insert(s.id).second) << s.id;
        EXPECT_EQ(s.id.find('/'), std::string_view::npos) << s.id;
        if (!s.legacyKey.empty()) {
            ++legacyCount;
            EXPECT_TRUE(legacy.insert(s.legacyKey).second) << s.legacyKey;
            EXPECT_EQ(findLegacySetting(s.legacyKey), &s);
        }
        EXPECT_EQ(findSetting(s.id), &s);
    }
    EXPECT_EQ(legacyCount, 206u);
    EXPECT_EQ(findSetting("no.such"), nullptr);
    EXPECT_EQ(findLegacySetting(""), nullptr);
}

TEST(SettingsRegistry, AudioOptionsAreTheFirstOrdinals)
{
    const auto all = settingDefinitions();
    ASSERT_GE(all.size(), std::size(kLegacyOrder));
    for (std::size_t i = 0; i < std::size(kLegacyOrder); ++i) {
        EXPECT_EQ(all[i].legacyKey, kLegacyOrder[i]);
        EXPECT_TRUE(all[i].legacyAudioFile) << kLegacyOrder[i];
    }
    for (std::size_t i = std::size(kLegacyOrder); i < all.size(); ++i)
        EXPECT_FALSE(all[i].legacyAudioFile) << all[i].id;
    EXPECT_FALSE(findLegacySetting("AUDIO_BOX_HEIGHT")->legacyAudioFile);
    EXPECT_FALSE(findLegacySetting("AUDIO_RECENT_FILES")->legacyAudioFile);
}

TEST(SettingsRegistry, DefaultsAreLegacyDefaults)
{
    for (const auto &s : settingDefinitions()) {
        if (s.legacyKey.empty())
            continue;
        const auto it = kExplicitDefaults.find(std::string(s.legacyKey));
        SettingValue expected = it != kExplicitDefaults.end() ? it->second : emptyOf(s.type);
        if (s.legacyKey == "AUTO_MOVE_TAGS_FROM_ORIGINAL" || s.legacyKey == "AUDIO_LOCK_SCROLL_ON_CURSOR")
            expected = true;
        if (s.legacyKey == "STYLE_PREVIEW_TEXT")
            expected = std::string(reinterpret_cast<const char *>(u8"光 Hikari 日本"));
        EXPECT_EQ(s.defaultValue, expected) << s.legacyKey;
    }
    EXPECT_EQ(findSetting("autosave.maxFiles")->legacyKey, "AUTOSAVE_MAX_FILES");
    EXPECT_EQ(findSetting("autosave.intervalSeconds")->defaultValue, SettingValue(std::int64_t{20}));
    EXPECT_EQ(findSetting("autosave.savedCopies")->defaultValue, SettingValue(std::int64_t{3}));
    EXPECT_EQ(findSetting("subtitles.saveWithVideoName")->legacyKey, "SUBS_AUTONAMING");
}

TEST(Settings, TheOldPreviewTextDefaultReadsAsTheNewOne)
{
    const std::string fresh(reinterpret_cast<const char *>(u8"光 Hikari 日本"));
    MemorySettingsStorage storage;
    Settings settings(storage);
    EXPECT_EQ(settings.text("styles.previewText"), fresh);
    settings.set("styles.previewText", std::string(reinterpret_cast<const char *>(u8"Podgląd")));
    EXPECT_EQ(settings.text("styles.previewText"), fresh);
    settings.set("styles.previewText", std::string("Mine"));
    EXPECT_EQ(settings.text("styles.previewText"), "Mine");
    settings.set("styles.editFilterText", std::string(reinterpret_cast<const char *>(u8"Podgląd")));
    EXPECT_EQ(settings.text("styles.editFilterText"), std::string(reinterpret_cast<const char *>(u8"Podgląd")));
}

TEST(Settings, StableOnlyDefaultsOnForAStableBuildAndOffForAPrerelease)
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    EXPECT_TRUE(settings.boolean("updater.checkForStable"));
    setInstalledVersion("0.1.0-beta.4");
    EXPECT_FALSE(settings.boolean("updater.checkForStable"));
    EXPECT_EQ(findSetting("updater.checkForStable")->defaultValue, SettingValue(false));
    setInstalledVersion("0.1.0-rc.1");
    EXPECT_FALSE(settings.boolean("updater.checkForStable"));
    setInstalledVersion("0.1.0");
    EXPECT_TRUE(settings.boolean("updater.checkForStable"));
    EXPECT_EQ(findSetting("updater.checkForStable")->defaultValue, SettingValue(true));
    setInstalledVersion("0.2.3");
    EXPECT_TRUE(settings.boolean("updater.checkForStable"));
    setInstalledVersion("0.1.0");
}

TEST(Settings, ABeta3SettingsFileStillGetsTheNextBeta)
{
    const std::vector<ReleaseEntry> feed{{"v0.1.0-beta.5", "", "u", "", false, true, {}}};
    const auto offered = [&](Settings &settings) {
        return updateCandidates(feed, "0.1.0-beta.4", settings.boolean("updater.checkForStable")).size();
    };
    setInstalledVersion("0.1.0-beta.4");
    MemorySettingsStorage untouched;
    Settings fresh(untouched);
    EXPECT_EQ(offered(fresh), 1u);
    MemorySettingsStorage unticked;
    Settings off(unticked);
    off.set("updater.checkForStable", false);
    EXPECT_EQ(offered(off), 1u);
    setInstalledVersion("0.1.0");
}

TEST(Settings, AnExplicitStableOnlyChoiceOutlivesTheBuild)
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    setInstalledVersion("0.1.0-beta.4");
    settings.set("updater.checkForStable", true);
    setInstalledVersion("0.1.0-beta.5");
    EXPECT_TRUE(settings.boolean("updater.checkForStable"));
    setInstalledVersion("0.1.0");
    EXPECT_TRUE(settings.boolean("updater.checkForStable"));
    settings.set("updater.checkForStable", false);
    setInstalledVersion("0.1.1-beta.1");
    EXPECT_FALSE(settings.boolean("updater.checkForStable"));
    setInstalledVersion("0.1.0");
}

TEST(SettingsRegistry, NoColourSettingOutsideThemeColours)
{
    const std::set<std::string_view> pickers{"appearance.colours"};
    const std::set<std::string_view> documentColours{"colourPicker.recentColours"};
    std::set<std::string_view> colourSettings;
    for (const auto &s : settingDefinitions()) {
        std::string id(s.id);
        for (auto &c : id)
            c = char(std::tolower(static_cast<unsigned char>(c)));
        const auto *text = std::get_if<std::string>(&s.defaultValue);
        const bool colourDefault = text && !text->empty() && parseSettingColour(*text).has_value();
        const bool text_ = s.type == SettingType::String || s.type == SettingType::StringList;
        const bool colourName =
            text_ && (id.find("colour") != std::string::npos || id.find("color") != std::string::npos);
        if (colourDefault || colourName)
            colourSettings.insert(s.id);
    }
    std::set<std::string_view> expected(pickers);
    expected.insert(documentColours.begin(), documentColours.end());
    EXPECT_EQ(colourSettings, expected);
    for (const auto id : pickers) {
        const auto *s = findSetting(id);
        ASSERT_NE(s, nullptr) << id;
        EXPECT_TRUE(s->legacyKey.empty());
        EXPECT_EQ(s->scope, SettingScope::Profile);
    }
    MemorySettingsStorage storage;
    Settings settings(storage);
    EXPECT_EQ(retiredSettings().size(), 16u);
    EXPECT_EQ(findLegacySetting("EDITOR_ON"), nullptr);
    for (const auto id : retiredSettings()) {
        EXPECT_EQ(findSetting(id), nullptr) << id;
        EXPECT_FALSE(settings.set(id, std::string("#123456"))) << id;
    }
}

TEST(SettingsRegistry, AppearanceSettingsAndDefaults)
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    EXPECT_EQ(settings.text("appearance.theme"), "dark");
    EXPECT_TRUE(settings.boolean("appearance.followSystem"));
    EXPECT_EQ(settings.text("appearance.lightTheme"), "light");
    EXPECT_EQ(settings.text("appearance.darkTheme"), "dark");
    EXPECT_EQ(settings.text("appearance.highContrastLightTheme"), "highContrastWhite");
    EXPECT_EQ(settings.text("appearance.highContrastDarkTheme"), "highContrastBlack");
    EXPECT_TRUE(settings.list("appearance.accents").empty());
    EXPECT_TRUE(settings.list("appearance.colours").empty());
    for (const auto &folded : foldedSettings()) {
        EXPECT_EQ(findSetting(folded.from), nullptr) << folded.from;
        EXPECT_NE(findSetting(folded.to), nullptr) << folded.to;
    }
    EXPECT_EQ(settings.text("appearance.titleBar"), "auto");
    EXPECT_EQ(settings.text("appearance.aiSideBar"), "start");
    EXPECT_EQ(settings.text("appearance.iconTheme"), "hikarisub");
    std::size_t count = 0;
    for (const auto &s : settingDefinitions())
        if (s.id.starts_with("appearance.")) {
            ++count;
            EXPECT_TRUE(s.legacyKey.empty()) << s.id;
            EXPECT_EQ(s.scope, SettingScope::Profile) << s.id;
        }
    EXPECT_EQ(count, 11u);
}

TEST(SettingsRegistry, TheOldHideTagsFlagIsATagsMode)
{
    using enum GridTagsMode;
    EXPECT_EQ(findSetting(kRetiredHideTagsSetting), nullptr);
    const auto *mode = findLegacySetting("GRID_HIDE_TAGS");
    ASSERT_NE(mode, nullptr);
    EXPECT_EQ(mode->id, kGridTagsModeSetting);
    EXPECT_EQ(mode->type, SettingType::Int);
    EXPECT_EQ(mode->defaultValue, SettingValue(std::int64_t(Show)));
    EXPECT_EQ(gridTagsModeOfHideTags(false, std::nullopt), Show);
    EXPECT_EQ(gridTagsModeOfHideTags(false, std::string()), Show);
    EXPECT_EQ(gridTagsModeOfHideTags(true, std::nullopt), ReplaceWithSymbol);
    EXPECT_EQ(gridTagsModeOfHideTags(true, std::string("*")), ReplaceWithSymbol);
    EXPECT_EQ(gridTagsModeOfHideTags(true, std::string()), Hide);
}

TEST(SettingsRegistry, GridMarksTheCurrentFrameByDefaultAsAegisubDoes)
{
    const auto *mark = findSetting("grid.markCurrentFrame");
    ASSERT_NE(mark, nullptr);
    EXPECT_EQ(mark->type, SettingType::Bool);
    EXPECT_EQ(mark->scope, SettingScope::Profile);
    EXPECT_TRUE(mark->legacyKey.empty());
    EXPECT_EQ(mark->defaultValue, SettingValue(true));
}

TEST(SettingsRegistry, FoldingKeepsAnEntryAlreadyInTheList)
{
    const auto &dark = foldedSettings()[1];
    EXPECT_EQ(foldInto({}, dark, "purple"), (std::vector<std::string>{"dark=purple"}));
    EXPECT_EQ(foldInto({"light=blue"}, dark, "purple"), (std::vector<std::string>{"light=blue", "dark=purple"}));
    EXPECT_EQ(foldInto({"dark=red"}, dark, "purple"), (std::vector<std::string>{"dark=red"}));
    EXPECT_EQ(foldInto({"dark=red"}, dark, ""), (std::vector<std::string>{"dark=red"}));
}

TEST(SettingsRegistry, ThemesAreExcludedAndUnresolvedOnesKept)
{
    const auto *theme = findLegacySetting("PROGRAM_THEME");
    ASSERT_NE(theme, nullptr);
    EXPECT_EQ(theme->disposition, SettingDisposition::Excluded);
    MemorySettingsStorage storage;
    Settings settings(storage);
    EXPECT_FALSE(settings.set(theme->id, std::string("LightSentro")));
    EXPECT_FALSE(settings.isSet(theme->id));
    for (const char *key : {"AUDIO_DRAW_TIME_CURSOR", "COLORPICKER_RECENT_COLORS",
                            "FFMS2_VIDEO_SEEKING", "SHIFT_TIMES_BY_TIME", "SHIFT_TIMES_MOVE_FORWARD",
                            "SHIFT_TIMES_PROFILES", "VIDEO_GPU_CONVERSION", "VSFILTER_INSTANCE", "DONT_SHOW_CRASH_INFO"}) {
        const auto *s = findLegacySetting(key);
        ASSERT_NE(s, nullptr) << key;
        EXPECT_EQ(s->disposition, SettingDisposition::Unresolved) << key;
        EXPECT_TRUE(settings.set(s->id, sampleFor(*s))) << key;
        EXPECT_EQ(settings.value(s->id), sampleFor(*s)) << key;
    }
}

TEST(SettingsRegistry, UnreadSettingsAreMappedLegacySettingsTheStoreStillKeeps)
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    EXPECT_EQ(unreadSettings().size(), 26u);
    for (const std::string_view id : unreadSettings()) {
        const auto *s = findSetting(id);
        ASSERT_NE(s, nullptr) << id;
        EXPECT_EQ(s->disposition, SettingDisposition::Mapped) << id;
        EXPECT_FALSE(s->legacyKey.empty()) << id;
        EXPECT_TRUE(settings.set(id, sampleFor(*s))) << id;
        EXPECT_EQ(settings.value(id), sampleFor(*s)) << id;
    }
}

TEST(SettingsRegistry, EverySettingRoundTripsAndResets)
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    std::vector<std::string> heard;
    settings.setObserver([&](const SettingDefinition &s) { heard.emplace_back(s.id); });
    for (const auto &s : settingDefinitions()) {
        if (s.disposition == SettingDisposition::Excluded)
            continue;
        EXPECT_FALSE(settings.isSet(s.id)) << s.id;
        EXPECT_EQ(settings.value(s.id), s.defaultValue) << s.id;
        const auto sample = sampleFor(s);
        EXPECT_TRUE(settings.set(s.id, sample)) << s.id;
        EXPECT_TRUE(settings.isSet(s.id)) << s.id;
        EXPECT_EQ(settings.value(s.id), sample) << s.id;
        ASSERT_FALSE(heard.empty());
        EXPECT_EQ(heard.back(), s.id);
    }
    heard.clear();
    settings.set("grid.hideColumns", settings.value("grid.hideColumns"));
    EXPECT_TRUE(heard.empty());
    settings.resetAll();
    for (const auto &s : settingDefinitions()) {
        EXPECT_FALSE(settings.isSet(s.id)) << s.id;
        EXPECT_EQ(settings.value(s.id), s.defaultValue) << s.id;
    }
    EXPECT_FALSE(heard.empty());
}

TEST(SettingsRegistry, ValuesAreConvertedToTheSettingsType)
{
    MemorySettingsStorage storage;
    Settings settings(storage);
    settings.set("grid.hideColumns", std::string("8193"));
    EXPECT_EQ(settings.integer("grid.hideColumns"), 8193);
    settings.set("grid.hideColumns", std::string("12abc"));
    EXPECT_EQ(settings.integer("grid.hideColumns"), 0);
    settings.set("video.index", std::string("false"));
    EXPECT_FALSE(settings.boolean("video.index"));
    settings.set("video.index", std::string("0"));
    EXPECT_FALSE(settings.boolean("video.index"));
    settings.set("video.index", std::string("yes"));
    EXPECT_TRUE(settings.boolean("video.index"));
    settings.set("convert.resolutionWidth", std::int64_t{1920});
    EXPECT_EQ(settings.text("convert.resolutionWidth"), "1920");
    settings.set("recent.subtitles", std::string("a.ass"));
    EXPECT_EQ(settings.list("recent.subtitles"), std::vector<std::string>{"a.ass"});
    EXPECT_EQ(settings.integer("convert.resolutionWidth"), 1920);
    EXPECT_EQ(settings.value("no.such"), SettingValue(false));
    EXPECT_FALSE(settings.set("no.such", true));
}

TEST(SettingsRegistry, InterimKeysNameSettingsOfTheirType)
{
    std::set<std::string_view> keys, targets;
    for (const auto &k : interimKeys()) {
        EXPECT_TRUE(keys.insert(k.key).second) << k.key;
        EXPECT_TRUE(targets.insert(k.setting).second) << k.setting;
        const auto *s = findSetting(k.setting);
        ASSERT_NE(s, nullptr) << k.setting;
        EXPECT_NE(s->disposition, SettingDisposition::Excluded);
    }
    EXPECT_EQ(findSetting("selectLines.options")->legacyKey, "SELECT_LINES_OPTIONS");
    EXPECT_EQ(findSetting("grid.hideColumns")->legacyKey, "GRID_HIDE_COLUMNS");
    EXPECT_EQ(findSetting("convert.assTagsToInsertInLine")->legacyKey, "CONVERT_ASS_TAGS_TO_INSERT_IN_LINE");
    EXPECT_EQ(findSetting("updater.checkForStable")->legacyKey, "UPDATER_CHECK_FOR_STABLE");
    std::int64_t all = 0;
    for (const auto &b : interimShiftOptionBits()) {
        EXPECT_FALSE(keys.contains(b.key));
        EXPECT_EQ(all & b.bit, 0);
        all |= b.bit;
    }
    EXPECT_EQ(all, 63);
    EXPECT_EQ(findSetting("shiftTimes.options")->legacyKey, "SHIFT_TIMES_OPTIONS");
    ASSERT_NE(findSetting(kAutomationHotkeysSetting), nullptr);
    EXPECT_TRUE(findSetting(kAutomationHotkeysSetting)->legacyKey.empty());
}

TEST(ProjectSettings, TheAllowlistCoversTheProjectDataSettings)
{
    for (const char *id : {"editor.dictionaryLanguage", "editor.spellchecker", "grammar.language",
                           "grammar.group.properNouns", "scriptProperties.title", "scriptProperties.updateOn",
                           "scriptProperties.askForChange", "translation.autoMoveTagsFromOriginal", "ai.exclude",
                           "translation.sourceLanguage", "translation.targetLanguage", "export.format",
                           "explorer.exclude", "new.styleCatalog"})
        EXPECT_TRUE(findSetting(id)->projectable) << id;
    for (const char *id : {"privacy.usageData", "updater.autoInstall", "ai.off", "ai.webSearch", "plugins.network",
                           "trust.folders", "program.theme", "program.font", "shortcuts.hotkeys",
                           "scriptProperties.linkResolutions", "translation.showOriginal", "export.choices",
                           "ai.inline.translateTo", "explorer.allFiles", "explorer.groupByName"})
        EXPECT_FALSE(findSetting(id)->projectable) << id;
    std::vector<std::string> widening;
    for (const auto &setting : settingDefinitions())
        if (setting.widens)
            widening.emplace_back(setting.id);
    EXPECT_EQ(widening, (std::vector<std::string>{"privacy.discordDetails", "privacy.discordState", "privacy.discordShow",
                                                  "translation.translator", "translation.reviewer"}));
}

TEST(ProjectSettings, NoProjectValueWidensWhatTheAiMayDo)
{
    for (const auto &setting : settingDefinitions()) {
        if (!setting.id.starts_with("ai.") && !setting.id.starts_with("trust.") && !setting.id.starts_with("privacy."))
            continue;
        const bool narrows = setting.id == "ai.exclude" || setting.id == "privacy.discordProject";
        const bool presenceText = setting.id == "privacy.discordShow" || setting.id == "privacy.discordDetails" ||
                                  setting.id == "privacy.discordState";
        EXPECT_EQ(projectMaySet(setting, false), narrows) << setting.id;
        EXPECT_EQ(projectMaySet(setting, true), narrows || presenceText) << setting.id;
    }
}

TEST(ProjectSettings, AProjectOverridesTheUserPerKey)
{
    MemorySettingsStorage user;
    auto project = std::make_shared<MemorySettingsStorage>();
    LayeredSettingsStorage layered(user);
    Settings settings(layered);
    settings.set("editor.dictionaryLanguage", std::string("pl"));
    settings.set("grammar.language", std::int64_t{1});
    project->write(*findSetting("editor.dictionaryLanguage"), std::string("en_GB"));
    EXPECT_EQ(settings.text("editor.dictionaryLanguage"), "pl");

    layered.setProject(project, false);
    EXPECT_EQ(settings.text("editor.dictionaryLanguage"), "en_GB");
    EXPECT_TRUE(layered.fromProject(*findSetting("editor.dictionaryLanguage")));
    EXPECT_EQ(settings.integer("grammar.language"), 1);
    EXPECT_FALSE(layered.fromProject(*findSetting("grammar.language")));

    layered.setProject(nullptr, false);
    EXPECT_EQ(settings.text("editor.dictionaryLanguage"), "pl");
}

TEST(ProjectSettings, AProjectNeverSetsWhatIsOffTheAllowlist)
{
    MemorySettingsStorage user;
    auto project = std::make_shared<MemorySettingsStorage>();
    LayeredSettingsStorage layered(user);
    layered.setProject(project, true);
    Settings settings(layered);
    project->write(*findSetting("privacy.usageData"), false);
    project->write(*findSetting("shortcuts.hotkeys"), std::vector<std::string>{"x"});
    EXPECT_EQ(settings.value("privacy.usageData"), findSetting("privacy.usageData")->defaultValue);
    EXPECT_FALSE(settings.isSet("shortcuts.hotkeys"));
}

TEST(ProjectSettings, AProjectReplacesListsWholesale)
{
    const SettingDefinition list{"test.list", "", SettingType::StringList, SettingScope::Profile,
                                 SettingDisposition::Mapped, false, std::vector<std::string>(), true};
    MemorySettingsStorage user;
    auto project = std::make_shared<MemorySettingsStorage>();
    LayeredSettingsStorage layered(user);
    layered.setProject(project, false);
    user.write(list, std::vector<std::string>{"mine", "shared"});
    project->write(list, std::vector<std::string>{"theirs"});
    EXPECT_EQ(layered.read(list), SettingValue(std::vector<std::string>{"theirs"}));
}

TEST(ProjectSettings, AWideningValueWaitsForTrust)
{
    const SettingDefinition widening{"test.widening", "", SettingType::Bool, SettingScope::Profile,
                                     SettingDisposition::Mapped, false, false, true, true};
    MemorySettingsStorage user;
    auto project = std::make_shared<MemorySettingsStorage>();
    project->write(widening, true);
    LayeredSettingsStorage layered(user);
    layered.setProject(project, false);
    EXPECT_FALSE(layered.read(widening).has_value());
    EXPECT_FALSE(projectMaySet(widening, false));
    layered.setProject(project, true);
    EXPECT_EQ(layered.read(widening), SettingValue(true));
}

TEST(ProjectSettings, WritesGoToTheUsersTier)
{
    MemorySettingsStorage user;
    auto project = std::make_shared<MemorySettingsStorage>();
    LayeredSettingsStorage layered(user);
    layered.setProject(project, true);
    Settings settings(layered);
    settings.set("editor.dictionaryLanguage", std::string("de_DE"));
    EXPECT_EQ(user.read(*findSetting("editor.dictionaryLanguage")), SettingValue(std::string("de_DE")));
    EXPECT_FALSE(project->read(*findSetting("editor.dictionaryLanguage")).has_value());
}
