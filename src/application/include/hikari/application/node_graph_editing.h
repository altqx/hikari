#pragma once

#include "hikari/application/edit_session.h"
#include "hikari/application/node_graph.h"
#include "hikari/core/document.h"

#include <expected>
#include <optional>
#include <span>
#include <utility>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace hikari::application {

enum class WireRefusal { UnknownNode, NotAnOutput, NotAnInput, SameNode, Types, Loop };

struct RefusedWire {
    WireRefusal reason;
    PortType from = PortType::Any, to = PortType::Any; // set for WireRefusal::Types
};

// Why the canvas refuses the wire, or nothing when it may be drawn. A wire into an input that
// already has one replaces it, so that is no refusal.
std::optional<RefusedWire> wireRefusal(const NodeGraph &graph, const GraphWire &wire);

// The graph with `wire` in place of whatever fed its input.
NodeGraph withWire(NodeGraph graph, const GraphWire &wire);

// The graph without the node and every wire to or from it.
NodeGraph withoutNode(NodeGraph graph, std::string_view node);

// The graph with `node` put into `wire`, which it replaces: the wire's source feeds the node's
// first unwired input that takes it, and the node's first output that fits feeds the wire's end.
// Nothing when no input or output fits, the wire isn't in the graph, or `node` is one of its ends.
std::optional<NodeGraph> withNodeOnWire(NodeGraph graph, std::string_view node, const GraphWire &wire);

// The graph without any wire to or from the node.
NodeGraph withNodeDisconnected(NodeGraph graph, std::string_view node);

// The graph with node `from` renamed, its wires following; unchanged when `to` is taken or not an id.
std::optional<NodeGraph> withNodeRenamed(NodeGraph graph, std::string_view from, std::string_view to);

// The graph with `field` set to `value` on each of `nodes`, or taken off them, so the node's
// default applies, when `value` is nothing.
NodeGraph withFieldOnNodes(NodeGraph graph, std::span<const std::string> nodes, std::string_view field,
                           const std::optional<json::Json> &value);

// The `nodes`, each with a canvas position, the wires between them and the frames they sit in, as a
// graph of their own.
NodeGraph copiedNodes(const NodeGraph &graph, std::span<const std::string> nodes);

struct PastedNodes {
    NodeGraph graph;
    std::vector<std::string> ids; // the pasted nodes, in `clip`'s order
};

// `graph` with `clip`'s nodes, wires and frames added, the top left of the nodes at `at`. A pasted id
// that is taken becomes "fade_2", "fade_3", ... and its wires follow.
PastedNodes withPasted(NodeGraph graph, const NodeGraph &clip, std::pair<double, double> at);

// The graph with each of `nodes` moved by `dx` and `dy` on the canvas, and the reroute points of
// the wires between them.
NodeGraph withNodesMoved(NodeGraph graph, std::span<const std::string> nodes, double dx, double dy);

// The nodes whose canvas position falls in the frame: the nodes it holds.
std::vector<std::string> nodesInFrame(const NodeGraph &graph, std::size_t frame);
NodeGraph withFrame(NodeGraph graph, GraphFrame frame);
// The frame and the nodes and reroute points in it, moved by `dx` and `dy`.
NodeGraph withFrameMoved(NodeGraph graph, std::size_t frame, double dx, double dy);
NodeGraph withFrameReshaped(NodeGraph graph, std::size_t frame, std::pair<double, double> at, std::pair<double, double> size);
NodeGraph withFrameRenamed(NodeGraph graph, std::size_t frame, std::string title);
// The graph without the frame; its nodes stay where they are.
NodeGraph withoutFrame(NodeGraph graph, std::size_t frame);

// The wire into `to`, with a reroute point put at `point` before its via[`index`], or last.
NodeGraph withReroute(NodeGraph graph, const GraphEnd &to, std::size_t index, std::pair<double, double> point);
NodeGraph withRerouteMoved(NodeGraph graph, const GraphEnd &to, std::size_t index, std::pair<double, double> point);
NodeGraph withoutReroute(NodeGraph graph, const GraphEnd &to, std::size_t index);

// The graph with each of `nodes` bypassed or not; collapsed or not.
NodeGraph withNodesBypassed(NodeGraph graph, std::span<const std::string> nodes, bool bypass);
NodeGraph withNodesCollapsed(NodeGraph graph, std::span<const std::string> nodes, bool collapsed);
NodeGraph withInputShown(NodeGraph graph, const std::string &node, const std::string &input, bool shown);

// A node id not yet in the graph, from the type's last part: "random", "random2", ...
std::string freeNodeId(const NodeGraph &graph, std::string_view type);

// The graph inside the groups `path` names, outermost first; the graph itself for an empty path.
std::optional<NodeGraph> graphAt(const NodeGraph &root, std::span<const std::string> path);
// `root` with the graph inside the groups `path` names replaced by `inner`.
std::optional<NodeGraph> withGraphAt(NodeGraph root, std::span<const std::string> path, const NodeGraph &inner);

// The graph with the `nodes` moved into a new group `groupId`. Each wire into or out of them
// becomes a port of the group, through its Group input or Group output, so the graph gives what
// it gave before. Nothing when no node is named or `groupId` is taken.
std::optional<NodeGraph> groupedNodes(const NodeGraph &graph, std::span<const std::string> nodes, std::string_view groupId);

// The graph with `snippet`'s nodes and wires inside a new group `groupId` at `at`, with no ports.
// Nothing when the snippet is empty or `groupId` is taken.
std::optional<NodeGraph> withSnippet(NodeGraph graph, const NodeGraph &snippet, std::string_view groupId,
                                     std::pair<double, double> at);

// Whether the canvas hides the node's unwired outputs until asked.
bool foldsUnwiredOutputs(const GraphNode &node);

// The fields the node's card shows as rows of their own, in catalogue order.
std::vector<const FieldSpec *> cardFields(const GraphNode &node);

// Whether the node reads its input or field `name`: Calculate reads only what its operation uses.
bool readsInput(const GraphNode &node, std::string_view name);
// The name the Node panel gives input `name`: Calculate's operation names its inputs ("low", "high").
std::string_view inputLabel(const GraphNode &node, std::string_view name);

// Places every node without a canvas position: in columns by how far it is from the graph's
// inputs, top to bottom in graph order. Nodes with a position keep it.
NodeGraph laidOutGraph(NodeGraph graph);

// The KE3 karaoke presets that exist as graphs, `templateFile` naming the preset's template file,
// then examples of nodes no template can express, named by `example`.
struct NodeGraphPreset {
    std::string_view templateFile;
    std::string_view graph;
    std::string_view example;
};
std::span<const NodeGraphPreset> nodeGraphPresets();

// A graph name the Document's graphs don't use, from `base`: "base", "base 2", ...
std::u8string freeGraphName(const core::Document &document, std::u8string_view base);

// Each is one undo step on the graph Line, and refuses a name isGraphName refuses or another
// graph has.
std::expected<core::LineId, CommandRefusal> addGraph(EditSession &session, std::u8string_view name,
                                                     std::u8string_view style, const NodeGraph &graph,
                                                     std::string commandName = "New graph");
std::expected<void, CommandRefusal> editGraph(EditSession &session, core::LineId graphLine, const NodeGraph &graph);
std::expected<void, CommandRefusal> setGraphStyle(EditSession &session, core::LineId graphLine, std::u8string_view style);
// The graph's generated Lines take the new name too, so the next Apply still replaces them.
std::expected<void, CommandRefusal> renameGraph(EditSession &session, core::LineId graphLine, std::u8string_view name);
// Removes the graph Line and the Lines it generated.
std::expected<void, CommandRefusal> deleteGraph(EditSession &session, core::LineId graphLine);

}
