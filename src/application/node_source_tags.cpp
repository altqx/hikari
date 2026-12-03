#include "node_source_tags.h"

#include "override_blocks.h"

#include "hikari/core/style.h"

#include <algorithm>
#include <charconv>
#include <cmath>
#include <cstdlib>
#include <optional>
#include <set>
#include <string>
#include <vector>

namespace hikari::application::node_source_tags {

namespace {

bool isKaraokeTag(std::u8string_view name)
{
    return name == u8"k" || name == u8"K" || name == u8"kf" || name == u8"ko" || name == u8"kt";
}

std::string serializeNonKaraoke(const std::vector<blocks::Item> &items)
{
    std::string out;
    for (const blocks::Item &item : items) {
        if (!item.tag || item.tag->name.empty() || isKaraokeTag(item.tag->name))
            continue;
        out += '\\';
        out += blocks::narrow(item.tag->name);
        out += blocks::narrow(item.tag->value);
    }
    return out;
}

std::string firstOverrideBlock(std::string_view text)
{
    if (text.empty() || text.front() != '{')
        return {};
    const std::size_t close = text.find('}');
    if (close == std::string_view::npos)
        return {};
    return serializeNonKaraoke(blocks::parseTags(blocks::wide(std::string(text.substr(1, close - 1)))));
}

std::string allOverrideBlocks(std::string_view text)
{
    std::string out;
    for (const blocks::Piece &p : blocks::parse(blocks::wide(std::string(text))))
        if (p.block)
            out += serializeNonKaraoke(p.items);
    return out;
}

std::string blocksUpToByte(std::string_view text, std::size_t byteOffset)
{
    std::string out;
    std::size_t plainBytes = 0;
    for (const blocks::Piece &p : blocks::parse(blocks::wide(std::string(text)))) {
        if (p.block) {
            if (plainBytes <= byteOffset)
                out += serializeNonKaraoke(p.items);
            continue;
        }
        plainBytes += p.text.size();
        if (plainBytes > byteOffset)
            break;
    }
    return out;
}

std::string trimmed(std::string_view s)
{
    const std::size_t first = s.find_first_not_of(" \t");
    if (first == std::string_view::npos)
        return {};
    return std::string(s.substr(first, s.find_last_not_of(" \t") - first + 1));
}

std::optional<double> parseDouble(std::string_view s)
{
    std::string t = trimmed(s);
    if (t.empty())
        return std::nullopt;
    if (t.front() == '+')
        t.erase(0, 1);
    double v = 0;
    const auto [ptr, ec] = std::from_chars(t.data(), t.data() + t.size(), v);
    if (ec != std::errc{} || ptr != t.data() + t.size() || !std::isfinite(v))
        return std::nullopt;
    return v;
}

bool isRectClip(std::u8string_view value)
{
    const auto args = blocks::arguments(value);
    if (args.size() != 4)
        return false;
    return std::ranges::all_of(args, [](const blocks::u8s &a) { return parseDouble(blocks::narrow(a)).has_value(); });
}

std::string conflictKey(const blocks::Tag &tag)
{
    const std::string name = blocks::narrow(blocks::canonical(tag.name));
    if (name == "pos" || name == "move")
        return "pos_move";
    if (name == "fad" || name == "fade")
        return "fade";
    if (name == "a" || name == "an")
        return "an";
    if (name == "clip" || name == "iclip")
        return isRectClip(tag.value) ? "clip_rect" : "clip_vec";
    return name;
}

struct TransformParts {
    std::string prefix;
    std::vector<blocks::Item> inner;
};

std::optional<TransformParts> splitTransform(std::u8string_view value)
{
    const std::size_t open = value.find(u8'(');
    const std::size_t close = value.rfind(u8')');
    if (open == std::u8string_view::npos || close == std::u8string_view::npos || close <= open)
        return std::nullopt;
    const std::u8string_view inside = value.substr(open + 1, close - open - 1);
    const std::size_t slash = inside.find(u8'\\');
    if (slash == std::u8string_view::npos)
        return TransformParts{blocks::narrow(inside), {}};
    return TransformParts{blocks::narrow(inside.substr(0, slash)), blocks::parseTags(inside.substr(slash))};
}

std::optional<int> legacyAlignment(int a)
{
    switch (a) {
    case 1: return 1;
    case 2: return 2;
    case 3: return 3;
    case 5: return 7;
    case 6: return 8;
    case 7: return 9;
    case 9: return 4;
    case 10: return 5;
    case 11: return 6;
    default: return std::nullopt;
    }
}

NodeColour toNodeColour(const karaoke_layout::StyleColour &c)
{
    return {c.r, c.g, c.b};
}

double styleAlpha(const karaoke_layout::StyleInfo &style, std::size_t fieldIndex)
{
    if (fieldIndex >= style.fields.size())
        return 0.0;
    const core::Colour c = core::legacy::colour(blocks::wide(style.fields[fieldIndex]));
    return static_cast<double>(std::clamp<std::int64_t>(c.a, 0, 255));
}

std::optional<NodeColour> parseTagColour(std::u8string_view value)
{
    if (trimmed(blocks::narrow(value)).empty())
        return std::nullopt;
    const core::Colour c = core::legacy::colour(value);
    return NodeColour{static_cast<int>(c.r), static_cast<int>(c.g), static_cast<int>(c.b)};
}

std::optional<double> parseTagAlpha(std::u8string_view value)
{
    if (trimmed(blocks::narrow(value)).empty())
        return std::nullopt;
    return static_cast<double>(std::clamp(blocks::hexValue(value) & 0xFF, 0, 255));
}

}

std::string unitSourceTags(std::string_view lineText, SourceUnit unit, int sylIndex, std::string_view sylRaw,
                           std::size_t charByteOffset)
{
    switch (unit) {
    case SourceUnit::Line:
        return allOverrideBlocks(lineText);
    case SourceUnit::Syl:
        if (sylIndex <= 1)
            return allOverrideBlocks(sylRaw);
        return firstOverrideBlock(lineText) + allOverrideBlocks(sylRaw);
    case SourceUnit::Char:
        if (sylIndex <= 1)
            return blocksUpToByte(sylRaw, charByteOffset);
        return firstOverrideBlock(lineText) + blocksUpToByte(sylRaw, charByteOffset);
    case SourceUnit::Furi: {
        const std::size_t bar = sylRaw.find('|');
        const std::string_view beforeBar = bar == std::string_view::npos ? sylRaw : sylRaw.substr(0, bar);
        if (sylIndex == 1)
            return allOverrideBlocks(beforeBar);
        return firstOverrideBlock(lineText) + (sylIndex > 1 ? allOverrideBlocks(beforeBar) : std::string());
    }
    }
    return {};
}

std::string mergeSourceAndGraphTags(std::string_view sourceTags, std::string_view graphTags)
{
    if (sourceTags.empty())
        return std::string(graphTags);
    if (graphTags.empty())
        return std::string(sourceTags);

    std::set<std::string, std::less<>> graphTop;
    std::set<std::string, std::less<>> graphAnim;
    for (const blocks::Item &item : blocks::parseTags(blocks::wide(std::string(graphTags)))) {
        if (!item.tag || item.tag->name.empty())
            continue;
        if (item.tag->name == u8"t") {
            if (const auto parts = splitTransform(item.tag->value))
                for (const blocks::Item &inner : parts->inner)
                    if (inner.tag && !inner.tag->name.empty())
                        graphAnim.insert(conflictKey(*inner.tag));
            continue;
        }
        graphTop.insert(conflictKey(*item.tag));
    }

    std::string kept;
    for (const blocks::Item &item : blocks::parseTags(blocks::wide(std::string(sourceTags)))) {
        if (!item.tag || item.tag->name.empty())
            continue;
        if (item.tag->name == u8"t") {
            const auto parts = splitTransform(item.tag->value);
            if (!parts)
                continue;
            std::string surviving;
            for (const blocks::Item &inner : parts->inner) {
                if (!inner.tag || inner.tag->name.empty())
                    continue;
                const std::string key = conflictKey(*inner.tag);
                if (graphTop.contains(key) || graphAnim.contains(key))
                    continue;
                surviving += '\\';
                surviving += blocks::narrow(inner.tag->name);
                surviving += blocks::narrow(inner.tag->value);
            }
            if (!surviving.empty())
                kept += "\\t(" + parts->prefix + surviving + ")";
            continue;
        }
        if (graphTop.contains(conflictKey(*item.tag)))
            continue;
        kept += '\\';
        kept += blocks::narrow(item.tag->name);
        kept += blocks::narrow(item.tag->value);
    }
    kept += graphTags;
    return kept;
}

SourceTagValues readSourceTags(std::string_view sourceTags, const karaoke_layout::StyleInfo &style, double unitX,
                               double unitY)
{
    const double defA1 = styleAlpha(style, 3);
    const double defA2 = styleAlpha(style, 4);
    const double defA3 = styleAlpha(style, 5);
    const double defA4 = styleAlpha(style, 6);

    SourceTagValues out;
    out.position = {unitX, unitY};
    out.primary = toNodeColour(style.primary);
    out.secondary = toNodeColour(style.secondary);
    out.outline = toNodeColour(style.outlineColour);
    out.back = toNodeColour(style.back);
    out.primaryAlpha = defA1;
    out.secondaryAlpha = defA2;
    out.outlineAlpha = defA3;
    out.backAlpha = defA4;
    out.size = style.fontsize;
    out.scaleX = style.scaleX;
    out.scaleY = style.scaleY;
    out.rotation = style.angle;
    out.alignment = static_cast<double>(style.align);

    bool hasOrigin = false;
    bool hasAlignment = false;

    for (const blocks::Item &item : blocks::parseTags(blocks::wide(std::string(sourceTags)))) {
        if (!item.tag || item.tag->name.empty())
            continue;
        const std::string name = blocks::narrow(blocks::canonical(item.tag->name));
        const std::u8string_view val = item.tag->value;
        if (name == "pos" || name == "move") {
            if (!out.hasPosition) {
                const auto args = blocks::arguments(val);
                if (args.size() >= 2) {
                    const auto x = parseDouble(blocks::narrow(args[0]));
                    const auto y = parseDouble(blocks::narrow(args[1]));
                    if (x && y) {
                        out.position = {*x, *y};
                        out.hasPosition = true;
                    }
                }
            }
        } else if (name == "org") {
            if (!hasOrigin) {
                const auto args = blocks::arguments(val);
                if (args.size() >= 2) {
                    const auto x = parseDouble(blocks::narrow(args[0]));
                    const auto y = parseDouble(blocks::narrow(args[1]));
                    if (x && y) {
                        out.origin = {*x, *y};
                        hasOrigin = true;
                    }
                }
            }
        } else if (name == "an") {
            if (!hasAlignment) {
                if (const auto n = parseDouble(blocks::narrow(val)); n && *n >= 1 && *n <= 9) {
                    out.alignment = std::floor(*n);
                    hasAlignment = true;
                }
            }
        } else if (name == "a") {
            if (!hasAlignment) {
                if (const auto n = parseDouble(blocks::narrow(val))) {
                    if (const auto mapped = legacyAlignment(static_cast<int>(*n))) {
                        out.alignment = static_cast<double>(*mapped);
                        hasAlignment = true;
                    }
                }
            }
        } else if (name == "1c") {
            out.primary = parseTagColour(val).value_or(toNodeColour(style.primary));
        } else if (name == "2c") {
            out.secondary = parseTagColour(val).value_or(toNodeColour(style.secondary));
        } else if (name == "3c") {
            out.outline = parseTagColour(val).value_or(toNodeColour(style.outlineColour));
        } else if (name == "4c") {
            out.back = parseTagColour(val).value_or(toNodeColour(style.back));
        } else if (name == "alpha") {
            if (const auto a = parseTagAlpha(val)) {
                out.primaryAlpha = out.secondaryAlpha = out.outlineAlpha = out.backAlpha = *a;
            } else {
                out.primaryAlpha = defA1;
                out.secondaryAlpha = defA2;
                out.outlineAlpha = defA3;
                out.backAlpha = defA4;
            }
        } else if (name == "1a") {
            out.primaryAlpha = parseTagAlpha(val).value_or(defA1);
        } else if (name == "2a") {
            out.secondaryAlpha = parseTagAlpha(val).value_or(defA2);
        } else if (name == "3a") {
            out.outlineAlpha = parseTagAlpha(val).value_or(defA3);
        } else if (name == "4a") {
            out.backAlpha = parseTagAlpha(val).value_or(defA4);
        } else if (name == "fs") {
            out.size = parseDouble(blocks::narrow(val)).value_or(style.fontsize);
        } else if (name == "fscx") {
            out.scaleX = parseDouble(blocks::narrow(val)).value_or(style.scaleX);
        } else if (name == "fscy") {
            out.scaleY = parseDouble(blocks::narrow(val)).value_or(style.scaleY);
        } else if (name == "frz") {
            out.rotation = parseDouble(blocks::narrow(val)).value_or(style.angle);
        } else if (name == "r") {
            out.primary = toNodeColour(style.primary);
            out.secondary = toNodeColour(style.secondary);
            out.outline = toNodeColour(style.outlineColour);
            out.back = toNodeColour(style.back);
            out.primaryAlpha = defA1;
            out.secondaryAlpha = defA2;
            out.outlineAlpha = defA3;
            out.backAlpha = defA4;
            out.size = style.fontsize;
            out.scaleX = style.scaleX;
            out.scaleY = style.scaleY;
            out.rotation = style.angle;
        }
    }

    if (!hasOrigin)
        out.origin = out.position;
    return out;
}

}
