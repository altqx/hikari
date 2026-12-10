#include "hikari/application/grid_split.h"
#include "hikari/core/ass_load.h"

#include <gtest/gtest.h>

#include <cstdlib>
#include <cstring>
#include <optional>
#include <set>
#include <string_view>
#include <tuple>

using namespace hikari;
using namespace hikari::application;

namespace {

core::Document load(std::string_view text)
{
    std::vector<std::byte> bytes(text.size());
    std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

LegacyTimebase timebase()
{
    std::vector<int> t;
    for (int i = 0; i < 50; ++i)
        t.push_back(i * 40);
    return LegacyTimebase(std::move(t), 25.0);
}

constexpr std::string_view kTextScript =
    "[Script Info]\n"
    "PlayResX: 640\n"
    "PlayResY: 480\n"
    "\n"
    "[V4+ Styles]\n"
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
    "MarginR, MarginV, Encoding\n"
    "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n"
    "\n"
    "[Events]\n"
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";

std::int64_t ms(core::DocumentTime t)
{
    return t.microseconds() / 1000;
}

}

TEST(LegacyTimebase, FramesAndMidpointTimes)
{
    const auto tb = timebase();
    EXPECT_EQ(tb.frameAt(0), 0);
    EXPECT_EQ(tb.frameAt(50), 2);
    EXPECT_EQ(tb.frameAt(80), 2);
    EXPECT_EQ(tb.frameShownAt(79), 1);
    EXPECT_EQ(tb.startTimeFor(2), 65);
    EXPECT_EQ(tb.endTimeFor(2), 105);
    EXPECT_EQ(tb.startTimeFor(0), 0);
    EXPECT_EQ(tb.msAt(52), 2080);
    EXPECT_EQ(tb.clampFrame(70), 49);
}

TEST(SplitLines, AtVideoTimeEndsAtTheFramesEndTime)
{
    EditSession session{load("[Events]\n"
                             "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,a\n"
                             "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,b\n")};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    ASSERT_TRUE(splitAtVideoTime(session, timebase(), 410));
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(ms(lines[0]->end.value), 460);
    EXPECT_EQ(ms(lines[1]->start.value), 460);
    EXPECT_EQ(ms(lines[1]->end.value), 1000);
    EXPECT_EQ(lines[1]->text, u8"a");
    EXPECT_EQ(session.history().back().name, "Splitting lines");
    session.setSelection(Selection{a, {a, lines[2]->id}, a, {}});
    EXPECT_FALSE(splitAtVideoTime(session, timebase(), 410));
}

TEST(SplitLines, IntoFramesWithTheMoveAsAPositionPerFrame)
{
    EditSession session{load("[Events]\n"
                             "Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{\\move(0,0,100,100)\\bord2}x\n")};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    ASSERT_TRUE(splitIntoFrames(session, timebase(), FrameAnimations::Keep));
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(lines[0]->id, a);
    EXPECT_EQ(ms(lines[0]->start.value), 60);
    EXPECT_EQ(ms(lines[0]->end.value), 100);
    EXPECT_EQ(ms(lines[1]->start.value), 100);
    EXPECT_EQ(ms(lines[2]->end.value), 180);
    EXPECT_EQ(lines[0]->text, u8"{\\pos(25,25)\\bord2}x");
    EXPECT_EQ(lines[1]->text, u8"{\\pos(58.333,58.333)\\bord2}x");
    EXPECT_EQ(lines[2]->text, u8"{\\pos(91.667,91.667)\\bord2}x");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.document().lines().size(), 1u);
    EXPECT_FALSE(splitIntoFrames(session, LegacyTimebase({}, 25.0), FrameAnimations::Bake));
}

TEST(SplitLines, KeepingAnimationsLeavesEveryTagButTheMove)
{
    const std::u8string text = u8"{\\move(0,0,100,100)\\fad(60,0)\\t(\\fscx200)}x";
    EditSession session{load(std::string(kTextScript) +
                             "Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{\\move(0,0,100,100)\\fad(60,0)"
                             "\\t(\\fscx200)}x\n")};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    ASSERT_TRUE(splitIntoFrames(session, timebase(), FrameAnimations::Keep));
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 3u);
    for (std::size_t i = 0; i < 3; ++i)
        EXPECT_EQ(lines[i]->text, legacy::moveToPos(text, 50, 170, 80 + 40 * static_cast<int>(i))) << i;
    EXPECT_EQ(lines[0]->text, u8"{\\pos(25,25)\\fad(60,0)\\t(\\fscx200)}x");
}

TEST(SplitLines, BakingGivesEachFrameItsAnimatedTags)
{
    EditSession session{load(std::string(kTextScript) +
                             "Dialogue: 0,0:00:00.05,0:00:00.17,Default,,0,0,0,,{\\move(0,0,100,100)\\fad(60,0)"
                             "\\t(\\fscx200)}x\n")};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    ASSERT_TRUE(splitIntoFrames(session, timebase(), FrameAnimations::Bake));
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(lines[0]->text, u8"{\\alpha&H80&\\pos(25,25)\\fscx125}x");
    EXPECT_EQ(lines[1]->text, u8"{\\pos(58.333,58.333)\\fscx158.333}x");
    EXPECT_EQ(lines[2]->text, u8"{\\pos(91.667,91.667)\\fscx191.667}x");
    EXPECT_EQ(ms(lines[2]->end.value), 180);
    EXPECT_EQ(session.history().back().name, "Splitting lines");
    ASSERT_TRUE(session.undo());
    ASSERT_EQ(session.document().lines().size(), 1u);
    EXPECT_EQ(session.document().lines()[0]->text, u8"{\\move(0,0,100,100)\\fad(60,0)\\t(\\fscx200)}x");
}

TEST(SplitLines, MoveTimesAreRelativeToTheLine)
{
    EXPECT_EQ(legacy::moveToPos(u8"{\\move(10,20,110,220,100,300)}x", 1000, 2000, 1050), u8"{\\pos(10,20)}x");
    EXPECT_EQ(legacy::moveToPos(u8"{\\move(10,20,110,220,100,300)}x", 1000, 2000, 1200), u8"{\\pos(60,120)}x");
    EXPECT_EQ(legacy::moveToPos(u8"{\\move(10,20,110,220,100,300)}x", 1000, 2000, 1400), u8"{\\pos(110,220)}x");
    EXPECT_EQ(legacy::moveToPos(u8"no tags", 0, 100, 50), u8"no tags");
    EXPECT_EQ(legacy::floatText(2.5f), u8"2.5");
    EXPECT_EQ(legacy::floatText(3.0f), u8"3");
}

TEST(SplitLines, AppendFloatTextMatchesFloatTextOnEdgeValues)
{
    const std::pair<float, std::u8string_view> cases[] = {
        {0.0f, u8"0"},          {-0.0f, u8"-0"},       {1.5f, u8"1.5"},
        {1234.5678f, u8"1234.568"}, {0.0005f, u8"0.001"}, {-12.25f, u8"-12.25"},
    };
    for (const auto &[value, expected] : cases) {
        EXPECT_EQ(legacy::floatText(value), expected);
        std::u8string appended = u8"v=";
        legacy::appendFloatText(appended, value);
        EXPECT_EQ(appended, u8"v=" + std::u8string(expected));
    }
}

namespace {

struct FakeMeasure : TextMeasurePort {
    std::vector<std::string> measured;
    std::optional<TextExtents> measure(const std::vector<std::string> &style, const std::string &text) override
    {
        measured.push_back(text);
        return TextExtents{10.0 * static_cast<double>(text.size()), std::atof(style[2].c_str()), 0, 0};
    }
};

std::vector<std::pair<std::size_t, bool>> fakeWords(std::u16string_view text)
{
    std::vector<std::pair<std::size_t, bool>> out;
    auto alnum = [](char16_t c) { return (c >= u'a' && c <= u'z') || (c >= u'A' && c <= u'Z') || (c >= u'0' && c <= u'9'); };
    std::size_t i = 0;
    while (i < text.size()) {
        if (alnum(text[i])) {
            while (i < text.size() && alnum(text[i]))
                ++i;
            out.emplace_back(i, true);
        } else {
            out.emplace_back(++i, false);
        }
    }
    return out;
}

std::vector<std::u8string> splitTexts(std::string_view dialogue, SplitText kind)
{
    EditSession session{load(std::string(kTextScript) + std::string(dialogue))};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    FakeMeasure measure;
    const auto steps = session.historySize();
    EXPECT_TRUE(splitByText(session, kind, measure, fakeWords));
    std::vector<std::u8string> out;
    for (const auto *l : session.document().lines())
        out.push_back(l->text);
    EXPECT_EQ(session.historySize(), steps + (out.size() > 1 ? 1 : 0));
    return out;
}

}

TEST(SplitLines, CharactersArePlacedAcrossTheLinesWidth)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\n", SplitText::Characters),
              (std::vector<std::u8string>{u8"{\\pos(315,470)\\an2}a", u8"{\\pos(325,470)\\an2}b"}));
}

TEST(SplitLines, WordsKeepTheirTagsAndSkipSpaces)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(100,50)}ab cd\n",
                         SplitText::Words),
              (std::vector<std::u8string>{u8"{\\an7\\pos(100,50)}ab", u8"{\\an7\\pos(130,50)}cd"}));
}

TEST(SplitLines, WrapsStackFromTheBottom)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\\Ncdef\n", SplitText::Wraps),
              (std::vector<std::u8string>{u8"{\\pos(320,450)\\an2}ab", u8"{\\pos(320,470)\\an2}cdef"}));
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\n", SplitText::Wraps),
              (std::vector<std::u8string>{u8"ab"}));
}

TEST(SplitLines, LaterWrapsMergeTheirTagsIntoTheFirstBlock)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}ab\\N{\\i1}cd\n", SplitText::Wraps),
              (std::vector<std::u8string>{u8"{\\pos(320,450)\\an2\\b1}ab", u8"{\\pos(320,470)\\an2\\b1\\i1}cd"}));
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\bord2}ab\\N{\\b1}cd\n",
                         SplitText::Wraps),
              (std::vector<std::u8string>{u8"{\\pos(320,450)\\an2\\bord2}ab", u8"{\\pos(320,470)\\an2\\bord2}cd"}));
}

TEST(SplitLines, MoveKeepsItsDistanceAndEndsWithAComma)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\move(10,20,110,20)}ab\n",
                         SplitText::Characters),
              (std::vector<std::u8string>{u8"{\\an2\\move(5,20,105,20,)}a", u8"{\\an2\\move(15,20,115,20,)}b"}));
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\move(10,20,110,20,0,500)}ab\n",
                         SplitText::Characters)[0],
              u8"{\\an2\\move(5,20,105,20,0,500)}a");
}

TEST(SplitLines, TextSplitsAreOneUndoStepAndSkipTagOnlyLines)
{
    EditSession session{load(std::string(kTextScript) +
                             "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab\n"
                             "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\b1}\n"
                             "Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,cd\n")};
    const auto lines = session.document().lines();
    const auto a = lines[0]->id, b = lines[1]->id, c = lines[2]->id;
    session.setSelection(Selection{a, {a, b, c}, a, {}});
    FakeMeasure measure;
    const auto steps = session.historySize();
    ASSERT_TRUE(splitByText(session, SplitText::Characters, measure, fakeWords));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(session.history().back().name, "Splitting lines");
    const auto after = session.document().lines();
    ASSERT_EQ(after.size(), 5u);
    EXPECT_EQ(after[0]->id, a);
    EXPECT_EQ(after[2]->text, u8"{\\b1}");
    EXPECT_EQ(after[3]->id, c);
    EXPECT_EQ(after[4]->start.value.microseconds(), 4'000'000);
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.document().lines().size(), 3u);
}

TEST(SplitLines, LegacyPieces)
{
    EXPECT_EQ(legacy::splitByChar(u"a{\\b1}b\\Nc"), (std::vector<std::u16string>{u"a", u"{\\b1}b", u"\\N", u"c"}));
    EXPECT_EQ(legacy::splitByWrap(u"a\\Nb{\\N}c"), (std::vector<std::u16string>{u"a", u"b{\\N}c"}));
    EXPECT_EQ(legacy::splitByWord(u"{\\i1}ab, cd", fakeWords),
              (std::vector<std::u16string>{u"{\\i1}ab,", u" ", u"cd"}));
}

TEST(SplitLines, CharactersAreWholeGraphemeClusters)
{
    EXPECT_EQ(legacy::splitByChar(u"กินน้ำ"), (std::vector<std::u16string>{u"กิ", u"น", u"น้ำ"}));
    EXPECT_EQ(legacy::splitByChar(u"e\u0301x\U0001F600\U0001F468\u200D\U0001F469\u200D\U0001F467"),
              (std::vector<std::u16string>{u"e\u0301", u"x", u"\U0001F600", u"\U0001F468\u200D\U0001F469\u200D\U0001F467"}));
    EXPECT_EQ(legacy::splitByChar(u"ก{\\b1}ิน"), (std::vector<std::u16string>{u"ก{\\b1}ิ", u"น"}));
    EXPECT_EQ(legacy::splitByChar(u"a\\N\u0301"), (std::vector<std::u16string>{u"a", u"\\N", u"\u0301"}));
    EXPECT_EQ(legacy::splitByChar(u"กิ น", false), (std::vector<std::u16string>{u"กิ", u"น"}));
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,กิน\n", SplitText::Characters),
              (std::vector<std::u8string>{u8"{\\pos(305,470)\\an2}กิ", u8"{\\pos(350,470)\\an2}น"}));
}

TEST(SplitLines, CharactersWithoutMarksSplitAsBefore)
{
    EXPECT_EQ(legacy::splitByChar(u"漢字 a\\h{\\i1}b\\nc"),
              (std::vector<std::u16string>{u"漢", u"字", u" ", u"a", u"\\", u"h", u"{\\i1}b", u"\\N", u"c"}));
}

TEST(SplitLines, BothPiecesKeepTheLinesExtradata)
{
    EditSession session{load("[Events]\n"
                             "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{=0}a\n"
                             "\n[Aegisub Extradata]\nData: 0,k,ev\n")};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    ASSERT_TRUE(splitAtVideoTime(session, timebase(), 410));
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 2u);
    for (const auto *line : lines)
        EXPECT_EQ(line->extra, (std::vector<core::Extradata>{{u8"k", u8"v"}}));
}

TEST(SplitLines, TagBlocksCarryTheTagsInEffect)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}ab{\\i1}cd\n", SplitText::TagBlocks),
              (std::vector<std::u8string>{u8"{\\pos(310,470)\\an2\\b1}ab", u8"{\\pos(330,470)\\an2\\b1\\i1}cd"}));
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}ab{\\r\\i1}cd{\\u1}ef\n",
                         SplitText::TagBlocks),
              (std::vector<std::u8string>{u8"{\\pos(300,470)\\an2\\b1}ab", u8"{\\pos(320,470)\\an2\\b1\\r\\i1}cd",
                                          u8"{\\pos(340,470)\\an2\\b1\\r\\i1\\u1}ef"}));
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,abcd\n", SplitText::TagBlocks),
              (std::vector<std::u8string>{u8"abcd"}));
}

TEST(SplitLines, TagBlocksDelayKaraokeByTheSyllablesBefore)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab{\\kf30}cd{\\k5}ef\n",
                         SplitText::TagBlocks),
              (std::vector<std::u8string>{u8"{\\pos(300,470)\\an2\\k20}ab", u8"{\\pos(320,470)\\an2\\k20\\kf30}cd",
                                          u8"{\\pos(340,470)\\an2\\k50\\k5}ef"}));
}

TEST(SplitLines, TagBlockPiecesFollowTheirWrap)
{
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(100,50)}ab{\\i1}cd\\Nef\n",
                         SplitText::TagBlocks),
              (std::vector<std::u8string>{u8"{\\an7\\pos(100,50)}ab", u8"{\\an7\\pos(120,50)\\i1}cd",
                                          u8"{\\an7\\pos(100,70)\\i1}ef"}));
}

TEST(SplitLines, RotatedPiecesTurnAboutTheLinesOrigin)
{
    const auto pieces = splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\frz10}ab\n", SplitText::Characters);
    ASSERT_EQ(pieces.size(), 2u);
    for (const auto &p : pieces)
        EXPECT_NE(p.find(u8"\\org(320,470)"), std::u8string::npos) << std::string(p.begin(), p.end());
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\frz10\\org(1,2)}ab\n",
                         SplitText::Characters)[1]
                  .find(u8"\\org(320"),
              std::u8string::npos);
    EXPECT_EQ(splitTexts("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\frz0}ab\n", SplitText::Characters)[0]
                  .find(u8"\\org"),
              std::u8string::npos);
}

namespace {

core::LineRecord lineOf(std::string_view dialogue)
{
    const auto document = load(std::string(kTextScript) + std::string(dialogue));
    return *document.lines()[0];
}

std::vector<std::tuple<std::int64_t, std::int64_t, std::u8string>> pieces(std::string_view dialogue,
                                                                          const LegacyTimebase &tb, int count,
                                                                          SplitUnit unit)
{
    std::vector<std::tuple<std::int64_t, std::int64_t, std::u8string>> out;
    for (const auto &p : linePieces(lineOf(dialogue), tb, count, unit))
        out.emplace_back(ms(p.start.value), ms(p.end.value), p.text);
    return out;
}

using Pieces = std::vector<std::tuple<std::int64_t, std::int64_t, std::u8string>>;

}

TEST(SplitEvery, SecondsRetimeMovesTransformsAndFades)
{
    EXPECT_EQ(pieces("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\move(0,0,100,0)\\t(\\frz90)}a\n", {}, 2,
                     SplitUnit::Seconds),
              (Pieces{{0, 2000, u8"{\\move(0,0,100,0,0,5000)\\t(0,5000,\\frz90)}a"},
                      {2000, 4000, u8"{\\move(0,0,100,0,-2000,3000)\\t(-2000,3000,\\frz90)}a"},
                      {4000, 5000, u8"{\\move(0,0,100,0,-4000,1000)\\t(-4000,1000,\\frz90)}a"}}));
    EXPECT_EQ(pieces("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\t(0,1000,2,\\frz90)\\t(3000,4000,\\bord5)}a\n",
                     {}, 2, SplitUnit::Seconds),
              (Pieces{{0, 2000, u8"{\\t(0,1000,2,\\frz90)}a"},
                      {2000, 4000, u8"{\\frz90\\t(1000,2000,\\bord5)}a"},
                      {4000, 5000, u8"{\\frz90\\bord5}a"}}));
    EXPECT_EQ(pieces("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\fad(500,500)}a\n", {}, 2, SplitUnit::Seconds),
              (Pieces{{0, 2000, u8"{\\fade(255,0,255,0,500,4500,5000)}a"},
                      {2000, 4000, u8"a"},
                      {4000, 5000, u8"{\\fade(255,0,255,-4000,-3500,500,1000)}a"}}));
    EXPECT_EQ(pieces("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\move(0,0,100,0,500,1000)}a\n", {}, 2,
                     SplitUnit::Seconds)[1],
              (std::tuple<std::int64_t, std::int64_t, std::u8string>{2000, 4000, u8"{\\pos(100,0)}a"}));
}

TEST(SplitEvery, FramesCutOnFrameStartsOnConstantAndVariableTimebases)
{
    EXPECT_EQ(pieces("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,a\n", LegacyTimebase({}, 25.0), 10,
                     SplitUnit::Frames),
              (Pieces{{0, 380, u8"a"}, {380, 780, u8"a"}, {780, 1000, u8"a"}}));
    const LegacyTimebase vfr({0, 40, 90, 100, 150, 200, 260, 300, 340}, 25.0);
    const auto split = pieces("Dialogue: 0,0:00:00.00,0:00:00.30,Default,,0,0,0,,a\n", vfr, 3, SplitUnit::Frames);
    EXPECT_EQ(split, (Pieces{{0, 100, u8"a"}, {100, 230, u8"a"}, {230, 300, u8"a"}}));
    for (std::size_t k = 0; k < split.size(); ++k) {
        const int first = vfr.frameAt(int(std::get<0>(split[k]))), end = vfr.frameAt(int(std::get<1>(split[k])));
        EXPECT_EQ(first, int(3 * k));
        EXPECT_EQ(end - first, k + 1 < split.size() ? 3 : 1);
    }
    EXPECT_EQ(pieces("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,a\n", LegacyTimebase({}, 25.0), 2,
                     SplitUnit::Seconds),
              (Pieces{{0, 1980, u8"a"}, {1980, 3980, u8"a"}, {3980, 5000, u8"a"}}));
}

TEST(SplitEvery, OneUndoStepAndFramesNeedATimebase)
{
    EditSession session{load(std::string(kTextScript) + "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,ab\n"
                                                        "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,cd\n")};
    const auto lines = session.document().lines();
    session.setSelection(Selection{lines[0]->id, {lines[0]->id, lines[1]->id}, lines[0]->id, {}});
    EXPECT_FALSE(splitEvery(session, {}, 10, SplitUnit::Frames));
    EXPECT_FALSE(splitEvery(session, {}, 0, SplitUnit::Seconds));
    const auto steps = session.historySize();
    ASSERT_TRUE(splitEvery(session, {}, 2, SplitUnit::Seconds));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(session.history().back().name, "Splitting lines");
    const auto after = session.document().lines();
    ASSERT_EQ(after.size(), 4u);
    EXPECT_EQ(after[0]->id, lines[0]->id);
    EXPECT_EQ(ms(after[2]->end.value), 5000);
    EXPECT_EQ(after[3]->text, u8"cd");
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.document().lines().size(), 2u);
}

namespace {

std::optional<CursorSplit> at(std::u16string_view text, std::size_t cursor)
{
    return splitTextAt(text, cursor);
}

std::pair<std::u8string, std::u8string> halves(std::u16string_view text, std::size_t cursor)
{
    const auto split = splitTextAt(text, cursor);
    return split ? std::pair{split->first, split->second} : std::pair<std::u8string, std::u8string>{};
}

}

TEST(SplitAtCursor, TheSecondHalfStartsWithTheTagsInEffect)
{
    EXPECT_EQ(halves(u"{\\b1\\c&H0000FF&}Hello {\\i1}world", 30),
              (std::pair<std::u8string, std::u8string>{u8"{\\b1\\c&H0000FF&}Hello {\\i1}wor", u8"{\\b1\\c&H0000FF&\\i1}ld"}));
    EXPECT_EQ(halves(u"one two", 4), (std::pair<std::u8string, std::u8string>{u8"one", u8"two"}));
    EXPECT_EQ(halves(u"{\\b1}one {\\i1} two", 8), (std::pair<std::u8string, std::u8string>{u8"{\\b1}one", u8"{\\b1\\i1}two"}));
    EXPECT_EQ(halves(u"{\\b1}ab{note}cd", 14), (std::pair<std::u8string, std::u8string>{u8"{\\b1}ab{note}c", u8"{\\b1}d"}));
    EXPECT_EQ(halves(u"{\\b1}ab{\\r\\i1}cd", 15), (std::pair<std::u8string, std::u8string>{u8"{\\b1}ab{\\r\\i1}c", u8"{\\b1\\r\\i1}d"}));
    EXPECT_EQ(halves(u"{\\pos(10,20)\\k10}ab{\\k20}cd", 19),
              (std::pair<std::u8string, std::u8string>{u8"{\\pos(10,20)\\k10}ab", u8"{\\pos(10,20)\\k20}cd"}));
}

TEST(SplitAtCursor, ACursorInABlockOrABreakMovesPastIt)
{
    EXPECT_EQ(halves(u"ab{\\i1}cd", 4), (std::pair<std::u8string, std::u8string>{u8"ab{\\i1}", u8"{\\i1}cd"}));
    EXPECT_EQ(halves(u"ab{\\i1}cd", 3), halves(u"ab{\\i1}cd", 7));
    EXPECT_EQ(halves(u"ab\\Ncd", 3), (std::pair<std::u8string, std::u8string>{u8"ab", u8"cd"}));
    EXPECT_EQ(halves(u"ab \\N cd", 2), (std::pair<std::u8string, std::u8string>{u8"ab", u8"cd"}));
}

TEST(SplitAtCursor, AnEmptyHalfIsRefused)
{
    EXPECT_FALSE(at(u"{\\b1}abc", 2));
    EXPECT_FALSE(at(u"{\\b1}abc", 5));
    EXPECT_FALSE(at(u"abc", 3));
    EXPECT_FALSE(at(u"abc{\\i1} \\N", 3));
    EXPECT_FALSE(at(u" \\habc", 2));
    EXPECT_FALSE(at(u"ab{\\p1}m 0 0 l 1 1", 7));
    EXPECT_FALSE(at(u"ab{\\i1", 2));
    EXPECT_TRUE(at(u"abc", 1));
}

TEST(SplitAtCursor, CharactersAreTheVisibleOnes)
{
    const auto split = at(u"{\\b1}a\\hb\\Ncd{\\i1}ef", 13);
    ASSERT_TRUE(split);
    EXPECT_EQ(split->firstCharacters, 5u);
    EXPECT_EQ(split->secondCharacters, 2u);
    const auto graphemes = at(u"éé x", 4);
    ASSERT_TRUE(graphemes);
    EXPECT_EQ(graphemes->firstCharacters, 2u);
}

TEST(SplitAtCursor, EstimateKeepAndVideoTimes)
{
    const auto split = [](std::string_view line, std::size_t cursor, SplitTimes times, std::int64_t videoMs = 0) {
        EditSession session{load(std::string(kTextScript) + std::string(line))};
        const auto a = session.document().lines()[0]->id;
        session.setSelection(Selection{a, {a}, a, {}});
        EXPECT_TRUE(splitAtCursor(session, a, cursor, times, timebase(), videoMs));
        const auto lines = session.document().lines();
        EXPECT_EQ(lines.size(), 2u);
        EXPECT_EQ(lines[0]->id, a);
        EXPECT_EQ(lines[0]->end.value, lines[1]->start.value);
        return std::pair{ms(lines[0]->end.value), ms(lines[1]->end.value)};
    };
    EXPECT_EQ(split("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1\\i1}abcdefgh{\\u1}ij\n", 17,
                    SplitTimes::Estimate),
              (std::pair<std::int64_t, std::int64_t>{800, 1000}));
    EXPECT_EQ(split("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,abc\n", 2, SplitTimes::Estimate),
              (std::pair<std::int64_t, std::int64_t>{670, 1000}));
    EXPECT_EQ(split("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n", 3, SplitTimes::Video, 410),
              (std::pair<std::int64_t, std::int64_t>{460, 1000}));
    EXPECT_EQ(split("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n", 3, SplitTimes::Video, 1500),
              (std::pair<std::int64_t, std::int64_t>{980, 1000}));
    EXPECT_EQ(split("Dialogue: 0,0:00:00.50,0:00:01.00,Default,,0,0,0,,ab cd\n", 3, SplitTimes::Video, 0),
              (std::pair<std::int64_t, std::int64_t>{540, 1000}));

    EditSession session{load(std::string(kTextScript) + "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n")};
    const auto a = session.document().lines()[0]->id;
    EXPECT_FALSE(splitAtCursor(session, a, 3, SplitTimes::Video));
    ASSERT_TRUE(splitAtCursor(session, a, 3, SplitTimes::Keep));
    const auto lines = session.document().lines();
    for (const auto *line : lines)
        EXPECT_EQ(std::pair(ms(line->start.value), ms(line->end.value)), (std::pair<std::int64_t, std::int64_t>{0, 1000}));
}

TEST(SplitAtCursor, OneUndoStepAndTheSelectionStays)
{
    EditSession session{load(std::string(kTextScript) + "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,ab cd\n"
                                                        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ef\n")};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    EXPECT_FALSE(splitAtCursor(session, a, 0, SplitTimes::Keep));
    const auto steps = session.historySize();
    ASSERT_TRUE(splitAtCursor(session, a, 3, SplitTimes::Estimate));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(session.history().back().name, "Splitting lines");
    const auto lines = session.document().lines();
    ASSERT_EQ(lines.size(), 3u);
    EXPECT_EQ(lines[0]->text, u8"ab");
    EXPECT_EQ(lines[1]->text, u8"cd");
    EXPECT_EQ(lines[2]->text, u8"ef");
    EXPECT_EQ(session.selection().active, std::optional(a));
    EXPECT_EQ(session.selection().selected, (std::set<core::LineId>{a}));
    ASSERT_TRUE(session.undo());
    ASSERT_EQ(session.document().lines().size(), 2u);
    EXPECT_EQ(session.document().lines()[0]->text, u8"ab cd");
}

namespace {

struct Piece {
    std::u8string text;
    std::int64_t start = 0, end = 0;
    friend bool operator==(const Piece &, const Piece &) = default;
    friend void PrintTo(const Piece &p, std::ostream *os)
    {
        *os << std::string(p.text.begin(), p.text.end()) << " " << p.start << "-" << p.end;
    }
};

std::vector<Piece> karaokePieces(std::string_view dialogue, bool keepLayout = false)
{
    EditSession session{load(std::string(kTextScript) + std::string(dialogue))};
    const auto a = session.document().lines()[0]->id;
    session.setSelection(Selection{a, {a}, a, {}});
    FakeMeasure measure;
    EXPECT_TRUE(splitByKaraoke(session, keepLayout ? &measure : nullptr));
    std::vector<Piece> out;
    for (const auto *l : session.document().lines())
        out.push_back({l->text, ms(l->start.value), ms(l->end.value)});
    return out;
}

}

TEST(SplitByKaraoke, OneLinePerSyllableTimedToIt)
{
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}ab{\\kf30}cd{\\K50}ef\n"),
              (std::vector<Piece>{{u8"ab", 1000, 1200}, {u8"cd", 1200, 1500}, {u8"ef", 1500, 2000}}));
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}ab{\\k30}cd\n"),
              (std::vector<Piece>{{u8"ab", 1000, 1200}, {u8"cd", 1200, 2000}}));
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k60}ab{\\k60}cd{\\k10}ef\n"),
              (std::vector<Piece>{{u8"ab", 1000, 1600}, {u8"cd", 1600, 2000}, {u8"ef", 2000, 2000}}));
}

TEST(SplitByKaraoke, TextBeforeTheFirstTagIsASyllableAndEmptyOnesBetweenTagsGo)
{
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,ab{\\k20}cd\n"),
              (std::vector<Piece>{{u8"ab", 1000, 1000}, {u8"cd", 1000, 2000}}));
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}a{\\k0}{\\k30}b{\\k40}\n"),
              (std::vector<Piece>{{u8"a", 1000, 1200}, {u8"b", 1200, 1500}, {u8"", 1500, 2000}}));
}

TEST(SplitByKaraoke, EachLineCarriesTheTagsInEffect)
{
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,"
                            "{\\pos(10,20)\\b1\\k20}ab{\\i1\\k30}c{\\u1}d{\\k50}ef\n"),
              (std::vector<Piece>{{u8"{\\pos(10,20)\\b1}ab", 0, 200},
                                  {u8"{\\pos(10,20)\\b1\\i1}c{\\u1}d", 200, 500},
                                  {u8"{\\pos(10,20)\\b1\\i1\\u1}ef", 500, 1000}}));
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\b1}{\\k20}ab{\\r\\k30}cd\n"),
              (std::vector<Piece>{{u8"{\\b1}ab", 0, 200}, {u8"{\\b1\\r}cd", 200, 1000}}));
}

TEST(SplitByKaraoke, KeepLayoutPlacesEachWhereItSat)
{
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab{\\k30}cd\n", true),
              (std::vector<Piece>{{u8"{\\pos(310,470)\\an2}ab", 0, 200}, {u8"{\\pos(330,470)\\an2}cd", 200, 1000}}));
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\an7\\pos(100,50)\\k20}ab {\\k30}cd\n",
                            true),
              (std::vector<Piece>{{u8"{\\an7\\pos(100,50)}ab", 0, 200}, {u8"{\\an7\\pos(130,50)}cd", 200, 1000}}));
    EXPECT_EQ(karaokePieces("Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab\\N{\\k30}cdef\n", true),
              (std::vector<Piece>{{u8"{\\pos(320,450)\\an2}ab", 0, 200}, {u8"{\\pos(320,470)\\an2}cdef", 200, 1000}}));
}

TEST(SplitByKaraoke, OneStepSelectsTheNewLinesAndSkipsLinesWithOneSyllable)
{
    EditSession session{load(std::string(kTextScript) + "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{\\k20}ab\n"
                                                        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\k20}a{\\k20}b\n"
                                                        "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,cd\n")};
    const auto lines = session.document().lines();
    const auto a = lines[0]->id, b = lines[1]->id, c = lines[2]->id;
    session.setSelection(Selection{a, {a, c}, a, {}});
    EXPECT_FALSE(splitByKaraoke(session, nullptr));
    session.setSelection(Selection{b, {a, b, c}, b, {}});
    const auto steps = session.historySize();
    ASSERT_TRUE(splitByKaraoke(session, nullptr));
    EXPECT_EQ(session.historySize(), steps + 1);
    EXPECT_EQ(session.history().back().name, "Splitting lines by karaoke");
    const auto after = session.document().lines();
    ASSERT_EQ(after.size(), 4u);
    EXPECT_EQ(after[0]->id, a);
    EXPECT_EQ(after[1]->id, b);
    EXPECT_EQ(after[1]->text, u8"a");
    EXPECT_EQ(after[2]->text, u8"b");
    EXPECT_EQ(after[3]->id, c);
    EXPECT_EQ(session.selection().active, std::optional(b));
    EXPECT_EQ(session.selection().selected, (std::set<core::LineId>{b, after[2]->id}));
    ASSERT_TRUE(session.undo());
    EXPECT_EQ(session.document().lines().size(), 3u);
    EXPECT_EQ(session.document().lines()[1]->text, u8"{\\k20}a{\\k20}b");
}
