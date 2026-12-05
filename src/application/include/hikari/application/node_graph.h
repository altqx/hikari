#pragma once

#include "hikari/application/node_catalogue.h"
#include "hikari/core/document.h"
#include "hikari/json/json.h"

#include <cstdint>
#include <expected>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::application {

// The graph format's number; it grows add-only, as the Hikari API does.
inline constexpr int kNodeGraphFormat = 1;

// Letters, digits, '_' and '-'.
bool isNodeId(std::string_view id);

struct GraphNode {
    std::string id; // isNodeId
    std::string type;
    json::Json fields = json::Json::object();
    // Where the canvas draws it; the engine ignores it.
    std::optional<std::pair<double, double>> at;
    // Doesn't run: each output passes on its first input of the same type, see bypassPasses.
    bool bypass = false;
    bool collapsed = false;
    // The inputs whose values the card edits.
    std::vector<std::string> shown;
};

struct GraphEnd {
    std::string node, port;
};

struct GraphWire {
    GraphEnd from, to;
    // The reroute points it bends through, from the output.
    std::vector<std::pair<double, double>> via;
};

struct GraphFrame {
    std::string title;
    std::pair<double, double> at, size;
};

// A Line the graph names. In an .ass file, which keeps no Line ids, by its times, Style and text hash;
// each part is optional so later forms can name a Line in other ways.
struct GraphLineRef {
    std::optional<std::string> start, end, style, text;
    friend bool operator==(const GraphLineRef &, const GraphLineRef &) = default;
};

// Karaoke: the karaoke Lines of the graph Line's Style. Lines: the Lines a run names.
enum class GraphTarget { Karaoke, Lines };

struct NodeGraph {
    int format = kNodeGraphFormat;
    std::int64_t seed = 0;
    // The karaoke Lines of every Style, not only the graph Line's.
    bool allStyles = false;
    GraphTarget target = GraphTarget::Karaoke;
    std::vector<GraphNode> nodes;
    std::vector<GraphWire> wires;
    // The chosen Lines of a Lines graph, and the karaoke Lines a Karaoke graph leaves out.
    std::vector<GraphLineRef> sources, skip;
    std::vector<GraphFrame> frames;
};

// Empty `node`: the graph as a whole.
struct GraphProblem {
    std::string node;
    std::string port; // a port or field name, or empty
    std::string message;
    friend bool operator==(const GraphProblem &, const GraphProblem &) = default;
};

json::Json graphJson(const NodeGraph &graph);
std::expected<NodeGraph, GraphProblem> graphFromJson(const json::Json &json);
std::string graphText(const NodeGraph &graph);
std::expected<NodeGraph, GraphProblem> parseGraph(std::string_view text);

// A node's ports, those of Choose, Lua and groups resolved from its fields.
struct NodePorts {
    std::vector<PortSpec> inputs, outputs;
};
std::expected<NodePorts, GraphProblem> nodePorts(const GraphNode &node);

// The field's value, or its catalogue fallback; null for an unknown field.
json::Json nodeField(const GraphNode &node, std::string_view name);

// What a bypassed node's output passes on: its first input of the same type, or nothing.
struct BypassPass {
    std::string output;
    std::optional<std::string> input;
};
std::vector<BypassPass> bypassPasses(const GraphNode &node);
// The bypassed nodes, ids prefixed as flattenGraph prefixes them; none inside a bypassed group.
std::vector<GraphNode> bypassedNodes(const NodeGraph &graph);

// Every group's nodes in place of the group, ids prefixed "<group id>/", and their wires joined
// through the groups' inputs and outputs. Bypassed nodes go, their outputs fed through bypassPasses.
std::expected<NodeGraph, GraphProblem> flattenGraph(const NodeGraph &graph);

// Everything wrong with the graph, each at its node; empty when it can run.
std::vector<GraphProblem> validateGraph(const NodeGraph &graph);

// Whether adding `wire` (replacing any wire already feeding `wire.to`) creates a cycle,
// treating output.build in two stages (units -> piece_start/piece_end -> tags/text/drawing -> units).
bool wireMakesLoop(const NodeGraph &graph, const GraphWire &wire);

// Whether `node` runs user Lua code (lua.code, or tags.move in pieces mode with a path_expression).
bool isLuaNode(const GraphNode &node);

// Parses a tags.move `path` field ("x1, y1, x2, y2, ..."): at least two finite (x, y) points.
std::expected<std::vector<std::pair<double, double>>, std::string> parseMovePath(std::string_view text);

// A graph is stored as a Comment whose Effect is "graph <name>" and whose text is its JSON.
// Its Style picks the karaoke Lines it applies to, as a template Line's does.
std::optional<std::u8string> graphNameOf(const core::LineRecord &line);
// Not empty, no comma, control character or character a file name cannot hold, no space at
// either end nor a dot at the end, and no "karaoke" or "Karaoke": the templater would take Lines
// with such an Effect for karaoke Lines.
bool isGraphName(std::u8string_view name);
// "fx <name>": the Effect of the Lines a graph generates.
std::u8string generatedEffect(std::u8string_view graphName);
bool isGeneratedBy(const core::LineRecord &line, std::u8string_view graphName);
core::LineRecord graphLine(std::u8string_view name, std::u8string_view style, const NodeGraph &graph);

GraphLineRef lineRef(const core::LineRecord &line);

struct ResolvedLineRefs {
    std::vector<core::LineId> lines;
    std::size_t missing = 0;
};
// Each reference takes the first candidate with the same start, end, Style and text, else the first with
// the same start and Style; a candidate answers one reference.
ResolvedLineRefs resolveLineRefs(const std::vector<const core::LineRecord *> &candidates,
                                 const std::vector<GraphLineRef> &refs);

struct DocumentGraph {
    core::LineId line;
    std::u8string name;
    std::u8string style;
    std::expected<NodeGraph, GraphProblem> graph;
};
std::vector<DocumentGraph> documentGraphs(const core::Document &document);

}
