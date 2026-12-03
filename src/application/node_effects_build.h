#pragma once

#include "hikari/application/karaoke_layout.h"
#include "hikari/application/node_effects.h"
#include "hikari/application/node_random.h"
#include "hikari/application/typesetting_line.h"

#include <cstddef>
#include <cstdint>
#include <expected>
#include <functional>
#include <mutex>
#include <optional>
#include <span>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace hikari::application::node_build {

inline constexpr char kMoveSentinel = '\x1f';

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

struct PieceMove {
    std::string nodeId;
    std::vector<NodePoint> points;
    std::string timing;
    double tStart = 0, tEnd = 0;
};

struct BuiltPiece {
    std::string tags;
    bool hasExplicitText = false;
    std::string text;
    std::string unitText;
    std::string unitRaw;
    std::optional<NodeDrawing> drawing;
    std::optional<PieceMove> move;
};

struct BuiltLine {
    std::int64_t startMs = 0, endMs = 0;
    std::vector<BuiltPiece> pieces;
    bool hasPieceMoves = false;
};

struct MoveLuaPiece {
    double index = 1, count = 1;
    double tStart = 0, tEnd = 0;
    std::vector<NodeValue> unitValues;
};

node_random::Scope effectiveScope(node_random::Scope nodeScope, const SeedContext &ctx);
std::uint64_t effectiveGraphSeed(std::int64_t graphSeed, const SeedContext &ctx);
std::vector<PieceGroup> groupPieces(std::span<const PieceTiming> pieces, std::string_view per);
std::string formatBuiltLine(const BuiltLine &built, std::string_view emitTags, std::string_view emitUnitText);

bool hasShadowMoveConflict(std::string_view pieceTags);
PieceMetrics drawingMetrics(const NodeDrawing &drawing);
std::string shadowMoveTags(const PieceMove &move, const PiecePlace &place, std::string_view otherTags,
                           const karaoke_layout::StyleColour &stylePrimary, int stylePrimaryAlpha = 0);
std::string formatBuiltLineWithMoves(
    const BuiltLine &built, std::string_view emitTags, std::string_view emitUnitText, const karaoke_layout::Line &line,
    karaoke_layout::ExtentsCache *extents, std::mutex *extentsMutex, double playResX, double playResY, double xFactor,
    const std::function<void(const std::string &, std::string)> &onProblem,
    const std::function<void(const std::string &, const std::string &)> &onTrace = {});

std::span<const std::pair<std::string_view, PortType>> moveUnitInfoFields();
std::expected<std::vector<std::vector<NodePoint>>, std::string>
evalMovePathExpression(LuaNodePort *lua, std::string_view nodeId, std::string_view expression,
                       std::span<const MoveLuaPiece> pieces, bool &stopsRun);

}
