#include "hikari/application/node_random.h"

namespace hikari::application::node_random {

namespace {

std::uint64_t hashText(std::string_view s)
{
    std::uint64_t h = 0xCBF29CE484222325ULL;
    for (const char c : s) {
        h ^= static_cast<unsigned char>(c);
        h *= 0x100000001B3ULL;
    }
    return h;
}

}

std::optional<Scope> scope(std::string_view name)
{
    if (name == "graph")
        return Scope::Graph;
    if (name == "line")
        return Scope::Line;
    if (name == "unit")
        return Scope::Unit;
    if (name == "element")
        return Scope::Element;
    return std::nullopt;
}

Scope effectiveScope(Scope nodeScope, std::optional<Scope> buildScope, std::string_view buildPer)
{
    if (!buildScope || nodeScope != Scope::Element)
        return nodeScope;
    if (*buildScope == Scope::Line && buildPer == "unit")
        return Scope::Unit;
    return *buildScope;
}

std::uint64_t mix(std::uint64_t h, std::uint64_t v)
{
    h ^= v + 0x9E3779B97F4A7C15ULL + (h << 6) + (h >> 2);
    std::uint64_t z = h;
    z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ULL;
    z = (z ^ (z >> 27)) * 0x94D049BB133111EBULL;
    return z ^ (z >> 31);
}

std::uint64_t seed(Scope scope, const Place &place, std::uint64_t graphSeed, int node, std::string_view graphId)
{
    std::uint64_t h = mix(graphSeed, static_cast<std::uint64_t>(static_cast<std::int64_t>(node)));
    h = mix(h, hashText(graphId));
    if (scope == Scope::Graph)
        return h;
    h = mix(h, static_cast<std::uint64_t>(place.lineStartMs));
    h = mix(h, hashText(place.lineText));
    if (scope == Scope::Line)
        return h;
    h = mix(h, static_cast<std::uint64_t>(place.kind));
    h = mix(h, static_cast<std::uint64_t>(place.syl + 1));
    h = mix(h, static_cast<std::uint64_t>(place.ch + 1));
    h = mix(h, static_cast<std::uint64_t>(place.furi + 1));
    if (scope == Scope::Unit)
        return h;
    for (const auto &[loopNode, index] : place.loops)
        h = mix(mix(h, static_cast<std::uint64_t>(loopNode)), static_cast<std::uint64_t>(index));
    return h;
}

double unitDraw(std::uint64_t h)
{
    return static_cast<double>(h >> 11) * 0x1.0p-53;
}

}
