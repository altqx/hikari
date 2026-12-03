#include "node_effects_build.h"

#include <algorithm>
#include <cmath>
#include <map>

namespace hikari::application::node_build {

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

}
