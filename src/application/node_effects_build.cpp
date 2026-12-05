#include "node_effects_build.h"

#include "hikari/application/shape_kernel.h"

#include <algorithm>
#include <array>
#include <charconv>
#include <cmath>
#include <cstdio>
#include <cstdlib>
#include <map>

namespace hikari::application {

namespace {

std::string nameMoveChunk(std::string message)
{
    if (message.starts_with("code:"))
        return "Path expression:" + message.substr(5);
    if (message.starts_with("[string \"code\"]:"))
        return "Path expression:" + message.substr(16);
    return message;
}

}

std::optional<std::string> checkMovePathExpression(LuaNodePort *lua, std::string_view expression)
{
    if (!lua)
        return std::nullopt;
    const auto first = expression.find_first_not_of(" \t\r\n");
    if (first == std::string_view::npos)
        return std::nullopt;
    LuaNodePort::Call call;
    call.node = "tags.move";
    call.code = "return " + std::string(expression);
    auto res = lua->run(call);
    if (!res)
        return nameMoveChunk(res.error().message);
    return std::nullopt;
}

namespace node_build {

namespace {

std::string formatNumber(double v)
{
    if (!std::isfinite(v))
        return "0";
    v = std::floor(v * 1000.0 + 0.5) / 1000.0;
    if (v == 0.0)
        v = 0.0;
    std::array<char, 64> buf;
    const auto [ptr, ec] = std::to_chars(buf.data(), buf.data() + buf.size(), v);
    if (ec != std::errc{})
        return "0";
    return std::string(buf.data(), static_cast<std::size_t>(ptr - buf.data()));
}

std::string hexByte(int v)
{
    constexpr char kHex[] = "0123456789ABCDEF";
    v = std::clamp(v, 0, 255);
    return std::string{kHex[(v >> 4) & 0xF], kHex[v & 0xF]};
}

std::string formatAssColour(const karaoke_layout::StyleColour &c)
{
    return "&H" + hexByte(c.b) + hexByte(c.g) + hexByte(c.r) + "&";
}

std::string formatAssAlpha(int a)
{
    return "&H" + hexByte(a) + "&";
}

std::optional<double> parseLeadingNumber(std::string_view s)
{
    while (!s.empty() && (s.front() == ' ' || s.front() == '\t'))
        s.remove_prefix(1);
    if (s.empty())
        return std::nullopt;
    if (s.front() == '+')
        s.remove_prefix(1);
    double v = 0;
    const auto [end, ec] = std::from_chars(s.data(), s.data() + s.size(), v);
    if (ec != std::errc{} || end == s.data() || !std::isfinite(v))
        return std::nullopt;
    return v;
}

bool startsTag(std::string_view tags, std::size_t at, std::string_view name)
{
    if (at + 1 + name.size() > tags.size() || tags[at] != '\\')
        return false;
    if (tags.substr(at + 1, name.size()) != name)
        return false;
    if (at + 1 + name.size() == tags.size())
        return true;
    const char next = tags[at + 1 + name.size()];
    return !((next >= 'a' && next <= 'z') || (next >= 'A' && next <= 'Z'));
}

std::string stripSentinel(std::string_view tags)
{
    std::string out;
    out.reserve(tags.size());
    for (const char c : tags)
        if (c != kMoveSentinel)
            out.push_back(c);
    return out;
}

std::string extractColour(std::string_view tags, const karaoke_layout::StyleColour &fallback)
{
    std::string result = formatAssColour(fallback);
    int depth = 0;
    for (std::size_t i = 0; i < tags.size(); ++i) {
        if (tags[i] == '(') {
            ++depth;
            continue;
        }
        if (tags[i] == ')' && depth > 0) {
            --depth;
            continue;
        }
        if (depth > 0 || tags[i] != '\\')
            continue;
        std::size_t after = 0;
        if (startsTag(tags, i, "1c"))
            after = i + 3;
        else if (startsTag(tags, i, "c"))
            after = i + 2;
        else
            continue;
        if (after + 2 <= tags.size() && tags[after] == '&' && (tags[after + 1] == 'H' || tags[after + 1] == 'h')) {
            const std::size_t end = tags.find('&', after + 2);
            if (end != std::string_view::npos)
                result = std::string(tags.substr(after, end - after + 1));
        }
    }
    return result;
}

std::string extractAlpha(std::string_view tags, int fallbackAlpha)
{
    std::string result = formatAssAlpha(fallbackAlpha);
    int depth = 0;
    for (std::size_t i = 0; i < tags.size(); ++i) {
        if (tags[i] == '(') {
            ++depth;
            continue;
        }
        if (tags[i] == ')' && depth > 0) {
            --depth;
            continue;
        }
        if (depth > 0 || tags[i] != '\\')
            continue;
        std::size_t after = 0;
        if (startsTag(tags, i, "1a"))
            after = i + 3;
        else if (startsTag(tags, i, "alpha"))
            after = i + 6;
        else
            continue;
        if (after + 2 <= tags.size() && tags[after] == '&' && (tags[after + 1] == 'H' || tags[after + 1] == 'h')) {
            const std::size_t end = tags.find('&', after + 2);
            if (end != std::string_view::npos)
                result = std::string(tags.substr(after, end - after + 1));
        }
    }
    return result;
}

int stylePrimaryAlpha(const karaoke_layout::StyleInfo *style)
{
    if (!style || style->fields.size() <= 3)
        return 0;
    std::string_view text = style->fields[3];
    while (!text.empty() && (text.front() == ' ' || text.front() == '\t'))
        text.remove_prefix(1);
    if (text.size() >= 2 && text[0] == '&' && (text[1] == 'H' || text[1] == 'h'))
        text.remove_prefix(2);
    const unsigned long v = std::strtoul(std::string(text).c_str(), nullptr, 16);
    return static_cast<int>((v >> 24) & 0xFF);
}

constexpr std::array<std::pair<std::string_view, PortType>, 45> kMoveUnitFields{{
    {"text", PortType::Text},
    {"i", PortType::Number},
    {"n", PortType::Number},
    {"start", PortType::Time},
    {"end", PortType::Time},
    {"duration", PortType::Time},
    {"kdur", PortType::Number},
    {"mid", PortType::Time},
    {"left", PortType::Number},
    {"center", PortType::Number},
    {"right", PortType::Number},
    {"width", PortType::Number},
    {"top", PortType::Number},
    {"middle", PortType::Number},
    {"bottom", PortType::Number},
    {"height", PortType::Number},
    {"x", PortType::Number},
    {"y", PortType::Number},
    {"position", PortType::Point},
    {"layer", PortType::Number},
    {"line_index", PortType::Number},
    {"line_start", PortType::Time},
    {"line_end", PortType::Time},
    {"line_duration", PortType::Time},
    {"line_left", PortType::Number},
    {"line_center", PortType::Number},
    {"line_right", PortType::Number},
    {"line_width", PortType::Number},
    {"line_top", PortType::Number},
    {"line_middle", PortType::Number},
    {"line_bottom", PortType::Number},
    {"line_height", PortType::Number},
    {"style_fontsize", PortType::Number},
    {"style_scale_x", PortType::Number},
    {"style_scale_y", PortType::Number},
    {"style_spacing", PortType::Number},
    {"style_angle", PortType::Number},
    {"style_outline", PortType::Number},
    {"style_shadow", PortType::Number},
    {"style_alignment", PortType::Number},
    {"style_primary", PortType::Colour},
    {"style_secondary", PortType::Colour},
    {"style_outline_colour", PortType::Colour},
    {"style_back", PortType::Colour},
    {"line_alignment", PortType::Number},
}};

std::string buildLuaWrapper(std::string_view expr)
{
    std::string code = "local u = {";
    for (std::size_t i = 0; i < kMoveUnitFields.size(); ++i) {
        if (i > 0)
            code += ", ";
        const std::string name(kMoveUnitFields[i].first);
        code += "[\"" + name + "\"] = _u_" + name;
    }
    code += "}\nlocal function _move_path()\nreturn ";
    code.append(expr);
    code += "\nend\n"
            "local _x, _y, _extra = _move_path()\n"
            "if type(_x) ~= \"number\" or type(_y) ~= \"number\" or _extra ~= nil "
            "or _x ~= _x or _y ~= _y or math.abs(_x) == math.huge or math.abs(_y) == math.huge then\n"
            "  error(\"path expression must give two numbers (x, y)\")\n"
            "end\n"
            "x, y = _x, _y\n";
    return code;
}

}

node_random::Scope effectiveScope(node_random::Scope nodeScope, const SeedContext &ctx)
{
    return node_random::effectiveScope(nodeScope, ctx.scope, ctx.per);
}

std::uint64_t effectiveGraphSeed(std::int64_t graphSeed, const SeedContext &ctx)
{
    return static_cast<std::uint64_t>(graphSeed) + ctx.seedOffset;
}

std::vector<PieceGroup> groupPieces(std::span<const PieceTiming> pieces, std::string_view per)
{
    std::vector<PieceGroup> groups;
    if (pieces.empty())
        return groups;
    if (per == "unit") {
        std::map<UnitKey, std::size_t> byUnit;
        for (std::size_t i = 0; i < pieces.size(); ++i) {
            const auto [it, inserted] = byUnit.emplace(pieces[i].unit, groups.size());
            if (inserted)
                groups.emplace_back();
            groups[it->second].pieces.push_back(i);
        }
    } else {
        PieceGroup all;
        all.pieces.reserve(pieces.size());
        for (std::size_t i = 0; i < pieces.size(); ++i)
            all.pieces.push_back(i);
        groups.push_back(std::move(all));
    }
    for (PieceGroup &g : groups) {
        double lo = 0, hi = 0;
        bool first = true;
        for (const std::size_t idx : g.pieces) {
            const double s = pieces[idx].startMs;
            const double e = pieces[idx].endMs;
            if (!std::isfinite(s) || !std::isfinite(e)) {
                g.valid = false;
                break;
            }
            if (first) {
                lo = s;
                hi = e;
                first = false;
            } else {
                lo = std::min(lo, s);
                hi = std::max(hi, e);
            }
        }
        if (!g.valid)
            continue;
        g.startMs = toCentisecondsMs(lo);
        g.endMs = toCentisecondsMs(hi);
        g.offsets.reserve(g.pieces.size());
        const double base = static_cast<double>(g.startMs);
        for (const std::size_t idx : g.pieces)
            g.offsets.emplace_back(pieces[idx].startMs - base, pieces[idx].endMs - base);
    }
    return groups;
}

std::string formatBuiltLine(const BuiltLine &built, std::string_view emitTags, std::string_view emitUnitText)
{
    std::string out;
    if (!emitTags.empty()) {
        out.push_back('{');
        out.append(emitTags);
        out.push_back('}');
    }
    for (const BuiltPiece &piece : built.pieces) {
        if (piece.drawing) {
            out.push_back('{');
            out.append(piece.tags);
            out.append("\\p");
            out.append(std::to_string(piece.drawing->scale));
            out.push_back('}');
            out.append(piece.drawing->commands);
            out.append("{\\p0}");
            continue;
        }
        if (!piece.tags.empty()) {
            out.push_back('{');
            out.append(piece.tags);
            out.push_back('}');
        }
        if (piece.hasExplicitText)
            out.append(piece.text);
        else if (emitUnitText == "raw")
            out.append(piece.unitRaw);
        else if (emitUnitText != "none")
            out.append(piece.unitText);
    }
    return out;
}

bool hasShadowMoveConflict(std::string_view pieceTags)
{
    for (std::size_t i = 0; i < pieceTags.size(); ++i) {
        if (pieceTags[i] != '\\')
            continue;
        for (const std::string_view tag : {"bord", "xbord", "ybord", "shad", "blur"}) {
            if (startsTag(pieceTags, i, tag)) {
                if (const auto v = parseLeadingNumber(pieceTags.substr(i + 1 + tag.size())); v && *v > 0)
                    return true;
            }
        }
        for (const std::string_view tag : {"xshad", "yshad"}) {
            if (startsTag(pieceTags, i, tag)) {
                if (const auto v = parseLeadingNumber(pieceTags.substr(i + 1 + tag.size())); v && *v != 0)
                    return true;
            }
        }
    }
    return false;
}

PieceMetrics drawingMetrics(const NodeDrawing &drawing)
{
    const shape::Contours contours = shape::readDrawing(drawing.commands);
    const double scale = drawing.scale > 1 ? std::ldexp(1.0, 1 - drawing.scale) : 1.0;
    bool any = false;
    double minX = 0, maxX = 0, minY = 0, maxY = 0;
    for (const shape::Contour &c : contours) {
        for (const shape::Point &p : c) {
            const double x = p.x * scale, y = p.y * scale;
            if (!any) {
                minX = maxX = x;
                minY = maxY = y;
                any = true;
            } else {
                minX = std::min(minX, x);
                maxX = std::max(maxX, x);
                minY = std::min(minY, y);
                maxY = std::max(maxY, y);
            }
        }
    }
    if (!any)
        return {};
    return {maxX - minX, maxY - minY, minX, minY};
}

std::string shadowMoveTags(const PieceMove &move, const PiecePlace &place, std::string_view otherTags,
                           const karaoke_layout::StyleColour &stylePrimary, int stylePrimaryAlpha)
{
    if (move.points.size() < 2)
        return {};
    std::string out = "\\1a&HFF&\\3a&HFF&\\bord0\\4c" + extractColour(otherTags, stylePrimary) + "\\4a" +
                      extractAlpha(otherTags, stylePrimaryAlpha);
    const auto offsetTag = [&](const NodePoint &p) {
        return "\\xshad" + formatNumber(p.x - place.x) + "\\yshad" + formatNumber(p.y - place.y);
    };
    out += offsetTag(move.points.front());

    const std::size_t steps = move.points.size() - 1;
    std::vector<double> lengths(steps, 0.0);
    double totalLength = 0.0;
    for (std::size_t i = 0; i < steps; ++i) {
        const double d = std::hypot(move.points[i + 1].x - move.points[i].x, move.points[i + 1].y - move.points[i].y);
        lengths[i] = d;
        totalLength += d;
    }
    const bool byLength = move.timing != "even" && totalLength > 0.0;
    const double span = move.tEnd - move.tStart;
    double walked = 0.0;
    for (std::size_t i = 0; i < steps; ++i) {
        const double f0 = byLength ? walked / totalLength : double(i) / double(steps);
        walked += lengths[i];
        const double f1 = byLength ? walked / totalLength : double(i + 1) / double(steps);
        const double t0 = move.tStart + span * f0;
        const double t1 = move.tStart + span * f1;
        out += "\\t(" + formatNumber(t0) + "," + formatNumber(t1) + "," + offsetTag(move.points[i + 1]) + ")";
    }
    return out;
}

std::string formatBuiltLineWithMoves(
    const BuiltLine &built, std::string_view emitTags, std::string_view emitUnitText, const karaoke_layout::Line &line,
    karaoke_layout::ExtentsCache *extents, std::mutex *extentsMutex, double playResX, double playResY, double xFactor,
    const std::function<void(const std::string &, std::string)> &onProblem,
    const std::function<void(const std::string &, const std::string &)> &onTrace)
{
    if (!built.hasPieceMoves)
        return formatBuiltLine(built, emitTags, emitUnitText);
    std::vector<PieceMetrics> metrics;
    metrics.reserve(built.pieces.size());
    for (const BuiltPiece &piece : built.pieces) {
        if (piece.drawing) {
            metrics.push_back(drawingMetrics(*piece.drawing));
            continue;
        }
        std::string_view text;
        if (piece.hasExplicitText)
            text = piece.text;
        else if (emitUnitText == "raw")
            text = piece.unitRaw;
        else if (emitUnitText != "none")
            text = piece.unitText;
        if (extents && line.style && !text.empty()) {
            karaoke_layout::ExtentsCache::Result measured;
            if (extentsMutex) {
                std::scoped_lock lock(*extentsMutex);
                measured = extents->measure(line.style->fields, std::string(text));
            } else {
                measured = extents->measure(line.style->fields, std::string(text));
            }
            if (measured.extents)
                metrics.push_back({measured.extents->width * xFactor, measured.extents->height, 0, 0});
            else
                metrics.push_back({});
        } else {
            metrics.push_back({});
        }
    }
    const std::vector<PiecePlace> places = builtPiecePlaces(metrics, line, emitTags, playResX, playResY);
    const karaoke_layout::StyleColour stylePrimary = line.style ? line.style->primary : karaoke_layout::StyleColour{};
    const int primaryAlpha = stylePrimaryAlpha(line.style);

    BuiltLine resolved = built;
    for (std::size_t i = 0; i < resolved.pieces.size(); ++i) {
        BuiltPiece &bp = resolved.pieces[i];
        if (!bp.move)
            continue;
        const std::string clean = stripSentinel(bp.tags);
        if (hasShadowMoveConflict(clean)) {
            onProblem(bp.move->nodeId, "moves pieces through their shadow, so a piece can't have its own border or shadow");
            bp.tags = clean;
            continue;
        }
        const std::string replacement = shadowMoveTags(*bp.move, places[i], clean, stylePrimary, primaryAlpha);
        if (onTrace)
            onTrace(bp.move->nodeId, replacement);
        const std::size_t at = bp.tags.find(kMoveSentinel);
        if (at != std::string::npos) {
            bp.tags.replace(at, 1, replacement);
            std::erase(bp.tags, kMoveSentinel);
        } else {
            bp.tags += replacement;
        }
    }
    return formatBuiltLine(resolved, emitTags, emitUnitText);
}

std::span<const std::pair<std::string_view, PortType>> moveUnitInfoFields()
{
    return kMoveUnitFields;
}

std::expected<std::vector<std::vector<NodePoint>>, std::string>
evalMovePathExpression(LuaNodePort *lua, std::string_view nodeId, std::string_view expression,
                       std::span<const MoveLuaPiece> pieces, bool &stopsRun)
{
    if (pieces.empty())
        return std::vector<std::vector<NodePoint>>{};
    if (!lua)
        return std::unexpected("has no Lua helper to run it");
    if (auto syntax = checkMovePathExpression(lua, expression))
        return std::unexpected(*syntax);
    LuaNodePort::Call call;
    call.node = std::string(nodeId);
    call.code = buildLuaWrapper(expression);
    call.inputs.push_back({"t", PortType::Number});
    call.inputs.push_back({"index", PortType::Number});
    call.inputs.push_back({"count", PortType::Number});
    for (const auto &[name, type] : kMoveUnitFields)
        call.inputs.push_back({"_u_" + std::string(name), type});
    call.outputs = {{"x", PortType::Number}, {"y", PortType::Number}};

    std::vector<std::size_t> counts;
    counts.reserve(pieces.size());
    for (const MoveLuaPiece &p : pieces) {
        const double dur = std::max(0.0, p.tEnd - p.tStart);
        const int steps = std::clamp(static_cast<int>(std::ceil(dur / 40.0)), 1, 60);
        counts.push_back(static_cast<std::size_t>(steps + 1));
        for (int s = 0; s <= steps; ++s) {
            std::vector<NodeValue> row;
            row.reserve(call.inputs.size());
            row.emplace_back(double(s) / double(steps));
            row.emplace_back(p.index);
            row.emplace_back(p.count);
            for (const NodeValue &uv : p.unitValues)
                row.push_back(uv);
            call.rows.push_back(std::move(row));
        }
    }
    auto res = lua->run(call);
    if (!res) {
        if (res.error().stopsRun)
            stopsRun = true;
        return std::unexpected(nameMoveChunk(res.error().message));
    }
    if (res->size() != call.rows.size())
        return std::unexpected("gave a wrong number of rows");
    std::vector<std::vector<NodePoint>> out;
    out.reserve(pieces.size());
    std::size_t cursor = 0;
    for (const std::size_t n : counts) {
        std::vector<NodePoint> pts;
        pts.reserve(n);
        for (std::size_t k = 0; k < n; ++k, ++cursor) {
            const auto &r = (*res)[cursor];
            if (r.size() != 2)
                return std::unexpected("path expression must give two numbers (x, y)");
            const double x = std::get<double>(r[0]);
            const double y = std::get<double>(r[1]);
            if (!std::isfinite(x) || !std::isfinite(y))
                return std::unexpected("path expression must give two numbers (x, y)");
            pts.push_back({x, y});
        }
        out.push_back(std::move(pts));
    }
    return out;
}

}
}
