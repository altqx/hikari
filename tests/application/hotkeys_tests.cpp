#include "hikari/application/hotkeys.h"
#include "hikari/application/hotkey_order.h"
#include "hikari/regex/regex.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <cctype>
#include <fstream>
#include <map>
#include <set>
#include <sstream>
#include <string_view>

using namespace hikari::application;

namespace {

std::string readFile(const std::string &path)
{
    std::ifstream f(path, std::ios::binary);
    std::stringstream s;
    s << f.rdbuf();
    return s.str();
}

const std::map<std::string, int> &ids()
{
    static const auto table = [] {
        std::map<std::string, int> out;
        for (const auto &a : hotkeyActions().first(kLegacyHotkeyActions))
            out[std::string(a.symbol)] = a.id;
        return out;
    }();
    return table;
}

HotkeyList::Row rowNamed(const HotkeyList &list, const std::string &text)
{
    const int i = list.find(text);
    EXPECT_GE(i, 0) << text;
    return i >= 0 ? list.row(i) : HotkeyList::Row{};
}

constexpr int kSave = 5000;
constexpr int kHistory = 5008;
constexpr int kDuplicate = 4527;
constexpr int kNextDoubtful = 3017;

struct ToolCommand {
    int id;
    const char *symbol, *name, *accel;
};
constexpr ToolCommand kToolCommands[] = {
        {2022, "VIDEO_TOOL_CROSSHAIR", "Position pointer", "X"},
        {2023, "VIDEO_TOOL_POSITION", "Text positioning", "P"},
        {2024, "VIDEO_TOOL_MOVE", "Text moving", "G"},
        {2025, "VIDEO_TOOL_SCALE", "Text scaling", "S"},
        {2026, "VIDEO_TOOL_ROTATION_Z", "Text Z rotation", "R"},
        {2027, "VIDEO_TOOL_ROTATION_XY", "Text X / Y rotation", "T"},
        {2028, "VIDEO_TOOL_RECTANGLE_CLIP", "Rectangle clipping", "C"},
        {2029, "VIDEO_TOOL_VECTOR_CLIP", "Vector clipping", "V"},
        {2030, "VIDEO_TOOL_DRAWING", "Vector drawing", "D"},
        {2031, "VIDEO_TOOL_POSITION_SHIFTER", "Position shifter", "A"},
        {2032, "VIDEO_TOOL_HYDRA", "Hydra", "H"},
        {2033, "VIDEO_TOOL_PERSPECTIVE", "Perspective", "Q"},
        {2043, "VIDEO_TOOL_GRADIENT", "Gradient", "W"},
        {2044, "VIDEO_TOOL_TEXT_ON_PATH", "Text on path", ""},
};

}

TEST(Hotkeys, ActionTableIsLegacyIdsAndTheMigrationMap)
{
    ASSERT_EQ(ids().size(), 243u);
    ASSERT_EQ(hotkeyActions().size(), 493u);
    for (const auto &a : hotkeyActions().first(kLegacyHotkeyActions)) {
        EXPECT_EQ(hotkeyIdOf(a.symbol), a.id);
        EXPECT_EQ(hotkeySymbol(a.id), a.symbol);
    }
    for (const auto &a : hotkeyActions().subspan(kLegacyHotkeyActions)) {
        EXPECT_FALSE(ids().contains(std::string(a.symbol))) << a.symbol;
        EXPECT_TRUE(std::ranges::none_of(ids(), [&](const auto &l) { return l.second == a.id; })) << a.symbol;
        const bool editor = std::string_view(a.symbol).starts_with("EDITBOX_");
        const bool audio = a.id >= 1028 && a.id <= 1035;
        EXPECT_EQ(hotkeyType(a.id), editor                         ? EditorHotkey
                                    : a.id >= kNodeGraphFirst      ? NodeGraphHotkey
                                    : a.id >= 2021 && a.id <= 2046 ? VideoHotkey
                                    : audio                        ? AudioHotkey
                                                                   : GlobalHotkey)
            << a.symbol;
        EXPECT_EQ(hotkeyIdOf(a.symbol), a.id);
        EXPECT_EQ(hotkeySymbol(a.id), a.symbol);
    }
    EXPECT_EQ(hotkeyIdOf("GLOBAL_EDITOR_HIDE_TAGS"), 5169);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_RENDER_COST"), 5170);
    EXPECT_EQ(hotkeyIdOf("VIDEO_FULLSCREEN_BAR"), 2021);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TRANSLATION_MODE"), 5171);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_PLACE_RUN_1"), 3020);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_PLACE_RUN_9"), 3028);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_PLACE_NEXT_RUN"), 3029);
    EXPECT_EQ(hotkeyIdOf("AUDIO_KARAOKE_SPLIT"), 1028);
    EXPECT_EQ(hotkeyIdOf("AUDIO_KARAOKE_KF"), 1029);
    EXPECT_EQ(hotkeyIdOf("AUDIO_TAP"), 1030);
    EXPECT_EQ(hotkeyIdOf("AUDIO_SPEED_DOWN"), 1031);
    EXPECT_EQ(hotkeyIdOf("AUDIO_SPEED_UP"), 1032);
    EXPECT_EQ(hotkeyIdOf("AUDIO_GOTO_START"), 1033);
    EXPECT_EQ(hotkeyIdOf("AUDIO_GOTO_END"), 1034);
    EXPECT_EQ(hotkeyIdOf("AUDIO_COMMIT_DEFAULT"), 1035);
    for (const auto &tool : kToolCommands)
        EXPECT_EQ(hotkeyIdOf(tool.symbol), tool.id) << tool.symbol;
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CHECK_KARAOKE"), 5172);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_AUTOMATION_REPEAT_LAST_RUN"), 5173);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_KANJI_TIMER"), 5174);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_GETTING_STARTED"), 5176);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_EXPORT_SUBS_AS"), 5212);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_FIND_PREVIOUS"), 5213);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHOW_TIMING_POSTPROCESSOR"), 5214);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TIMING_POSTPROCESSOR"), 5215);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TOGGLE_LOCK_LAYOUT"), 5230);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TOGGLE_LEFT_SIDE_BAR"), 5339);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TOGGLE_RIGHT_SIDE_BAR"), 5340);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SWAP_SIDE_BARS"), 5341);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_AUTOMATION_RERUN_LAST_MACRO"), 5342);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_QUICK_OPEN"), 5343);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_COMMAND_PALETTE"), 5344);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CLEAR_COMMAND_HISTORY"), 5345);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SAVE_KEYFRAMES"), 5350);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CLOSE_KEYFRAMES"), 5351);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REMOVE_TEXT_KEEP_TAGS"), 5357);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_GRID_MARK_CURRENT_FRAME"), 5358);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SPLIT_BY_KARAOKE"), 5359);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_JOIN_AS_KARAOKE"), 5360);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_HIDE_TAGS"), 5029);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_GRID_TAGS_SHOW"), 5354);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_GRID_TAGS_REPLACE"), 5355);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_GRID_TAGS_HIDE"), 5356);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REOPEN_WITH_ENCODING"), 5371);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_OPEN_ATTACHMENTS"), 5372);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_QUICK_FIX"), 5373);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_FULL_SCREEN_TYPESETTING"), 5374);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_IMPORT_TEXT"), 5375);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_TRIGGER_COMPLETION"), 3126);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_SPLIT_AT_CURSOR_ESTIMATE"), 3120);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_SPLIT_AT_CURSOR_KEEP"), 3121);
    EXPECT_EQ(hotkeyIdOf("EDITBOX_SPLIT_AT_CURSOR_VIDEO"), 3122);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SAVE_SELECTED_AUDIO"), 5349);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_JUMP_TO"), 5361);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_50"), 5362);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_100"), 5363);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_200"), 5364);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_IN"), 5365);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_OUT"), 5366);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_FIT"), 5367);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS"), 5368);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_NEXT_SUBTITLE_BOUNDARY"), 5369);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PREVIOUS_SUBTITLE_BOUNDARY"), 5370);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_JOIN_PREVIOUS_AUDIO_SELECTION"), 5216);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHIFT_FRAMES_TO_VIDEO_START"), 5217);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHIFT_FRAMES_TO_VIDEO_END"), 5218);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_START"), 5219);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHIFT_FOLLOWING_FRAMES_TO_VIDEO_END"), 5220);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SNAP_START_TO_PREVIOUS_KEYFRAME"), 5318);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SNAP_START_TO_NEXT_KEYFRAME"), 5319);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SNAP_END_TO_PREVIOUS_KEYFRAME"), 5320);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SNAP_END_TO_NEXT_KEYFRAME"), 5321);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ADD_LEAD_IN"), 5322);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REMOVE_LEAD_IN"), 5323);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ADD_LEAD_OUT"), 5324);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REMOVE_LEAD_OUT"), 5325);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_START_FRAME_EARLIER"), 5326);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_START_FRAME_LATER"), 5327);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_END_FRAME_EARLIER"), 5328);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_END_FRAME_LATER"), 5329);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_EXTEND_PREVIOUS_TO_START"), 5330);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_EXTEND_NEXT_TO_END"), 5331);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TIMING_ASSISTANT"), 5332);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TIMING_ASSISTANT_ACCEPT"), 5333);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SNAP_TO_SCENE"), 5346);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_END_LATER_SHIFT_FOLLOWING"), 5347);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_END_EARLIER_SHIFT_FOLLOWING"), 5348);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHOW_EXPLORER"), 5337);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_INSERT_HARD_SPACE"), 5228);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PLUGINS"), 5231);
    EXPECT_EQ(hotkeyIdOf("VIDEO_VECTOR_CLIP_DRAG"), 2034);
    EXPECT_EQ(hotkeyIdOf("VIDEO_VECTOR_CLIP_INVERT"), 2040);
    EXPECT_EQ(hotkeyIdOf("VIDEO_VECTOR_CLIP_FREEHAND"), 2045);
    EXPECT_EQ(hotkeyIdOf("VIDEO_COMPARE_SOURCE"), 2046);
    EXPECT_EQ(hotkeyIdOf("VIDEO_COPY_SUBTITLES_TO_CLIPBOARD"), 2041);
    EXPECT_EQ(hotkeyIdOf("VIDEO_SAVE_SUBTITLES_TO_PNG"), 2042);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_RELOAD_VIDEO"), 5232);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_RELOAD_AUDIO"), 5233);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHOW_QC_NOTES"), 5241);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_NEXT_QC_NOTE"), 5242);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PREVIOUS_QC_NOTE"), 5243);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ADD_QC_NOTE"), 5254);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_MOVE_TAB_TO_NEW_WINDOW"), 5221);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_MOVE_TAB_TO_WINDOW"), 5222);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CLOSE_WINDOW"), 5263);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_IMPORT_LYRICS"), 5268);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CENTER_TIMES_IN_FRAMES"), 5229);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_TO_VIDEO"), 5238);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_IMPORT_LEGACY_SETTINGS"), 5223);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_OPEN_TIMECODES"), 5234);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SAVE_TIMECODES"), 5235);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CLOSE_TIMECODES"), 5236);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_VIDEO_DETAILS"), 5237);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_NODE_EFFECTS"), 5244);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PERSPECTIVE_TRACKING"), 5240);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_APPLY_MOTION_DATA"), 5257);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REVERT_MOTION_DATA"), 5258);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_COPY_MOTION_DATA"), 5259);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_COPY_POWER_PIN_TRACK"), 5260);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_EXTEND_TRACKED_LINES"), 5261);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_EXTRAPOLATE_MOVE"), 5262);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_BLUR_AND_GLOW_LAYERS"), 5264);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_BLUR_AND_GLOW_LAYERS_REPEAT"), 5265);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TYPESETTING_GRAPH"), 5338);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REMOVE_TAGS"), 5266);
    EXPECT_EQ(hotkeyIdOf("GRID_SPLIT_AT_TAG_BLOCKS"), 4557);
    EXPECT_EQ(hotkeyIdOf("GRID_SPLIT_EVERY_N"), 4558);
    EXPECT_EQ(hotkeyIdOf("GRID_MOVE_UP"), 4559);
    EXPECT_EQ(hotkeyIdOf("GRID_MOVE_DOWN"), 4560);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_INTERPOLATE_LINES"), 5267);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_INSERT_BALANCED_BREAK"), 5271);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_MOVE_BREAK_LEFT"), 5272);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_MOVE_BREAK_RIGHT"), 5273);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_REMOVE_BREAKS"), 5274);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY"), 5275);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_LOWERCASE"), 5276);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_UPPERCASE"), 5277);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_TITLE_CASE"), 5278);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_SENTENCE_CASE"), 5279);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_FULL_WIDTH"), 5280);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_TEXT_HALF_WIDTH"), 5281);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SWAP_DIALOGUE_ALTERNATIVES"), 5282);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN1"), 5285);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN2"), 5286);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN3"), 5287);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN4"), 5288);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN5"), 5289);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN6"), 5290);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN7"), 5291);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN8"), 5292);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGNMENT_KEEP_POSITION_AN9"), 5293);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_LEFT_EDGES"), 5294);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_CENTRES"), 5295);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_RIGHT_EDGES"), 5296);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_TOP_EDGES"), 5297);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_MIDDLES"), 5298);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_ALIGN_BOTTOM_EDGES"), 5299);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_DISTRIBUTE_HORIZONTALLY"), 5334);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_DISTRIBUTE_VERTICALLY"), 5335);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_POSITION_TO_MARGINS"), 5336);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_MARGINS_TO_POSITION"), 5303);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PHANTOM_KEEP_START"), 5304);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PHANTOM_KEEP_END"), 5305);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_BLUR"), 5306);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_BLUR_BACK"), 5307);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_BORD"), 5308);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_BORD_BACK"), 5309);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_SHAD"), 5310);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_SHAD_BACK"), 5311);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_ALPHA"), 5312);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_ALPHA_BACK"), 5313);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_AN"), 5314);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_AN_BACK"), 5315);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_FSP"), 5316);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_CYCLE_FSP_BACK"), 5317);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_KEEP_AI_CHANGE"), 5245);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_UNDO_AI_CHANGE"), 5246);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_NEXT_AI_CHANGE"), 5247);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_PREVIOUS_AI_CHANGE"), 5248);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_KEEP_ALL_AI_CHANGES"), 5249);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_UNDO_ALL_AI_CHANGES"), 5250);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHOW_AI_REVIEW"), 5251);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_SHOW_AI_AGENT"), 5252);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_NEW_AI_THREAD"), 5253);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_AI_ACTIONS"), 5283);
    EXPECT_EQ(hotkeyIdOf("GLOBAL_REPEAT_AI_ACTION"), 5284);
    for (int id = 5245; id <= 5253; ++id)
        EXPECT_TRUE(aiCommand(id)) << id;
    EXPECT_TRUE(aiCommand(5283));
    EXPECT_TRUE(aiCommand(5284));
    EXPECT_FALSE(aiCommand(5231));
    EXPECT_FALSE(aiCommand(hotkeyIdOf("GLOBAL_AUTOMATION_RELOAD_AUTOLOAD")));
    std::istringstream csv(readFile(HIKARI_ACTIONS_CSV));
    std::string line;
    std::getline(csv, line);
    int rows = 0;
    const auto row = *hikari::regex::Pattern::compile(R"re(^"(\w+)","(\d+)")re");
    while (std::getline(csv, line)) {
        const auto m = row.search(line);
        if (!m)
            continue;
        ++rows;
        EXPECT_EQ(hotkeyIdOf(std::string((*m)[1])), std::stoi(std::string((*m)[2]))) << (*m)[1];
    }
    EXPECT_EQ(rows, 243);
    EXPECT_EQ(hotkeyIdOf("NOT_A_SYMBOL"), 0);
    EXPECT_EQ(hotkeySymbol(30100), "");
    EXPECT_EQ(kGridFilterIgnoreInActions, ids().at("GRID_FILTER_IGNORE_IN_ACTIONS"));
    EXPECT_EQ(kGlobalQuit, ids().at("GLOBAL_QUIT"));
}

TEST(Hotkeys, TheOneOffHideAndTheSelectionFilterHaveTheirOwnNames)
{
    EXPECT_EQ(hotkeyIdOf("GRID_HIDE_SELECTED"), 4535);
    EXPECT_EQ(hotkeyIdOf("GRID_FILTER_BY_SELECTIONS"), 4538);
    EXPECT_EQ(hotkeyName(4535), "Hide selected lines now");
    EXPECT_EQ(hotkeyName(4538), "Filter hides selected lines");
}

TEST(Hotkeys, AltF4ClosesTheWindowAndExitHasNoDefault)
{
    EXPECT_EQ(hotkeyName(kGlobalCloseWindow), "Close window");
    EXPECT_EQ(hotkeyType(kGlobalCloseWindow), GlobalHotkey);
    EXPECT_EQ(defaultHotkey(HotkeyId{kGlobalCloseWindow, GlobalHotkey}), "Alt-F4");
    EXPECT_EQ(defaultHotkey(HotkeyId{kGlobalQuit, GlobalHotkey}), "");
    EXPECT_EQ(defaultHotkey(HotkeyId{4534, GridHotkey}), "Ctrl-Q");
    HotkeyMap copy;
    HotkeyList list(copy);
    list.build(defaultHotkeys());
    EXPECT_EQ(rowNamed(list, "Global Close window").accel, "Alt-F4");
}

TEST(Hotkeys, OnlyCloseWindowCanTakeAltF4)
{
    using R = HotkeyCapture::Result;
    const HotkeyPress altF4{wxk::F4, true, false, false, false};
    const HotkeyPress altShiftF4{wxk::F4, true, false, true, false};
    EXPECT_EQ(captureHotkey(altF4, GlobalHotkey, kGlobalCloseWindow).accel, "Alt-F4");
    EXPECT_EQ(captureHotkey(altShiftF4, GlobalHotkey, kGlobalCloseWindow).accel, "Alt-Shift-F4");
    for (const int command : {0, kGlobalQuit}) {
        const auto refused = captureHotkey(altF4, GlobalHotkey, command);
        EXPECT_EQ(refused.result, R::Refused) << command;
        EXPECT_EQ(refused.message, "Alt+F4 is kept for closing the window.") << command;
    }
    EXPECT_EQ(captureHotkey(altF4, VideoHotkey, 2001).result, R::Refused);
}

TEST(Hotkeys, TypesFollowGetType)
{
    EXPECT_EQ(hotkeyType(1000), AudioHotkey);
    EXPECT_EQ(hotkeyType(1999), AudioHotkey);
    EXPECT_EQ(hotkeyType(2000), VideoHotkey);
    EXPECT_EQ(hotkeyType(3000), EditorHotkey);
    EXPECT_EQ(hotkeyType(3119), EditorHotkey);
    EXPECT_EQ(hotkeyType(4001), GridHotkey);
    EXPECT_EQ(hotkeyType(4560), GridHotkey);
    EXPECT_EQ(hotkeyType(5000), GlobalHotkey);
    EXPECT_EQ(hotkeyType(30100), GlobalHotkey);
    EXPECT_EQ(hotkeyWindowName(GridHotkey), "Subtitles");
}

TEST(Hotkeys, StoredLinesAreSaveHkeys)
{
    HotkeyMap map = defaultHotkeys();
    map[HotkeyId{kSave, GridHotkey}] = Hotkey{"Save", "F7"};
    map[HotkeyId{kHistory, GlobalHotkey}].accel.clear();
    map[HotkeyId{30100, GlobalHotkey}] = Hotkey{"Script a.lua-1", "Ctrl-K"};
    map[HotkeyId{7000, VideoHotkey}] = Hotkey{"", "F12"};
    map[HotkeyId{ids().at("AUDIO_PLAY"), GlobalHotkey}] = Hotkey{"", "Ctrl-P"};
    const auto main = hotkeyLines(map, false);
    const auto audio = hotkeyLines(map, true);
    EXPECT_EQ(main.size(), 62u + 2u - 1u + 1u + 12u + 9u + 1u + 1u + 4u - 4u + 1u + 1u + 2u + 2u + 1u + 1u + 5u + 2u + 28u + 1u + 2u);
    EXPECT_EQ(audio.size(), 23u + 3u + 2u);
    EXPECT_EQ(main.front(), "AUDIO_PLAY G=Ctrl-P");
    EXPECT_NE(std::ranges::find(main, "GLOBAL_SAVE_SUBS G=Ctrl-S"), main.end());
    EXPECT_NE(std::ranges::find(main, "GLOBAL_SAVE_SUBS S=F7"), main.end());
    EXPECT_NE(std::ranges::find(main, "7000 V=F12"), main.end());
    EXPECT_NE(std::ranges::find(main, "VIDEO_VOLUME_MINUS V=Num 0"), main.end());
    EXPECT_EQ(std::ranges::find(main, "GLOBAL_HISTORY G="), main.end());
    for (const auto &l : main)
        EXPECT_FALSE(l.starts_with("Script")) << l;
    EXPECT_EQ(audio.front(), "AUDIO_COMMIT_ALT A=G");

    HotkeyMap read;
    readHotkeyLines(read, main);
    readHotkeyLines(read, audio);
    for (const auto &[k, h] : map)
        if (!h.accel.empty() && k.id < kFirstScriptHotkey) {
            EXPECT_EQ(read.at(k).accel, h.accel) << k.id;
        }
    EXPECT_FALSE(read.contains(HotkeyId{kHistory, GlobalHotkey}));
    HotkeyMap odd;
    readHotkeyLines(odd, {"  GLOBAL_SAVE_SUBS G=Ctrl-K \r", "NOPE G=F1", "GLOBAL_UNDO X=F2", "GLOBAL_REDO G=",
                          "Script a.lua-1=Ctrl-J", "5300 G=F6", ""});
    EXPECT_EQ(odd.size(), 4u);
    EXPECT_EQ(odd.at(HotkeyId{kSave, GlobalHotkey}).accel, "Ctrl-K");
    EXPECT_EQ(odd.at(HotkeyId{0, GlobalHotkey}).accel, "F1");
    EXPECT_EQ(odd.at(HotkeyId{ids().at("GLOBAL_UNDO"), -1}).accel, "F2");
    EXPECT_EQ(odd.at(HotkeyId{5300, GlobalHotkey}).accel, "F6");
}

TEST(Hotkeys, AcceleratorTextBecomesQtSequences)
{
    EXPECT_EQ(qtKeysOfAccel("Ctrl-Shift-O"), "Ctrl+Shift+O");
    EXPECT_EQ(qtKeysOfAccel("Alt-Space"), "Alt+Space");
    EXPECT_EQ(qtKeysOfAccel("Enter"), "Return");
    EXPECT_EQ(qtKeysOfAccel("Shift-Enter"), "Shift+Return");
    EXPECT_EQ(qtKeysOfAccel("Num Enter"), "Num+Enter");
    EXPECT_EQ(qtKeysOfAccel("Num 0"), "Num+0");
    EXPECT_EQ(qtKeysOfAccel("Num ."), "Num+.");
    EXPECT_EQ(qtKeysOfAccel("Num +"), "Num++");
    EXPECT_EQ(qtKeysOfAccel("Shift-Delete"), "Shift+Del");
    EXPECT_EQ(qtKeysOfAccel("Ctrl-PgDn"), "Ctrl+PgDown");
    EXPECT_EQ(qtKeysOfAccel("Ctrl-,"), "Ctrl+,");
    EXPECT_EQ(qtKeysOfAccel("Ctrl--"), "Ctrl+-");
    EXPECT_EQ(qtKeysOfAccel(";"), ";");
    EXPECT_EQ(qtKeysOfAccel("Ctrl-F12"), "Ctrl+F12");
    EXPECT_EQ(qtKeysOfAccel("Num -"), "-");
    EXPECT_EQ(qtKeysOfAccel("Shift-Ctrl-X"), "Ctrl+Shift+X");
    EXPECT_EQ(qtKeysOfAccel("Ctrl-Bogus"), "");
    EXPECT_EQ(qtKeysOfAccel("Num |"), "");
    EXPECT_EQ(qtKeysOfAccel(""), "");

    EXPECT_EQ(accelOfQtKeys("Ctrl+Shift+A"), "Ctrl-Shift-A");
    EXPECT_EQ(accelOfQtKeys("Shift+Alt+Ctrl+A"), "Alt-Ctrl-Shift-A");
    EXPECT_EQ(accelOfQtKeys("Return"), "Enter");
    EXPECT_EQ(accelOfQtKeys("Num+Enter"), "Num Enter");
    EXPECT_EQ(accelOfQtKeys("Num+0"), "Num 0");
    EXPECT_EQ(accelOfQtKeys("Num++"), "Num +");
    EXPECT_EQ(accelOfQtKeys("Ctrl++"), "Ctrl-+");
    EXPECT_EQ(accelOfQtKeys("Shift+Del"), "Shift-Delete");
    EXPECT_EQ(accelOfQtKeys("PgDown"), "PgDn");
    for (const char *a : {"Ctrl-Shift-O", "Alt-Space", "Enter", "Num 0", "Num Enter", "Ctrl-,", "F9", "Ctrl-PgUp"})
        EXPECT_EQ(accelOfQtKeys(qtKeysOfAccel(a)), a);
}

TEST(Hotkeys, MappingWindowReadsKeysAsOnKeyPress)
{
    using R = HotkeyCapture::Result;
    const auto press = [](int key, bool alt, bool ctrl, bool shift) {
        return HotkeyPress{key, alt, ctrl, shift, ctrl && !alt && !shift};
    };
    EXPECT_EQ(captureHotkey(press(wxk::Shift, false, false, true), GlobalHotkey).result, R::Ignored);
    EXPECT_EQ(captureHotkey(press(wxk::Control, false, true, false), GlobalHotkey).result, R::Ignored);
    auto c = captureHotkey(press('K', true, true, true), GlobalHotkey);
    EXPECT_EQ(c.result, R::Accepted);
    EXPECT_EQ(c.accel, "Alt-Ctrl-Shift-K");
    c = captureHotkey(press('K', false, false, false), GlobalHotkey);
    EXPECT_EQ(c.result, R::Refused);
    EXPECT_EQ(c.message, "Global and editor shortcuts must include modifiers (e.g. Shift, Ctrl, Alt).");
    EXPECT_EQ(captureHotkey(press('K', false, false, false), EditorHotkey).result, R::Refused);
    EXPECT_EQ(captureHotkey(press(wxk::Space, false, false, false), GlobalHotkey).result, R::Refused);
    EXPECT_EQ(captureHotkey(press('K', false, false, false), VideoHotkey).accel, "K");
    EXPECT_EQ(captureHotkey(press('K', false, false, false), GridHotkey).accel, "K");
    EXPECT_EQ(captureHotkey(press(wxk::F1 + 6, false, false, false), GlobalHotkey).accel, "F7");
    EXPECT_EQ(captureHotkey(press(wxk::Numpad0 + 3, false, false, false), GlobalHotkey).accel, "Num 3");
    EXPECT_EQ(captureHotkey(press(wxk::Delete, false, false, false), GlobalHotkey).accel, "Delete");
    EXPECT_EQ(captureHotkey(press(wxk::Return, false, false, false), EditorHotkey).accel, "Enter");
    c = captureHotkey(press('V', false, true, false), VideoHotkey);
    EXPECT_EQ(c.result, R::Refused);
    EXPECT_EQ(c.message, "You cannot use shortcuts for copying, cutting, and pasting.");
    EXPECT_EQ(captureHotkey(press('Z', false, true, false), GridHotkey).result, R::Refused);
    EXPECT_EQ(captureHotkey(press('V', false, true, true), GridHotkey).accel, "Ctrl-Shift-V");
    c = captureHotkey(press(wxk::F4, true, false, false), VideoHotkey);
    EXPECT_EQ(c.message, "Alt+F4 is kept for closing the window.");
    EXPECT_EQ(captureHotkey(press(wxk::F4, true, true, false), VideoHotkey).accel, "Alt-Ctrl-F4");
    EXPECT_EQ(captureHotkey(press(wxk::Escape, false, false, false), VideoHotkey).result, R::Ignored);
    EXPECT_EQ(captureHotkey(press('#', false, true, false), VideoHotkey).result, R::Ignored);
    EXPECT_EQ(captureHotkey(press('a', false, true, false), VideoHotkey).result, R::Ignored);
    EXPECT_EQ(captureHotkey(press(0x0105, false, true, false), VideoHotkey).result, R::Ignored);
    EXPECT_EQ(captureHotkey(press(wxk::Home + 62, false, true, false), VideoHotkey).result, R::Ignored);
    EXPECT_EQ(captureHotkey(press(';', false, false, false), VideoHotkey).accel, ";");
    EXPECT_EQ(captureHotkey(press('`', false, true, false), VideoHotkey).accel, "Ctrl-`");
}

TEST(Hotkeys, TextFieldKeepsItsOwnKeys)
{
    for (const char *a : {"Enter", "Delete", "Backspace", "Ctrl-Backspace", "Left", "Shift-Up", "Ctrl-Shift-Left",
                          "Ctrl-A", "Ctrl-C", "Ctrl-V", "Ctrl-X", "Shift-Ctrl-Right"})
        EXPECT_TRUE(textFieldOwnsKey(a, true)) << a;
    for (const char *a : {"Ctrl-Enter", "Shift-Enter", "Ctrl-B", "Alt-Down", "Ctrl-Up", "Num 1", "Num Enter"})
        EXPECT_FALSE(textFieldOwnsKey(a, true)) << a;
    EXPECT_TRUE(textFieldOwnsKey("Num 1", false));
    EXPECT_FALSE(textFieldOwnsKey("Ctrl-Num 1", false));
}

TEST(Hotkeys, ListFollowsTheShortcutOrder)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    auto live = defaultHotkeys();
    constexpr int open = 5100;
    list.build(live, {}, {{kSave, open, kSave, kFirstScriptHotkey}, {}});
    std::vector<HotkeyId> expected{{kSave, GlobalHotkey}, {open, GlobalHotkey}};
    for (int type = 0; type < kHotkeyWindows; ++type) {
        std::vector<int> ids = hotkeyOrder(type);
        for (const auto &[id, name] : hotkeyNames())
            if (hotkeyType(id) == type)
                ids.push_back(id);
        for (const int id : ids)
            if (std::ranges::find(expected, HotkeyId{id, type}) == expected.end())
                expected.push_back({id, type});
    }
    std::vector<HotkeyId> rows;
    for (std::size_t i = 0; i < list.rowCount(); ++i)
        rows.push_back(list.row(int(i)).key);
    EXPECT_EQ(rows, expected);
    EXPECT_EQ(list.rowCount(), 468u);
    EXPECT_EQ(rowNamed(list, "Global Quick fix").accel, "Alt-Enter");
    EXPECT_EQ(rowNamed(list, "Global Previous subtitle boundary").accel, "Ctrl-Shift-Left");
    EXPECT_EQ(rowNamed(list, "Global Next subtitle boundary").accel, "Ctrl-Shift-Right");
    EXPECT_EQ(rowNamed(list, "Global Zoom out").accel, "Ctrl-Num -");
    EXPECT_EQ(rowNamed(list, "Global Zoom in").accel, "Ctrl-Num +");
    EXPECT_EQ(rowNamed(list, "Global Jump to").accel, "Ctrl-G");
    EXPECT_EQ(rowNamed(list, "Global Full screen typesetting").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Attachments…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Close tab").accel, "Ctrl-W");
    EXPECT_EQ(rowNamed(list, "Global Load session from file…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Save session to file…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Delete old autosaves…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Open dummy video…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Hide tags in the line editor").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Render cost").accel, "");
    EXPECT_EQ(rowNamed(list, "Video Full screen bar: when the pointer moves / always / never").accel, "Tab");
    EXPECT_EQ(rowNamed(list, "Audio Tap to time").accel, "Y");
    EXPECT_EQ(rowNamed(list, "Audio Go to selection start").accel, "");
    EXPECT_EQ(rowNamed(list, "Audio Go to selection end").accel, "");
    for (const auto &tool : kToolCommands)
        EXPECT_EQ(rowNamed(list, std::string("Video ") + tool.name).accel, tool.accel);
    EXPECT_EQ(rowNamed(list, "Global Check karaoke").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Kanji timer").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Getting started").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Apply the audio selection and end the previous line there").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Shift selected lines by frames: start at video").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Shift selected lines by frames: end at video").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Shift following lines by frames: start at video").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Shift following lines by frames: end at video").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Plugins").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Centre times within frames").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Align to video…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Convert Aegisub folds to line groups").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Import settings…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Open timecodes…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Save timecodes…").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Close timecodes").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Video details").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Keep AI change").accel, "Ctrl-Shift-Enter");
    EXPECT_EQ(rowNamed(list, "Global Undo AI change").accel, "Ctrl-Shift-Backspace");
    EXPECT_EQ(rowNamed(list, "Global Next AI change").accel, "Ctrl-Alt-Down");
    EXPECT_EQ(rowNamed(list, "Global Previous AI change").accel, "Ctrl-Alt-Up");
    EXPECT_EQ(rowNamed(list, "Global Keep all AI changes").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Undo all AI changes").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Show in Review panel").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Agent panel").accel, "");
    EXPECT_EQ(rowNamed(list, "Global New agent thread").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Snap start to the previous keyframe").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Snap start to the next keyframe").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Snap end to the previous keyframe").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Snap end to the next keyframe").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Add lead-in to the selected lines").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Remove lead-in from the selected lines").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Add lead-out to the selected lines").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Remove lead-out from the selected lines").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Move start one frame earlier").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Move start one frame later").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Move end one frame earlier").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Move end one frame later").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Extend the previous line to this start").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Extend the next line to this end").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Timing assistant").accel, "");
    EXPECT_EQ(rowNamed(list, "Global Accept the timing assistant’s suggestion").accel, "");
    EXPECT_EQ(rowNamed(list, "Subtitles Hide line wraps").key.id, 4513);
    EXPECT_EQ(list.row(int(list.rowCount()) - 1).key, (HotkeyId{hotkeyOrder(NodeGraphHotkey).back(), NodeGraphHotkey}));
    EXPECT_EQ(rowNamed(list, "Global Exit").accel, "");
    EXPECT_EQ(list.selection(), 0);
    EXPECT_FALSE(list.modified());
    int last = -1;
    for (std::size_t i = 0; i < list.rowCount(); ++i) {
        const auto &r = list.row(int(i));
        EXPECT_GE(r.key.type, last);
        last = r.key.type;
        EXPECT_EQ(r.text, std::string(hotkeyWindowName(r.key.type)) + " " + r.name);
    }
    EXPECT_EQ(rowNamed(list, "Video Volume down").accel, "Num 0");
    EXPECT_EQ(rowNamed(list, "Editor First tag button").accel, "");

    live[HotkeyId{30100, GlobalHotkey}] = Hotkey{"Script a.lua-1", "Ctrl-K"};
    live[HotkeyId{kSave, GridHotkey}] = Hotkey{"Save", "F7"};
    HotkeyList more(copy);
    more.build(live);
    ASSERT_EQ(more.rowCount(), 470u);
    const int script = more.find("Global Script a.lua-1");
    const int copied = more.find("Subtitles Save");
    ASSERT_GE(script, 0);
    ASSERT_GE(copied, 0);
    EXPECT_EQ(more.row(script - 1).key.type, GlobalHotkey);
    EXPECT_EQ(more.row(script + 1).key.type, GridHotkey);
    EXPECT_EQ(more.row(copied + 1).key.type, EditorHotkey);
    EXPECT_EQ(more.row(copied).accel, "F7");

    auto fewer = defaultHotkeys();
    fewer.erase(HotkeyId{hotkeyIdOf("NODE_GRAPH_ADD_NODE"), NodeGraphHotkey});
    HotkeyList cut(copy);
    cut.build(fewer);
    EXPECT_EQ(cut.rowCount(), 468u);
    ASSERT_GE(cut.find("Node graph Add node…"), 0);
    EXPECT_EQ(cut.row(cut.find("Node graph Add node…")).accel, "");
    auto odd = fewer;
    odd[HotkeyId{5001, -1}] = Hotkey{"", "F1"};
    HotkeyList whole(copy);
    whole.build(odd);
    EXPECT_EQ(whole.rowCount(), 468u);
}

TEST(Hotkeys, EveryNamedCommandHasAPlaceInTheShortcutOrder)
{
    for (int type = 0; type < kHotkeyWindows; ++type) {
        const auto &order = hotkeyOrder(type);
        const std::set<int> placed(order.begin(), order.end());
        EXPECT_EQ(placed.size(), order.size()) << hotkeyWindowName(type);
        for (const int id : order)
            EXPECT_EQ(hotkeyType(id), type) << id;
        if (type == GlobalHotkey)
            continue;
        for (const auto &[id, name] : hotkeyNames())
            if (hotkeyType(id) == type)
                EXPECT_TRUE(placed.contains(id)) << hotkeyWindowName(type) << " " << name;
    }
}

TEST(Hotkeys, MacroRowsFollowTheNamedRowsByName)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    auto live = defaultHotkeys();
    live[HotkeyId{kFirstScriptHotkey, GlobalHotkey}] = Hotkey{"Script b.lua-0", "Ctrl-Alt-B"};
    live[HotkeyId{kFirstScriptHotkey + 1, GlobalHotkey}] = Hotkey{"Script a.lua-0", ""};
    live[HotkeyId{kFirstScriptHotkey + 2, GlobalHotkey}] = Hotkey{"script A.lua-0", ""};
    const auto caseless = [](const std::string &a, const std::string &b) {
        return std::ranges::lexicographical_compare(a, b, {}, ::tolower, ::tolower);
    };
    list.build(live, {}, {{}, caseless});
    const int first = list.find("Global Script a.lua-0");
    ASSERT_GT(first, 0);
    EXPECT_NE(hotkeyNames().find(list.row(first - 1).key.id), hotkeyNames().end());
    EXPECT_EQ(list.row(first + 1).text, "Global script A.lua-0");
    EXPECT_EQ(list.row(first + 2).text, "Global Script b.lua-0");
    EXPECT_EQ(list.row(first + 3).key.type, GridHotkey);
}

TEST(Hotkeys, AutomationAndPluginsFiltersSplitTheScriptRows)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    auto live = defaultHotkeys();
    live[HotkeyId{kFirstScriptHotkey, GlobalHotkey}] = Hotkey{"Script macro.lua-0", "Ctrl-Alt-M"};
    live[HotkeyId{kFirstScriptHotkey + 1, GlobalHotkey}] = Hotkey{"plugin.com.example.hello.greet", "Ctrl-Alt-H"};
    live[HotkeyId{kFirstScriptHotkey + 2, GlobalHotkey}] = Hotkey{"plugin.com.example.hello.spin", ""};
    list.build(live);
    const auto names = [&](int mode) {
        list.filter(mode);
        std::vector<std::string> out;
        for (const int i : list.shown())
            out.push_back(list.row(i).name);
        return out;
    };
    EXPECT_EQ(names(7), std::vector<std::string>{"Script macro.lua-0"});
    EXPECT_EQ(names(8), (std::vector<std::string>{"plugin.com.example.hello.greet", "plugin.com.example.hello.spin"}));
    EXPECT_FALSE(list.mapOffersWindows(list.shown().front()));
    EXPECT_TRUE(isPluginCommand("plugin.a.b"));
    EXPECT_FALSE(isPluginCommand("Script plugin.lua-0"));
}

TEST(Hotkeys, FilterModesAndSelection)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const auto count = [&](int mode) {
        list.filter(mode);
        return list.shown().size();
    };
    EXPECT_EQ(count(1), 159u);
    EXPECT_EQ(count(3), std::size_t(std::ranges::count_if(hotkeyNames(), [](const auto &n) { return hotkeyType(n.first) == GridHotkey; })));
    EXPECT_EQ(count(6), 31u);
    list.filter(5);
    EXPECT_EQ(list.row(list.selection()).key.type, VideoHotkey);
    list.selectShown(2);
    EXPECT_EQ(list.selection(), list.shown()[2]);
    list.filter(1);
    const int first = list.selection();
    list.remove(first, live);
    EXPECT_EQ(list.shown().size(), 159u);
    EXPECT_EQ(list.row(first).accel, "");
    list.filter(1);
    EXPECT_EQ(list.shown().size(), 158u);
    list.filter(0);
    EXPECT_EQ(list.shown().size(), 468u);
}

TEST(Hotkeys, SourceAndConflictsFilters)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    auto live = defaultHotkeys();
    std::vector<HotkeyId> global;
    for (const auto &[key, hotkey] : live)
        if (key.type == GlobalHotkey && !hotkey.accel.empty() && key.id < kFirstScriptHotkey)
            global.push_back(key);
    ASSERT_GE(global.size(), 2u);
    const HotkeyId kept = global[0], moved = global[1];
    live[moved].accel = live[kept].accel;
    live[HotkeyId{kFirstScriptHotkey, GlobalHotkey}] = Hotkey{"Script macro.lua-0", "Ctrl-Alt-M"};
    live[HotkeyId{kFirstScriptHotkey + 1, GlobalHotkey}] = Hotkey{"plugin.com.example.hello.greet", "Ctrl-Alt-H"};
    list.build(live);
    const auto rowOf = [&](const HotkeyId &key) {
        for (std::size_t i = 0; i < list.rowCount(); ++i)
            if (list.row(int(i)).key == key)
                return int(i);
        return -1;
    };
    const auto shows = [&](const HotkeyId &key) { return std::ranges::contains(list.shown(), rowOf(key)); };
    const auto names = [&] {
        std::vector<std::string> out;
        for (const int i : list.shown())
            out.push_back(list.row(i).name);
        return out;
    };

    list.filterSource(1);
    EXPECT_TRUE(shows(kept));
    EXPECT_FALSE(shows(moved));
    EXPECT_TRUE(list.filtered());
    list.filterSource(2);
    EXPECT_TRUE(shows(moved));
    EXPECT_FALSE(shows(kept));
    list.filterSource(3);
    EXPECT_EQ(names(), std::vector<std::string>{"plugin.com.example.hello.greet"});
    list.filterSource(4);
    EXPECT_EQ(names(), std::vector<std::string>{"Script macro.lua-0"});
    list.filterSource(0);
    EXPECT_EQ(list.shown().size(), list.rowCount());

    list.filterConflicts(true);
    EXPECT_TRUE(list.conflictsOnly());
    EXPECT_TRUE(shows(kept));
    EXPECT_TRUE(shows(moved));
    EXPECT_FALSE(shows(HotkeyId{kFirstScriptHotkey, GlobalHotkey}));
    EXPECT_TRUE(std::ranges::contains(list.clashes(rowOf(kept)), rowOf(moved)));
    list.filterConflicts(false);
    EXPECT_EQ(list.shown().size(), list.rowCount());
}

TEST(Hotkeys, SearchNarrowsTheFilter)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    list.search("gLOBAL hISTORY");
    ASSERT_EQ(list.shown().size(), 1u);
    EXPECT_EQ(list.row(list.selection()).text, "Global History");
    list.search("ctrl-shift-h");
    EXPECT_TRUE(std::ranges::any_of(list.shown(), [&](int i) { return list.row(i).text == "Global History"; }));
    list.filter(5);
    EXPECT_TRUE(std::ranges::none_of(list.shown(), [&](int i) { return list.row(i).text == "Global History"; }));
    list.filter(0);
    list.search("no such function");
    EXPECT_TRUE(list.shown().empty());
    list.search("my script", [](const HotkeyList::Row &r) { return r.text == "Global Save" ? "My Script" : ""; });
    ASSERT_EQ(list.shown().size(), 1u);
    EXPECT_EQ(list.row(list.shown()[0]).text, "Global Save");
    list.search("");
    EXPECT_EQ(list.shown().size(), list.rowCount());
}

TEST(Hotkeys, ResetAllIsOneStep)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const int history = list.find("Global History");
    const int open = list.find("Global Open subtitles…");
    list.map(history, "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Cancel, live);
    list.remove(open, live);
    list.filter(5);
    list.resetAll(live);
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-H");
    EXPECT_EQ(list.row(open).accel, "Ctrl-O");
    EXPECT_EQ(copy.at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-Shift-H");
    EXPECT_EQ(list.row(history).visible, 0);
    list.undo();
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-J");
    EXPECT_EQ(list.row(open).accel, "");
    list.redo();
    EXPECT_EQ(list.row(open).accel, "Ctrl-O");
}

TEST(Hotkeys, ResetAllRerunsTheSearch)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const int history = list.find("Global History");
    list.map(history, "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Cancel, live);
    list.search("ctrl-shift-j");
    ASSERT_TRUE(std::ranges::any_of(list.shown(), [&](int i) { return i == history; }));
    list.resetAll(live);
    EXPECT_TRUE(std::ranges::none_of(list.shown(), [&](int i) { return i == history; }));
    list.search("ctrl-shift-h");
    EXPECT_TRUE(std::ranges::any_of(list.shown(), [&](int i) { return i == history; }));
}

TEST(Hotkeys, EditsRerunTheSearch)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const int history = list.find("Global History");
    const auto shown = [&](int row) { return std::ranges::any_of(list.shown(), [&](int i) { return i == row; }); };
    list.search("global history");
    list.map(history, "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Cancel, live);
    EXPECT_TRUE(shown(history));
    EXPECT_EQ(list.selection(), history);
    list.search("ctrl-shift-j");
    ASSERT_TRUE(shown(history));
    list.remove(history, live);
    EXPECT_FALSE(shown(history));
    list.undo();
    EXPECT_TRUE(shown(history));
    list.redo();
    EXPECT_FALSE(shown(history));
    list.undo();
    list.map(history, "Ctrl-Shift-K", GlobalHotkey, HotkeyAnswer::Cancel, live);
    EXPECT_FALSE(shown(history));
}

TEST(Hotkeys, MapSetsTheBindingAndCommitWritesTheCopy)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const int history = list.find("Global History");
    EXPECT_EQ(list.mapName(history), "History");
    EXPECT_TRUE(list.mapOffersWindows(history));
    EXPECT_FALSE(list.mapConflict(history, "Ctrl-Shift-J", GlobalHotkey, live));
    EXPECT_EQ(copy, live);
    list.map(history, "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Cancel, live);
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-J");
    EXPECT_TRUE(list.row(history).keyModified);
    EXPECT_TRUE(list.row(history).textModified);
    EXPECT_TRUE(list.modified());
    auto committed = list.commit();
    ASSERT_TRUE(committed);
    EXPECT_EQ(committed->at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-Shift-J");
    EXPECT_FALSE(list.row(history).keyModified);
    EXPECT_FALSE(list.modified());
    EXPECT_FALSE(list.commit());
}

TEST(Hotkeys, VideoControlDefaultsShareNoKeyWithAGlobalOrEditboxDefault)
{
    const auto defaults = defaultHotkeys();
    for (const int id : {5361, 5365, 5366, 5369, 5370}) {
        const std::string accel = defaultHotkey(HotkeyId{id, GlobalHotkey});
        ASSERT_FALSE(accel.empty()) << id;
        for (const auto &[key, hotkey] : defaults)
            if (key.id != id && (key.type == GlobalHotkey || key.type == EditorHotkey))
                EXPECT_NE(hotkey.accel, accel) << id << " and " << key.id;
    }
}

TEST(Hotkeys, ConflictsPerWindow)
{
    const auto live = defaultHotkeys();
    {
        HotkeyMap copy;
        HotkeyList list(copy);
        list.build(live);
        const int history = list.find("Global History");
        auto c = list.mapConflict(history, "Ctrl-S", GlobalHotkey, live);
        ASSERT_TRUE(c);
        EXPECT_TRUE(c->doubled);
        EXPECT_EQ(c->message, "This hotkey already exists for \"Save\".\nWhat to do?");
        EXPECT_EQ(c->commands, std::vector<std::string>{"Save"});
        EXPECT_TRUE(c->canSwitch);
        EXPECT_FALSE(c->canSetAnyway);
        list.map(history, "Ctrl-S", GlobalHotkey, HotkeyAnswer::Cancel, live);
        EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-H");
        list.map(history, "Ctrl-S", GlobalHotkey, HotkeyAnswer::Switch, live);
        EXPECT_EQ(list.row(history).accel, "Ctrl-S");
        EXPECT_EQ(rowNamed(list, "Global Save").accel, "Ctrl-Shift-H");
        EXPECT_EQ(copy.at(HotkeyId{kSave, GlobalHotkey}).accel, "Ctrl-Shift-H");
        const int open = list.find("Global Open subtitles…");
        list.map(open, "Ctrl-S", GlobalHotkey, HotkeyAnswer::Delete, live);
        EXPECT_EQ(list.row(history).accel, "");
        EXPECT_EQ(copy.at(HotkeyId{kHistory, GlobalHotkey}).accel, "");
        EXPECT_EQ(list.row(open).accel, "Ctrl-S");
    }
    {
        HotkeyMap copy;
        HotkeyList list(copy);
        list.build(live);
        const int dup = list.find("Subtitles Duplicate lines");
        auto c = list.mapConflict(dup, "Ctrl-R", GridHotkey, live);
        ASSERT_TRUE(c);
        EXPECT_FALSE(c->doubled);
        EXPECT_EQ(c->message, "This shortcut already exists in another window as a shortcut for \"Editor Next "
                              "untranslated line\".\nWhat would you like to do?");
        EXPECT_TRUE(c->canSwitch);
        EXPECT_TRUE(c->canSetAnyway);
        list.map(dup, "Ctrl-R", GridHotkey, HotkeyAnswer::SetAnyway, live);
        EXPECT_EQ(list.row(dup).accel, "Ctrl-R");
        EXPECT_EQ(rowNamed(list, "Editor Next untranslated line").accel, "Ctrl-R");
        copy[HotkeyId{kSave, VideoHotkey}] = Hotkey{"Save", "Ctrl-R"};
        const int history = list.find("Global History");
        c = list.mapConflict(history, "Ctrl-R", GlobalHotkey, live);
        ASSERT_TRUE(c);
        EXPECT_EQ(c->count, 3u);
        EXPECT_FALSE(c->canSwitch);
        EXPECT_EQ(c->message, "This shortcut already exists in other windows as a shortcut for \"Subtitles Duplicate "
                              "lines, Editor Next untranslated line, Video Save\".\nWhat would you like to do?");
        EXPECT_EQ(c->commands, (std::vector<std::string>{"Duplicate lines", "Next untranslated line", "Save"}));
        list.map(history, "Ctrl-R", GlobalHotkey, HotkeyAnswer::Delete, live);
        EXPECT_EQ(list.row(dup).accel, "");
        EXPECT_EQ(rowNamed(list, "Editor Next untranslated line").accel, "");
        EXPECT_EQ(copy.at(HotkeyId{kSave, VideoHotkey}).accel, "Ctrl-R");
    }
    {
        HotkeyMap copy;
        HotkeyList list(copy);
        list.build(live);
        const int stop = list.find("Video Stop");
        auto c = list.mapConflict(stop, "E", VideoHotkey, live);
        ASSERT_TRUE(c);
        EXPECT_TRUE(c->doubled);
        EXPECT_EQ(c->message, "This hotkey already exists for \"Play the first 500 ms\".\nWhat to do?");
        list.map(stop, "E", VideoHotkey, HotkeyAnswer::Delete, live);
        EXPECT_EQ(list.row(stop).accel, "E");
        EXPECT_EQ(rowNamed(list, "Audio Play the first 500 ms").accel, "E");
        const int insert = list.find("Subtitles Insert before");
        c = list.mapConflict(insert, "L", GridHotkey, live);
        ASSERT_TRUE(c);
        EXPECT_TRUE(c->doubled);
        const int newTab = list.find("Global Open new tab");
        c = list.mapConflict(newTab, "Shift-L", GlobalHotkey, live);
        EXPECT_FALSE(c);
    }
    {
        auto withScript = live;
        withScript[HotkeyId{30100, GlobalHotkey}] = Hotkey{"Script a.lua-1", "Ctrl-K"};
        HotkeyMap copy;
        HotkeyList list(copy);
        list.build(withScript);
        const int history = list.find("Global History");
        auto c = list.mapConflict(history, "Ctrl-K", GlobalHotkey, withScript);
        ASSERT_TRUE(c);
        EXPECT_EQ(c->message, "This hotkey already exists for \"Script a.lua-1\".\nWhat to do?");
        list.map(history, "Ctrl-K", GlobalHotkey, HotkeyAnswer::Delete, withScript);
        EXPECT_EQ(copy.at(HotkeyId{30100, GlobalHotkey}).accel, "Ctrl-K");
        EXPECT_EQ(rowNamed(list, "Global Script a.lua-1").accel, "Ctrl-K");
        EXPECT_EQ(list.row(history).accel, "Ctrl-K");
    }
}

TEST(Hotkeys, MapToAnotherWindowAddsOrUpdatesItsRow)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const int save = list.find("Global Save");
    list.map(save, "F7", VideoHotkey, HotkeyAnswer::Cancel, live);
    EXPECT_EQ(list.row(save).accel, "Ctrl-S");
    ASSERT_EQ(list.rowCount(), 469u);
    const auto &added = list.row(468);
    EXPECT_EQ(added.text, "Video Save");
    EXPECT_EQ((added.key), (HotkeyId{kSave, VideoHotkey}));
    EXPECT_EQ(added.accel, "F7");
    EXPECT_EQ(list.selection(), -1);
    EXPECT_EQ(copy.at(HotkeyId{kSave, VideoHotkey}).accel, "F7");
    list.map(save, "F6", VideoHotkey, HotkeyAnswer::Cancel, live);
    EXPECT_EQ(list.rowCount(), 469u);
    EXPECT_EQ(list.row(468).accel, "F6");
    EXPECT_EQ(list.selection(), 468);
}

TEST(Hotkeys, ResetDeleteUndoRedo)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    const int history = list.find("Global History");
    const int open = list.find("Global Open subtitles…");
    list.map(history, "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Cancel, live);
    list.map(open, "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Switch, live);
    EXPECT_EQ(list.row(history).accel, "Ctrl-O");
    list.reset(history, live);
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-H");
    list.reset(open, live);
    EXPECT_EQ(list.row(open).accel, "Ctrl-O");
    list.remove(open, live);
    EXPECT_EQ(list.row(open).accel, "");
    EXPECT_TRUE(list.row(open).keyModified);
    EXPECT_EQ(copy.at(HotkeyId{5100, GlobalHotkey}).accel, "");
    list.undo();
    EXPECT_EQ(list.row(open).accel, "Ctrl-O");
    EXPECT_EQ(copy.at(HotkeyId{5100, GlobalHotkey}).accel, "Ctrl-O");
    list.undo();
    list.undo();
    EXPECT_EQ(list.row(history).accel, "Ctrl-O");
    EXPECT_EQ(list.row(open).accel, "Ctrl-Shift-J");
    EXPECT_EQ(copy.at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-O");
    list.redo();
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-H");
    list.undo();
    list.undo();
    list.undo();
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-H");
    EXPECT_EQ(list.row(open).accel, "Ctrl-O");
    list.undo();
    EXPECT_EQ(list.row(history).accel, "Ctrl-Shift-H");
    list.remove(history, live);
    list.redo();
    EXPECT_EQ(list.row(history).accel, "");
    EXPECT_EQ(list.row(open).accel, "Ctrl-O");
    const int save = list.find("Global Save");
    list.map(save, "F7", VideoHotkey, HotkeyAnswer::Cancel, live);
    list.undo();
    EXPECT_EQ(list.find("Video Save"), -1);
    EXPECT_EQ(copy.at(HotkeyId{kSave, VideoHotkey}).accel, "F7");
    const auto committed = list.commit();
    ASSERT_TRUE(committed);
    EXPECT_EQ(committed->at(HotkeyId{kSave, VideoHotkey}).accel, "F7");
}

TEST(Hotkeys, TheCopyOutlivesTheDialogAndSetDefault)
{
    HotkeyMap copy;
    auto live = defaultHotkeys();
    {
        HotkeyList first(copy);
        first.build(live);
        first.map(first.find("Global History"), "Ctrl-Shift-J", GlobalHotkey, HotkeyAnswer::Cancel, live);
    }
    mapHotkeyNow(live, kDuplicate, "Duplicate lines", "Ctrl-Shift-D", GridHotkey, HotkeyAnswer::Cancel);
    HotkeyList second(copy);
    second.build(live);
    EXPECT_EQ(rowNamed(second, "Global History").accel, "Ctrl-Shift-H");
    EXPECT_EQ(rowNamed(second, "Subtitles Duplicate lines").accel, "Ctrl-Shift-D");
    second.remove(second.find("Global Save"), live);
    const auto committed = second.commit();
    ASSERT_TRUE(committed);
    EXPECT_EQ(committed->at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-Shift-J");
    EXPECT_EQ(committed->at(HotkeyId{kDuplicate, GridHotkey}).accel, "Ctrl-D");
    EXPECT_EQ(committed->at(HotkeyId{kSave, GlobalHotkey}).accel, "");

    HotkeyList third(copy);
    third.build(*committed);
    third.map(third.find("Global Open subtitles…"), "F7", GlobalHotkey, HotkeyAnswer::Cancel, *committed);
    third.filter(2);
    auto reset = defaultHotkeys();
    third.clear();
    third.build(reset);
    EXPECT_EQ(third.shown().size(), 468u);
    EXPECT_EQ(third.filterMode(), 2);
    EXPECT_EQ(rowNamed(third, "Global Open subtitles…").accel, "Ctrl-O");
    EXPECT_TRUE(third.modified());
    third.undo();
    EXPECT_EQ(rowNamed(third, "Global Open subtitles…").accel, "Ctrl-O");
    third.remove(third.find("Global Find…"), reset);
    third.undo();
    EXPECT_EQ(rowNamed(third, "Global Find…").accel, "Ctrl-F");
    const auto after = third.commit();
    ASSERT_TRUE(after);
    EXPECT_EQ(after->at(HotkeyId{5100, GlobalHotkey}).accel, "F7");
    EXPECT_EQ(after->at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-Shift-J");
}

TEST(Hotkeys, GestureMapsAtOnce)
{
    auto live = defaultHotkeys();
    auto c = mapHotkeyNowConflict(live, kSave, "Ctrl-S", GlobalHotkey);
    ASSERT_TRUE(c);
    EXPECT_TRUE(c->doubled);
    EXPECT_EQ(c->message, "This hotkey already exists for \"Save\".\nWhat to do?");
    c = mapHotkeyNowConflict(live, ids().at("VIDEO_STOP"), "E", VideoHotkey);
    ASSERT_TRUE(c);
    EXPECT_FALSE(c->doubled);
    EXPECT_EQ(c->message, "This shortcut already exists in another window as a shortcut for \"Audio Play the first "
                          "500 ms\".\nWhat would you like to do?");
    auto r = mapHotkeyNow(live, ids().at("VIDEO_STOP"), "Stop", "E", VideoHotkey, HotkeyAnswer::SetAnyway);
    EXPECT_TRUE(r.changed);
    EXPECT_TRUE(r.saveAudio);
    EXPECT_EQ(live.at(HotkeyId{ids().at("VIDEO_STOP"), VideoHotkey}).accel, "E");
    EXPECT_EQ(live.at(HotkeyId{ids().at("AUDIO_PLAY_500MS_FIRST"), AudioHotkey}).accel, "E");
    r = mapHotkeyNow(live, kNextDoubtful, "Next unconfirmed line", "Ctrl-R", EditorHotkey, HotkeyAnswer::Switch);
    EXPECT_FALSE(r.saveAudio);
    EXPECT_EQ(live.at(HotkeyId{kNextDoubtful, EditorHotkey}).accel, "Ctrl-R");
    EXPECT_EQ(live.at(HotkeyId{3018, EditorHotkey}).accel, "Ctrl-D");
    r = mapHotkeyNow(live, kSave, "Save", "Ctrl-D", GridHotkey, HotkeyAnswer::Delete);
    EXPECT_EQ(live.at(HotkeyId{kDuplicate, GridHotkey}).accel, "");
    EXPECT_EQ(live.at(HotkeyId{3018, EditorHotkey}).accel, "Ctrl-D");
    EXPECT_EQ(live.at(HotkeyId{kSave, GridHotkey}).name, "Save");
    const auto before = live;
    r = mapHotkeyNow(live, kHistory, "History", "Ctrl-S", GlobalHotkey, HotkeyAnswer::Cancel);
    EXPECT_FALSE(r.changed);
    EXPECT_EQ(live, before);
    r = mapHotkeyNow(live, ids().at("AUDIO_GOTO"), "Go to selection", "F12", AudioHotkey, HotkeyAnswer::Cancel);
    EXPECT_TRUE(r.changed);
    EXPECT_TRUE(r.saveAudio);
}

TEST(Hotkeys, GestureSwitchFollowsLegacyOrder)
{
    HotkeyMap live;
    live[HotkeyId{5005, GlobalHotkey}] = Hotkey{"", "Ctrl-K"};
    live[HotkeyId{kHistory, GlobalHotkey}] = Hotkey{"", "Ctrl-K"};
    live[HotkeyId{5100, GlobalHotkey}] = Hotkey{"", "Ctrl-K"};
    live[HotkeyId{kDuplicate, GridHotkey}] = Hotkey{"", "Ctrl-K"};
    const auto c = mapHotkeyNowConflict(live, kHistory, "Ctrl-K", GlobalHotkey);
    ASSERT_TRUE(c);
    EXPECT_TRUE(c->doubled);
    const auto r = mapHotkeyNow(live, kHistory, "History", "Ctrl-K", GlobalHotkey, HotkeyAnswer::Switch);
    EXPECT_TRUE(r.changed);
    EXPECT_EQ(live.at(HotkeyId{5005, GlobalHotkey}).accel, "Ctrl-K");
    EXPECT_EQ(live.at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-K");
    EXPECT_EQ(live.at(HotkeyId{5100, GlobalHotkey}).accel, "");
    EXPECT_EQ(live.at(HotkeyId{kDuplicate, GridHotkey}).accel, "Ctrl-K");
    live[HotkeyId{5100, GlobalHotkey}].accel = "Ctrl-J";
    live[HotkeyId{5005, GlobalHotkey}].accel = "Ctrl-J";
    mapHotkeyNow(live, kHistory, "History", "Ctrl-J", GlobalHotkey, HotkeyAnswer::Switch);
    EXPECT_EQ(live.at(HotkeyId{5005, GlobalHotkey}).accel, "Ctrl-K");
    EXPECT_EQ(live.at(HotkeyId{5100, GlobalHotkey}).accel, "Ctrl-K");
    EXPECT_EQ(live.at(HotkeyId{kHistory, GlobalHotkey}).accel, "Ctrl-J");
}

TEST(Hotkeys, InvalidKeysAreReportedAsGetHKeyLogsThem)
{
    EXPECT_EQ(invalidHotkeyKey("Ctrl-Bogus"), "Bogus");
    EXPECT_EQ(invalidHotkeyKey("Ctrl-Shift"), "Shift");
    EXPECT_EQ(invalidHotkeyKey("Num 0"), "");
    EXPECT_EQ(invalidHotkeyKey("Num -"), "");
    EXPECT_EQ(invalidHotkeyKey("Ctrl-A"), "");
    EXPECT_EQ(invalidHotkeyKey("Alt-\xc3\xa9"), "");
    EXPECT_EQ(qtKeysOfAccel("Alt-\xc3\xa9"), "");
    EXPECT_EQ(invalidHotkeyKey("Alt-\xf0\x9f\x98\x80"), "\xf0\x9f\x98\x80");
    EXPECT_EQ(invalidHotkeyKey(""), "");
}

TEST(Hotkeys, NumericLabelsAreReadWithEachPlatformsWxAtoi)
{
    EXPECT_EQ(hotkeyLabelNumber("99999999999", true), 2147483647);
    EXPECT_EQ(hotkeyLabelNumber("99999999999", false), 1215752191);
    EXPECT_EQ(hotkeyLabelNumber("-99999999999", true), -2147483647 - 1);
    EXPECT_EQ(hotkeyLabelNumber("-99999999999", false), -1215752191);
    EXPECT_EQ(hotkeyLabelNumber("4294971297", true), 2147483647);
    EXPECT_EQ(hotkeyLabelNumber("4294971297", false), 4001);
    EXPECT_EQ(hotkeyLabelNumber("99999999999999999999999", true), 2147483647);
    EXPECT_EQ(hotkeyLabelNumber("99999999999999999999999", false), -1);
    for (const bool windows : {true, false}) {
        EXPECT_EQ(hotkeyLabelNumber("+4527", windows), kDuplicate);
        EXPECT_EQ(hotkeyLabelNumber("-5", windows), -5);
        EXPECT_EQ(hotkeyLabelNumber("-", windows), 0);
        EXPECT_EQ(hotkeyLabelNumber("2147483647", windows), 2147483647);
    }
    for (const bool windows : {true, false}) {
        HotkeyMap map;
        EXPECT_NO_THROW(readHotkeyLines(
            map, {"99999999999 G=Ctrl-K", "4294971297 S=F1", "-5 S=F2", "+4527 S=F3", "12a G=F4"}, windows));
        EXPECT_EQ(map.at(HotkeyId{windows ? 2147483647 : 1215752191, GlobalHotkey}).accel, "Ctrl-K");
        EXPECT_EQ(map.contains(HotkeyId{4001, GridHotkey}), !windows);
        EXPECT_EQ(map.at(HotkeyId{-5, GridHotkey}).accel, "F2");
        EXPECT_EQ(map.at(HotkeyId{kDuplicate, GridHotkey}).accel, "F3");
        EXPECT_EQ(map.at(HotkeyId{0, GlobalHotkey}).accel, "F4");
        std::vector<std::string> expected{"GRID_DUPLICATE_LINES S=F3"};
        if (!windows)
            expected.insert(expected.begin(), "GRID_HIDE_LAYER S=F1");
        EXPECT_EQ(hotkeyLines(map, false), expected);
    }
    HotkeyMap host;
    readHotkeyLines(host, {"99999999999 G=Ctrl-K"});
#ifdef _WIN32
    EXPECT_TRUE(host.contains(HotkeyId{2147483647, GlobalHotkey}));
#else
    EXPECT_TRUE(host.contains(HotkeyId{1215752191, GlobalHotkey}));
#endif
}

TEST(Hotkeys, FilteredListShowsAndHidesBlocks)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    HotkeyMap defaults = defaultHotkeys();
    defaults.erase(HotkeyId{5369, GlobalHotkey});
    defaults.erase(HotkeyId{5370, GlobalHotkey});
    list.build(defaults, {}, {{5369, 5370}, {}});
    EXPECT_FALSE(list.filtered());
    list.filter(1);
    ASSERT_TRUE(list.filtered());
    const auto shown = list.shown();
    ASSERT_EQ(shown.front(), 2);
    EXPECT_EQ(list.hiddenBlock(-1), 1);
    int position = -1;
    for (int i = 0; i + 1 < int(shown.size()); ++i)
        if (shown[std::size_t(i) + 1] > shown[std::size_t(i)] + 1) {
            position = i;
            break;
        }
    ASSERT_GE(position, 0);
    const int first = shown[std::size_t(position)];
    const int next = shown[std::size_t(position) + 1];
    EXPECT_EQ(list.hiddenBlock(position), 1);
    list.toggleBlock(position);
    EXPECT_EQ(list.shown().size(), shown.size() + std::size_t(next - first - 1));
    EXPECT_EQ(list.row(first + 1).visible, 2);
    EXPECT_EQ(list.hiddenBlock(position), 2);
    list.toggleBlock(position);
    EXPECT_EQ(list.shown(), shown);
    list.toggleBlock(int(shown.size()) - 1);
    EXPECT_EQ(list.shown(), shown);
    list.filter(0);
    EXPECT_FALSE(list.filtered());
    EXPECT_EQ(list.hiddenBlock(0), 0);
}

TEST(Hotkeys, RetiredIndexingBindingsAreDropped)
{
    HotkeyMap map;
    readHotkeyLines(map, {"GLOBAL_VIDEO_INDEXING G=Ctrl-Shift-F", "GLOBAL_SAVE_SUBS G=Ctrl-S", "VIDEO_DELETE_FILE V=Delete"});
    const int indexing = ids().at("GLOBAL_VIDEO_INDEXING");
    EXPECT_TRUE(map.contains(HotkeyId{indexing, GlobalHotkey}));
    EXPECT_TRUE(isRetiredHotkey(indexing));
    EXPECT_FALSE(isRetiredHotkey(ids().at("VIDEO_DELETE_FILE")));
    const auto dropped = dropRetiredHotkeys(map);
    ASSERT_EQ(dropped.size(), 1u);
    EXPECT_EQ(dropped[0].first, (HotkeyId{indexing, GlobalHotkey}));
    EXPECT_EQ(dropped[0].second.accel, "Ctrl-Shift-F");
    EXPECT_FALSE(map.contains(HotkeyId{indexing, GlobalHotkey}));
    EXPECT_EQ(map.size(), 2u);
    EXPECT_EQ(hotkeyName(ids().at("VIDEO_DELETE_FILE")), "Unload video");
    EXPECT_EQ(hotkeyName(indexing), "");
    EXPECT_TRUE(dropRetiredHotkeys(map).empty());
    for (const auto &line : hotkeyLines(map, false))
        EXPECT_EQ(line.find("GLOBAL_VIDEO_INDEXING"), std::string::npos);
}

TEST(Hotkeys, RetiredFixMinorErrorsBindingsAreDroppedAndTheIdStaysTaken)
{
    HotkeyMap map;
    readHotkeyLines(map, {"GLOBAL_MISSPELLS_REPLACER G=Ctrl-Shift-M", "GLOBAL_SAVE_SUBS G=Ctrl-S"});
    const int removed = ids().at("GLOBAL_MISSPELLS_REPLACER");
    EXPECT_EQ(removed, 5012);
    EXPECT_TRUE(isRetiredHotkey(removed));
    const auto dropped = dropRetiredHotkeys(map);
    ASSERT_EQ(dropped.size(), 1u);
    EXPECT_EQ(dropped[0].second.accel, "Ctrl-Shift-M");
    EXPECT_EQ(map.size(), 1u);
    EXPECT_EQ(hotkeyName(removed), "");
    for (const auto &[symbol, id] : ids())
        EXPECT_TRUE(id != removed || symbol == "GLOBAL_MISSPELLS_REPLACER") << symbol;
}

TEST(Hotkeys, RetiredAutomationHotkeysWindowBindingsAreDropped)
{
    HotkeyMap map;
    readHotkeyLines(map, {"GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW G=Ctrl-Shift-H", "GLOBAL_SAVE_SUBS G=Ctrl-S"});
    const int window = ids().at("GLOBAL_AUTOMATION_OPEN_HOTKEYS_WINDOW");
    EXPECT_TRUE(map.contains(HotkeyId{window, GlobalHotkey}));
    EXPECT_TRUE(isRetiredHotkey(window));
    EXPECT_FALSE(isRetiredHotkey(ids().at("GLOBAL_AUTOMATION_LOAD_SCRIPT")));
    const auto dropped = dropRetiredHotkeys(map);
    ASSERT_EQ(dropped.size(), 1u);
    EXPECT_EQ(dropped[0].second.accel, "Ctrl-Shift-H");
    EXPECT_EQ(map.size(), 1u);
    EXPECT_EQ(hotkeyName(window), "");
    HotkeyMap copy;
    HotkeyList list(copy);
    list.build(defaultHotkeys());
    EXPECT_EQ(list.find("Global Open shortcut mapping window"), -1);
}

TEST(Hotkeys, RetiredViewAndEditorBindingsAreDropped)
{
    HotkeyMap map;
    readHotkeyLines(map, {"GLOBAL_VIEW_ALL G=Ctrl-1", "GLOBAL_VIEW_VIDEO G=Ctrl-2", "GLOBAL_VIEW_AUDIO G=Ctrl-3",
                          "5034 G=Ctrl-4", "GLOBAL_VIEW_SUBS G=Ctrl-5", "GLOBAL_EDITOR G=Ctrl-E",
                          "GLOBAL_SAVE_SUBS G=Ctrl-S"});
    std::vector<int> retired;
    for (const char *symbol : {"GLOBAL_VIEW_ALL", "GLOBAL_VIEW_AUDIO", "GLOBAL_VIEW_VIDEO", "GLOBAL_VIEW_ONLY_VIDEO",
                               "GLOBAL_VIEW_SUBS", "GLOBAL_EDITOR"}) {
        const int id = ids().at(symbol);
        EXPECT_TRUE(isRetiredHotkey(id)) << symbol;
        EXPECT_EQ(hotkeyName(id), "") << symbol;
        EXPECT_EQ(defaultHotkey(HotkeyId{id, GlobalHotkey}), "") << symbol;
        retired.push_back(id);
    }
    EXPECT_EQ(ids().at("GLOBAL_VIEW_ONLY_VIDEO"), 5034);
    EXPECT_FALSE(isRetiredHotkey(ids().at("GLOBAL_SAVE_SUBS")));
    EXPECT_FALSE(isRetiredHotkey(5030));
    EXPECT_FALSE(isRetiredHotkey(5036));
    EXPECT_FALSE(isRetiredHotkey(5108));
    EXPECT_FALSE(isRetiredHotkey(5110));
    const auto dropped = dropRetiredHotkeys(map);
    ASSERT_EQ(dropped.size(), 6u);
    for (const auto &[key, hotkey] : dropped)
        EXPECT_NE(std::find(retired.begin(), retired.end(), key.id), retired.end()) << key.id;
    EXPECT_TRUE(map.contains(HotkeyId{ids().at("GLOBAL_SAVE_SUBS"), GlobalHotkey}));
    for (const int id : retired)
        EXPECT_FALSE(map.contains(HotkeyId{id, GlobalHotkey})) << id;
    for (const auto &line : hotkeyLines(map, false)) {
        EXPECT_EQ(line.find("GLOBAL_VIEW_"), std::string::npos) << line;
        EXPECT_NE(line.rfind("GLOBAL_EDITOR ", 0), 0u) << line;
    }
}

TEST(Hotkeys, RetiredConversionBindingsAreDropped)
{
    HotkeyMap map;
    readHotkeyLines(map, {"GLOBAL_CONVERT_TO_ASS G=F9", "GLOBAL_CONVERT_TO_SRT G=F8", "5022 G=Ctrl-F12",
                          "GLOBAL_CONVERT_TO_MDVD G=Ctrl-Alt-M", "GLOBAL_CONVERT_TO_MPL2 G=F11", "GLOBAL_SAVE_SUBS G=Ctrl-S"});
    std::vector<int> retired;
    for (const char *symbol : {"GLOBAL_CONVERT_TO_ASS", "GLOBAL_CONVERT_TO_SRT", "GLOBAL_CONVERT_TO_TMP",
                               "GLOBAL_CONVERT_TO_MDVD", "GLOBAL_CONVERT_TO_MPL2"}) {
        const int id = ids().at(symbol);
        EXPECT_TRUE(isRetiredHotkey(id)) << symbol;
        EXPECT_EQ(hotkeyName(id), "") << symbol;
        EXPECT_EQ(defaultHotkey(HotkeyId{id, GlobalHotkey}), "") << symbol;
        retired.push_back(id);
    }
    EXPECT_EQ(ids().at("GLOBAL_CONVERT_TO_TMP"), 5022);
    EXPECT_FALSE(isRetiredHotkey(5019));
    EXPECT_FALSE(isRetiredHotkey(5025));
    EXPECT_FALSE(isRetiredHotkey(hotkeyIdOf("GLOBAL_EXPORT_SUBS_AS")));
    const auto dropped = dropRetiredHotkeys(map);
    ASSERT_EQ(dropped.size(), 5u);
    for (const auto &[key, hotkey] : dropped)
        EXPECT_NE(std::find(retired.begin(), retired.end(), key.id), retired.end()) << key.id;
    EXPECT_EQ(map.size(), 1u);
    for (const auto &line : hotkeyLines(map, false))
        EXPECT_EQ(line.find("GLOBAL_CONVERT_TO_"), std::string::npos) << line;
    HotkeyMap defaults;
    loadDefaultHotkeys(defaults, false);
    for (const int id : retired)
        EXPECT_FALSE(defaults.contains(HotkeyId{id, GlobalHotkey})) << id;
}

TEST(Hotkeys, RetiredBlankAudioBindingsAreDropped)
{
    HotkeyMap map;
    readHotkeyLines(map, {"GLOBAL_OPEN_DUMMY_AUDIO G=Ctrl-Alt-B", "GLOBAL_SAVE_SUBS G=Ctrl-S"});
    const int blank = ids().at("GLOBAL_OPEN_DUMMY_AUDIO");
    EXPECT_TRUE(map.contains(HotkeyId{blank, GlobalHotkey}));
    EXPECT_TRUE(isRetiredHotkey(blank));
    EXPECT_FALSE(isRetiredHotkey(ids().at("GLOBAL_OPEN_DUMMY_VIDEO")));
    const auto dropped = dropRetiredHotkeys(map);
    ASSERT_EQ(dropped.size(), 1u);
    EXPECT_EQ(dropped[0].first, (HotkeyId{blank, GlobalHotkey}));
    EXPECT_EQ(dropped[0].second.accel, "Ctrl-Alt-B");
    EXPECT_EQ(map.size(), 1u);
    EXPECT_EQ(hotkeyName(blank), "");
    for (const auto &line : hotkeyLines(map, false))
        EXPECT_EQ(line.find("GLOBAL_OPEN_DUMMY_AUDIO"), std::string::npos);
    HotkeyMap defaults;
    loadDefaultHotkeys(defaults, false);
    EXPECT_FALSE(defaults.contains(HotkeyId{blank, GlobalHotkey}));
}

TEST(Hotkeys, TheNodeGraphHasItsOwnWindowAndKeys)
{
    EXPECT_EQ(hotkeyType(6001), NodeGraphHotkey);
    EXPECT_EQ(hotkeyType(6999), NodeGraphHotkey);
    EXPECT_EQ(hotkeyType(7000), GlobalHotkey);
    EXPECT_EQ(hotkeyWindowName(NodeGraphHotkey), "Node graph");
    EXPECT_EQ(hotkeyIdOf("NODE_GRAPH_GROUP"), 6011);
    EXPECT_EQ(defaultHotkey(HotkeyId{6011, NodeGraphHotkey}), "Ctrl-G");
    EXPECT_EQ(defaultHotkey(HotkeyId{6020, NodeGraphHotkey}), "Left");
    EXPECT_EQ(defaultHotkey(HotkeyId{6018, NodeGraphHotkey}), "Ctrl-=");
    EXPECT_EQ(defaultHotkey(HotkeyId{6019, NodeGraphHotkey}), "Ctrl--");
    EXPECT_EQ(qtKeysOfAccel("Ctrl--"), "Ctrl+-");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_RENAME"), NodeGraphHotkey}), "F2");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_ABOUT"), NodeGraphHotkey}), "F1");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_COMPARE_SOURCE"), NodeGraphHotkey}), "\\");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("VIDEO_COMPARE_SOURCE"), VideoHotkey}), "\\");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_COPY"), NodeGraphHotkey}), "Ctrl-C");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_CUT"), NodeGraphHotkey}), "Ctrl-X");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_PASTE"), NodeGraphHotkey}), "Ctrl-V");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_DUPLICATE"), NodeGraphHotkey}), "Ctrl-D");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_BYPASS"), NodeGraphHotkey}), "B");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_COLLAPSE"), NodeGraphHotkey}), "H");
    EXPECT_EQ(defaultHotkey(HotkeyId{hotkeyIdOf("NODE_GRAPH_FRAME"), NodeGraphHotkey}), "Ctrl-J");
    EXPECT_EQ(defaultHotkey(HotkeyId{5244, GlobalHotkey}), "Ctrl-Shift-E");
    EXPECT_EQ(defaultHotkey(HotkeyId{5338, GlobalHotkey}), "Ctrl-Shift-G");
}

TEST(Hotkeys, NodeGraphKeysAreSavedWithTheirLetterAndReadBack)
{
    HotkeyMap map;
    map[HotkeyId{6011, NodeGraphHotkey}] = Hotkey{"Group", "Ctrl-Shift-J"};
    const auto main = hotkeyLines(map, false);
    ASSERT_EQ(main, std::vector<std::string>{"NODE_GRAPH_GROUP N=Ctrl-Shift-J"});
    EXPECT_TRUE(hotkeyLines(map, true).empty());
    HotkeyMap read;
    readHotkeyLines(read, main);
    ASSERT_EQ(read.size(), 1u);
    EXPECT_EQ(read.begin()->first, (HotkeyId{6011, NodeGraphHotkey}));
    EXPECT_EQ(read.begin()->second.accel, "Ctrl-Shift-J");
}

TEST(Hotkeys, NodeGraphRowsFollowTheAudioRowsAndHaveTheirOwnFilter)
{
    HotkeyMap copy;
    HotkeyList list(copy);
    const auto live = defaultHotkeys();
    list.build(live);
    std::vector<int> types;
    for (std::size_t i = 0; i < list.rowCount(); ++i)
        if (types.empty() || types.back() != list.row(int(i)).key.type)
            types.push_back(list.row(int(i)).key.type);
    EXPECT_EQ(types, (std::vector<int>{GlobalHotkey, GridHotkey, EditorHotkey, VideoHotkey, AudioHotkey, NodeGraphHotkey}));
    list.filter(9);
    const auto shown = list.shown();
    ASSERT_EQ(shown.size(), 29u);
    EXPECT_EQ(list.row(shown.front()).text, "Node graph Add node…");
    EXPECT_EQ(list.row(shown.back()).text, "Node graph Compare with the source");
    for (const int i : shown)
        EXPECT_EQ(list.row(i).key.type, NodeGraphHotkey);
}
