// HIKARI_UPDATE_DOCUMENT_GOLDENS=1 rewrites the goldens from the C++ reader and writer.

#include "document_dump.h"

#include "hikari/core/ass_attachments.h"
#include "hikari/core/ass_load.h"
#include "hikari/core/ass_save.h"

#include <gtest/gtest.h>

#include <algorithm>
#include <cstdlib>
#include <filesystem>
#include <fstream>
#include <iterator>
#include <string>
#include <vector>

using namespace hikari::core;
namespace fs = std::filesystem;

namespace {

std::vector<std::byte> readBytes(const fs::path &path)
{
    std::ifstream in(path, std::ios::binary);
    EXPECT_TRUE(in) << path;
    const std::string data((std::istreambuf_iterator<char>(in)), std::istreambuf_iterator<char>());
    std::vector<std::byte> out(data.size());
    std::ranges::transform(data, out.begin(), [](char c) { return static_cast<std::byte>(c); });
    return out;
}

std::string text(const std::vector<std::byte> &bytes)
{
    return std::string(reinterpret_cast<const char *>(bytes.data()), bytes.size());
}

std::u8string u8(std::string_view s)
{
    return std::u8string(s.begin(), s.end());
}

std::vector<fs::path> inputs()
{
    std::ifstream manifest(fs::path(HIKARI_DOCUMENT_GOLDENS) / "inputs.txt");
    EXPECT_TRUE(manifest);
    std::vector<fs::path> out;
    for (std::string line; std::getline(manifest, line);)
        if (!line.empty() && line.front() != '#')
            out.emplace_back(line);
    EXPECT_FALSE(out.empty());
    return out;
}

fs::path goldenFor(const fs::path &input)
{
    std::string name = input.generic_string();
    std::ranges::replace(name, '/', '~');
    return fs::path(HIKARI_DOCUMENT_GOLDENS) / (name + ".golden");
}

class Golden {
public:
    explicit Golden(std::string input) : m_input(std::move(input)) {}

    void add(std::string_view name, const std::string &bytes)
    {
        ((m_out += "== ") += name) += ' ';
        if (bytes == m_input) {
            m_out += "input\n";
            return;
        }
        (m_out += std::to_string(bytes.size())) += '\n';
        (m_out += bytes) += '\n';
    }
    const std::string &bytes() const { return m_out; }

private:
    std::string m_input;
    std::string m_out;
};

LineRecord newLine(std::string_view words, std::int64_t startMs)
{
    LineRecord line;
    line.style = u8"Default";
    line.text = u8(words);
    line.start.value = *DocumentTime::fromMilliseconds(startMs);
    line.end.value = *DocumentTime::fromMilliseconds(startMs + 1'500);
    return line;
}

std::vector<std::u8string> firstStyleFields(const Document &document)
{
    for (const Section &section : document.sections())
        for (const Record &record : section.records)
            if (const auto *style = std::get_if<StyleRecord>(&record))
                return style->fields;
    return {};
}

std::size_t styleCount(const Document &document)
{
    std::size_t n = 0;
    for (const Section &section : document.sections())
        n += std::ranges::count_if(section.records, [](const Record &r) { return std::holds_alternative<StyleRecord>(r); });
    return n;
}

std::string runEditScript(Document &document)
{
    std::string results;
    const auto note = [&results](std::string_view step, bool ok) {
        ((results += step) += ok ? " 1" : " 0") += '\n';
    };

    if (document.lines().empty())
        note("appendLine", document.appendLine(newLine("Appended to an empty script", 0)).has_value());
    const auto ids = [&document] {
        std::vector<LineId> out;
        for (const LineRecord *line : document.lines())
            out.push_back(line->id);
        return out;
    };
    std::vector<LineId> lines = ids();
    if (!lines.empty()) {
        const LineId first = lines.front();
        note("setLineText", document.setLineText(first, u8"Golden édit {\\i1}one{\\i0}"));
        note("insertLineAfter", document.insertLineAfter(first, newLine("Inserted after", 1'000)).has_value());
        note("insertLineBefore", document.insertLineBefore(lines.back(), newLine("Inserted before", 2'000)).has_value());
        note("setLineUnconfirmed", document.setLineUnconfirmed(first, true));
        note("markLineChanged", document.markLineChanged(lines.back()));
    }
    if (lines.size() >= 2) {
        note("editLine", document.editLine(lines[1], [](LineRecord &line) {
            line.comment = !line.comment;
            line.layer = {u8"3", 3};
            line.style = u8"Golden";
            line.actor = u8"Gate";
            line.marginLeft = {u8"12", 12};
            line.effect = u8"Banner;10";
            line.start.value = *DocumentTime::fromMilliseconds(61'230);
            line.translation = u8"Traduit";
        }));
        note("editLine kept", document.editLine(lines[1], [](LineRecord &line) { line.actor += u8" kept"; },
                                                ChangeMark::Kept));
    }
    if (lines.size() >= 3)
        note("removeLine", document.removeLine(lines[2]));
    if (lines.size() >= 4) {
        note("moveLine", document.moveLine(lines[3], lines.front()));
        note("moveLine end", document.moveLine(lines.front(), std::nullopt));
    }
    std::size_t visited = 0;
    note("editLines", document.editLines([&visited](LineRecord &line) {
        if (visited++ % 5 != 0)
            return false;
        line.text += u8"{\\b1}";
        return true;
    }) > 0);
    std::size_t seen = 0;
    note("removeLinesIf", document.removeLinesIf([&seen](const LineRecord &) { return ++seen % 7 == 0; }) > 0);

    lines = ids();
    std::vector<std::variant<LineId, LineRecord>> order(lines.rbegin(), lines.rend());
    order.insert(order.begin() + static_cast<std::ptrdiff_t>(order.size() / 2), newLine("Arranged in", 3'000));
    note("arrangeLines", document.arrangeLines(std::move(order)));

    note("setScriptInfo", document.setScriptInfo(u8"Title", u8"Golden"));
    note("setScriptInfo new", document.setScriptInfo(u8"GoldenKey", u8"value"));
    note("removeScriptInfo", document.removeScriptInfo(u8"ScaledBorderAndShadow"));

    std::vector<std::u8string> style = firstStyleFields(document);
    note("appendStyle", document.appendStyle({u8"GoldenStyle", u8"Arial", u8"40"}));
    if (!style.empty()) {
        if (style.size() > 2)
            style[2] = u8"77";
        note("editStyle", document.editStyle(0, style));
    }
    if (const std::size_t n = styleCount(document); n > 0) {
        std::vector<Document::StyleSlot> slots;
        for (std::size_t i = n; i-- > 0;)
            slots.push_back({i, std::nullopt});
        note("rearrangeStyles", document.rearrangeStyles(slots));
    }
    note("removeStyle", document.removeStyle(u8"GoldenStyle"));
    note("rearrangeScriptInfo", document.rearrangeScriptInfo({{0, std::nullopt}, {std::nullopt, std::pair(
                                                                 std::u8string(u8"Added"), std::u8string(u8"1"))}}));

    note("setHikariProperty", document.setHikariProperty(u8"golden", u8"1"));
    note("setProjectGarbage", document.setProjectGarbage(u8"Video File", u8"golden.mkv"));
    note("removeProjectGarbage", document.removeProjectGarbage(u8"Audio File"));

    std::vector<std::byte> font(200);
    for (std::size_t i = 0; i < font.size(); ++i)
        font[i] = static_cast<std::byte>(i * 37 % 256);
    note("addAttachment", document.addAttachment(AttachmentKind::Font, u8"golden_0.ttf", font));
    if (attachments(document).size() > 1)
        note("removeAttachment", document.removeAttachment(0));
    return results;
}

std::string goldenOf(const std::vector<std::byte> &input)
{
    Golden golden(text(input));
    LoadResult loaded = loadAss(input);
    golden.add("load", golden::dumpDocument(loaded.document, loaded.diagnostics));
    golden.add("renderer", text(encodeAss(loaded.document, {.renderer = true})));
    golden.add("renderer-hidden", text(encodeAss(loaded.document, {.hideOriginalOnVideo = true, .renderer = true})));
    golden.add("hidden", text(encodeAss(loaded.document, {.hideOriginalOnVideo = true})));
    golden.add("generator", text(withGeneratorComment(input, u8"Script generated by Golden", u8"https://example.invalid")));

    Document &edited = loaded.document;
    golden.add("edit-results", runEditScript(edited));
    golden.add("edited", golden::dumpDocument(edited));
    golden.add("edited-save", text(encodeAss(edited)));
    golden.add("edited-renderer", text(encodeAss(edited, {.renderer = true})));
    return golden.bytes();
}

}

TEST(DocumentGoldens, AnUnchangedDocumentEncodesToItsInput)
{
    for (const fs::path &input : inputs()) {
        const auto bytes = readBytes(fs::path(HIKARI_SOURCE_DIR) / input);
        EXPECT_EQ(encodeAss(loadAss(bytes).document), bytes) << input;
    }
}

TEST(DocumentGoldens, TheReaderAndWriterMatchTheirGoldens)
{
    const bool update = std::getenv("HIKARI_UPDATE_DOCUMENT_GOLDENS") != nullptr;
    const std::vector<fs::path> all = inputs();
    ASSERT_FALSE(all.empty());
    for (const fs::path &input : all) {
        const std::string ours = goldenOf(readBytes(fs::path(HIKARI_SOURCE_DIR) / input));
        const fs::path golden = goldenFor(input);
        if (update) {
            std::ofstream(golden, std::ios::binary) << ours;
            continue;
        }
        EXPECT_EQ(ours, text(readBytes(golden))) << input;
    }
}

namespace {

std::vector<std::vector<std::byte>> variantsOf(const std::vector<std::byte> &input)
{
    std::vector<std::vector<std::byte>> out{input};
    for (const std::size_t cut : {input.size() / 3, input.size() / 2, input.size() - input.size() / 7})
        out.emplace_back(input.begin(), input.begin() + static_cast<std::ptrdiff_t>(cut));
    std::vector<std::byte> flipped = input;
    for (std::size_t i = 13; i < flipped.size(); i += 97)
        flipped[i] ^= std::byte{0x5a};
    out.push_back(std::move(flipped));
    return out;
}

std::string bothWays(const Document &document)
{
    std::string out;
    for (const AssSaveOptions &options : {AssSaveOptions{}, AssSaveOptions{.renderer = true},
                                          AssSaveOptions{.hideOriginalOnVideo = true, .renderer = true},
                                          AssSaveOptions{.hideOriginalOnVideo = true}}) {
        const std::string rust = text(encodeAss(document, options));
        EXPECT_EQ(rust, text(cpp::encodeAss(document, options)));
        out += rust;
    }
    return out;
}

}

TEST(DocumentSideBySide, TheRustAndCppReadersAndWritersAgree)
{
    for (const fs::path &input : inputs()) {
        for (const std::vector<std::byte> &bytes : variantsOf(readBytes(fs::path(HIKARI_SOURCE_DIR) / input))) {
            SCOPED_TRACE(input.generic_string() + " at " + std::to_string(bytes.size()) + " bytes");
            LoadResult rust = loadAss(bytes);
            LoadResult cpp = cpp::loadAss(bytes);
            ASSERT_EQ(golden::dumpDocument(rust.document, rust.diagnostics),
                      golden::dumpDocument(cpp.document, cpp.diagnostics));
            bothWays(rust.document);
            ASSERT_EQ(runEditScript(rust.document), runEditScript(cpp.document));
            EXPECT_EQ(golden::dumpDocument(rust.document), golden::dumpDocument(cpp.document));
            EXPECT_EQ(bothWays(rust.document), bothWays(cpp.document));
        }
    }
}
