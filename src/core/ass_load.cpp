#include "hikari/core/ass_load.h"
#include "hikari/core/document_core.h"
#include "hikari/core/ass_attachments.h"
#include "hikari/core/extradata.h"
#include "hikari/core/line_groups.h"

#include "text_util.h"

#include <algorithm>
#include <atomic>
#include <boost/dynamic_bitset.hpp>
#include <cstdint>
#include <limits>
#include <map>
#include <set>
#include <string>

namespace hikari::core {

namespace {

using namespace detail;

bool equalsIgnoringCase(u8sv a, u8sv b)
{
    const auto lower = [](char8_t c) { return c >= u8'A' && c <= u8'Z' ? static_cast<char8_t>(c + 32) : c; };
    return std::ranges::equal(a, b, [&](char8_t x, char8_t y) { return lower(x) == lower(y); });
}

SectionKind headerKind(u8sv header)
{
    if (equalsIgnoringCase(header, u8"[Aegisub Extradata]"))
        return SectionKind::AegisubExtradata;
    // Prefix matches, as HikariSub legacy reads headers.
    if (startsWith(header, u8"[Script Info]"))
        return SectionKind::ScriptInfo;
    if (startsWith(header, u8"[V4+"))
        return SectionKind::Styles;
    if (startsWith(header, u8"[V4"))
        return SectionKind::SsaStyles;
    if (startsWith(header, u8"[Eve"))
        return SectionKind::Events;
    if (startsWith(header, u8"[Fonts]"))
        return SectionKind::Fonts;
    if (startsWith(header, u8"[Graphics]"))
        return SectionKind::Graphics;
    if (startsWith(header, u8"[Hikari]"))
        return SectionKind::Hikari;
    return SectionKind::Unknown;
}

std::vector<u8sv> splitAll(u8sv s, char8_t sep)
{
    std::vector<u8sv> parts;
    std::size_t start = 0;
    for (std::size_t i = 0; i <= s.size(); ++i) {
        if (i == s.size() || s[i] == sep) {
            parts.push_back(s.substr(start, i - start));
            start = i + 1;
        }
    }
    return parts;
}

std::u8string str(u8sv s)
{
    return std::u8string(s);
}

// Removes every occurrence; true when there was one.
bool replaceAll(std::u8string &text, u8sv marker)
{
    bool found = false;
    for (std::size_t p; (p = text.find(marker)) != std::u8string::npos; found = true)
        text.erase(p, marker.size());
    return found;
}

class Loader {
public:
    explicit Loader(std::span<const std::byte> bytes)
    {
        DocumentBuilder::source(m_result.document).bytes.assign(bytes.begin(), bytes.end());
    }

    LoadResult run()
    {
        auto &src = DocumentBuilder::source(m_result.document);
        const auto &b = src.bytes;
        std::size_t pos = 0;
        if (b.size() >= 3 && b[0] == std::byte{0xEF} && b[1] == std::byte{0xBB} && b[2] == std::byte{0xBF}) {
            src.encoding = TextEncoding::Utf8WithBom;
            pos = 3;
        } else if (b.size() >= 2 && ((b[0] == std::byte{0xFF} && b[1] == std::byte{0xFE}) ||
                                     (b[0] == std::byte{0xFE} && b[1] == std::byte{0xFF}))) {
            addDiagnostic(Diagnostic::Severity::Error, Diagnostic::Kind::UnsupportedEncoding, 0, {});
            current().records.push_back(OpaqueRecord{SourceSpan{0, b.size(), 0}});
            return std::move(m_result);
        }
        while (pos < b.size()) {
            std::size_t end = pos;
            while (end < b.size() && b[end] != std::byte{'\n'})
                ++end;
            SourceSpan span{pos, end - pos, end < b.size() ? 1u : 0u};
            if (span.terminatorLength == 1 && span.length > 0 && b[end - 1] == std::byte{'\r'}) {
                span.length -= 1;
                span.terminatorLength = 2;
            }
            m_spans.push_back(span);
            pos = end < b.size() ? end + 1 : end;
        }
        // MUST KILL: pair() advances m_next behind this loop
        for (m_next = 0; m_next < m_spans.size();)
            line(m_spans[m_next++]);
        resolveExtra();
        return std::move(m_result);
    }

private:
    Section &current()
    {
        auto &sections = DocumentBuilder::sections(m_result.document);
        if (sections.empty())
            sections.push_back(Section{});
        return sections.back();
    }

    std::optional<std::u8string> scriptInfoSoFar(u8sv key)
    {
        std::optional<std::u8string> value;
        for (const auto &section : DocumentBuilder::sections(m_result.document))
            if (section.kind == SectionKind::ScriptInfo)
                for (const auto &record : section.records)
                    if (const auto *p = std::get_if<PropertyRecord>(&record); p && p->key == key)
                        value = p->value;
        return value;
    }

    void resolveExtra()
    {
        const auto &table = DocumentBuilder::extradata(m_result.document);
        std::vector<LineRecord *> lines;
        for (auto &section : DocumentBuilder::sections(m_result.document))
            for (auto &record : section.records)
                if (auto *line = std::get_if<LineRecord>(&record); line && !line->extradataIds.empty()) {
                    line->extra = resolveExtradata(table, line->extradataIds);
                    lines.push_back(line);
                }
        linkGeneratedLines(lines);
    }

    void addDiagnostic(Diagnostic::Severity severity, Diagnostic::Kind kind, std::size_t offset, u8sv excerpt)
    {
        m_result.diagnostics.push_back({severity, kind, offset, str(excerpt.substr(0, 80))});
    }

    void line(const SourceSpan &span)
    {
        const auto &b = DocumentBuilder::source(m_result.document).bytes;
        const std::byte *p = b.data() + span.offset;
        if (!validUtf8(p, span.length)) {
            addDiagnostic(Diagnostic::Severity::Warning, Diagnostic::Kind::InvalidUtf8, span.offset, {});
            current().records.push_back(OpaqueRecord{span});
            return;
        }
        const u8sv raw(reinterpret_cast<const char8_t *>(p), span.length);
        const u8sv view = trimLeft(raw);
        if (!view.empty() && view.front() == u8'[') {
            header(trimRight(view), span);
            return;
        }
        Section &section = current();
        // Events count in every section but [Fonts] and [Graphics], as HikariSub legacy loads them.
        if ((startsWith(view, u8"Dial") || startsWith(view, u8"Comm")) && section.kind != SectionKind::Fonts &&
            section.kind != SectionKind::Graphics) {
            event(view, span);
            return;
        }
        switch (section.kind) {
        case SectionKind::ScriptInfo:
            if (!view.empty() && view.front() != u8';' && view.find(u8':') != u8sv::npos &&
                !startsWith(view, u8"Format")) {
                const auto colon = view.find(u8':');
                section.records.push_back(PropertyRecord{str(trim(view.substr(0, colon))),
                                                         str(trim(view.substr(colon + 1))), span});
                return;
            }
            break;
        case SectionKind::Hikari:
            if (!view.empty() && view.front() != u8';' && view.find(u8'=') != u8sv::npos) {
                const auto equals = view.find(u8'=');
                section.records.push_back(PropertyRecord{str(trim(view.substr(0, equals))),
                                                         str(trim(view.substr(equals + 1))), span});
                return;
            }
            break;
        case SectionKind::Styles:
        case SectionKind::SsaStyles:
            if (startsWith(view, u8"Format:")) {
                section.records.push_back(FormatRecord{fields(view.substr(7)), span});
                return;
            }
            if (startsWith(view, u8"Style:")) {
                auto parts = fields(view.substr(6));
                StyleRecord style{parts.empty() ? std::u8string{} : str(trim(parts.front())), std::move(parts), span};
                section.records.push_back(std::move(style));
                return;
            }
            break;
        case SectionKind::Events:
            if (startsWith(view, u8"Format:")) {
                section.records.push_back(FormatRecord{fields(view.substr(7)), span});
                return;
            }
            break;
        case SectionKind::AegisubExtradata:
            if (auto entry = parseExtradataLine(view))
                DocumentBuilder::extradata(m_result.document).push_back(std::move(*entry));
            break;
        default:
            break;
        }
        section.records.push_back(OpaqueRecord{span});
    }

    static std::vector<std::u8string> fields(u8sv rest)
    {
        std::vector<std::u8string> out;
        for (auto part : splitAll(rest, u8','))
            out.push_back(str(part));
        return out;
    }

    void header(u8sv text, const SourceSpan &span)
    {
        const SectionKind kind = headerKind(text);
        if (kind == SectionKind::Unknown) {
            addDiagnostic(Diagnostic::Severity::Info, Diagnostic::Kind::UnknownSection, span.offset, text);
        } else if (!m_seenKinds.insert(kind).second) {
            addDiagnostic(Diagnostic::Severity::Info, Diagnostic::Kind::RepeatedSection, span.offset, text);
        }
        if (kind == SectionKind::SsaStyles)
            addDiagnostic(Diagnostic::Severity::Info, Diagnostic::Kind::SsaStyles, span.offset, text);
        if (kind == SectionKind::Events) {
            // Evaluated at every "[Eve" header, from the Script Info read so far.
            const auto mode = scriptInfoSoFar(u8"TLMode");
            const auto style = scriptInfoSoFar(u8"TLMode Style");
            m_tlStyle.reset();
            if (mode == u8"Yes" && style && !style->empty())
                m_tlStyle = style;
        }
        DocumentBuilder::sections(m_result.document).push_back(Section{kind, str(text), span, {}});
    }

    TimeField time(u8sv lexeme, std::size_t offset)
    {
        if (!legacy::isCanonicalAssTime(lexeme))
            addDiagnostic(Diagnostic::Severity::Warning, Diagnostic::Kind::MalformedTime, offset, lexeme);
        const std::int64_t ms = legacy::assTimeMilliseconds(lexeme);
        return TimeField{str(lexeme), DocumentTime(ms * 1000)};
    }

    void event(u8sv view, const SourceSpan &span)
    {
        LineRecord line = parseEvent(view, span);
        if (line.unparsed)
            addDiagnostic(Diagnostic::Severity::Warning, Diagnostic::Kind::MalformedEvent, span.offset, view);
        if (m_tlStyle && line.style == *m_tlStyle && pair(line, view))
            return;
        line.id = DocumentBuilder::nextLineId(m_result.document);
        current().records.push_back(std::move(line));
    }

    // An event needs a "Dialogue"/"Comment" prefix and at least 9 comma fields; otherwise the whole line is
    // plain text.
    LineRecord parseEvent(u8sv view, const SourceSpan &span)
    {
        LineRecord line;
        line.span = span;
        const auto parts = splitAll(view, u8',');
        if (parts.size() < 9 || !(startsWith(view, u8"Dialogue") || startsWith(view, u8"Comment"))) {
            line.unparsed = true;
            line.style = u8"Default";
            for (char8_t c : trimRight(view))
                if (c != u8'\r')
                    line.text += c;
            return line;
        }
        const u8sv first = parts[0];
        line.comment = !startsWith(first, u8"Dialogue");
        u8sv layerLexeme;
        if (first.find(u8"arked=") == u8sv::npos) {
            const auto space = first.find(u8' ');
            layerLexeme = space == u8sv::npos ? u8sv{} : first.substr(space + 1);
        } else {
            layerLexeme = first.substr(first.rfind(u8'=') + 1);
        }
        line.layer = {str(layerLexeme), legacy::atoi(layerLexeme)};
        line.start = time(parts[1], span.offset);
        line.end = time(parts[2], span.offset);
        line.style = str(parts[3]);
        line.actor = legacy::actorMarkers(parts[4], line);
        line.marginLeft = {str(parts[5]), legacy::atoi(parts[5])};
        line.marginRight = {str(parts[6]), legacy::atoi(parts[6])};
        line.marginVertical = {str(parts[7]), legacy::atoi(parts[7])};
        line.effect = str(trim(parts[8]));
        std::size_t consumed = 0;
        for (std::size_t i = 0; i < 9; ++i)
            consumed += parts[i].size() + 1;
        u8sv text = consumed <= view.size() ? view.substr(consumed) : u8sv{};
        if (auto prefix = extradataPrefix(text)) {
            line.extradataIds = std::move(prefix->ids);
            text.remove_prefix(prefix->length);
        }
        line.text = str(trim(text));
        return line;
    }

    // TLMode: the next non-empty line (a CRLF blank counts) is the translation, read without left trimming.
    // False when the original stays unpaired.
    bool pair(LineRecord &original, u8sv originalView)
    {
        const auto &b = DocumentBuilder::source(m_result.document).bytes;
        std::size_t j = m_next;
        while (j < m_spans.size() && m_spans[j].length == 0 && m_spans[j].terminatorLength != 2)
            ++j;
        LineRecord merged;
        if (j < m_spans.size() && validUtf8(b.data() + m_spans[j].offset, m_spans[j].length)) {
            const SourceSpan &ps = m_spans[j];
            const u8sv raw(reinterpret_cast<const char8_t *>(b.data() + ps.offset), ps.length);
            const bool braces = startsWith(raw, u8"{") && raw.ends_with(u8'}') &&
                                std::ranges::count(raw, u8'{') == 1 && std::ranges::count(raw, u8'}') == 1;
            if (startsWith(raw, u8";") || braces) {
                addDiagnostic(Diagnostic::Severity::Warning, Diagnostic::Kind::MalformedPair, original.span.offset,
                              original.text);
                return false;
            }
            merged = parseEvent(raw, ps);
            merged.span = SourceSpan{original.span.offset, ps.offset + ps.length - original.span.offset,
                                     ps.terminatorLength};
            m_next = j + 1;
        } else {
            // No translation line: paired with an empty one.
            merged.unparsed = true;
            merged.style = u8"Default";
            merged.span = original.span;
        }
        if (merged.unparsed)
            addDiagnostic(Diagnostic::Severity::Warning, Diagnostic::Kind::MalformedPair, original.span.offset,
                          original.text);
        merged.id = DocumentBuilder::nextLineId(m_result.document);
        merged.originalSpan = original.span;
        merged.translation = std::move(merged.text);
        merged.text = std::move(original.text);
        if (merged.extradataIds.empty())
            merged.extradataIds = std::move(original.extradataIds);
        // The authored Effect "\fD" marks Unconfirmed.
        const auto fields = splitAll(originalView, u8',');
        merged.unconfirmed = fields.size() > 8 && fields[8] == u8"\fD";
        current().records.push_back(std::move(merged));
        return true;
    }

    LoadResult m_result;
    std::set<SectionKind> m_seenKinds;
    std::vector<SourceSpan> m_spans;
    std::size_t m_next = 0;
    std::optional<std::u8string> m_tlStyle; // set while TLMode pairing is on
};

}

namespace legacy {

namespace {

bool takeMarker(std::u8string_view &text, std::u8string_view marker)
{
    if (!text.starts_with(marker))
        return false;
    text.remove_prefix(marker.size());
    return true;
}

// Nested line groups (#696): two or more leading tree markers, outermost first.
bool takeStackedGroups(std::u8string &actor, LineRecord &line)
{
    std::u8string_view rest = actor;
    std::vector<GroupMarker> memberships;
    for (;;) {
        if (takeMarker(rest, u8"[tree_opened]"))
            memberships.push_back(GroupMarker::Opened);
        else if (takeMarker(rest, u8"[tree_closed]"))
            memberships.push_back(GroupMarker::Closed);
        else
            break;
    }
    const bool description = takeMarker(rest, u8"[tree_description]");
    if (memberships.size() + (description ? 1 : 0) < 2)
        return false;
    actor.erase(0, actor.size() - rest.size());
    setGroupMarkers(line, std::move(memberships), description);
    return true;
}

}

std::u8string actorMarkers(std::u8string_view field, LineRecord &line)
{
    std::u8string actor(field);
    if (takeStackedGroups(actor, line)) {
        if (!actor.empty() && actor.front() == u8'[' && replaceAll(actor, u8"[bookmark]"))
            line.bookmark = true;
    } else if (!actor.empty() && actor.front() == u8'[') {
        if (replaceAll(actor, u8"[bookmark]")) {
            line.bookmark = true;
        } else if (replaceAll(actor, u8"[hidden]")) {
            line.visibility = LineVisibility::Hidden;
        } else if (replaceAll(actor, u8"[visible]")) {
            line.visibility = LineVisibility::VisibleBlock;
        } else if (replaceAll(actor, u8"[tree_closed]")) {
            line.group = GroupMarker::Closed;
            line.visibility = LineVisibility::Hidden;
        } else if (replaceAll(actor, u8"[tree_opened]")) {
            line.group = GroupMarker::Opened;
        } else if (replaceAll(actor, u8"[tree_description]")) {
            line.group = GroupMarker::Description;
        }
    }
    return str(trim(actor));
}

std::int64_t atoi(std::u8string_view text)
{
    std::size_t i = 0;
    while (i < text.size() && isSpace(text[i]))
        ++i;
    bool negative = false;
    if (i < text.size() && (text[i] == u8'+' || text[i] == u8'-'))
        negative = text[i++] == u8'-';
    // Saturates at the 64-bit long range, then truncates to int.
    constexpr std::uint64_t limit = static_cast<std::uint64_t>(std::numeric_limits<std::int64_t>::max());
    std::uint64_t magnitude = 0;
    bool saturated = false;
    for (; i < text.size() && text[i] >= u8'0' && text[i] <= u8'9'; ++i) {
        const std::uint64_t digit = static_cast<std::uint64_t>(text[i] - u8'0');
        if (magnitude > (limit + (negative ? 1 : 0) - digit) / 10)
            saturated = true;
        else
            magnitude = magnitude * 10 + digit;
    }
    std::int64_t asLong;
    if (saturated)
        asLong = negative ? std::numeric_limits<std::int64_t>::min() : std::numeric_limits<std::int64_t>::max();
    else if (negative)
        asLong = magnitude == limit + 1 ? std::numeric_limits<std::int64_t>::min()
                                        : -static_cast<std::int64_t>(magnitude);
    else
        asLong = static_cast<std::int64_t>(magnitude);
    return static_cast<std::int32_t>(static_cast<std::uint32_t>(static_cast<std::uint64_t>(asLong)));
}

std::int64_t assTimeMilliseconds(std::u8string_view lexeme)
{
    const u8sv raw = trimRight(lexeme);
    if (raw.empty())
        return 0;
    // MUST KILL: without a ':' the offsets wrap from npos on purpose
    const std::size_t colon = raw.find(u8':');
    const std::int64_t hours = atoi(wxSubString(raw, 0, colon - 1));
    const std::int64_t minutes = atoi(wxSubString(raw, colon + 1, colon + 2));
    const std::int64_t seconds = atoi(wxSubString(raw, colon + 4, colon + 5));
    const std::int64_t centis = atoi(wxSubString(raw, colon + 7, colon + 8));
    return hours * 3'600'000 + minutes * 60'000 + seconds * 1'000 + centis * 10;
}

bool isCanonicalAssTime(std::u8string_view lexeme)
{
    const u8sv t = trim(lexeme);
    const auto colon = t.find(u8':');
    if (colon == u8sv::npos || colon == 0 || t.size() != colon + 9)
        return false;
    auto digits = [&](std::size_t from, std::size_t count) {
        for (std::size_t k = from; k < from + count; ++k)
            if (t[k] < u8'0' || t[k] > u8'9')
                return false;
        return true;
    };
    return digits(0, colon) && digits(colon + 1, 2) && t[colon + 3] == u8':' && digits(colon + 4, 2) &&
           t[colon + 6] == u8'.' && digits(colon + 7, 2);
}

}

namespace cpp {

LoadResult loadAss(std::span<const std::byte> bytes)
{
    return Loader(bytes).run();
}

}

LoadResult loadAss(std::span<const std::byte> bytes)
{
    auto loaded = hikari::rust::document::load_ass_document({reinterpret_cast<const std::uint8_t *>(bytes.data()), bytes.size()});
    LoadResult result{DocumentCoreAccess::adopt(std::move(loaded.document)), {}};
    for (const auto &d : loaded.diagnostics)
        result.diagnostics.push_back({static_cast<Diagnostic::Severity>(d.severity), static_cast<Diagnostic::Kind>(d.kind),
                                      d.offset, std::u8string(reinterpret_cast<const char8_t *>(d.excerpt.data()), d.excerpt.size())});
    return result;
}

}
