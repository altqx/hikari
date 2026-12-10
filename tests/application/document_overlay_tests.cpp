#include "document_counters.h"

#include "hikari/application/document_overlay.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"

#include <gtest/gtest.h>

#include <cstddef>
#include <cstdio>
#include <cstring>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::application {
namespace {

core::Document loadAss(std::string_view text)
{
    std::vector<std::byte> bytes(text.size());
    if (!text.empty())
        std::memcpy(bytes.data(), text.data(), text.size());
    return core::loadAss(bytes).document;
}

core::Document legacyWithOnlyLine(const core::Document &document, core::LineId line)
{
    core::Document only = document;
    only.removeLinesIf([line](const core::LineRecord &record) { return record.id != line; });
    return only;
}

void expectSameEncoding(const core::Document &document, core::LineId id)
{
    const core::Document fast = withOnlyLine(document, id);
    const core::Document legacy = legacyWithOnlyLine(document, id);
    for (const core::AssSaveOptions options : {
             core::AssSaveOptions{.hideOriginalOnVideo = false, .renderer = false},
             core::AssSaveOptions{.hideOriginalOnVideo = false, .renderer = true},
             core::AssSaveOptions{.hideOriginalOnVideo = true, .renderer = false},
             core::AssSaveOptions{.hideOriginalOnVideo = true, .renderer = true},
         }) {
        EXPECT_EQ(core::encodeAss(fast, options), core::encodeAss(legacy, options));
    }
}

std::string makeManyLinesAss(int count)
{
    std::string s = "[Script Info]\n"
                    "ScriptType: v4.00+\n"
                    "PlayResX: 1920\n"
                    "PlayResY: 1080\n\n"
                    "[V4+ Styles]\n"
                    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, "
                    "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, "
                    "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n"
                    "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,"
                    "10,10,10,1\n\n"
                    "[Events]\n"
                    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    char buf[256];
    for (int i = 0; i < count; ++i) {
        std::snprintf(buf, sizeof buf, "Dialogue: 0,0:00:%02d.00,0:00:%02d.50,Default,,0,0,0,,Line %d\n", i % 60,
                      (i + 1) % 60, i);
        s += buf;
    }
    return s;
}

TEST(DocumentOverlayTests, WithOnlyLineMatchesLegacyAcrossSectionsCommentsAndOptions)
{
    constexpr std::string_view kRich =
        "\xEF\xBB\xBF[Script Info]\r\n"
        "; leading comment\r\n"
        "ScriptType: v4.00+\r\n"
        "PlayResX: 1920\r\n"
        "PlayResY: 1080\r\n"
        "TLMode: Yes\r\n"
        "TLMode Style: TLMode Original\r\n"
        "\r\n"
        "[Aegisub Project Garbage]\r\n"
        "Last Style Storage: Default\r\n"
        "\r\n"
        "[V4+ Styles]\r\n"
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, "
        "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, "
        "MarginR, MarginV, Encoding\r\n"
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n"
        "Style: TLMode Original,Arial,30,&H00FFFF00,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,8,10,10,"
        "10,1\r\n"
        "\r\n"
        "[Events]\r\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n"
        "; comment before first line\r\n"
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0}{\\pos(100,200)}First\r\n"
        "; comment between lines\r\n"
        "Dialogue: 0,0:00:02.00,0:00:03.00,TLMode Original,,0,0,0,,Original two\r\n"
        "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Translated two\r\n"
        "\r\n"
        "[Events]\r\n"
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n"
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\k20}Ka{\\k30}ra\r\n"
        "Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\p1}m 0 0 l 10 0 10 10{\\p0}\r\n"
        "\r\n"
        "[Hikari]\r\n"
        "note=keep\r\n"
        "\r\n"
        "[Aegisub Extradata]\r\n"
        "Data: 0,k,eVal\r\n"
        "Data: 1,unused,eOther\r\n"
        "\r\n"
        "[Fonts]\r\n"
        "fontname: fake.ttf\r\n"
        "!!!!\r\n"
        "\r\n"
        "[Graphics]\r\n"
        "filename: fake.png\r\n"
        "!!!!\r\n";

    const core::Document doc = loadAss(kRich);
    const auto all = doc.lines();
    ASSERT_EQ(all.size(), 4u);
    for (const core::LineRecord *line : all)
        expectSameEncoding(doc, line->id);
    expectSameEncoding(doc, core::LineId{99999});
}

TEST(DocumentOverlayTests, WithOnlyLineReflectsHeaderAndLineMutations)
{
    core::Document doc = loadAss(makeManyLinesAss(20));
    const auto all = doc.lines();
    ASSERT_EQ(all.size(), 20u);
    const core::LineId first = all.front()->id;
    const core::LineId mid = all[10]->id;

    expectSameEncoding(doc, first);
    expectSameEncoding(doc, mid);

    ASSERT_TRUE(doc.setScriptInfo(u8"PlayResX", u8"1280"));
    expectSameEncoding(doc, mid);

    ASSERT_TRUE(doc.editStyle(0, {u8"Default", u8"Tahoma", u8"36", u8"&H00FFFFFF", u8"&H000000FF", u8"&H00000000",
                                  u8"&H00000000", u8"0", u8"0", u8"0", u8"0", u8"100", u8"100", u8"0", u8"0", u8"1",
                                  u8"2", u8"2", u8"2", u8"10", u8"10", u8"10", u8"1"}));
    expectSameEncoding(doc, mid);

    ASSERT_TRUE(doc.setLineText(mid, u8"Updated middle"));
    expectSameEncoding(doc, mid);

    core::LineRecord added = *all[10];
    added.text = u8"Inserted line";
    const auto inserted = doc.insertLineAfter(mid, added);
    ASSERT_TRUE(inserted);
    expectSameEncoding(doc, *inserted);
    expectSameEncoding(doc, mid);

    ASSERT_TRUE(doc.removeLine(first));
    expectSameEncoding(doc, first);
    expectSameEncoding(doc, *inserted);

    const std::vector<std::byte> fontBytes{std::byte{0x41}, std::byte{0x42}, std::byte{0x43}};
    ASSERT_TRUE(doc.addAttachment(core::AttachmentKind::Font, u8"extra.ttf", fontBytes));
    expectSameEncoding(doc, *inserted);

    core::Document editedFast = withOnlyLine(doc, mid);
    core::Document editedLegacy = legacyWithOnlyLine(doc, mid);
    const auto tweak = [](core::LineRecord &r) {
        r.text = u8"{\\pos(10,20)}Checked";
        r.unparsed = false;
    };
    ASSERT_TRUE(editedFast.editLine(mid, tweak));
    ASSERT_TRUE(editedLegacy.editLine(mid, tweak));
    EXPECT_EQ(core::encodeAss(editedFast, core::AssSaveOptions{.renderer = true}),
              core::encodeAss(editedLegacy, core::AssSaveOptions{.renderer = true}));
}

TEST(DocumentOverlayTests, WithOnlyLineDoesNotScanAllLines)
{
    const core::Document doc = loadAss(makeManyLinesAss(2000));
    const core::LineId ids[] = {core::LineId{1}, core::LineId{500}, core::LineId{1000}, core::LineId{1999},
                                core::LineId{2000}};
    ASSERT_NE(doc.line(ids[0]), nullptr);

    const std::uint64_t before = core::counters::documentLinesCalls.load(std::memory_order_relaxed);
    for (int round = 0; round < 2; ++round) {
        for (const core::LineId id : ids) {
            const core::Document only = withOnlyLine(doc, id);
            ASSERT_NE(only.line(id), nullptr);
            EXPECT_FALSE(core::encodeAss(only, core::AssSaveOptions{.renderer = true}).empty());
        }
    }
    const std::uint64_t calls = core::counters::documentLinesCalls.load(std::memory_order_relaxed) - before;
    EXPECT_EQ(calls, 0u);
}

}
}
