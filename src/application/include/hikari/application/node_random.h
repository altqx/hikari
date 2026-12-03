#pragma once

#include <cstdint>
#include <optional>
#include <span>
#include <string_view>
#include <utility>

namespace hikari::application::node_random {

enum class Scope { Graph, Line, Unit, Element };

// "graph", "line", "unit" or "element".
std::optional<Scope> scope(std::string_view name);

// Effective scope of a Random or Particles node under an output.build.
// Build's scope only overrides Scope::Element; when buildPer is "unit", Build scope Line maps to Scope::Unit.
Scope effectiveScope(Scope nodeScope, std::optional<Scope> buildScope, std::string_view buildPer);

struct Place {
    std::int64_t lineStartMs = 0;
    std::string_view lineText;
    int kind = 0, syl = 0, ch = -1, furi = -1;
    // Enclosing loops as (loop node index, 1-based iteration index).
    std::span<const std::pair<int, int>> loops;
};

std::uint64_t mix(std::uint64_t h, std::uint64_t v);
// Deterministic seed from the graph seed, the node's seed and id (`graphId`), and `place` per `scope`.
std::uint64_t seed(Scope scope, const Place &place, std::uint64_t graphSeed, int node, std::string_view graphId);
double unitDraw(std::uint64_t h);

}
