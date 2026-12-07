#include "hikari/rust/document_lines.h"
#include "hikari-document-bridge/src/lib.rs.h"

#include <algorithm>
#include <cstring>

namespace hikari::rust::document {

namespace {

::rust::Slice<const std::uint8_t> bytes(const std::u8string &text)
{
    return {reinterpret_cast<const std::uint8_t *>(text.data()), text.size()};
}

std::u8string text(::rust::Slice<const std::uint8_t> bytes)
{
    return std::u8string(reinterpret_cast<const char8_t *>(bytes.data()), bytes.size());
}

Span spanOut(const core::SourceSpan &span)
{
    return Span{span.offset, span.length, span.terminatorLength};
}

core::SourceSpan spanIn(const Span &span)
{
    return core::SourceSpan{span.offset, span.length, span.terminator_length};
}

}

LineFieldsView line_view(const core::LineRecord &line)
{
    return LineFieldsView{
        line.id.value,
        line.comment,
        line.layer.value,
        line.start.value.microseconds(),
        line.end.value.microseconds(),
        bytes(line.style),
        bytes(line.actor),
        line.bookmark,
        static_cast<std::uint8_t>(line.visibility),
        static_cast<std::uint8_t>(line.group),
        line.marginLeft.value,
        line.marginRight.value,
        line.marginVertical.value,
        bytes(line.effect),
        bytes(line.text),
        spanOut(line.span),
        line.edited,
        line.inserted,
        line.originalSpan.has_value(),
        spanOut(line.originalSpan.value_or(core::SourceSpan{})),
        bytes(line.translation),
        line.unconfirmed,
        {line.extradataIds.data(), line.extradataIds.size()},
        line.startFrame.has_value(),
        line.startFrame.value_or(0),
        line.endFrame.has_value(),
        line.endFrame.value_or(0),
    };
}

::rust::Vec<std::uint8_t> line_outer_groups(const core::LineRecord &line)
{
    ::rust::Vec<std::uint8_t> out;
    for (const auto marker : line.outerGroups)
        out.push_back(static_cast<std::uint8_t>(marker));
    return out;
}

std::size_t line_extra_count(const core::LineRecord &line)
{
    return line.extra.size();
}

::rust::Slice<const std::uint8_t> line_extra_key(const core::LineRecord &line, std::size_t index)
{
    return bytes(line.extra.at(index).key);
}

::rust::Slice<const std::uint8_t> line_extra_value(const core::LineRecord &line, std::size_t index)
{
    return bytes(line.extra.at(index).value);
}

std::shared_ptr<core::LineRecord> line_inserted_as(const core::LineRecord &line, std::uint64_t id, std::size_t offset)
{
    auto inserted = std::make_shared<core::LineRecord>(line);
    inserted->id = core::LineId{id};
    inserted->inserted = true;
    inserted->edited = true;
    inserted->originalSpan.reset();
    inserted->span = core::SourceSpan{offset, 0, 0};
    return inserted;
}

std::size_t line_heap_bytes(const core::LineRecord &line)
{
    std::size_t total = sizeof(core::LineRecord);
    for (const std::u8string *s : {&line.layer.lexeme, &line.start.lexeme, &line.end.lexeme, &line.style, &line.actor,
                                   &line.marginLeft.lexeme, &line.marginRight.lexeme, &line.marginVertical.lexeme,
                                   &line.effect, &line.text, &line.translation})
        total += s->capacity() > 15 ? s->capacity() : 0;
    for (const auto &e : line.extra)
        total += sizeof(e) + e.key.capacity() + e.value.capacity();
    return total + line.extradataIds.capacity() * sizeof(std::uint32_t);
}

std::shared_ptr<core::LineRecord> line_from_parts(const LineParts &parts)
{
    auto line = std::make_shared<core::LineRecord>();
    line->id = core::LineId{parts.id};
    line->comment = parts.comment;
    line->unparsed = parts.unparsed;
    line->layer = {text(parts.layer), parts.layer_value};
    line->start = {text(parts.start), core::DocumentTime(parts.start_us)};
    line->end = {text(parts.end), core::DocumentTime(parts.end_us)};
    line->style = text(parts.style);
    line->actor = text(parts.actor);
    line->bookmark = parts.bookmark;
    line->visibility = static_cast<core::LineVisibility>(parts.visibility);
    line->group = static_cast<core::GroupMarker>(parts.group);
    for (const auto marker : parts.outer_groups)
        line->outerGroups.push_back(static_cast<core::GroupMarker>(marker));
    line->marginLeft = {text(parts.margin_left), parts.margin_left_value};
    line->marginRight = {text(parts.margin_right), parts.margin_right_value};
    line->marginVertical = {text(parts.margin_vertical), parts.margin_vertical_value};
    line->effect = text(parts.effect);
    line->text = text(parts.text);
    line->span = spanIn(parts.span);
    line->edited = parts.edited;
    line->inserted = parts.inserted;
    if (parts.has_original_span)
        line->originalSpan = spanIn(parts.original_span);
    line->translation = text(parts.translation);
    line->unconfirmed = parts.unconfirmed;
    line->changeVersion = parts.change_version;
    line->generatedFrom = core::LineId{parts.generated_from};
    line->extradataIds.assign(parts.extradata_ids.begin(), parts.extradata_ids.end());
    for (const auto &pair : parts.extra)
        line->extra.push_back({std::u8string(reinterpret_cast<const char8_t *>(pair.key.data()), pair.key.size()),
                               std::u8string(reinterpret_cast<const char8_t *>(pair.value.data()), pair.value.size())});
    return line;
}

}
