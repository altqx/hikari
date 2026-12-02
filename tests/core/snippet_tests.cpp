#include "hikari/core/snippet.h"

#include <gtest/gtest.h>

#include <string>

using namespace hikari::core::snippet;

namespace {

std::string s8(std::u16string_view s)
{
    return std::string(s.begin(), s.end());
}

std::u16string between(const std::u16string &text, Place place)
{
    return text.substr(place.from, place.to - place.from);
}

struct Field {
    std::u16string text;
    std::size_t caret = 0;
    std::optional<Walk> walk;

    Field(std::u16string before, std::u16string_view insert, std::u16string after = {})
    {
        const Expansion expansion = expand(insert);
        text = before + expansion.text + after;
        walk = Walk::begin(text, before.size(), expansion);
        if (walk)
            caret = walk->current().to;
    }

    std::u16string selected() const { return between(text, walk->current()); }

    Walk::After replace(std::size_t from, std::size_t to, std::u16string_view with)
    {
        text.replace(from, to - from, with);
        caret = from + with.size();
        const Walk::After after = walk->edited(text, caret);
        if (after == Walk::After::Mirrored) {
            text = walk->text();
            caret = walk->caret();
        }
        if (after == Walk::After::Ended)
            walk.reset();
        return after;
    }

    Walk::After typeOverSelection(std::u16string_view with)
    {
        const Place place = walk->current();
        return replace(place.from, place.to, with);
    }
};

}

TEST(Snippet, DefaultsFillTheirStopsAndTheWalkEndsAtZero)
{
    const Expansion e = expand(u"\\fad(${1:200},${2:300})$0");
    EXPECT_EQ(s8(e.text), "\\fad(200,300)");
    ASSERT_EQ(e.stops.size(), 3u);
    EXPECT_EQ(e.stops[0], (Stop{1, {{5, 8}}}));
    EXPECT_EQ(e.stops[1], (Stop{2, {{9, 12}}}));
    EXPECT_EQ(e.stops[2], (Stop{0, {{13, 13}}}));
}

TEST(Snippet, WithoutAZeroStopTheWalkEndsAtTheEnd)
{
    const Expansion e = expand(u"\\move($2,$1)");
    EXPECT_EQ(s8(e.text), "\\move(,)");
    ASSERT_EQ(e.stops.size(), 3u);
    EXPECT_EQ(e.stops[0], (Stop{1, {{7, 7}}}));
    EXPECT_EQ(e.stops[1], (Stop{2, {{6, 6}}}));
    EXPECT_EQ(e.stops[2], (Stop{0, {{8, 8}}}));
}

TEST(Snippet, EscapesAndDollarsThatStartNoStopStayText)
{
    const Expansion e = expand(u"\\$1 a$ b${x} ${1:a\\}b} ${2:open");
    EXPECT_EQ(s8(e.text), "$1 a$ b${x} a}b ${2:open");
    ASSERT_EQ(e.stops.size(), 2u);
    EXPECT_EQ(e.stops[0], (Stop{1, {{12, 15}}}));
    EXPECT_EQ(expand(u"plain").stops, (std::vector<Stop>{{0, {{5, 5}}}}));
}

TEST(Snippet, NestedStopsSitInsideTheirParentsDefault)
{
    const Expansion e = expand(u"\\t(${1:${2:0},${3:500},}${4:\\blur2})");
    EXPECT_EQ(s8(e.text), "\\t(0,500,\\blur2)");
    ASSERT_EQ(e.stops.size(), 5u);
    EXPECT_EQ(e.stops[0], (Stop{1, {{3, 9}}}));
    EXPECT_EQ(e.stops[1], (Stop{2, {{3, 4}}}));
    EXPECT_EQ(e.stops[2], (Stop{3, {{5, 8}}}));
    EXPECT_EQ(e.stops[3], (Stop{4, {{9, 15}}}));
}

TEST(Snippet, MirrorsShowTheFirstDefaultWhereverItIs)
{
    const Expansion e = expand(u"\\1c&H$1& \\3c&H${1:FFFFFF}&");
    EXPECT_EQ(s8(e.text), "\\1c&HFFFFFF& \\3c&HFFFFFF&");
    ASSERT_EQ(e.stops.size(), 2u);
    EXPECT_EQ(e.stops[0], (Stop{1, {{18, 24}, {5, 11}}}));
}

TEST(Snippet, OnlyAZeroStopHasNothingToWalk)
{
    EXPECT_FALSE(Walk::begin(u"x", 0, expand(u"x$0")));
    EXPECT_FALSE(Walk::begin(u"plain", 0, expand(u"plain")));
}

TEST(Snippet, TabAndShiftTabWalkTheStopsInOrder)
{
    Field f(u"{", u"\\fad(${1:200},${2:300})", u"}");
    ASSERT_TRUE(f.walk);
    EXPECT_EQ(s8(f.selected()), "200");
    EXPECT_FALSE(f.walk->atLast());
    EXPECT_EQ(s8(between(f.text, f.walk->next())), "300");
    EXPECT_EQ(s8(between(f.text, f.walk->previous())), "200");
    EXPECT_EQ(s8(between(f.text, f.walk->previous())), "200");
    f.walk->next();
    EXPECT_EQ(f.walk->next(), (Place{14, 14}));
    EXPECT_TRUE(f.walk->atLast());
    EXPECT_EQ(f.walk->next(), (Place{14, 14}));
}

TEST(Snippet, TypingInAStopKeepsTheLaterStopsInPlace)
{
    Field f(u"{", u"\\fad(${1:200},${2:300})$0", u"}");
    EXPECT_EQ(f.typeOverSelection(u"1"), Walk::After::Followed);
    EXPECT_EQ(f.replace(f.caret, f.caret, u"50"), Walk::After::Followed);
    EXPECT_EQ(s8(f.text), "{\\fad(150,300)}");
    EXPECT_EQ(s8(f.selected()), "150");
    EXPECT_EQ(s8(between(f.text, f.walk->next())), "300");
    EXPECT_EQ(f.replace(f.walk->current().from, f.walk->current().to, u""), Walk::After::Followed);
    EXPECT_EQ(f.replace(f.caret, f.caret, u"1000"), Walk::After::Followed);
    EXPECT_EQ(s8(f.text), "{\\fad(150,1000)}");
    EXPECT_EQ(f.walk->next(), (Place{15, 15}));
}

TEST(Snippet, TypingOverTheWholeSnippetsOnlyStopKeepsTheWalk)
{
    Field f(u"", u"${1:abc}");
    EXPECT_EQ(f.typeOverSelection(u"x"), Walk::After::Followed);
    EXPECT_EQ(s8(f.selected()), "x");
    EXPECT_EQ(f.walk->next(), (Place{1, 1}));
}

TEST(Snippet, EditsBeforeTheSnippetMoveItAndRemovingItEndsTheWalk)
{
    Field f(u"ab ", u"\\pos(${1:0},${2:0})");
    EXPECT_EQ(f.replace(0, 0, u"zz"), Walk::After::Followed);
    EXPECT_EQ(s8(f.selected()), "0");
    EXPECT_EQ(f.walk->current(), (Place{10, 11}));
    EXPECT_EQ(f.replace(2, f.text.size(), u""), Walk::After::Ended);
    EXPECT_FALSE(f.walk);
}

TEST(Snippet, DeletingAStopsTextKeepsItsPlace)
{
    Field f(u"", u"${1:ab}${2:cd}");
    EXPECT_EQ(f.typeOverSelection(u""), Walk::After::Followed);
    EXPECT_EQ(f.walk->current(), (Place{0, 0}));
    EXPECT_EQ(s8(between(f.text, f.walk->next())), "cd");
}

TEST(Snippet, ReplacingAParentDropsTheStopsInIt)
{
    Field f(u"", u"\\t(${1:${2:0},${3:500},}\\blur${4:2})");
    EXPECT_EQ(s8(f.selected()), "0,500,");
    EXPECT_EQ(f.typeOverSelection(u""), Walk::After::Followed);
    EXPECT_EQ(s8(f.text), "\\t(\\blur2)");
    EXPECT_EQ(s8(between(f.text, f.walk->next())), "2");
    EXPECT_EQ(f.walk->next(), (Place{10, 10}));
}

TEST(Snippet, TypingInANestedStopGrowsItsParent)
{
    Field f(u"", u"${1:a${2:b}c}$0");
    EXPECT_EQ(s8(between(f.text, f.walk->next())), "b");
    EXPECT_EQ(f.typeOverSelection(u"xyz"), Walk::After::Followed);
    EXPECT_EQ(s8(f.walk->text()), "axyzc");
    EXPECT_EQ(s8(between(f.text, f.walk->previous())), "axyzc");
}

TEST(Snippet, MirrorsFollowWhatIsTypedInAnyOfTheirPlaces)
{
    Field f(u"{", u"\\1c&H${1:FFFFFF}&\\3c&H$1&", u"}");
    EXPECT_EQ(f.typeOverSelection(u"0"), Walk::After::Mirrored);
    EXPECT_EQ(s8(f.text), "{\\1c&H0&\\3c&H0&}");
    EXPECT_EQ(f.caret, 7u);
    EXPECT_EQ(f.replace(7, 7, u"0FF"), Walk::After::Mirrored);
    EXPECT_EQ(s8(f.text), "{\\1c&H00FF&\\3c&H00FF&}");
    EXPECT_EQ(f.caret, 10u);
    EXPECT_EQ(f.replace(16, 17, u""), Walk::After::Mirrored);
    EXPECT_EQ(s8(f.text), "{\\1c&H0FF&\\3c&H0FF&}");
    EXPECT_EQ(f.walk->next(), (Place{19, 19}));
}

TEST(Snippet, APressOutsideTheSnippetIsNotCovered)
{
    Field f(u"ab", u"x${1:y}z", u"cd");
    EXPECT_TRUE(f.walk->covers(2));
    EXPECT_TRUE(f.walk->covers(5));
    EXPECT_FALSE(f.walk->covers(1));
    EXPECT_FALSE(f.walk->covers(6));
}
