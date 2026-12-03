#pragma once

#include "hikari/application/node_effects.h"
#include "hikari/application/node_random.h"

#include <cstddef>
#include <cstdint>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace hikari::application::node_build {

struct SeedContext {
    std::uint64_t seedOffset = 0;
    std::optional<node_random::Scope> scope;
    std::string_view per;
};

struct UnitKey {
    int kind = 0, syl = 0, ch = -1, furi = -1;
    auto operator<=>(const UnitKey &) const = default;
};

struct PieceTiming {
    UnitKey unit;
    double startMs = 0, endMs = 0;
};

struct PieceGroup {
    std::vector<std::size_t> pieces;
    std::int64_t startMs = 0, endMs = 0;
    std::vector<std::pair<double, double>> offsets;
    bool valid = true;
};

struct BuiltPiece {
    std::string tags;
    bool hasExplicitText = false;
    std::string text;
    std::string unitText;
    std::string unitRaw;
    std::optional<NodeDrawing> drawing;
};

struct BuiltLine {
    std::int64_t startMs = 0, endMs = 0;
    std::vector<BuiltPiece> pieces;
};

node_random::Scope effectiveScope(node_random::Scope nodeScope, const SeedContext &ctx);
std::uint64_t effectiveGraphSeed(std::int64_t graphSeed, const SeedContext &ctx);
std::vector<PieceGroup> groupPieces(std::span<const PieceTiming> pieces, std::string_view per);
std::string formatBuiltLine(const BuiltLine &built, std::string_view emitTags, std::string_view emitUnitText);

}
