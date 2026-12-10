#include "hikari/application/shift_times.h"
#include "hikari/core/ass_load.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <cstring>
#include <string>
#include <string_view>

using namespace hikari;
using namespace hikari::application;

namespace {

core::Document load(std::string_view text)
{
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

constexpr std::string_view kLines =
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n"
    "Dialogue: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,,b\n"
    "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n";

std::vector<std::pair<int, int>> times(const EditSession &s)
{
    std::vector<std::pair<int, int>> out;
    for (const auto *l : s.document().lines())
        out.emplace_back(static_cast<int>(l->start.value.microseconds() / 1000), static_cast<int>(l->end.value.microseconds() / 1000));
    return out;
}

LegacyTimebase timebase()
{
    std::vector<int> t;
    for (int i = 0; i < 400; ++i)
        t.push_back(i * 40);
    return LegacyTimebase(std::move(t), 25.0);
}

struct Shift : ::testing::Test {
    EditSession session{load(kLines)};
    core::LineId row(std::size_t i) { return session.document().lines()[i]->id; }
    void select(std::set<std::size_t> rows, std::size_t active)
    {
        std::set<core::LineId> ids;
        for (auto r : rows)
            ids.insert(row(r));
        session.setSelection(Selection{row(active), ids, row(active), {}});
    }
};

}

TEST_F(Shift, AllLinesForwardAndBackwardAsOneStep)
{
    ShiftTimesSettings s;
    s.timeMs = 1500;
    const auto steps = session.historySize();
    ASSERT_TRUE(shiftTimes(session, s, {}));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{2500, 3500}, {4500, 5500}, {6500, 7500}}));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(session.history().back().name, "Shifting times");
    s.forward = false;
    s.timeMs = 4000;
    ASSERT_TRUE(shiftTimes(session, s, {}));
    EXPECT_EQ(times(session)[0], (std::pair{0, 0}));
    ASSERT_TRUE(session.undo());
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(times(session)[0], (std::pair{1000, 2000}));
}

TEST_F(Shift, WhichLinesAndWhichTimes)
{
    select({1}, 1);
    ShiftTimesSettings s;
    s.timeMs = 100;
    s.whichLines = 1;
    ASSERT_TRUE(shiftTimes(session, s, {}));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1000, 2000}, {3100, 4100}, {5000, 6000}}));
    s.whichLines = 2;
    s.whichTimes = 1;
    ASSERT_TRUE(shiftTimes(session, s, {}));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1000, 2000}, {3200, 4100}, {5100, 6000}}));
    s.whichLines = 4;
    s.whichTimes = 2;
    ASSERT_TRUE(shiftTimes(session, s, {}));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1000, 2100}, {3200, 4200}, {5100, 6000}}));
    s.whichLines = 5;
    s.whichTimes = 0;
    s.styles = u8"Default";
    ASSERT_TRUE(shiftTimes(session, s, {}));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1100, 2200}, {3200, 4200}, {5200, 6100}}));
    s.styles.clear();
    EXPECT_EQ(std::get<ShiftProblem>(shiftTimes(session, s, {}).error()), ShiftProblem::NoStylesChosen);
    session.setSelection({});
    s.whichLines = 1;
    EXPECT_EQ(std::get<ShiftProblem>(shiftTimes(session, s, {}).error()), ShiftProblem::NoLinesSelected);
}

TEST_F(Shift, ByFramesOnTheTimebase)
{
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.byFrames = true;
    s.frames = 2;
    EXPECT_EQ(std::get<ShiftProblem>(shiftTimes(session, s, {}).error()), ShiftProblem::NoExactTimebase);
    ShiftContext c;
    c.timebase = &tb;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session)[0], (std::pair{1060, 2060}));
}

TEST_F(Shift, MoveToVideoTime)
{
    select({0}, 0);
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.moveToVideoTime = true;
    s.fromStartTime = true;
    ShiftContext c;
    c.timebase = &tb;
    c.videoFrame = 75;
    c.videoFrameStartMs = 2985;
    c.videoFrameEndMs = 3025;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session)[0], (std::pair{2980, 3980}));
}

TEST(ShiftTagTimes, LegacyChangeTimes)
{
    EXPECT_EQ(legacy::changeTagTimes(u8"{\\move(1,2,3,4,100,200)\\t(0,500,\\fs20)\\fad(100,200)}x", 10, 20),
              u8"{\\move(1,2,3,4,110,220)\\t(10,520,\\fs20)\\fad(110,220)}x");
    EXPECT_EQ(legacy::changeTagTimes(u8"{\\t(5,50,\\b1)\\move(1,2,3,4)\\fade(1,2,3,4,5,6,7)}x", -10, -100),
              u8"{\\t(0,0,\\b1)\\move(1,2,3,4)\\fade(1,2,3,4,5,6,7)}x");
}

TEST_F(Shift, TagTimesFollowTheFrames)
{
    EditSession tagged{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\move(1,2,3,4,100,900)}x\n")};
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.timeMs = 15;
    s.tagTimes = true;
    ShiftContext c;
    c.timebase = &tb;
    ASSERT_TRUE(shiftTimes(tagged, s, c));
    EXPECT_EQ(tagged.document().lines()[0]->text, u8"{\\move(1,2,3,4,125,925)}x");
}

TEST_F(Shift, CenteringPutsEveryShiftedTimeInTheMiddleOfItsFrame)
{
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.timeMs = 15;
    s.centerTimes = true;
    ShiftContext c;
    c.timebase = &tb;
    const auto steps = session.historySize();
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1020, 2020}, {3020, 4020}, {5020, 6020}}));
    EXPECT_EQ(session.historySize(), steps + 1);
}

TEST_F(Shift, CenteringAloneMovesNoTimeOffItsFrame)
{
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.timeMs = 0;
    s.centerTimes = true;
    ShiftContext c;
    c.timebase = &tb;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{980, 1980}, {2980, 3980}, {4980, 5980}}));
    const std::vector<std::pair<int, int>> before{{1000, 2000}, {3000, 4000}, {5000, 6000}};
    for (std::size_t i = 0; i < before.size(); ++i) {
        EXPECT_EQ(tb.frameAt(times(session)[i].first), tb.frameAt(before[i].first));
        EXPECT_EQ(tb.frameAt(times(session)[i].second), tb.frameAt(before[i].second));
    }
    const auto again = planShift(session, s, c, {});
    ASSERT_TRUE(again);
    EXPECT_TRUE(std::ranges::none_of(again->lines, &ShiftedLine::changed));
}

TEST_F(Shift, CenteringFollowsWhichTimes)
{
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.timeMs = 15;
    s.centerTimes = true;
    s.whichTimes = 1;
    ShiftContext c;
    c.timebase = &tb;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session)[0], (std::pair{1020, 2000}));
    s.whichTimes = 2;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session)[0], (std::pair{1020, 2020}));
}

TEST_F(Shift, CenteringKeepsTagTimesOnTheirFrames)
{
    EditSession tagged{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\move(1,2,3,4,100,900)}x\n")};
    const auto tb = timebase();
    ShiftTimesSettings s;
    s.timeMs = 15;
    s.tagTimes = true;
    s.centerTimes = true;
    ShiftContext c;
    c.timebase = &tb;
    ASSERT_TRUE(shiftTimes(tagged, s, c));
    EXPECT_EQ(times(tagged)[0], (std::pair{1020, 2020}));
    EXPECT_EQ(tagged.document().lines()[0]->text, u8"{\\move(1,2,3,4,120,920)}x");
}

TEST_F(Shift, CenteringWithoutATimebaseIsSkipped)
{
    ShiftTimesSettings s;
    s.timeMs = 15;
    s.centerTimes = true;
    const auto r = shiftTimes(session, s, {});
    ASSERT_TRUE(r);
    EXPECT_TRUE(r->centeringSkipped);
    EXPECT_EQ(times(session)[0], (std::pair{1015, 2015}));
}

TEST(ShiftEndCorrection, OverlapsAndTextLength)
{
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    EditSession a{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                       "Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,a\n"
                       "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n")};
    ShiftTimesSettings s;
    s.timeMs = 10;
    s.correctEndTimes = 1;
    ASSERT_TRUE(shiftTimes(a, s, c));
    EXPECT_EQ(times(a), (std::vector<std::pair<int, int>>{{1010, 3010}, {3010, 4010}}));
    EditSession b{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                       "Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,,a\n"
                       "Dialogue: 0,0:00:03.00,0:00:03.20,Default,,0,0,0,,abc\n"
                       "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,c\n")};
    s.timeMs = 0;
    s.correctEndTimes = 2;
    s.timePerCharacter = 100;
    ASSERT_TRUE(shiftTimes(b, s, c));
    EXPECT_EQ(times(b), (std::vector<std::pair<int, int>>{{1000, 1500}, {3000, 4000}, {5000, 6000}}));
    EditSession d{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                       "Dialogue: 0,0:00:01.00,0:00:03.50,Default,,0,0,0,,a\n"
                       "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,b\n")};
    s.timeMs = 10;
    s.correctEndTimes = 1;
    const auto r = shiftTimes(d, s, {});
    ASSERT_TRUE(r);
    EXPECT_TRUE(r->endCorrectionSkipped);
    EXPECT_EQ(times(d), (std::vector<std::pair<int, int>>{{1010, 3510}, {3010, 4010}}));
}

TEST(ShiftProfiles, LegacyProfileText)
{
    ShiftTimesSettings s;
    s.timeMs = 1500;
    s.forward = false;
    s.tagTimes = true;
    s.whichLines = 5;
    s.styles = u8"Default,Sign";
    s.correctEndTimes = 1;
    const std::string text = shiftProfileText("Fix", s);
    EXPECT_EQ(text, "Fix: Time: 1500 Forward: 0 Frames: 0 MoveTagTimes: 1 MoveToStartTimes: 0 MoveToVideoTime: 0 "
                    "MoveToVideoTime: 0 WhichLines: 5 StylesText: Default,Sign WhichTimes: 0 EndTimeCorrection: 1");
    EXPECT_EQ(shiftProfileName(text), "Fix");
    const auto back = applyShiftProfile(text, {});
    EXPECT_EQ(back.timeMs, 1500);
    EXPECT_FALSE(back.forward);
    EXPECT_TRUE(back.tagTimes);
    EXPECT_EQ(back.whichLines, 5);
    EXPECT_EQ(back.styles, u8"Default,Sign");
    EXPECT_EQ(back.correctEndTimes, 1);
    s.styles = u8"Main Dialogue";
    const auto shifted = applyShiftProfile(shiftProfileText("Odd", s), {});
    EXPECT_EQ(shifted.styles, u8"Main");
    EXPECT_EQ(shifted.whichTimes, 0);
}

namespace {

EditSession twoLines(std::string_view a, std::string_view b)
{
    const std::string text = std::string("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n") +
                             "Dialogue: 0," + std::string(a) + ",Default,,0,0,0,,a\n" + "Dialogue: 0," + std::string(b) +
                             ",Default,,0,0,0,,b\n";
    return EditSession{load(text)};
}

}

TEST(Postprocessor, LeadInAndOutReplaceTheShift)
{
    auto session = twoLines("0:00:01.00,0:00:02.00", "0:00:03.00,0:00:04.00");
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    ShiftTimesSettings s;
    s.timeMs = 5000;
    s.postprocessor = 16 | 1 | 2;
    s.leadIn = 200;
    s.leadOut = 300;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{800, 2300}, {2800, 4300}}));
    EXPECT_EQ(session.history().back().name, "Shifting times");
    auto plain = twoLines("0:00:01.00,0:00:02.00", "0:00:03.00,0:00:04.00");
    s.postprocessor = 1 | 2;
    s.timeMs = 100;
    ASSERT_TRUE(shiftTimes(plain, s, c));
    EXPECT_EQ(times(plain)[0], (std::pair{1100, 2100}));
    s.postprocessor = 16 | 1;
    EXPECT_EQ(std::get<ShiftProblem>(shiftTimes(plain, s, {}).error()), ShiftProblem::NoExactTimebase);
}

TEST(Postprocessor, ContinuousTimesCloseSmallGaps)
{
    auto session = twoLines("0:00:01.00,0:00:02.00", "0:00:02.30,0:00:03.00");
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    ShiftTimesSettings s;
    s.postprocessor = 16 | 4;
    s.thresholdStart = 200;
    s.thresholdEnd = 300;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1000, 2180}, {2180, 3000}}));
}

TEST(Postprocessor, ContinuousTimesCloseOverlapsUpToTheMaximum)
{
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    ShiftTimesSettings s;
    s.postprocessor = 16 | 4;
    s.thresholdStart = 200;
    s.thresholdEnd = 300;

    auto kept = twoLines("0:00:01.00,0:00:02.20", "0:00:02.00,0:00:03.00");
    EXPECT_FALSE(planShift(kept, s, c)->lines[0].changed());

    s.maxOverlap = 250;
    auto session = twoLines("0:00:01.00,0:00:02.20", "0:00:02.00,0:00:03.00");
    const auto plan = planShift(session, s, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->lines[0].rules, unsigned(OverlapClosed));
    EXPECT_EQ(plan->lines[1].rules, unsigned(OverlapClosed));
    EXPECT_TRUE(plan->lines[0].marked);
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session), (std::vector<std::pair<int, int>>{{1000, 2080}, {2080, 3000}}));

    auto far = twoLines("0:00:01.00,0:00:02.30", "0:00:02.00,0:00:03.00");
    EXPECT_FALSE(planShift(far, s, c)->lines[0].changed());

    s.thresholdStart = s.thresholdEnd = 0;
    auto even = twoLines("0:00:01.00,0:00:02.20", "0:00:02.00,0:00:03.00");
    ASSERT_TRUE(shiftTimes(even, s, c));
    EXPECT_EQ(times(even), (std::vector<std::pair<int, int>>{{1000, 2100}, {2100, 3000}}));
}

TEST(Postprocessor, SnapToKeyframes)
{
    EditSession session{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                             "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n")};
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    c.keyframes = {25, 50};
    ShiftTimesSettings s;
    s.postprocessor = 16 | 8;
    s.keyframeBeforeStart = s.keyframeAfterStart = s.keyframeBeforeEnd = s.keyframeAfterEnd = 100;
    ASSERT_TRUE(shiftTimes(session, s, c));
    EXPECT_EQ(times(session)[0], (std::pair{980, 1980}));
}

#include "hikari/application/keyframe_files.h"

TEST(KeyframeFiles, LegacyFormats)
{
    EXPECT_EQ(parseKeyframes("# keyframe format v1\nfps 23.976\n0\n120\r\n240\n"), (std::vector<int>{0, 0, 120, 240}));
    EXPECT_EQ(parseKeyframes("# XviD 2pass stat file\ni 1 2\np 3\nb 4\ni 5\n#comment\np\ni\n"), (std::vector<int>{0, 3, 5}));
    EXPECT_EQ(parseKeyframes("#options: preset=x\nin:0 out:0 type:I\nin:1 out:1 type:P\nin:2 out:2 type:b\nin:3 out:3 type:i\n"),
              (std::vector<int>{0, 3}));
    EXPECT_TRUE(parseKeyframes("##map version 1\nI frame\nP frame\n").empty());
    EXPECT_TRUE(parseKeyframes("not a keyframes file\n1\n").empty());
}

namespace {

std::vector<std::pair<int, int>> planned(const ShiftPlan &plan, std::vector<std::pair<int, int>> all)
{
    for (const auto &l : plan.lines)
        all[l.row] = {l.start, l.end};
    return all;
}

}

TEST_F(Shift, PlanIsTheRunWithoutTheStep)
{
    select({1}, 1);
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    std::vector<ShiftTimesSettings> cases(4);
    cases[0].timeMs = 1500;
    cases[1].timeMs = 100;
    cases[1].whichLines = 2;
    cases[1].whichTimes = 1;
    cases[2].byFrames = true;
    cases[2].frames = 2;
    cases[2].forward = false;
    cases[3].timeMs = 2500;
    cases[3].correctEndTimes = 1;
    for (const auto &s : cases) {
        const auto before = times(session);
        const auto steps = session.historySize();
        const auto plan = planShift(session, s, c);
        ASSERT_TRUE(plan);
        EXPECT_EQ(times(session), before);
        EXPECT_EQ(session.historySize(), steps);
        for (const auto &l : plan->lines) {
            EXPECT_EQ(l.startBefore, before[l.row].first);
            EXPECT_EQ(l.endBefore, before[l.row].second);
        }
        ASSERT_TRUE(shiftTimes(session, s, c));
        EXPECT_EQ(times(session), planned(*plan, before));
    }
}

TEST_F(Shift, PlanCountsOnlyLinesThatMoveAndGivesTheAmount)
{
    select({0}, 0);
    ShiftTimesSettings s;
    s.whichLines = 1;
    s.timeMs = 0;
    auto plan = planShift(session, s, {});
    ASSERT_TRUE(plan);
    ASSERT_EQ(plan->lines.size(), 1u);
    EXPECT_FALSE(plan->lines[0].changed());
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    c.videoFrame = 75;
    c.videoFrameStartMs = 2985;
    c.videoFrameEndMs = 3025;
    s.moveToVideoTime = true;
    s.fromStartTime = true;
    plan = planShift(session, s, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->amount, 1980);
    EXPECT_TRUE(plan->lines[0].changed());
    s.byFrames = true;
    plan = planShift(session, s, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->amount, 50);
    EXPECT_EQ(std::get<ShiftProblem>(planShift(EditSession{load(kLines)}, s, {}).error()), ShiftProblem::NoExactTimebase);
}

TEST_F(Shift, TheStepTakesThePanelsName)
{
    ShiftTimesSettings s;
    s.timeMs = 10;
    ASSERT_TRUE(shiftTimes(session, s, {}, {}, "Shift times"));
    EXPECT_EQ(session.history().back().name, "Shift times");
}

TEST(Postprocessor, ThePlanNamesTheRuleThatMovedEachTime)
{
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    ShiftTimesSettings s;
    s.postprocessor = 16 | 1 | 2;
    s.leadIn = 200;
    s.leadOut = 300;
    auto session = twoLines("0:00:01.00,0:00:02.00", "0:00:03.00,0:00:04.00");
    auto plan = planShift(session, s, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->amount, 0);
    EXPECT_EQ(plan->lines[0].rules, unsigned(LeadIn | LeadOut));

    auto gaps = twoLines("0:00:01.00,0:00:02.00", "0:00:02.30,0:00:03.00");
    s.postprocessor = 16 | 4;
    s.thresholdStart = 200;
    s.thresholdEnd = 300;
    plan = planShift(gaps, s, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->lines[0].rules, unsigned(GapClosed));
    EXPECT_EQ(plan->lines[1].rules, unsigned(GapClosed));

    EditSession one{load("[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
                         "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,a\n")};
    c.keyframes = {25, 50};
    s.postprocessor = 16 | 8;
    s.keyframeBeforeStart = s.keyframeAfterStart = s.keyframeBeforeEnd = s.keyframeAfterEnd = 100;
    plan = planShift(one, s, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->lines[0].start, 980);
    EXPECT_EQ(plan->lines[0].rules, unsigned(SnappedStart | SnappedEnd));
}

TEST_F(Shift, PlanSkipsUnchangedTextCopyAndHandlesStylesAndUtf16Lengths)
{
    ShiftTimesSettings s;
    s.timeMs = 100;
    auto plan = planShift(session, s, {});
    ASSERT_TRUE(plan);
    ASSERT_EQ(plan->lines.size(), 3u);
    for (const auto &l : plan->lines) {
        EXPECT_FALSE(l.textChanged);
        EXPECT_TRUE(l.text.empty());
    }

    EditSession utf8{load(
        "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
        "Dialogue: 0,0:00:00.50,0:00:00.90,Default,,0,0,0,,head\n"
        "Dialogue: 0,0:00:01.00,0:00:01.10,Default,,0,0,0,,a\xC3\xA9\xE3\x81\x82\xF0\x9F\x98\x80\n"
        "Dialogue: 0,0:00:10.00,0:00:11.00,Default2,,0,0,0,,tail\n"
        "Dialogue: 0,0:00:12.00,0:00:13.00,Sign,,0,0,0,,sign\n")};
    const auto utf8Lines = utf8.document().lines();
    utf8.setSelection(Selection{utf8Lines[0]->id, {utf8Lines[0]->id}, utf8Lines[0]->id, {}});
    const auto tb = timebase();
    ShiftContext c;
    c.timebase = &tb;
    ShiftTimesSettings endCorr;
    endCorr.correctEndTimes = 2;
    endCorr.timePerCharacter = 300;
    plan = planShift(utf8, endCorr, c);
    ASSERT_TRUE(plan);
    EXPECT_EQ(plan->lines[1].end, 1000 + 1500);

    ShiftTimesSettings byStyle;
    byStyle.whichLines = 5;
    byStyle.styles = u8"Default,Sign";
    byStyle.timeMs = 100;
    plan = planShift(utf8, byStyle, {});
    ASSERT_TRUE(plan);
    ASSERT_EQ(plan->lines.size(), 3u);
    EXPECT_EQ(plan->lines[0].row, 0u);
    EXPECT_EQ(plan->lines[1].row, 1u);
    EXPECT_EQ(plan->lines[2].row, 3u);
}

TEST(Postprocessor, KeyframeSnapMatchesReferenceOnEdgesAndLargeKeyTables)
{
    std::vector<int> frameTimes;
    frameTimes.reserve(60000);
    for (int i = 0; i < 60000; ++i)
        frameTimes.push_back(i * 40);
    const LegacyTimebase tb(std::move(frameTimes), 25.0);

    auto referenceSnap = [](const std::vector<int> &keyStarts, int oldStart, int oldEnd, int &curStart, int &curEnd,
                            int &startMods, int &endMods, unsigned &rules, const ShiftTimesSettings &s) {
        int startRange = curStart - s.keyframeBeforeStart, startRange1 = oldStart + s.keyframeAfterStart;
        int endRange = oldEnd - s.keyframeBeforeEnd, endRange1 = curEnd + s.keyframeAfterEnd;
        int startResult = INT_MAX, endResult = -1;
        for (const int key : keyStarts) {
            if (key >= startRange && key <= startRange1) {
                if (oldStart == key) {
                    startRange = startRange1 = -1;
                    startResult = INT_MAX;
                    curStart = oldStart;
                    --startMods;
                    rules &= ~unsigned(LeadIn);
                }
                if (startResult > key &&
                    (startResult == INT_MAX || std::abs(startResult - curStart) > std::abs(key - curStart)))
                    startResult = key;
            }
            if (key >= endRange && key <= endRange1) {
                if (oldEnd == key) {
                    endRange = endRange1 = -1;
                    endResult = -1;
                    curEnd = oldEnd;
                    --endMods;
                    rules &= ~unsigned(LeadOut);
                }
                if (endResult < key && key > curStart &&
                    (endResult == -1 || std::abs(endResult - curEnd) > std::abs(key - curEnd)))
                    endResult = key;
            }
        }
        if (startResult != INT_MAX) {
            const int checkEnd = endResult != -1 ? endResult : curEnd;
            if (curStart != startResult && checkEnd - startResult > 600) {
                curStart = startResult;
                ++startMods;
                rules = (rules & ~unsigned(LeadIn)) | SnappedStart;
            }
        }
        if (endResult != -1) {
            if (curEnd != endResult && endResult - curStart > 600) {
                curEnd = endResult;
                ++endMods;
                rules = (rules & ~unsigned(LeadOut)) | SnappedEnd;
            }
        }
    };

    auto buildDoc = [](const std::vector<std::pair<int, int>> &ranges) {
        std::string ass = "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
        auto fmt = [](int ms) {
            char buf[32];
            std::snprintf(buf, sizeof buf, "%d:%02d:%02d.%02d", ms / 3600000, (ms / 60000) % 60, (ms / 1000) % 60,
                          (ms / 10) % 100);
            return std::string(buf);
        };
        for (std::size_t i = 0; i < ranges.size(); ++i)
            ass += "Dialogue: 0," + fmt(ranges[i].first) + "," + fmt(ranges[i].second) + ",Default,,0,0,0,,L" +
                   std::to_string(i) + "\n";
        return EditSession{load(ass)};
    };

    std::vector<int> keyframes;
    keyframes.reserve(3005);
    for (int i = 0; i < 3000; ++i)
        keyframes.push_back(i * 15 + 5);
    keyframes.push_back(25);
    keyframes.push_back(25);
    keyframes.push_back(50);
    std::sort(keyframes.begin(), keyframes.end());

    std::vector<int> keyStarts;
    keyStarts.reserve(keyframes.size());
    for (int kf : keyframes)
        keyStarts.push_back((tb.startTimeFor(kf) / 10) * 10);

    std::vector<std::pair<int, int>> ranges;
    for (int i = 0; i < 120; ++i) {
        const int base = (i + 1) * 3000;
        const int start = i % 5 == 0 ? keyStarts[std::size_t(i) * 5 % keyStarts.size()] : base + (i % 7) * 30;
        const int end = i % 6 == 0 ? keyStarts[(std::size_t(i) * 5 + 3) % keyStarts.size()]
                                   : start + 500 + (i % 4) * 400;
        if (end > start)
            ranges.emplace_back(start, end);
    }

    ShiftTimesSettings s;
    s.postprocessor = 16 | 1 | 2 | 8;
    s.leadIn = 120;
    s.leadOut = 160;
    s.keyframeBeforeStart = 200;
    s.keyframeAfterStart = 200;
    s.keyframeBeforeEnd = 200;
    s.keyframeAfterEnd = 200;

    ShiftContext c;
    c.timebase = &tb;
    c.keyframes = keyframes;

    auto doc = buildDoc(ranges);
    const auto plan = planShift(doc, s, c);
    ASSERT_TRUE(plan);
    ASSERT_EQ(plan->lines.size(), ranges.size());

    for (std::size_t i = 0; i < ranges.size(); ++i) {
        const int oldStart = ranges[i].first, oldEnd = ranges[i].second;
        int curStart = std::max(0, oldStart - s.leadIn);
        int curEnd = std::max(0, oldEnd + s.leadOut);
        int startMods = 1, endMods = 1;
        unsigned rules = LeadIn | LeadOut;
        referenceSnap(keyStarts, oldStart, oldEnd, curStart, curEnd, startMods, endMods, rules, s);
        EXPECT_EQ(plan->lines[i].start, curStart) << "line " << i;
        EXPECT_EQ(plan->lines[i].end, curEnd) << "line " << i;
        EXPECT_EQ(plan->lines[i].rules, rules) << "line " << i;
    }

    ShiftContext unsorted = c;
    unsorted.keyframes = {100, 25, 50, 10};
    auto small = buildDoc({{1000, 2000}, {3800, 4800}});
    const auto unsortedPlan = planShift(small, s, unsorted);
    ASSERT_TRUE(unsortedPlan);
    EXPECT_EQ(unsortedPlan->lines.size(), 2u);
}
