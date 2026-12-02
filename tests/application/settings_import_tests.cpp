#include "hikari/application/settings_import.h"

#include "hikari/application/hotkeys.h"
#include "hikari/application/settings.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <fstream>
#include <functional>
#include <map>
#include <set>
#include <sstream>

using namespace hikari::application;
using namespace hikari::application::settings_import;

namespace {

std::string readFile(const std::string &path)
{
    std::ifstream f(path, std::ios::binary);
    std::stringstream s;
    s << f.rdbuf();
    return s.str();
}

std::vector<std::string> csvFields(const std::string &line)
{
    std::vector<std::string> out;
    std::string field;
    bool quoted = false;
    for (std::size_t i = 0; i < line.size(); ++i) {
        const char c = line[i];
        if (quoted) {
            if (c == '"' && i + 1 < line.size() && line[i + 1] == '"') {
                field += '"';
                ++i;
            } else if (c == '"') {
                quoted = false;
            } else {
                field += c;
            }
        } else if (c == '"') {
            quoted = true;
        } else if (c == ',') {
            out.push_back(std::move(field));
            field.clear();
        } else if (c != '\r') {
            field += c;
        }
    }
    out.push_back(std::move(field));
    return out;
}

std::vector<std::vector<std::string>> csvRows(const std::string &path)
{
    std::istringstream csv(readFile(path));
    std::string line;
    std::getline(csv, line);
    std::vector<std::vector<std::string>> rows;
    while (std::getline(csv, line))
        if (!line.empty())
            rows.push_back(csvFields(line));
    return rows;
}

std::string fakeHash(std::string_view bytes)
{
    return std::to_string(std::hash<std::string_view>{}(bytes));
}

SourceFile source(SourceKind kind, std::string path, std::string bytes)
{
    SourceFile s;
    s.kind = kind;
    s.path = std::move(path);
    s.sha256 = fakeHash(bytes);
    s.bytes = std::move(bytes);
    return s;
}

constexpr std::string_view kHeader = "[HikariSub v0.0.1-rc.1]\r\n";
constexpr std::string_view kBuildHeader = "[Kainote v0.9.0.1500]\r\n";

SourceFile config(std::string_view body, std::string_view header = kHeader)
{
    return source(SourceKind::Config, "Config/Config.txt", std::string(header) + std::string(body));
}

SourceFile audioConfig(std::string_view body, std::string_view header = kHeader)
{
    return source(SourceKind::AudioConfig, "Config/AudioConfig.txt", std::string(header) + std::string(body));
}

SourceFile hotkeys(std::string_view body, std::string_view header = kBuildHeader)
{
    return source(SourceKind::Hotkeys, "Config/Hotkeys.txt", std::string(header) + std::string(body));
}

SourceFile audioHotkeys(std::string_view body, std::string_view header = kBuildHeader)
{
    return source(SourceKind::AudioHotkeys, "Config/AudioHotkeys.txt", std::string(header) + std::string(body));
}

std::string padding()
{
    std::string out;
    for (int i = 1; i <= 11; ++i)
        out += "EDITBOX_TAG_BUTTON_VALUE" + std::to_string(i) + "=\r\n";
    return out;
}

Destination linuxHost()
{
    Destination d;
    d.windowsHost = false;
    return d;
}

PlanOptions readBy(ReadBy r)
{
    PlanOptions o;
    o.readBy = r;
    return o;
}

const PlanRow &rowOf(const Plan &plan, std::string_view id)
{
    const PlanRow *row = plan.row(id);
    EXPECT_NE(row, nullptr) << id;
    static const PlanRow none;
    return row ? *row : none;
}

std::vector<const PlanRow *> rowsKeyed(const Plan &plan, std::string_view key)
{
    std::vector<const PlanRow *> out;
    for (const auto &r : plan.rows)
        if (r.sourceKey == key)
            out.push_back(&r);
    return out;
}

std::string sampleRaw(const SettingDefinition &def)
{
    if (def.legacyKey == "AUDIO_SPECTRUM_NON_LINEAR_ON" || def.legacyKey == "GRID_HIDE_TAGS")
        return "true";
    switch (def.type) {
    case SettingType::Bool:
        return std::get<bool>(def.defaultValue) ? "false" : "true";
    case SettingType::Int:
        return std::to_string(std::get<std::int64_t>(def.defaultValue) + 7);
    case SettingType::String:
        return std::get<std::string>(def.defaultValue) + "x";
    case SettingType::StringList:
        return "{\n\ta\n\t\n\tb\n}";
    }
    return {};
}

Destination destinationOf(const Profile &profile, Destination base = linuxHost())
{
    base.values = profile.values;
    base.files.clear();
    for (const auto &[path, bytes] : profile.files)
        base.files[path] = DestinationFile{bytes, fakeHash(bytes)};
    return base;
}

}

TEST(SettingsImport, KnownSourcesAreLegacysFiles)
{
    std::vector<std::string> paths;
    for (const auto &s : knownSources())
        paths.emplace_back(s.path);
    EXPECT_EQ(paths, (std::vector<std::string>{"Config/Config.txt", "Config/AudioConfig.txt", "Config/Hotkeys.txt",
                                               "Config/AudioHotkeys.txt", "Config/Rules.txt",
                                               "Dictionary/UserDic.udic", "hotkey.json"}));
}

namespace {

SourceFile aegisub(std::string_view json)
{
    return source(SourceKind::AegisubHotkeys, "hotkey.json", std::string(json));
}

std::string aegisubFixture(std::string_view name)
{
    return readFile(std::string(HIKARI_AEGISUB_HOTKEY_FIXTURES) + "/" + std::string(name) + ".json");
}

constexpr std::string_view kAegisubFlavours[] = {"3.1.3", "3.2.2", "arch1t3cht-3.4.2", "3.5"};

}

TEST(SettingsImport, AegisubKeysBecomeHikariSubAccelerators)
{
    EXPECT_EQ(accelOfAegisubKeys("Ctrl-Shift-S"), "Ctrl-Shift-S");
    EXPECT_EQ(accelOfAegisubKeys("Ctrl-Alt-Up"), "Alt-Ctrl-Up");
    EXPECT_EQ(accelOfAegisubKeys("KP_5"), "Num 5");
    EXPECT_EQ(accelOfAegisubKeys("Shift-KP_Add"), "Shift-Num +");
    EXPECT_EQ(accelOfAegisubKeys("KP_Enter"), "Num Enter");
    EXPECT_EQ(accelOfAegisubKeys("PageDown"), "PgDn");
    EXPECT_EQ(accelOfAegisubKeys("Ctrl-Hyphen"), "Ctrl--");
    EXPECT_EQ(accelOfAegisubKeys("Ctrl--"), "Ctrl--");
    EXPECT_EQ(accelOfAegisubKeys("Return"), "Enter");
    EXPECT_EQ(accelOfAegisubKeys("F12"), "F12");
    for (const char *none : {"Escape", "F13", "KP_Home", "Num_Lock", "Print", "Ctrl-", ""})
        EXPECT_EQ(accelOfAegisubKeys(none), "") << none;
}

TEST(SettingsImport, EveryAegisubCommandHasASymbolOrAReason)
{
    std::set<std::string_view> seen;
    for (const auto &c : aegisubCommands()) {
        EXPECT_TRUE(seen.insert(c.command).second) << c.command;
        if (c.symbol.empty())
            EXPECT_FALSE(c.reason.empty()) << c.command;
        else
            EXPECT_GE(hotkeyIdOf(c.symbol), 100) << c.command;
    }
    EXPECT_EQ(seen.size(), 237u);
    for (const auto flavour : kAegisubFlavours) {
        const auto file = readAegisubHotkeyFile(aegisubFixture(flavour));
        ASSERT_EQ(file.error, "") << flavour;
        EXPECT_EQ(file.oldForm, flavour == "3.1.3") << flavour;
        for (const auto &h : file.hotkeys)
            EXPECT_TRUE(seen.contains(h.command)) << flavour << " " << h.command;
    }
}

TEST(SettingsImport, EachAegisubFlavourImportsTheSameWay)
{
    for (const auto flavour : kAegisubFlavours) {
        SCOPED_TRACE(std::string(flavour));
        const Plan plan = buildPlan({aegisub(aegisubFixture(flavour))}, linuxHost());
        EXPECT_EQ(rowOf(plan, "file:hotkey.json").disposition, Disposition::Read);
        EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G").disposition, Disposition::Unchanged);
        const PlanRow &keyframes = rowOf(plan, "shortcut:GLOBAL_SAVE_KEYFRAMES:G");
        EXPECT_EQ(keyframes.disposition, Disposition::Change);
        EXPECT_EQ(keyframes.value, SettingValue(std::string("Ctrl-Shift-K")));
        EXPECT_TRUE(keyframes.proposedImport);
        EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_NEXT_FRAME:V").value, SettingValue(std::string("Right")));
        EXPECT_EQ(rowOf(plan, "shortcut:AUDIO_STOP:A").value, SettingValue(std::string("H")));
        EXPECT_EQ(rowOf(plan, "shortcut:GRID_MOVE_UP:S").disposition, Disposition::Unchanged);
        EXPECT_EQ(rowOf(plan, "shortcut:GRID_MOVE_DOWN:S").disposition, Disposition::Unchanged);
        EXPECT_EQ(rowOf(plan, "aegisub:Translation Assistant:tool/translation_assistant/preview:F8").reason,
                  "HikariSub has no Translation Assistant");
    }
}

TEST(SettingsImport, AegisubContextsPickThePanel)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Default": {"video/frame/next": ["Ctrl-KP_6"], "edit/line/copy": ["Ctrl-C"]},
        "Video": {"video/frame/next": ["Right"]},
        "Subtitle Grid": {"video/frame/next/keyframe": ["Shift-Right"], "grid/move/up": ["Alt-KP_8"],
                          "edit/clear": ["Ctrl-Delete"], "edit/clear/text": ["Ctrl-Shift-Delete"],
                          "grid/tag/cycle_hiding": ["Ctrl-F8"], "grid/tags/show": ["Ctrl-F9"],
                          "grid/tags/simplify": ["Ctrl-F10"], "grid/tags/hide": ["Ctrl-F11"]},
        "Subtitle Edit Box": {"edit/color/primary": ["Alt-1"]},
        "Audio": {"time/length/increase": ["KP_Add"]},
        "Always": {"time/next": ["KP_2"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_NEXT_FRAME:G").value, SettingValue(std::string("Ctrl-Num 6")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_NEXT_FRAME:V").value, SettingValue(std::string("Right")));
    EXPECT_EQ(rowOf(plan, "shortcut:GRID_COPY:S").value, SettingValue(std::string("Ctrl-C")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_GO_TO_NEXT_KEYFRAME:S").value, SettingValue(std::string("Shift-Right")));
    EXPECT_EQ(rowOf(plan, "shortcut:GRID_MOVE_UP:S").value, SettingValue(std::string("Alt-Num 8")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_REMOVE_TEXT:S").value, SettingValue(std::string("Ctrl-Delete")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_REMOVE_TEXT_KEEP_TAGS:S").value,
              SettingValue(std::string("Ctrl-Shift-Delete")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_HIDE_TAGS:S").value, SettingValue(std::string("Ctrl-F8")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_GRID_TAGS_SHOW:S").value, SettingValue(std::string("Ctrl-F9")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_GRID_TAGS_REPLACE:S").value, SettingValue(std::string("Ctrl-F10")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_GRID_TAGS_HIDE:S").value, SettingValue(std::string("Ctrl-F11")));
    EXPECT_EQ(rowOf(plan, "shortcut:EDITBOX_CHANGE_COLOR_PRIMARY:E").value, SettingValue(std::string("Alt-1")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_END_FRAME_LATER:A").value, SettingValue(std::string("Num +")));
    EXPECT_EQ(rowOf(plan, "shortcut:AUDIO_NEXT:A").value, SettingValue(std::string("Num 2")));
}

TEST(SettingsImport, AegisubSplitAtCursorGoesToTheLineEditor)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Default": {"edit/line/split/estimate": ["Ctrl-F5"], "edit/line/split/video": ["Ctrl-F7"],
                    "edit/line/split/after": ["Ctrl-Shift-D"]},
        "Subtitle Edit Box": {"edit/line/split/preserve": ["Ctrl-F6"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "shortcut:EDITBOX_SPLIT_AT_CURSOR_ESTIMATE:E").value, SettingValue(std::string("Ctrl-F5")));
    EXPECT_EQ(rowOf(plan, "shortcut:EDITBOX_SPLIT_AT_CURSOR_KEEP:E").value, SettingValue(std::string("Ctrl-F6")));
    EXPECT_EQ(rowOf(plan, "shortcut:EDITBOX_SPLIT_AT_CURSOR_VIDEO:E").value, SettingValue(std::string("Ctrl-F7")));
    EXPECT_EQ(rowOf(plan, "aegisub:Default:edit/line/split/after:Ctrl-Shift-D").reason, "HikariSub has no such command");
}

TEST(SettingsImport, AegisubRevertAndInsertOriginalGoToTheLineAsItWas)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Subtitle Edit Box": {"edit/revert": ["Ctrl-F8"], "edit/insert_original": ["Ctrl-F9"],
                              "tool/translation_assistant/insert_original": ["Ctrl-F10"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "shortcut:EDITBOX_REVERT_LINE:E").value, SettingValue(std::string("Ctrl-F8")));
    EXPECT_EQ(rowOf(plan, "shortcut:EDITBOX_INSERT_AS_IT_WAS:E").value, SettingValue(std::string("Ctrl-F9")));
    EXPECT_EQ(rowOf(plan, "aegisub:Subtitle Edit Box:tool/translation_assistant/insert_original:Ctrl-F10").reason,
              "HikariSub has no Translation Assistant");
}

TEST(SettingsImport, AegisubKaraokeSplitAndJoinGoToTheGrid)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Default": {"edit/line/split/by_karaoke": ["Ctrl-K"]},
        "Subtitle Grid": {"edit/line/join/as_karaoke": ["Ctrl-Shift-K"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_SPLIT_BY_KARAOKE:G").value, SettingValue(std::string("Ctrl-K")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_JOIN_AS_KARAOKE:S").value, SettingValue(std::string("Ctrl-Shift-K")));
}

TEST(SettingsImport, AegisubVideoControlsImportToTheirCommands)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Video": {"video/jump": ["Ctrl-J"], "video/zoom/50": ["F5"], "video/zoom/100": ["F6"],
                  "video/zoom/200": ["F7"], "video/zoom/in": ["Alt-KP_Add"], "video/zoom/out": ["Alt-KP_Subtract"],
                  "video/frame/next/boundary": ["Alt-Right"], "video/frame/prev/boundary": ["Alt-Left"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_JUMP_TO:V").value, SettingValue(std::string("Ctrl-J")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_VIDEO_ZOOM_50:V").value, SettingValue(std::string("F5")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_VIDEO_ZOOM_100:V").value, SettingValue(std::string("F6")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_VIDEO_ZOOM_200:V").value, SettingValue(std::string("F7")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_VIDEO_ZOOM_IN:V").value, SettingValue(std::string("Alt-Num +")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_VIDEO_ZOOM_OUT:V").value, SettingValue(std::string("Alt-Num -")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_NEXT_SUBTITLE_BOUNDARY:V").value, SettingValue(std::string("Alt-Right")));
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY:V").value,
              SettingValue(std::string("Alt-Left")));
}

TEST(SettingsImport, AegisubCommandsAndKeysHikariSubLacksAreListed)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Default": {"help/website": ["F11"], "made/up": ["F10"], "subtitle/open": ["Escape"],
                    "app/display/full": ["Ctrl-F11"]},
        "Translation Assistant": {"audio/play/selection": ["End"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "aegisub:Default:help/website:F11").disposition, Disposition::Unresolved);
    EXPECT_EQ(rowOf(plan, "aegisub:Default:help/website:F11").reason, "HikariSub has no such command");
    EXPECT_EQ(rowOf(plan, "aegisub:Default:made/up:F10").reason, "not an Aegisub command HikariSub knows");
    EXPECT_EQ(rowOf(plan, "aegisub:Default:subtitle/open:Escape").reason, "HikariSub has no such key");
    EXPECT_NE(rowOf(plan, "aegisub:Default:app/display/full:Ctrl-F11").reason.find("retired"), std::string::npos);
    EXPECT_EQ(rowOf(plan, "aegisub:Translation Assistant:audio/play/selection:End").reason,
              "HikariSub has no Translation Assistant");
}

TEST(SettingsImport, ASecondAegisubKeyTakesTheAltCommandAndAThirdIsListed)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Audio": {"audio/commit": ["Ctrl-Enter", "Ctrl-G"], "audio/play/selection": ["S", "Space"],
                  "audio/play/toggle": ["B"]},
        "Always": {"audio/commit": ["KP_Enter"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(plan, "shortcut:AUDIO_COMMIT:A").value, SettingValue(std::string("Ctrl-Enter")));
    EXPECT_EQ(rowOf(plan, "shortcut:AUDIO_COMMIT_ALT:A").value, SettingValue(std::string("Ctrl-G")));
    const PlanRow &third = rowOf(plan, "aegisub:Always:audio/commit:KP_Enter");
    EXPECT_EQ(third.disposition, Disposition::Superseded);
    EXPECT_NE(third.reason.find("one key per command"), std::string::npos);
    EXPECT_EQ(rowOf(plan, "shortcut:AUDIO_PLAY:A").value, SettingValue(std::string("S")));
    EXPECT_EQ(rowOf(plan, "shortcut:AUDIO_PLAY_ALT:A").value, SettingValue(std::string("Space")));
    EXPECT_EQ(rowOf(plan, "aegisub:Audio:audio/play/toggle:B").disposition, Disposition::Superseded);
}

TEST(SettingsImport, AegisubKeysThatClashAreShown)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Default": {"video/play": ["Ctrl-P"], "subtitle/open": ["Ctrl-O"]},
        "Subtitle Grid": {"subtitle/save/as": ["Ctrl-O"]}
    })")},
                                linuxHost());
    const PlanRow &play = rowOf(plan, "shortcut:GLOBAL_PLAY_PAUSE:G");
    EXPECT_TRUE(play.proposedImport);
    EXPECT_NE(play.reason.find("the default binding of GLOBAL_QUICK_OPEN has these keys"), std::string::npos);
    const PlanRow &quickOpen = rowOf(plan, "shortcut:GLOBAL_QUICK_OPEN:G");
    EXPECT_EQ(quickOpen.disposition, Disposition::Change);
    EXPECT_EQ(quickOpen.value, SettingValue(std::string()));
    EXPECT_TRUE(quickOpen.proposedImport);
    EXPECT_NE(quickOpen.reason.find("video/play (Default, Ctrl-P)"), std::string::npos);
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS_AS:S").value, SettingValue(std::string("Ctrl-O")));

    const Plan grid = buildPlan({aegisub(R"({
        "Default": {"edit/line/copy": ["Ctrl-K"]},
        "Subtitle Grid": {"edit/line/cut": ["Ctrl-K"]}
    })")},
                                linuxHost());
    EXPECT_EQ(rowOf(grid, "shortcut:GRID_CUT:S").value, SettingValue(std::string("Ctrl-K")));
    EXPECT_EQ(rowOf(grid, "aegisub:Default:edit/line/copy:Ctrl-K").disposition, Disposition::Superseded);

    Destination users = linuxHost();
    HotkeyMap mine;
    loadDefaultHotkeys(mine, false);
    mine[HotkeyId{hotkeyIdOf("GLOBAL_HISTORY"), GlobalHotkey}].accel = "Ctrl-Alt-H";
    users.values[std::string(kHotkeysSetting)] = hotkeyLines(mine, false);
    const Plan conflict = buildPlan({aegisub(R"({"Default": {"edit/redo": ["Ctrl-Alt-H"]}})")}, users);
    const PlanRow &redo = rowOf(conflict, "shortcut:GLOBAL_REDO:G");
    EXPECT_FALSE(redo.proposedImport);
    EXPECT_NE(redo.reason.find("your binding of GLOBAL_HISTORY has these keys"), std::string::npos);
}

TEST(SettingsImport, DefaultsAegisubLeavesUnboundCanBeUnbound)
{
    const Plan plan = buildPlan({aegisub(R"({"Default": {"subtitle/open": ["Ctrl-O"]}})")}, linuxHost());
    const PlanRow &save = rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G");
    EXPECT_EQ(save.disposition, Disposition::Missing);
    EXPECT_TRUE(save.selectable);
    EXPECT_FALSE(save.proposedImport);
    EXPECT_EQ(plan.row("shortcut:GLOBAL_QUICK_OPEN:G"), nullptr);
}

TEST(SettingsImport, AnAegisubImportWritesItsChosenRows)
{
    const Plan plan = buildPlan({aegisub(R"({
        "Video": {"video/frame/next": ["Ctrl-Right"]},
        "Audio": {"audio/commit": ["Ctrl-Enter"]}
    })")},
                                linuxHost());
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    HotkeyMap map;
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kAudioHotkeysSetting))));
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_NEXT_FRAME"), VideoHotkey}).accel, "Ctrl-Right");
    EXPECT_EQ(map.at(HotkeyId{kAudioCommit, AudioHotkey}).accel, "Ctrl-Enter");

    const auto broken = buildPlan({aegisub("{\"Default\": ")}, linuxHost());
    EXPECT_EQ(rowOf(broken, "file:hotkey.json").disposition, Disposition::Unresolved);
}

TEST(SettingsImport, EveryWorksheetOptionReachesADestinationOrADisposition)
{
    std::string mainBody, audioBody;
    for (const auto &def : settingDefinitions()) {
        if (def.legacyKey.empty())
            continue;
        (def.legacyAudioFile ? audioBody : mainBody) +=
            std::string(def.legacyKey) + "=" + sampleRaw(def) + "\r\n";
    }
    const Plan plan = buildPlan({config(mainBody), audioConfig(audioBody)}, linuxHost(), readBy(ReadBy::Windows));
    const auto rows = csvRows(HIKARI_MIGRATION_MAP "/options.csv");
    ASSERT_EQ(rows.size(), 207u);
    int audio = 0;
    for (const auto &csv : rows) {
        const std::string &key = csv.at(1);
        audio += csv.at(2) == "AudioConfig.txt";
        const SettingDefinition *def = findLegacySetting(key);
        if (key == "EDITOR_ON") {
            EXPECT_EQ(def, nullptr);
            EXPECT_TRUE(isRetiredOption(key));
            continue;
        }
        ASSERT_NE(def, nullptr) << key;
        EXPECT_EQ(def->legacyAudioFile, csv.at(2) == "AudioConfig.txt") << key;
        const auto found = rowsKeyed(plan, key);
        ASSERT_EQ(found.size(), 1u) << key;
        const PlanRow &row = *found.front();
        EXPECT_EQ(row.destination, def->id) << key;
        EXPECT_EQ(row.source.substr(0, row.source.find(':')),
                  def->legacyAudioFile ? "Config/AudioConfig.txt" : "Config/Config.txt")
            << key;
        if (key == "PROGRAM_THEME") {
            EXPECT_EQ(row.disposition, Disposition::Excluded);
            EXPECT_EQ(csv.at(9), "exclude-accepted-theme");
        } else if (key == "TOOLBAR_IDS" || key == "TOOLBAR_ALIGNMENT") {
            EXPECT_EQ(row.disposition, Disposition::Retired) << key;
            EXPECT_NE(row.reason.find("no main toolbar"), std::string::npos);
        } else if (key == "UPDATER_CHECK_FOR_STABLE") {
            EXPECT_EQ(row.disposition, Disposition::Retired);
            EXPECT_NE(row.reason.find("build's default"), std::string::npos);
        } else {
            EXPECT_EQ(row.disposition, Disposition::Change) << key << " " << row.reason;
            EXPECT_TRUE(row.selectable) << key;
            EXPECT_TRUE(row.proposedImport) << key;
            ASSERT_TRUE(row.value.has_value()) << key;
        }
    }
    EXPECT_EQ(audio, 34);

    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    for (const auto &def : settingDefinitions()) {
        if (def.legacyKey.empty())
            continue;
        const auto it = profile.values.find(def.id);
        if (def.legacyKey == "PROGRAM_THEME" || isRetiredOption(def.legacyKey)) {
            EXPECT_EQ(it, profile.values.end()) << def.id;
            continue;
        }
        ASSERT_NE(it, profile.values.end()) << def.id;
        switch (def.type) {
        case SettingType::Bool:
            EXPECT_EQ(it->second, SettingValue(!std::get<bool>(def.defaultValue))) << def.id;
            break;
        case SettingType::Int:
            EXPECT_EQ(it->second, SettingValue(def.legacyKey == "AUDIO_SPECTRUM_NON_LINEAR_ON" ||
                                                       def.legacyKey == "GRID_HIDE_TAGS"
                                                   ? std::int64_t{1}
                                                   : std::get<std::int64_t>(def.defaultValue) + 7))
                << def.id;
            break;
        case SettingType::String:
            EXPECT_EQ(it->second, SettingValue(std::get<std::string>(def.defaultValue) + "x")) << def.id;
            break;
        case SettingType::StringList:
            EXPECT_EQ(it->second, SettingValue(std::vector<std::string>{"a", "", "b"})) << def.id;
            break;
        }
    }
    EXPECT_EQ(legacyTable("{\n\ta\n\n\tb\n}", TableMode::Strtok), (std::vector<std::string>{"a", "b"}));
    EXPECT_EQ(legacyTable("{\n\ta\n\n\tb\n}", TableMode::ReturnEmptyAll), (std::vector<std::string>{"a", "", "b"}));
}

TEST(SettingsImport, OptionsTheFilesLeaveOutAreMissingWithTheCurrentValueKept)
{
    const Plan plan =
        buildPlan({config(padding() + "GRID_FONT=Arial\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &font = rowOf(plan, "setting:grid.font");
    EXPECT_EQ(font.disposition, Disposition::Change);
    for (const auto &def : settingDefinitions()) {
        if (def.legacyKey.empty() || def.legacyKey == "GRID_FONT" || def.legacyKey.starts_with("EDITBOX_TAG_BUTTON_VALUE"))
            continue;
        if (def.disposition == SettingDisposition::Excluded || isRetiredOption(def.legacyKey)) {
            EXPECT_EQ(plan.row("setting:" + std::string(def.id)), nullptr) << def.id;
            continue;
        }
        const PlanRow &row = rowOf(plan, "setting:" + std::string(def.id));
        EXPECT_EQ(row.disposition, Disposition::Missing) << def.id;
        EXPECT_FALSE(row.selectable) << def.id;
        EXPECT_FALSE(row.value.has_value()) << def.id;
    }
}

TEST(SettingsImport, LegacyStableOnlyLeavesTheBuildsDefault)
{
    setInstalledVersion("0.1.0-beta.4");
    const Plan plan =
        buildPlan({config(padding() + "UPDATER_CHECK_FOR_STABLE=true\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(plan, "setting:UPDATER_CHECK_FOR_STABLE").disposition, Disposition::Retired);
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    EXPECT_FALSE(profile.values.contains("updater.checkForStable"));
    MemorySettingsStorage storage;
    Settings settings(storage);
    for (const auto &[id, value] : profile.values)
        settings.set(id, value);
    EXPECT_FALSE(settings.boolean("updater.checkForStable"));
    setInstalledVersion("0.1.0");
}

TEST(SettingsImport, DictionaryLanguageBecomesThePrimaryLanguage)
{
    const Plan plan = buildPlan({config(padding() + "DICTIONARY_LANGUAGE=pl\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &language = rowOf(plan, "setting:editor.dictionaryLanguage");
    EXPECT_EQ(language.disposition, Disposition::Change);
    EXPECT_EQ(language.value, SettingValue(std::string("pl")));
    EXPECT_EQ(findLegacySetting("DICTIONARY_LANGUAGE")->id, "editor.dictionaryLanguage");
}

TEST(SettingsImport, EveryWorksheetActionReachesADestinationOrADisposition)
{
    std::string mainBody, audioBody;
    for (const auto &a : hotkeyActions()) {
        const int type = hotkeyType(a.id);
        std::string line = std::string(a.symbol) + " " + "GSEVAN"[type] + "=Ctrl-Alt-Shift-F12\r\n";
        (type == AudioHotkey ? audioBody : mainBody) += line;
    }
    const Plan plan = buildPlan({hotkeys(mainBody), audioHotkeys(audioBody)}, linuxHost(), readBy(ReadBy::Windows));
    const auto rows = csvRows(HIKARI_MIGRATION_MAP "/actions.csv");
    ASSERT_EQ(rows.size(), 243u);
    for (const auto &csv : rows) {
        const std::string &symbol = csv.at(0);
        const int id = std::stoi(csv.at(1));
        ASSERT_EQ(hotkeyIdOf(symbol), id) << symbol;
        const int type = hotkeyType(id);
        const std::string rowId = "shortcut:" + symbol + ":" + std::string(1, "GSEVAN"[type]);
        const PlanRow &row = rowOf(plan, rowId);
        EXPECT_EQ(row.binding, (HotkeyId{id, type})) << symbol;
        EXPECT_EQ(row.destination, symbol + " (" + std::string(hotkeyWindowName(type)) + ")");
        if (isRetiredHotkey(id)) {
            EXPECT_EQ(row.disposition, Disposition::Retired) << symbol;
            EXPECT_FALSE(row.selectable);
        } else {
            EXPECT_EQ(row.disposition, Disposition::Change) << symbol << " " << row.reason;
            EXPECT_EQ(row.value, SettingValue(std::string("Ctrl-Alt-Shift-F12"))) << symbol;
            EXPECT_TRUE(row.selectable) << symbol;
        }
    }
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    HotkeyMap map;
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kAudioHotkeysSetting))));
    int bound = 0;
    for (const auto &a : hotkeyActions()) {
        const auto it = map.find(HotkeyId{a.id, hotkeyType(a.id)});
        if (isRetiredHotkey(a.id)) {
            EXPECT_EQ(it, map.end()) << a.symbol;
            continue;
        }
        ASSERT_NE(it, map.end()) << a.symbol;
        bound += it->second.accel == "Ctrl-Alt-Shift-F12";
    }
    EXPECT_EQ(bound, 475);
}

TEST(SettingsImport, ConfigRecordsAreReadAsSetRawOptionsReadsThem)
{
    const ConfigFile f = readConfigFile("[HikariSub v0.0.1]\n  GRID_FONT  = Arial \n\nSUBS_RECENT_FILES={\n\ta\n\tb\n}\n"
                                        "NO_EQUALS\n___Program Crashed___");
    EXPECT_EQ(f.header, "HikariSub v0.0.1");
    EXPECT_TRUE(f.crashed);
    EXPECT_FALSE(f.converted);
    ASSERT_EQ(f.records.size(), 3u);
    EXPECT_EQ(f.records[0].label, "GRID_FONT");
    EXPECT_EQ(f.records[0].value, " Arial");
    EXPECT_EQ(f.records[0].line, 2);
    EXPECT_EQ(f.records[1].label, "SUBS_RECENT_FILES");
    EXPECT_EQ(f.records[1].value, "{\n\ta\n\tb\n}");
    EXPECT_EQ(f.records[1].line, 4);
    EXPECT_EQ(f.records[2].label, "NO_EQUALS");
    EXPECT_EQ(f.records[2].value, "");
    EXPECT_EQ(f.count, 3);

    const ConfigFile open = readConfigFile("[x v0.0.1]\nSUBS_RECENT_FILES={\n\ta\n");
    EXPECT_TRUE(open.records.empty());
    EXPECT_EQ(open.unterminatedBlock, "SUBS_RECENT_FILES={\n\ta\n");
}

TEST(SettingsImport, CrlfIsAcceptedOnEveryPlatform)
{
    const std::string body = padding() + "SUBS_RECENT_FILES={\r\n\ta.ass\r\n\tb.ass\r\n}\r\nGRID_FONT=Arial\r\n";
    for (const ReadBy by : {ReadBy::Windows, ReadBy::Linux}) {
        SCOPED_TRACE(by == ReadBy::Windows ? "Windows" : "Linux");
        const Plan plan = buildPlan({config(body)}, linuxHost(), readBy(by));
        EXPECT_EQ(rowOf(plan, "setting:recent.subtitles").value,
                  SettingValue(std::vector<std::string>{"a.ass", "b.ass"}));
        EXPECT_EQ(rowOf(plan, "setting:recent.subtitles").disposition, Disposition::Change);
        EXPECT_EQ(rowOf(plan, "setting:grid.font").value, SettingValue(std::string("Arial")));

        const auto text = decodeSettingsText(config(body).bytes, by);
        ASSERT_TRUE(text.text);
        EXPECT_EQ(text.text->find('\r'), std::string::npos);
        EXPECT_TRUE(text.evidence.crlf);
        const ConfigFile file = readConfigFile(*text.text);
        EXPECT_TRUE(file.unterminatedBlock.empty());

        std::string utf16 = "\xFF\xFE";
        for (const char c : std::string(kHeader) + body) {
            utf16 += c;
            utf16 += '\0';
        }
        const auto wide = decodeSettingsText(utf16, by);
        ASSERT_TRUE(wide.text);
        EXPECT_EQ(wide.text->find('\r'), std::string::npos);

        const Plan keys = buildPlan({hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n")}, linuxHost(), readBy(by));
        EXPECT_EQ(rowOf(keys, "file:Config/Hotkeys.txt").raw, "[Kainote v0.9.0.1500]");
        EXPECT_EQ(rowOf(keys, "shortcut:GLOBAL_SAVE_SUBS:G").value, SettingValue(std::string("Ctrl-Alt-S")));
    }
    const Plan linux = buildPlan({config(body)}, linuxHost(), readBy(ReadBy::Linux));
    EXPECT_NE(rowOf(linux, "file:Config/Config.txt").reason.find("O3-linux-crlf-blocks"), std::string::npos);
    const Plan windows = buildPlan({config(body)}, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(windows, "file:Config/Config.txt").reason.find("O3-linux-crlf-blocks"), std::string::npos);
    std::string lfBody = padding() + "GRID_FONT=Arial\n";
    std::erase(lfBody, '\r');
    const Plan lf = buildPlan({config(lfBody, "[HikariSub v0.0.1-rc.1]\n")}, linuxHost(), readBy(ReadBy::Linux));
    EXPECT_EQ(rowOf(lf, "file:Config/Config.txt").reason.find("O3-linux-crlf-blocks"), std::string::npos);

    const auto lone = decodeSettingsText("a\rb\r\nc\x1A" "d", ReadBy::Linux);
    ASSERT_TRUE(lone.text);
    EXPECT_EQ(*lone.text, "a\rb\nc\x1A" "d");
    const auto ctrlZ = decodeSettingsText("a\rb\r\nc\x1A" "d", ReadBy::Windows);
    ASSERT_TRUE(ctrlZ.text);
    EXPECT_EQ(*ctrlZ.text, "a\rb\nc");
}

TEST(SettingsImport, ShortConfigFileIsWhatEachBuildPutInEffect)
{
    const std::string body = "GRID_FONT=Arial\r\nSPELLCHECKER_ON=false\r\nGRID_HIDE_COLUMNS=4\r\n";
    const Plan linux = buildPlan({config(body)}, linuxHost(), readBy(ReadBy::Linux));
    EXPECT_EQ(rowOf(linux, "superseded:Config/Config.txt:2").disposition, Disposition::Superseded);
    EXPECT_EQ(rowOf(linux, "superseded:Config/Config.txt:3").disposition, Disposition::Superseded);
    EXPECT_EQ(linux.row("setting:grid.font"), nullptr);
    EXPECT_EQ(rowOf(linux, "setting:grid.hideColumns").disposition, Disposition::Change);
    EXPECT_NE(rowOf(linux, "file:Config/Config.txt").reason.find("10 or fewer"), std::string::npos);
    const Plan windows = buildPlan({config(body)}, linuxHost(), readBy(ReadBy::Windows));
    for (const int line : {2, 3, 4})
        EXPECT_EQ(rowOf(windows, "superseded:Config/Config.txt:" + std::to_string(line)).disposition,
                  Disposition::Superseded);
    EXPECT_EQ(windows.row("setting:grid.hideColumns"), nullptr);
    EXPECT_TRUE(proposedRows(windows).empty());
}

TEST(SettingsImport, LaterRecordsAndTheAudioResetSupersede)
{
    const Plan plan = buildPlan({config(padding() + "GRID_FONT=Arial\r\nGRID_FONT=Verdana\r\n")}, linuxHost(),
                                readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(plan, "setting:grid.font").value, SettingValue(std::string("Verdana")));
    EXPECT_EQ(rowOf(plan, "superseded:Config/Config.txt:13").disposition, Disposition::Superseded);

    const Plan reset = buildPlan({config(padding() + "AUDIO_DELAY=40\r\n"),
                                  audioConfig(padding() + "AUDIO_VOLUME=20\r\n", "[HikariSub v0.0.0]\r\n")},
                                 linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(reset, "superseded:Config/Config.txt:13").disposition, Disposition::Superseded);
    EXPECT_EQ(rowOf(reset, "setting:audio.volume").value, SettingValue(std::int64_t{20}));
}

TEST(SettingsImport, TheNonLinearSpectrumSwitchBecomesTheSpeechCurve)
{
    const Plan plan =
        buildPlan({config(padding() + "AUDIO_SPECTRUM_NON_LINEAR_ON=true\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &curve = rowOf(plan, "setting:audio.spectrumCurve");
    EXPECT_EQ(curve.disposition, Disposition::Change);
    EXPECT_EQ(curve.value, SettingValue(std::int64_t{1}));
    const Plan off =
        buildPlan({config(padding() + "AUDIO_SPECTRUM_NON_LINEAR_ON=false\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(off, "setting:audio.spectrumCurve").value, SettingValue(std::int64_t{0}));
}

TEST(SettingsImport, TheHideTagsSwitchAndSwapCharacterBecomeTheTagsMode)
{
    const auto modeOf = [](const std::string &records) {
        const Plan plan = buildPlan({config(padding() + records)}, linuxHost(), readBy(ReadBy::Windows));
        const PlanRow &mode = rowOf(plan, "setting:grid.tagsMode");
        EXPECT_TRUE(mode.disposition == Disposition::Change || mode.disposition == Disposition::Unchanged);
        return mode.value;
    };
    EXPECT_EQ(modeOf("GRID_HIDE_TAGS=false\r\nGRID_TAGS_SWAP_CHARACTER=\r\n"), SettingValue(std::int64_t{0}));
    EXPECT_EQ(modeOf("GRID_HIDE_TAGS=true\r\n"), SettingValue(std::int64_t{1}));
    EXPECT_EQ(modeOf("GRID_HIDE_TAGS=true\r\nGRID_TAGS_SWAP_CHARACTER=*\r\n"), SettingValue(std::int64_t{1}));
    EXPECT_EQ(modeOf("GRID_TAGS_SWAP_CHARACTER=\r\nGRID_HIDE_TAGS=true\r\n"), SettingValue(std::int64_t{2}));
}

TEST(SettingsImport, MalformedValuesStayUnresolvedWithLegacysReading)
{
    const Plan plan = buildPlan({config(padding() + "SPELLCHECKER_ON=yes\r\nGRID_FONT_SIZE=12px\r\nSUBS_RECENT_FILES=a.ass\r\n"
                                                    "PROGRAM_LANGUAGE=1\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &spell = rowOf(plan, "setting:editor.spellchecker");
    EXPECT_EQ(spell.disposition, Disposition::Unresolved);
    EXPECT_FALSE(spell.selectable);
    EXPECT_EQ(spell.raw, "yes");
    EXPECT_NE(spell.reason.find("GetBool"), std::string::npos);
    const PlanRow &size = rowOf(plan, "setting:grid.fontSize");
    EXPECT_EQ(size.disposition, Disposition::Unresolved);
    EXPECT_EQ(size.value, SettingValue(std::int64_t{12}));
    EXPECT_EQ(rowOf(plan, "setting:recent.subtitles").disposition, Disposition::Unresolved);
    const PlanRow &language = rowOf(plan, "setting:program.language");
    EXPECT_EQ(language.value, SettingValue(std::string()));
    EXPECT_NE(language.reason.find("hikarisubApp.cpp:331-336"), std::string::npos);
}

TEST(SettingsImport, OldHeadersAreReadThroughConfigConvertersRenames)
{
    EXPECT_TRUE(configNeedsConversion("Kainote v0.8.0.1100"));
    EXPECT_FALSE(configNeedsConversion("Kainote v0.9.0.1142"));
    EXPECT_FALSE(configNeedsConversion("HikariSub v0.0.1-rc.1"));
    EXPECT_TRUE(configNeedsConversion("HikariSub"));
    std::string body = padding();
    body += "GridFontName=Arial\r\nEditboxTagButton1=\\i1\fItalic\r\nToolbarIDs=PlayPause|NotAName\r\n"
            "AudioAutoCommit=false\r\n";
    const Plan plan = buildPlan({config(body, "[Kainote v0.8.0.1100]\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &font = rowOf(plan, "setting:grid.font");
    EXPECT_EQ(font.value, SettingValue(std::string("Arial")));
    EXPECT_NE(font.reason.find("renamed from GridFontName"), std::string::npos);
    EXPECT_EQ(rowOf(plan, "setting:editor.tagButton1").raw, "{\n\t\\i1\n\tItalic\n}");
    const auto commit = rowsKeyed(plan, "AUDIO_AUTO_COMMIT");
    ASSERT_EQ(commit.size(), 1u);
    EXPECT_EQ(commit.front()->disposition, Disposition::Superseded);
    const auto toolbar = rowsKeyed(plan, "TOOLBAR_IDS");
    ASSERT_EQ(toolbar.size(), 1u);
    EXPECT_EQ(toolbar.front()->raw, "{\n\tVIDEO_PLAY_PAUSE\n\tNotAName\n}");
    EXPECT_EQ(toolbar.front()->disposition, Disposition::Retired);
    EXPECT_NE(rowOf(plan, "file:Config/Config.txt").reason.find("ConfigConverter"), std::string::npos);

    const Plan current = buildPlan({config(padding() + "AudioAutoCommit=false\r\n")}, linuxHost(),
                                   readBy(ReadBy::Windows));
    const auto old = rowsKeyed(current, "AudioAutoCommit");
    ASSERT_EQ(old.size(), 1u);
    EXPECT_EQ(old.front()->disposition, Disposition::Unresolved);
}

TEST(SettingsImport, ThemesAndColourKeysAreExcludedWithANotice)
{
    PlanOptions o = readBy(ReadBy::Windows);
    o.themeFiles = {"Themes/DarkSentro.txt", "Themes/Mine.txt"};
    const Plan plan = buildPlan({config(padding() + "PROGRAM_THEME=Mine\r\nWINDOW_BACKGROUND=#102030\r\n"
                                                    "WindowBackground=#000000\r\nNOT_AN_OPTION=1\r\n")},
                                linuxHost(), o);
    const auto theme = rowsKeyed(plan, "PROGRAM_THEME");
    ASSERT_EQ(theme.size(), 1u);
    EXPECT_EQ(theme.front()->disposition, Disposition::Excluded);
    EXPECT_FALSE(theme.front()->selectable);
    for (const auto *key : {"WINDOW_BACKGROUND", "WindowBackground"}) {
        const auto colour = rowsKeyed(plan, key);
        ASSERT_EQ(colour.size(), 1u) << key;
        EXPECT_EQ(colour.front()->disposition, Disposition::Excluded) << key;
        EXPECT_NE(colour.front()->reason.find("per-colour theme settings are gone"), std::string::npos);
    }
    for (const auto *file : {"file:Themes/DarkSentro.txt", "file:Themes/Mine.txt"}) {
        EXPECT_EQ(rowOf(plan, file).disposition, Disposition::Excluded);
        EXPECT_NE(rowOf(plan, file).reason.find("legacy themes are not imported"), std::string::npos);
    }
    const auto unknown = rowsKeyed(plan, "NOT_AN_OPTION");
    ASSERT_EQ(unknown.size(), 1u);
    EXPECT_EQ(unknown.front()->disposition, Disposition::Unresolved);
    EXPECT_EQ(unknown.front()->raw, "1");
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    EXPECT_FALSE(profile.values.contains("program.theme"));
}

TEST(SettingsImport, RetiredOptionsAndActionsAreDroppedWithANotice)
{
    const Plan plan = buildPlan({config(padding() + "TOOLBAR_IDS={\n\tGLOBAL_SAVE_SUBS\n}\r\nTOOLBAR_ALIGNMENT=2\r\n"),
                                 hotkeys("GLOBAL_VIDEO_INDEXING G=Ctrl-Alt-I\r\n5015 S=Ctrl-Alt-J\r\n"
                                         "GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW G=Ctrl-Shift-H\r\n"
                                         "GLOBAL_OPEN_DUMMY_AUDIO G=Ctrl-Alt-B\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    for (const auto *key : {"TOOLBAR_IDS", "TOOLBAR_ALIGNMENT"}) {
        const PlanRow &row = rowOf(plan, std::string("setting:") + key);
        EXPECT_EQ(row.disposition, Disposition::Retired) << key;
        EXPECT_FALSE(row.selectable);
    }
    for (const auto *id : {"shortcut:GLOBAL_VIDEO_INDEXING:G", "shortcut:GLOBAL_VIDEO_INDEXING:S",
                           "shortcut:GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW:G"}) {
        EXPECT_EQ(rowOf(plan, id).disposition, Disposition::Retired) << id;
        EXPECT_NE(rowOf(plan, id).reason.find("retired"), std::string::npos);
    }
    const PlanRow &blank = rowOf(plan, "shortcut:GLOBAL_OPEN_DUMMY_AUDIO:G");
    EXPECT_EQ(blank.disposition, Disposition::Retired);
    EXPECT_NE(blank.reason.find("dummy video"), std::string::npos) << blank.reason;
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    EXPECT_FALSE(profile.values.contains("toolbar.actions"));
    EXPECT_FALSE(profile.values.contains("toolbar.alignment"));
    EXPECT_FALSE(profile.values.contains(std::string(kHotkeysSetting)));
}

TEST(SettingsImport, RetiredConversionShortcutsAreDroppedWithANotice)
{
    const Plan plan = buildPlan({hotkeys("GLOBAL_CONVERT_TO_ASS G=F9\r\nGLOBAL_CONVERT_TO_SRT G=F8\r\n"
                                         "GLOBAL_CONVERT_TO_TMP G=Ctrl-F12\r\nGLOBAL_CONVERT_TO_MDVD G=F10\r\n"
                                         "GLOBAL_CONVERT_TO_MPL2 G=F11\r\nGLOBAL_SAVE_SUBS G=Ctrl-S\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &ass = rowOf(plan, "shortcut:GLOBAL_CONVERT_TO_ASS:G");
    EXPECT_EQ(ass.disposition, Disposition::Retired);
    EXPECT_NE(ass.reason.find("Save as"), std::string::npos) << ass.reason;
    for (const auto *symbol : {"GLOBAL_CONVERT_TO_SRT", "GLOBAL_CONVERT_TO_TMP", "GLOBAL_CONVERT_TO_MDVD",
                               "GLOBAL_CONVERT_TO_MPL2"}) {
        const PlanRow &row = rowOf(plan, std::string("shortcut:") + symbol + ":G");
        EXPECT_EQ(row.disposition, Disposition::Retired) << symbol;
        EXPECT_NE(row.reason.find("Export as"), std::string::npos) << row.reason;
    }
    EXPECT_NE(rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G").disposition, Disposition::Retired);
}

TEST(SettingsImport, RetiredViewArrangementsAndEditorSwitchAreDroppedWithANotice)
{
    const Plan plan = buildPlan({config(padding() + "EDITOR_ON=0\r\n"),
                                 hotkeys("GLOBAL_VIEW_ALL G=Ctrl-1\r\nGLOBAL_VIEW_VIDEO G=Ctrl-2\r\n"
                                         "GLOBAL_VIEW_AUDIO G=Ctrl-3\r\n5034 G=Ctrl-4\r\nGLOBAL_VIEW_SUBS G=Ctrl-5\r\n"
                                         "GLOBAL_EDITOR G=Ctrl-E\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &editorOn = rowOf(plan, "setting:EDITOR_ON");
    EXPECT_EQ(editorOn.disposition, Disposition::Retired);
    EXPECT_FALSE(editorOn.selectable);
    EXPECT_NE(editorOn.reason.find("editor is always shown"), std::string::npos) << editorOn.reason;
    for (const auto *symbol : {"GLOBAL_VIEW_ALL", "GLOBAL_VIEW_VIDEO", "GLOBAL_VIEW_AUDIO", "GLOBAL_VIEW_ONLY_VIDEO",
                               "GLOBAL_VIEW_SUBS"}) {
        const PlanRow &row = rowOf(plan, std::string("shortcut:") + symbol + ":G");
        EXPECT_EQ(row.disposition, Disposition::Retired) << symbol;
        EXPECT_FALSE(row.selectable) << symbol;
        EXPECT_NE(row.reason.find("saved layouts replace the View arrangements"), std::string::npos) << row.reason;
    }
    const PlanRow &editor = rowOf(plan, "shortcut:GLOBAL_EDITOR:G");
    EXPECT_EQ(editor.disposition, Disposition::Retired);
    EXPECT_NE(editor.reason.find("editor is always shown"), std::string::npos) << editor.reason;
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G").disposition, Disposition::Change);
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    EXPECT_FALSE(profile.values.contains("workspace.editorOn"));
    HotkeyMap map;
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_SAVE_SUBS"), GlobalHotkey}).accel, "Ctrl-Alt-S");
    for (const auto *symbol : {"GLOBAL_VIEW_ALL", "GLOBAL_VIEW_ONLY_VIDEO", "GLOBAL_EDITOR"})
        EXPECT_FALSE(map.contains(HotkeyId{hotkeyIdOf(symbol), GlobalHotkey})) << symbol;
}

TEST(SettingsImport, ShortHotkeyFileImportsItsValidBindings)
{
    const Plan plan = buildPlan({hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nGRID_DUPLICATE_LINES S=Ctrl-D\r\n"
                                         "NOT_AN_ACTION G=Ctrl-K\r\nGLOBAL_UNDO G=\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &file = rowOf(plan, "file:Config/Hotkeys.txt");
    EXPECT_EQ(file.disposition, Disposition::Read);
    EXPECT_NE(file.reason.find("C04-short-file"), std::string::npos);
    const PlanRow &save = rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G");
    EXPECT_EQ(save.disposition, Disposition::Change);
    EXPECT_EQ(save.current, SettingValue(std::string("Ctrl-S")));
    EXPECT_TRUE(save.proposedImport);
    EXPECT_EQ(rowOf(plan, "shortcut:GRID_DUPLICATE_LINES:S").disposition, Disposition::Unchanged);
    const PlanRow &unknown = rowOf(plan, "record:Config/Hotkeys.txt:4");
    EXPECT_EQ(unknown.disposition, Disposition::Unresolved);
    EXPECT_EQ(unknown.raw, "NOT_AN_ACTION G=Ctrl-K");
    const PlanRow &blank = rowOf(plan, "record:Config/Hotkeys.txt:5");
    EXPECT_EQ(blank.disposition, Disposition::Unresolved);
    EXPECT_NE(blank.reason.find("no proof of unbinding"), std::string::npos);
    const PlanRow &undo = rowOf(plan, "shortcut:GLOBAL_UNDO:G");
    EXPECT_EQ(undo.disposition, Disposition::Missing);
    EXPECT_TRUE(undo.selectable);
    EXPECT_FALSE(undo.proposedImport);
    EXPECT_NE(undo.reason.find("legacy added its default Ctrl-Z"), std::string::npos);

    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    HotkeyMap map;
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_SAVE_SUBS"), GlobalHotkey}).accel, "Ctrl-Alt-S");
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_UNDO"), GlobalHotkey}).accel, "Ctrl-Z");
    EXPECT_FALSE(profile.values.contains(std::string(kAudioHotkeysSetting)));
}

TEST(SettingsImport, RenamedShortcutsImportByTheirSymbols)
{
    const Plan plan = buildPlan({hotkeys("GLOBAL_OPEN_ASS_PROPERTIES G=Ctrl-Alt-F2\r\nGLOBAL_OPEN_AUTO_SAVE G=Ctrl-Alt-F3\r\n"
                                         "EDITBOX_CHANGE_FONT E=Ctrl-Alt-F4\r\n"),
                                 audioHotkeys("AUDIO_COMMIT A=Ctrl-Alt-F5\r\nAUDIO_COMMIT_ALT A=Ctrl-Alt-F6\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
    HotkeyMap map;
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
    readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kAudioHotkeysSetting))));
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_OPEN_ASS_PROPERTIES"), GlobalHotkey}).accel, "Ctrl-Alt-F2");
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_OPEN_AUTO_SAVE"), GlobalHotkey}).accel, "Ctrl-Alt-F3");
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("EDITBOX_CHANGE_FONT"), EditorHotkey}).accel, "Ctrl-Alt-F4");
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("AUDIO_COMMIT"), AudioHotkey}).accel, "Ctrl-Alt-F5");
    EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("AUDIO_COMMIT_ALT"), AudioHotkey}).accel, "Ctrl-Alt-F6");
    EXPECT_EQ(hotkeyName(hotkeyIdOf("AUDIO_COMMIT")), "Apply changes");
    EXPECT_EQ(hotkeyName(hotkeyIdOf("EDITBOX_CHANGE_FONT")), "Choose font…");
}

TEST(SettingsImport, EmptyAndMalformedHotkeyFiles)
{
    const Plan empty = buildPlan({hotkeys("")}, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(empty, "file:Config/Hotkeys.txt").disposition, Disposition::Read);
    EXPECT_TRUE(proposedRows(empty).empty());

    const Plan noHeader = buildPlan({hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n", "")}, linuxHost(),
                                    readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(noHeader, "file:Config/Hotkeys.txt").disposition, Disposition::Unresolved);
    EXPECT_EQ(rowOf(noHeader, "record:Config/Hotkeys.txt:1").disposition, Disposition::Unresolved);
    EXPECT_TRUE(proposedRows(noHeader).empty());

    const Plan mixed = buildPlan({hotkeys("GLOBAL_SAVE_SUBS X=Ctrl-Alt-S\r\nGLOBAL_UNDO G=Ctrl-Bogus\r\n"
                                          "5000 S=Ctrl-Alt-W\r\n")},
                                 linuxHost(), readBy(ReadBy::Windows));
    EXPECT_NE(rowOf(mixed, "record:Config/Hotkeys.txt:2").reason.find("no window letter"), std::string::npos);
    const PlanRow &invalid = rowOf(mixed, "shortcut:GLOBAL_UNDO:G");
    EXPECT_EQ(invalid.disposition, Disposition::Unresolved);
    EXPECT_NE(invalid.reason.find("\"Bogus\""), std::string::npos);
    EXPECT_EQ(rowOf(mixed, "shortcut:GLOBAL_SAVE_SUBS:S").value, SettingValue(std::string("Ctrl-Alt-W")));
}

TEST(SettingsImport, SemanticVersionHotkeyHeaderIsRead)
{
    const HotkeyFile own = readHotkeyFile("[HikariSub v0.0.1-rc.1]\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n");
    EXPECT_TRUE(own.semanticVersion);
    EXPECT_TRUE(own.accepted);
    EXPECT_FALSE(own.converted);
    EXPECT_EQ(own.version, 0);
    ASSERT_EQ(own.records.size(), 1u);
    for (const std::string_view header : {"[HikariSub v1.2.3]\n", "[HikariSub v0.0.1-rc.1+build.7] \n"}) {
        const HotkeyFile f = readHotkeyFile(std::string(header) + "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n");
        EXPECT_TRUE(f.semanticVersion) << header;
        EXPECT_TRUE(f.accepted) << header;
        EXPECT_FALSE(f.converted) << header;
    }

    for (const ReadBy by : {ReadBy::Windows, ReadBy::Linux}) {
        const Plan plan = buildPlan({hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nNOT_AN_ACTION G=Ctrl-K\r\n", kHeader)},
                                    linuxHost(), readBy(by));
        const PlanRow &file = rowOf(plan, "file:Config/Hotkeys.txt");
        EXPECT_EQ(file.disposition, Disposition::Read);
        EXPECT_NE(file.reason.find("O3-hotkeys-semver-header"), std::string::npos);
        const PlanRow &save = rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G");
        EXPECT_EQ(save.disposition, Disposition::Change);
        EXPECT_EQ(save.value, SettingValue(std::string("Ctrl-Alt-S")));
        EXPECT_EQ(rowOf(plan, "record:Config/Hotkeys.txt:3").disposition, Disposition::Unresolved);
        const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
        HotkeyMap map;
        readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
        EXPECT_EQ(map.at(HotkeyId{hotkeyIdOf("GLOBAL_SAVE_SUBS"), GlobalHotkey}).accel, "Ctrl-Alt-S");
    }

    const HotkeyFile current = readHotkeyFile("[Kainote v0.9.0.1500]\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n");
    EXPECT_FALSE(current.semanticVersion);
    EXPECT_EQ(current.version, 1500);
    EXPECT_TRUE(current.accepted);
    EXPECT_FALSE(current.converted);
    const HotkeyFile old = readHotkeyFile("[Kainote v0.8.0.1100]\nPlayPause W=Space\n");
    EXPECT_TRUE(old.accepted);
    EXPECT_TRUE(old.converted);
    for (const std::string_view header : {"[Kainote v0.8.0.487]\n", "[HikariSub v0.0]\n", "[HikariSub v1.2.3.x]\n"}) {
        const HotkeyFile f = readHotkeyFile(std::string(header) + "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\n");
        EXPECT_FALSE(f.semanticVersion) << header;
        EXPECT_FALSE(f.accepted) << header;
    }
    const Plan outdated = buildPlan({hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n", "[Kainote v0.8.0.487]\r\n")},
                                    linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(outdated, "file:Config/Hotkeys.txt").disposition, Disposition::Unresolved);
    EXPECT_EQ(rowOf(outdated, "record:Config/Hotkeys.txt:2").disposition, Disposition::Unresolved);
    EXPECT_TRUE(proposedRows(outdated).empty());
}

TEST(SettingsImport, OldHotkeyNamesAreConvertedAndAbsentTargetsStayUnresolved)
{
    const Plan plan = buildPlan({hotkeys("PlayPause W=Space\r\nPlus5SecondG G=Ctrl-Alt-Right\r\n",
                                         "[Kainote v0.8.0.1100]\r\n")},
                                linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &play = rowOf(plan, "shortcut:VIDEO_PLAY_PAUSE:V");
    EXPECT_NE(play.reason.find("renamed from PlayPause"), std::string::npos);
    EXPECT_EQ(play.disposition, Disposition::Unchanged);
    const PlanRow &absent = rowOf(plan, "record:Config/Hotkeys.txt:3");
    EXPECT_EQ(absent.disposition, Disposition::Unresolved);
    EXPECT_NE(absent.reason.find("GLOBAL_5_SECONDS_FORWARD"), std::string::npos);
}

TEST(SettingsImport, ExitOnAltF4MovesToCloseWindowAndExitOnAnyOtherKeyStays)
{
    const auto hasRow = [](const Plan &plan, std::string_view id) {
        return std::ranges::any_of(plan.rows, [&](const PlanRow &r) { return r.id == id; });
    };
    for (const auto &[body, header] : {std::pair{"GLOBAL_QUIT G=Alt-F4\r\n", kBuildHeader},
                                       std::pair{"Quit G=Alt-F4\r\n", std::string_view("[Kainote v0.8.0.1100]\r\n")}}) {
        const Plan plan = buildPlan({hotkeys(body, header)}, linuxHost(), readBy(ReadBy::Windows));
        const PlanRow &close = rowOf(plan, "shortcut:GLOBAL_CLOSE_WINDOW:G");
        EXPECT_EQ(close.binding, (HotkeyId{kGlobalCloseWindow, GlobalHotkey})) << body;
        EXPECT_EQ(close.destination, "GLOBAL_CLOSE_WINDOW (Global)");
        EXPECT_EQ(close.value, SettingValue(std::string("Alt-F4")));
        EXPECT_EQ(close.disposition, Disposition::Unchanged);
        EXPECT_NE(close.reason.find("as Close window"), std::string::npos) << close.reason;
        EXPECT_FALSE(hasRow(plan, "shortcut:GLOBAL_QUIT:G")) << body;
    }

    for (const char *accel : {"Ctrl-Q", "Ctrl-Alt-F4"}) {
        const Plan plan = buildPlan({hotkeys("GLOBAL_QUIT G=" + std::string(accel) + "\r\n")}, linuxHost(),
                                    readBy(ReadBy::Windows));
        const PlanRow &exit = rowOf(plan, "shortcut:GLOBAL_QUIT:G");
        EXPECT_EQ(exit.binding, (HotkeyId{kGlobalQuit, GlobalHotkey}));
        EXPECT_EQ(exit.value, SettingValue(std::string(accel)));
        EXPECT_EQ(exit.disposition, Disposition::Change);
        EXPECT_TRUE(exit.proposedImport) << exit.reason;
        EXPECT_EQ(exit.reason.find("Close window"), std::string::npos) << exit.reason;
        const Profile profile = applyPlan(plan, proposedRows(plan), linuxHost());
        HotkeyMap map;
        readHotkeyLines(map, std::get<std::vector<std::string>>(profile.values.at(std::string(kHotkeysSetting))));
        const HotkeyId exitKey{kGlobalQuit, GlobalHotkey}, closeKey{kGlobalCloseWindow, GlobalHotkey};
        ASSERT_TRUE(map.contains(exitKey));
        EXPECT_EQ(map[exitKey].accel, accel);
        ASSERT_TRUE(map.contains(closeKey));
        EXPECT_EQ(map[closeKey].accel, "Alt-F4");
    }
}

TEST(SettingsImport, LaterBindingsSupersedeAndConflictsAreShown)
{
    std::string body = "GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\nGLOBAL_SAVE_SUBS G=Ctrl-Alt-Q\r\nGLOBAL_UNDO G=Ctrl-S\r\n";
    const Plan plan = buildPlan({hotkeys(body)}, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(plan, "record:Config/Hotkeys.txt:2").disposition, Disposition::Superseded);
    EXPECT_EQ(rowOf(plan, "shortcut:GLOBAL_SAVE_SUBS:G").value, SettingValue(std::string("Ctrl-Alt-Q")));
    const PlanRow &undo = rowOf(plan, "shortcut:GLOBAL_UNDO:G");
    EXPECT_EQ(undo.disposition, Disposition::Change);
    EXPECT_EQ(undo.reason.find("the default binding of"), std::string::npos);

    Destination users = linuxHost();
    HotkeyMap mine;
    loadDefaultHotkeys(mine, false);
    mine[HotkeyId{hotkeyIdOf("GLOBAL_HISTORY"), GlobalHotkey}].accel = "Ctrl-Alt-H";
    users.values[std::string(kHotkeysSetting)] = hotkeyLines(mine, false);
    const Plan conflict = buildPlan({hotkeys("GLOBAL_REDO G=Ctrl-Alt-H\r\n")}, users,
                                    readBy(ReadBy::Windows));
    const PlanRow &redo = rowOf(conflict, "shortcut:GLOBAL_REDO:G");
    EXPECT_FALSE(redo.proposedImport);
    EXPECT_NE(redo.reason.find("your binding of GLOBAL_HISTORY has these keys"), std::string::npos);
}

TEST(SettingsImport, MacroBindingsUseTheFileNameAndOrdinalAlias)
{
    Destination d = linuxHost();
    d.macroProblem = [](std::string_view alias) {
        return alias == "dup.lua:1" ? std::string("two scripts are named dup.lua") : std::string();
    };
    const Plan plan = buildPlan({hotkeys("Script tools.lua-2=Ctrl-Shift-A\r\nScript dup.lua-1=Ctrl-Shift-B\r\n"
                                         "Script nameless=Ctrl-Shift-C\r\nScript blank.lua-1=\r\n")},
                                d, readBy(ReadBy::Windows));
    const PlanRow &tools = rowOf(plan, "macro:Script tools.lua-2");
    EXPECT_EQ(tools.kind, RowKind::Macro);
    EXPECT_EQ(tools.destination, "tools.lua:2");
    EXPECT_EQ(tools.value, SettingValue(std::string("Ctrl+Shift+A")));
    EXPECT_TRUE(tools.proposedImport);
    EXPECT_NE(rowOf(plan, "macro:Script dup.lua-1").reason.find("two scripts are named dup.lua"), std::string::npos);
    EXPECT_EQ(rowOf(plan, "record:Config/Hotkeys.txt:4").disposition, Disposition::Unresolved);
    EXPECT_EQ(rowOf(plan, "record:Config/Hotkeys.txt:5").disposition, Disposition::Unresolved);

    const Profile profile = applyPlan(plan, {"macro:Script tools.lua-2"}, d);
    EXPECT_EQ(profile.values.at(std::string(kAutomationHotkeysSetting)),
              SettingValue(std::vector<std::string>{"Script tools.lua-2\tCtrl+Shift+A\t\t"}));

    Destination bound = destinationOf(profile, d);
    const Plan again = buildPlan({hotkeys("Script tools.lua-2=Ctrl-Shift-Z\r\n")}, bound, readBy(ReadBy::Windows));
    EXPECT_FALSE(rowOf(again, "macro:Script tools.lua-2").proposedImport);
}

TEST(SettingsImport, ForeignAndMissingPathsAreReportedNotRepaired)
{
    EXPECT_TRUE(isForeignPath("D:\\media\\a.ass", false));
    EXPECT_TRUE(isForeignPath("\\\\server\\share", false));
    EXPECT_FALSE(isForeignPath("/home/u/a.ass", false));
    EXPECT_TRUE(isForeignPath("/home/u/a.ass", true));
    EXPECT_FALSE(isForeignPath("D:\\media\\a.ass", true));

    Destination d = linuxHost();
    d.pathExists = [](std::string_view p) { return p != "/gone/b.ass"; };
    const std::string body = padding() + "SUBS_RECENT_FILES={\n\tD:\\media\\a.ass\n\t/gone/b.ass\n\t/here/c.ass\n}\r\n"
                                         "EXTERNAL_FONTS_DIRECTORY=D:\\fonts\r\n";
    const Plan plan = buildPlan({config(body)}, d, readBy(ReadBy::Windows));
    const PlanRow &recent = rowOf(plan, "setting:recent.subtitles");
    EXPECT_EQ(recent.disposition, Disposition::Change);
    EXPECT_EQ(recent.unresolvedPaths, (std::vector<std::string>{"D:\\media\\a.ass", "/gone/b.ass"}));
    EXPECT_EQ(recent.value,
              SettingValue(std::vector<std::string>{"D:\\media\\a.ass", "/gone/b.ass", "/here/c.ass"}));
    const auto fonts = rowsKeyed(plan, "EXTERNAL_FONTS_DIRECTORY");
    ASSERT_EQ(fonts.size(), 1u);
    EXPECT_EQ(fonts.front()->disposition, Disposition::Unresolved);
    EXPECT_FALSE(fonts.front()->selectable);
    EXPECT_EQ(fonts.front()->unresolvedPaths, (std::vector<std::string>{"D:\\fonts"}));

    const Profile first = applyPlan(plan, proposedRows(plan), d);
    const Plan second = buildPlan({config(body)}, destinationOf(first, d), readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(second, "setting:recent.subtitles").disposition, Disposition::Unchanged);
    EXPECT_EQ(applyPlan(second, proposedRows(second), destinationOf(first, d)), first);
}

TEST(SettingsImport, ARendererThatIsNotInstalledStaysUnresolved)
{
    const std::string body = padding() + "VSFILTER_INSTANCE=vsfiltermod_textsub\r\n";
    Destination noCsri = linuxHost();
    noCsri.rendererInstalled = [](std::string_view name) { return name == "libass"; };
    const Plan plan = buildPlan({config(body)}, noCsri, readBy(ReadBy::Windows));
    const PlanRow &row = rowOf(plan, "setting:video.subtitleProvider");
    EXPECT_EQ(row.disposition, Disposition::Unresolved);
    EXPECT_FALSE(row.selectable);
    EXPECT_FALSE(row.proposedImport);
    EXPECT_NE(row.reason.find("not installed here"), std::string::npos) << row.reason;
    EXPECT_FALSE(proposedRows(plan).contains("setting:video.subtitleProvider"));
    EXPECT_FALSE(applyPlan(plan, {"setting:video.subtitleProvider"}, noCsri).values.contains("video.subtitleProvider"));
    const Plan libass = buildPlan({config(padding() + "VSFILTER_INSTANCE=libass\r\n")}, noCsri, readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(libass, "setting:video.subtitleProvider").disposition, Disposition::Change);
    EXPECT_TRUE(rowOf(libass, "setting:video.subtitleProvider").proposedImport);

    Destination package = linuxHost();
    package.windowsHost = true;
    package.rendererInstalled = [](std::string_view name) { return name == "libass" || name == "vsfiltermod_textsub"; };
    const Plan installed = buildPlan({config(body)}, package, readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(installed, "setting:video.subtitleProvider").disposition, Disposition::Change);
    EXPECT_TRUE(rowOf(installed, "setting:video.subtitleProvider").proposedImport);
    EXPECT_EQ(applyPlan(installed, proposedRows(installed), package).values.at("video.subtitleProvider"),
              SettingValue(std::string("vsfiltermod_textsub")));
    const Plan xy = buildPlan({config(padding() + "VSFILTER_INSTANCE=xy-vsfilter_textsub\r\n")}, package,
                              readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(xy, "setting:video.subtitleProvider").disposition, Disposition::Unresolved);
    EXPECT_FALSE(rowOf(xy, "setting:video.subtitleProvider").proposedImport);
    EXPECT_FALSE(applyPlan(xy, proposedRows(xy), package).values.contains("video.subtitleProvider"));
}

TEST(SettingsImport, CurrentChoicesAreKeptUnlessChosen)
{
    Destination d = linuxHost();
    d.values["grid.font"] = std::string("Mine");
    const Plan plan = buildPlan({config(padding() + "GRID_FONT=Arial\r\nGRID_FONT_SIZE=12\r\n")}, d,
                                readBy(ReadBy::Windows));
    const PlanRow &font = rowOf(plan, "setting:grid.font");
    EXPECT_EQ(font.disposition, Disposition::Change);
    EXPECT_EQ(font.current, SettingValue(std::string("Mine")));
    EXPECT_FALSE(font.proposedImport);
    EXPECT_TRUE(rowOf(plan, "setting:grid.fontSize").proposedImport);
    auto chosen = proposedRows(plan);
    chosen.insert("setting:grid.font");
    EXPECT_EQ(applyPlan(plan, chosen, d).values.at("grid.font"), SettingValue(std::string("Arial")));
    EXPECT_EQ(applyPlan(plan, proposedRows(plan), d).values.at("grid.font"), SettingValue(std::string("Mine")));
}

TEST(SettingsImport, TheOldPreviewTextDefaultImportsAsTheNewOne)
{
    const SettingValue fresh(std::string(reinterpret_cast<const char *>(u8"光 Hikari 日本")));
    const Plan plan = buildPlan({config(padding() + reinterpret_cast<const char *>(u8"STYLE_PREVIEW_TEXT=Podgląd\r\n"))},
                                linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &old = rowOf(plan, "setting:styles.previewText");
    EXPECT_EQ(old.value, fresh);
    EXPECT_EQ(old.disposition, Disposition::Unchanged);
    const Plan mine = buildPlan({config(padding() + "STYLE_PREVIEW_TEXT=Mine\r\n")}, linuxHost(), readBy(ReadBy::Windows));
    const PlanRow &chosen = rowOf(mine, "setting:styles.previewText");
    EXPECT_EQ(chosen.value, SettingValue(std::string("Mine")));
    EXPECT_TRUE(chosen.proposedImport);
}

TEST(SettingsImport, TheAudioPanelArrangementIsLeftAsItIs)
{
    Destination d = linuxHost();
    const SettingValue mine = std::vector<std::string>{"goto", "sliders"};
    d.values["audio.panelControls"] = mine;
    const Plan plan = buildPlan({config(padding() + "AUDIO_DELAY=40\r\n"),
                                 audioConfig(padding() + "AUDIO_VOLUME=20\r\n", "[HikariSub v0.0.0]\r\n")},
                                d, readBy(ReadBy::Windows));
    for (const auto &row : plan.rows)
        EXPECT_EQ(row.id.find("audio.panelControls"), std::string::npos) << row.id;
    const Profile imported = applyPlan(plan, proposedRows(plan), d);
    EXPECT_EQ(imported.values.at("audio.volume"), SettingValue(std::int64_t{20}));
    EXPECT_EQ(imported.values.at("audio.panelControls"), mine);
}

TEST(SettingsImport, RepeatedImportIsANoOpAndLaterEditsAreKept)
{
    const std::vector<SourceFile> sources = {
        config(padding() + "GRID_FONT=Arial\r\nGRID_FONT_SIZE=12\r\n"),
        hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n"),
        source(SourceKind::Rules, "Config/Rules.txt", "1\ta\tb\n"),
        source(SourceKind::UserDictionary, "Dictionary/UserDic.udic", "słowo\n"),
    };
    const Destination start = linuxHost();
    const Plan plan = buildPlan(sources, start, readBy(ReadBy::Windows));
    auto chosen = proposedRows(plan);
    chosen.erase("setting:grid.fontSize");
    const Profile imported = applyPlan(plan, chosen, start);
    EXPECT_FALSE(imported.files.contains("rules.toml"));
    EXPECT_EQ(imported.files.at("Dictionary/UserDic.udic"), "słowo\n");
    const Receipt receipt = receiptOf(plan, chosen, "default");
    EXPECT_TRUE(receipt.kept.contains("setting:grid.fontSize"));

    PlanOptions o = readBy(ReadBy::Windows);
    o.previous = &receipt;
    const Destination after = destinationOf(imported);
    const Plan again = buildPlan(sources, after, o);
    EXPECT_FALSE(rowOf(again, "setting:grid.fontSize").proposedImport);
    EXPECT_EQ(rowOf(again, "setting:grid.font").disposition, Disposition::Unchanged);
    EXPECT_EQ(rowOf(again, "collection:Dictionary/UserDic.udic").disposition, Disposition::Unchanged);
    EXPECT_EQ(applyPlan(again, proposedRows(again), after), imported);
    EXPECT_TRUE(receiptOf(again, proposedRows(again), "default").sameIdentity(receipt));

    Destination edited = after;
    edited.values["grid.font"] = std::string("Edited");
    const Plan third = buildPlan(sources, edited, o);
    const PlanRow &font = rowOf(third, "setting:grid.font");
    EXPECT_EQ(font.disposition, Disposition::Change);
    EXPECT_FALSE(font.proposedImport);
    EXPECT_NE(font.reason.find("changed since the last import"), std::string::npos);

    std::vector<SourceFile> changed = sources;
    changed[0] = config(padding() + "GRID_FONT=Verdana\r\nGRID_FONT_SIZE=12\r\n");
    const Plan fresh = buildPlan(changed, after, o);
    const PlanRow &verdana = rowOf(fresh, "setting:grid.font");
    EXPECT_EQ(verdana.disposition, Disposition::Change);
    EXPECT_TRUE(verdana.proposedImport);
    EXPECT_FALSE(receiptOf(fresh, proposedRows(fresh), "default").sameIdentity(receipt));
}

TEST(SettingsImport, CollectionsAreCarriedOverByteForByte)
{
    Destination d = linuxHost();
    d.files["rules.toml"] = DestinationFile{"mine", fakeHash("mine")};
    d.bundledDictionaries = {"en_US"};
    const Plan plan = buildPlan({source(SourceKind::Dictionary, "Dictionary/en_US.dic", "dic"),
                                 source(SourceKind::Dictionary, "Dictionary/en_US.aff", "aff"),
                                 source(SourceKind::Dictionary, "Dictionary/pl_PL.dic", "dic")},
                                d, readBy(ReadBy::Windows));
    const PlanRow &en = rowOf(plan, "collection:Dictionary/en_US");
    EXPECT_EQ(en.files, (std::vector<std::string>{"Dictionary/en_US.dic", "Dictionary/en_US.aff"}));
    EXPECT_NE(en.reason.find("would shadow"), std::string::npos);
    EXPECT_FALSE(en.proposedImport);
    EXPECT_EQ(rowOf(plan, "collection:Dictionary/pl_PL").disposition, Disposition::Unresolved);
    const Profile p = applyPlan(plan, {"collection:Dictionary/en_US"}, d);
    EXPECT_EQ(p.files.at("Dictionary/en_US.aff"), "aff");
    EXPECT_FALSE(p.files.contains("Dictionary/pl_PL.dic"));
}

TEST(SettingsImport, TheRemovedFixMinorErrorsRulesAreRetired)
{
    Destination d = linuxHost();
    d.files["rules.toml"] = DestinationFile{"mine", fakeHash("mine")};
    const Plan plan = buildPlan({source(SourceKind::Rules, "Config/Rules.txt", "rules\r\n"),
                                 hotkeys("GLOBAL_MISSPELLS_REPLACER G=Ctrl-Alt-M\r\n")},
                                d, readBy(ReadBy::Windows));
    const PlanRow &rules = rowOf(plan, "file:Config/Rules.txt");
    EXPECT_EQ(rules.disposition, Disposition::Retired);
    EXPECT_FALSE(rules.selectable);
    EXPECT_NE(rules.reason.find("Fix minor errors was removed"), std::string::npos) << rules.reason;
    EXPECT_EQ(plan.row("collection:rules.toml"), nullptr);
    EXPECT_TRUE(plan.files.empty());
    const PlanRow &binding = rowOf(plan, "shortcut:GLOBAL_MISSPELLS_REPLACER:G");
    EXPECT_EQ(binding.disposition, Disposition::Retired);
    EXPECT_NE(binding.reason.find("Fix minor errors was removed"), std::string::npos) << binding.reason;
    const Profile profile = applyPlan(plan, proposedRows(plan), d);
    EXPECT_EQ(profile, profileOf(d));
}

TEST(SettingsImport, AmbiguousEncodingNeedsAnExplicitInterpretation)
{
    const SourceFile latin = config(padding() + "GRID_FONT=Caf\xE9\r\n");
    const Plan plan = buildPlan({latin}, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_TRUE(plan.ambiguousEncoding);
    EXPECT_EQ(rowOf(plan, "file:Config/Config.txt").disposition, Disposition::Unresolved);
    EXPECT_EQ(plan.row("setting:grid.font"), nullptr);
    PlanOptions o = readBy(ReadBy::Windows);
    o.interpretation = Interpretation::Windows1252;
    const Plan chosen = buildPlan({latin}, linuxHost(), o);
    EXPECT_FALSE(chosen.ambiguousEncoding);
    EXPECT_EQ(rowOf(chosen, "setting:grid.font").value, SettingValue(std::string("Café")));
    EXPECT_NE(rowOf(chosen, "file:Config/Config.txt").reason.find("Windows-1252"), std::string::npos);

    std::string utf16 = "\xFF\xFE";
    for (const char c : std::string(kHeader) + padding() + "GRID_FONT=Arial\r\n") {
        utf16 += c;
        utf16 += '\0';
    }
    const Plan wide = buildPlan({source(SourceKind::Config, "Config/Config.txt", utf16)}, linuxHost(),
                                readBy(ReadBy::Windows));
    EXPECT_EQ(rowOf(wide, "setting:grid.font").value, SettingValue(std::string("Arial")));
}

TEST(SettingsImport, PlanSourcesAreTheSnapshotsHashes)
{
    const std::vector<SourceFile> sources = {hotkeys("GLOBAL_SAVE_SUBS G=Ctrl-Alt-S\r\n"),
                                             config(padding() + "GRID_FONT=Arial\r\n")};
    const Plan plan = buildPlan(sources, linuxHost(), readBy(ReadBy::Windows));
    EXPECT_EQ(plan.sources, (std::vector<std::pair<std::string, std::string>>{
                                {"Config/Config.txt", sources[1].sha256}, {"Config/Hotkeys.txt", sources[0].sha256}}));
    EXPECT_EQ(plan.mappingVersion, kMappingVersion);
}
