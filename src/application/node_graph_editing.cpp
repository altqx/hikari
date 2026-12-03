#include "hikari/application/node_graph_editing.h"

#include "hikari/application/node_math.h"
#include "hikari/application/node_tags.h"

#include <algorithm>
#include <functional>
#include <iterator>
#include <map>
#include <set>

namespace hikari::application {

namespace {

const GraphNode *nodeOf(const NodeGraph &graph, std::string_view id)
{
    const auto it = std::ranges::find(graph.nodes, id, &GraphNode::id);
    return it == graph.nodes.end() ? nullptr : &*it;
}

const PortSpec *portOf(const std::vector<PortSpec> &ports, std::string_view name)
{
    const auto it = std::ranges::find(ports, name, &PortSpec::name);
    return it == ports.end() ? nullptr : &*it;
}

const core::LineRecord *lineOf(const core::Document &document, core::LineId id)
{
    for (const core::LineRecord *line : document.lines())
        if (line->id == id)
            return line;
    return nullptr;
}

bool feeds(const GraphWire &wire, const GraphEnd &input)
{
    return wire.to.node == input.node && wire.to.port == input.port;
}

std::string narrow(std::u8string_view s)
{
    return std::string(s.begin(), s.end());
}

std::u8string wide(std::string_view s)
{
    return std::u8string(s.begin(), s.end());
}

bool namedGraph(const core::Document &document, std::u8string_view name, std::optional<core::LineId> except = {})
{
    return std::ranges::any_of(documentGraphs(document), [&](const DocumentGraph &g) {
        return g.name == name && g.line != except;
    });
}

std::expected<void, CommandRefusal> runOnGraphLine(EditSession &session, core::LineId graphLine, std::string name,
                                                   std::function<bool(core::Document &)> change)
{
    Command command;
    command.name = std::move(name);
    command.expectedRevision = session.revision();
    command.touches = {graphLine};
    command.apply = [&](core::Document &document) {
        const core::LineRecord *line = lineOf(document, graphLine);
        return line && graphNameOf(*line) && change(document);
    };
    return session.run(command);
}

constexpr double kColumn = 300, kGap = 28, kMargin = 40, kHeader = 32, kRow = 22;

std::size_t shownOutputs(const NodeGraph &graph, const GraphNode &node, const NodePorts &ports)
{
    if (!foldsUnwiredOutputs(node))
        return ports.outputs.size();
    const auto wired = std::ranges::count_if(ports.outputs, [&](const PortSpec &p) {
        return std::ranges::any_of(graph.wires, [&](const GraphWire &w) { return w.from.node == node.id && w.from.port == p.name; });
    });
    return static_cast<std::size_t>(wired);
}

double heightOf(const NodeGraph &graph, const GraphNode &node)
{
    const auto ports = nodePorts(node);
    std::size_t rows = cardFields(node).size() + (node.type == "lua.code" ? 1 : 0);
    if (ports) {
        const std::size_t outputs = shownOutputs(graph, node, *ports);
        const auto inputs = std::ranges::count_if(ports->inputs, [&](const PortSpec &p) {
            return readsInput(node, p.name) ||
                   std::ranges::any_of(graph.wires, [&](const GraphWire &w) { return w.to.node == node.id && w.to.port == p.name; });
        });
        rows += static_cast<std::size_t>(inputs) + outputs + (outputs < ports->outputs.size() ? 1 : 0);
    }
    return kHeader + kRow * static_cast<double>(std::max<std::size_t>(rows, 1));
}

}

std::optional<RefusedWire> wireRefusal(const NodeGraph &graph, const GraphWire &wire)
{
    const GraphNode *from = nodeOf(graph, wire.from.node), *to = nodeOf(graph, wire.to.node);
    if (!from || !to)
        return RefusedWire{WireRefusal::UnknownNode};
    if (from == to)
        return RefusedWire{WireRefusal::SameNode};
    const auto fromPorts = nodePorts(*from), toPorts = nodePorts(*to);
    if (!fromPorts || !toPorts)
        return RefusedWire{WireRefusal::UnknownNode};
    const PortSpec *out = portOf(fromPorts->outputs, wire.from.port);
    if (!out)
        return RefusedWire{WireRefusal::NotAnOutput};
    const PortSpec *in = portOf(toPorts->inputs, wire.to.port);
    if (!in)
        return RefusedWire{WireRefusal::NotAnInput};
    if (!portTypesConnect(out->type, in->type))
        return RefusedWire{WireRefusal::Types, out->type, in->type};
    std::set<std::string> reached;
    std::function<bool(const std::string &)> downstream = [&](const std::string &node) {
        if (node == wire.from.node)
            return true;
        if (!reached.insert(node).second)
            return false;
        return std::ranges::any_of(graph.wires, [&](const GraphWire &w) {
            return w.from.node == node && !feeds(w, wire.to) && downstream(w.to.node);
        });
    };
    if (downstream(wire.to.node))
        return RefusedWire{WireRefusal::Loop};
    return std::nullopt;
}

NodeGraph withWire(NodeGraph graph, const GraphWire &wire)
{
    std::erase_if(graph.wires, [&](const GraphWire &w) { return feeds(w, wire.to); });
    graph.wires.push_back(wire);
    return graph;
}

NodeGraph withoutNode(NodeGraph graph, std::string_view node)
{
    std::erase_if(graph.nodes, [&](const GraphNode &n) { return n.id == node; });
    std::erase_if(graph.wires, [&](const GraphWire &w) { return w.from.node == node || w.to.node == node; });
    return graph;
}

std::optional<NodeGraph> withNodeOnWire(NodeGraph graph, std::string_view node, const GraphWire &wire)
{
    const GraphNode *n = nodeOf(graph, node);
    if (!n || n->id == wire.from.node || n->id == wire.to.node)
        return std::nullopt;
    const auto wired = std::ranges::find_if(graph.wires, [&](const GraphWire &w) {
        return w.from.node == wire.from.node && w.from.port == wire.from.port && feeds(w, wire.to);
    });
    const auto ports = nodePorts(*n);
    if (wired == graph.wires.end() || !ports)
        return std::nullopt;
    const std::string id = n->id;
    graph.wires.erase(wired);
    for (const PortSpec &in : ports->inputs) {
        const GraphWire into{wire.from, {id, in.name}};
        if (std::ranges::any_of(graph.wires, [&](const GraphWire &w) { return feeds(w, into.to); }) ||
            wireRefusal(graph, into))
            continue;
        NodeGraph fed = withWire(graph, into);
        for (const PortSpec &out : ports->outputs) {
            const GraphWire onward{{id, out.name}, wire.to};
            if (!wireRefusal(fed, onward))
                return withWire(std::move(fed), onward);
        }
    }
    return std::nullopt;
}

NodeGraph withNodeDisconnected(NodeGraph graph, std::string_view node)
{
    std::erase_if(graph.wires, [&](const GraphWire &w) { return w.from.node == node || w.to.node == node; });
    return graph;
}

std::optional<NodeGraph> withNodeRenamed(NodeGraph graph, std::string_view from, std::string_view to)
{
    if (!isNodeId(to) || nodeOf(graph, to) || !nodeOf(graph, from))
        return std::nullopt;
    for (GraphNode &n : graph.nodes)
        if (n.id == from)
            n.id = std::string(to);
    for (GraphWire &w : graph.wires) {
        if (w.from.node == from)
            w.from.node = std::string(to);
        if (w.to.node == from)
            w.to.node = std::string(to);
    }
    return graph;
}

NodeGraph withFieldOnNodes(NodeGraph graph, std::span<const std::string> nodes, std::string_view field,
                           const std::optional<json::Json> &value)
{
    for (GraphNode &n : graph.nodes) {
        if (std::ranges::find(nodes, n.id) == nodes.end())
            continue;
        if (value)
            n.fields[field] = *value;
        else if (n.fields.isObject())
            std::erase_if(n.fields.asObject(), [&](const json::Json::Member &m) { return m.key == field; });
    }
    return graph;
}

NodeGraph copiedNodes(const NodeGraph &graph, std::span<const std::string> nodes)
{
    const auto chosen = [&](std::string_view id) { return std::ranges::find(nodes, id) != nodes.end(); };
    NodeGraph clip = laidOutGraph(graph);
    std::erase_if(clip.nodes, [&](const GraphNode &n) { return !chosen(n.id); });
    std::erase_if(clip.wires, [&](const GraphWire &w) { return !chosen(w.from.node) || !chosen(w.to.node); });
    std::vector<GraphFrame> frames;
    for (std::size_t f = 0; f < clip.frames.size(); ++f)
        if (std::ranges::any_of(nodesInFrame(clip, f), chosen))
            frames.push_back(clip.frames[f]);
    clip.frames = std::move(frames);
    return clip;
}

namespace {

std::string pastedId(const NodeGraph &graph, const std::string &id)
{
    if (!nodeOf(graph, id))
        return id;
    std::string base = id;
    if (const auto underscore = base.rfind('_'); underscore != std::string::npos && underscore + 1 < base.size()
        && std::ranges::all_of(base.substr(underscore + 1), [](char c) { return c >= '0' && c <= '9'; }))
        base.resize(underscore);
    for (int n = 2;; ++n)
        if (std::string next = base + "_" + std::to_string(n); !nodeOf(graph, next))
            return next;
}

}

PastedNodes withPasted(NodeGraph graph, const NodeGraph &clip, std::pair<double, double> at)
{
    double left = 0, top = 0;
    bool placed = false;
    for (const GraphNode &n : clip.nodes) {
        if (!n.at)
            continue;
        left = placed ? std::min(left, n.at->first) : n.at->first;
        top = placed ? std::min(top, n.at->second) : n.at->second;
        placed = true;
    }
    PastedNodes out;
    std::map<std::string, std::string, std::less<>> renamed;
    for (GraphNode n : clip.nodes) {
        const std::string id = pastedId(graph, n.id);
        renamed[n.id] = id;
        n.id = id;
        const auto [x, y] = n.at.value_or(std::pair(left, top));
        n.at = std::pair(at.first + x - left, at.second + y - top);
        out.ids.push_back(id);
        graph.nodes.push_back(std::move(n));
    }
    const auto shifted = [&](std::pair<double, double> p) { return std::pair(at.first + p.first - left, at.second + p.second - top); };
    for (GraphWire w : clip.wires) {
        const auto from = renamed.find(w.from.node), to = renamed.find(w.to.node);
        if (from == renamed.end() || to == renamed.end())
            continue;
        w.from.node = from->second;
        w.to.node = to->second;
        for (auto &point : w.via)
            point = shifted(point);
        graph.wires.push_back(std::move(w));
    }
    for (GraphFrame f : clip.frames) {
        f.at = shifted(f.at);
        graph.frames.push_back(std::move(f));
    }
    out.graph = std::move(graph);
    return out;
}

NodeGraph withNodesMoved(NodeGraph graph, std::span<const std::string> nodes, double dx, double dy)
{
    graph = laidOutGraph(std::move(graph));
    const auto moving = [&](std::string_view id) { return std::ranges::find(nodes, id) != nodes.end(); };
    for (GraphNode &n : graph.nodes)
        if (n.at && moving(n.id))
            n.at = std::pair(n.at->first + dx, n.at->second + dy);
    for (GraphWire &w : graph.wires)
        if (moving(w.from.node) && moving(w.to.node))
            for (auto &[x, y] : w.via) {
                x += dx;
                y += dy;
            }
    return graph;
}

namespace {

bool inFrame(const GraphFrame &frame, std::pair<double, double> p)
{
    return p.first >= frame.at.first && p.first < frame.at.first + frame.size.first && p.second >= frame.at.second
           && p.second < frame.at.second + frame.size.second;
}

GraphWire *wireInto(NodeGraph &graph, const GraphEnd &to)
{
    const auto it = std::ranges::find_if(graph.wires, [&](const GraphWire &w) { return w.to.node == to.node && w.to.port == to.port; });
    return it == graph.wires.end() ? nullptr : &*it;
}

}

std::vector<std::string> nodesInFrame(const NodeGraph &graph, std::size_t frame)
{
    std::vector<std::string> out;
    if (frame >= graph.frames.size())
        return out;
    for (const GraphNode &n : graph.nodes)
        if (n.at && inFrame(graph.frames[frame], *n.at))
            out.push_back(n.id);
    return out;
}

NodeGraph withFrame(NodeGraph graph, GraphFrame frame)
{
    graph.frames.push_back(std::move(frame));
    return graph;
}

NodeGraph withFrameMoved(NodeGraph graph, std::size_t frame, double dx, double dy)
{
    if (frame >= graph.frames.size())
        return graph;
    graph = laidOutGraph(std::move(graph));
    GraphFrame &f = graph.frames[frame];
    for (GraphNode &n : graph.nodes)
        if (n.at && inFrame(f, *n.at))
            n.at = std::pair(n.at->first + dx, n.at->second + dy);
    for (GraphWire &w : graph.wires)
        for (auto &point : w.via)
            if (inFrame(f, point))
                point = std::pair(point.first + dx, point.second + dy);
    f.at = std::pair(f.at.first + dx, f.at.second + dy);
    return graph;
}

NodeGraph withFrameReshaped(NodeGraph graph, std::size_t frame, std::pair<double, double> at, std::pair<double, double> size)
{
    if (frame < graph.frames.size()) {
        graph.frames[frame].at = at;
        graph.frames[frame].size = size;
    }
    return graph;
}

NodeGraph withFrameRenamed(NodeGraph graph, std::size_t frame, std::string title)
{
    if (frame < graph.frames.size())
        graph.frames[frame].title = std::move(title);
    return graph;
}

NodeGraph withoutFrame(NodeGraph graph, std::size_t frame)
{
    if (frame < graph.frames.size())
        graph.frames.erase(graph.frames.begin() + std::ptrdiff_t(frame));
    return graph;
}

NodeGraph withReroute(NodeGraph graph, const GraphEnd &to, std::size_t index, std::pair<double, double> point)
{
    if (GraphWire *w = wireInto(graph, to))
        w->via.insert(w->via.begin() + std::ptrdiff_t(std::min(index, w->via.size())), point);
    return graph;
}

NodeGraph withRerouteMoved(NodeGraph graph, const GraphEnd &to, std::size_t index, std::pair<double, double> point)
{
    if (GraphWire *w = wireInto(graph, to); w && index < w->via.size())
        w->via[index] = point;
    return graph;
}

NodeGraph withoutReroute(NodeGraph graph, const GraphEnd &to, std::size_t index)
{
    if (GraphWire *w = wireInto(graph, to); w && index < w->via.size())
        w->via.erase(w->via.begin() + std::ptrdiff_t(index));
    return graph;
}

NodeGraph withNodesBypassed(NodeGraph graph, std::span<const std::string> nodes, bool bypass)
{
    for (GraphNode &n : graph.nodes)
        if (std::ranges::find(nodes, n.id) != nodes.end())
            n.bypass = bypass;
    return graph;
}

NodeGraph withInputShown(NodeGraph graph, const std::string &node, const std::string &input, bool shown)
{
    for (GraphNode &n : graph.nodes) {
        if (n.id != node)
            continue;
        std::erase(n.shown, input);
        if (shown)
            n.shown.push_back(input);
    }
    return graph;
}

NodeGraph withNodesCollapsed(NodeGraph graph, std::span<const std::string> nodes, bool collapsed)
{
    for (GraphNode &n : graph.nodes)
        if (std::ranges::find(nodes, n.id) != nodes.end())
            n.collapsed = collapsed;
    return graph;
}

std::string freeNodeId(const NodeGraph &graph, std::string_view type)
{
    const auto dot = type.rfind('.');
    std::string base(dot == std::string_view::npos ? type : type.substr(dot + 1));
    std::erase_if(base, [](char c) { return !isNodeId(std::string_view(&c, 1)); });
    if (base.empty())
        base = "node";
    if (!nodeOf(graph, base))
        return base;
    for (int n = 2;; ++n)
        if (std::string id = base + std::to_string(n); !nodeOf(graph, id))
            return id;
}

namespace {

std::optional<NodeGraph> innerOf(const GraphNode &group)
{
    if (group.type != "groups.group")
        return std::nullopt;
    json::Json whole = nodeField(group, "graph");
    if (!whole.isObject())
        return std::nullopt;
    whole["format"] = json::Json(kNodeGraphFormat);
    auto inner = graphFromJson(whole);
    return inner ? std::optional(std::move(*inner)) : std::nullopt;
}

void setInner(GraphNode &group, const NodeGraph &inner)
{
    const json::Json whole = graphJson(inner);
    json::Json fields = json::Json::object({{"nodes", *whole.find("nodes")}, {"wires", *whole.find("wires")}});
    if (const json::Json *frames = whole.find("frames"))
        fields["frames"] = *frames;
    group.fields["graph"] = std::move(fields);
}

GraphNode *nodeIn(NodeGraph &graph, std::string_view id)
{
    const auto it = std::ranges::find(graph.nodes, id, &GraphNode::id);
    return it == graph.nodes.end() ? nullptr : &*it;
}

std::string freePortName(const json::Json &ports, std::string base)
{
    const auto taken = [&](const std::string &name) {
        return std::ranges::any_of(ports.asArray(), [&](const json::Json &p) { return p.find("name")->asString() == name; });
    };
    if (!taken(base))
        return base;
    for (int n = 2;; ++n)
        if (std::string name = base + std::to_string(n); !taken(name))
            return name;
}

}

std::optional<NodeGraph> graphAt(const NodeGraph &root, std::span<const std::string> path)
{
    std::optional<NodeGraph> at = root;
    for (const std::string &group : path) {
        const GraphNode *node = at ? nodeOf(*at, group) : nullptr;
        at = node ? innerOf(*node) : std::nullopt;
    }
    return at;
}

std::optional<NodeGraph> withGraphAt(NodeGraph root, std::span<const std::string> path, const NodeGraph &inner)
{
    if (path.empty())
        return inner;
    GraphNode *group = nodeIn(root, path.front());
    const std::optional<NodeGraph> below = group ? innerOf(*group) : std::nullopt;
    const auto replaced = below ? withGraphAt(*below, path.subspan(1), inner) : std::nullopt;
    if (!replaced)
        return std::nullopt;
    setInner(*group, *replaced);
    return root;
}

std::optional<NodeGraph> groupedNodes(const NodeGraph &graph, std::span<const std::string> nodes, std::string_view groupId)
{
    const std::set<std::string> chosen(nodes.begin(), nodes.end());
    if (chosen.empty() || !isNodeId(groupId) || (nodeOf(graph, groupId) && !chosen.contains(std::string(groupId))))
        return std::nullopt;
    for (const std::string &id : chosen)
        if (!nodeOf(graph, id))
            return std::nullopt;

    NodeGraph inner, outer;
    outer.format = graph.format;
    outer.seed = graph.seed;
    outer.allStyles = graph.allStyles;
    outer.target = graph.target;
    outer.frames = graph.frames;
    double left = 0, right = 0, top = 0, sumX = 0, sumY = 0;
    bool first = true;
    for (const GraphNode &n : graph.nodes) {
        if (!chosen.contains(n.id)) {
            outer.nodes.push_back(n);
            continue;
        }
        inner.nodes.push_back(n);
        const auto [x, y] = n.at.value_or(std::pair(0.0, 0.0));
        left = first ? x : std::min(left, x);
        right = first ? x : std::max(right, x);
        top = first ? y : std::min(top, y);
        sumX += x;
        sumY += y;
        first = false;
    }
    const std::string inId = freeNodeId(inner, "in"), outId = freeNodeId(inner, "out");
    GraphNode in{inId, "groups.input"}, out{outId, "groups.output"};
    in.fields["ports"] = json::Json::array();
    out.fields["ports"] = json::Json::array();
    in.at = std::pair(left - kColumn, top);
    out.at = std::pair(right + kColumn, top);

    std::map<std::pair<std::string, std::string>, std::string> inputFor, outputFor;
    const auto typeOf = [&](const GraphEnd &output) {
        const GraphNode *n = nodeOf(graph, output.node);
        if (!n)
            return PortType::Number;
        const auto ports = nodePorts(*n);
        const PortSpec *p = ports ? portOf(ports->outputs, output.port) : nullptr;
        return p ? p->type : PortType::Number;
    };
    const auto addPort = [&](GraphNode &io, const GraphEnd &source, std::string base) {
        const std::string name = freePortName(io.fields["ports"], std::move(base));
        io.fields["ports"].push(json::Json::object({{"name", json::Json(name)},
                                                    {"type", json::Json(portTypeName(typeOf(source)))}}));
        return name;
    };
    std::vector<GraphWire> outerWires;
    for (const GraphWire &w : graph.wires) {
        const bool fromIn = chosen.contains(w.from.node), toIn = chosen.contains(w.to.node);
        if (fromIn && toIn) {
            inner.wires.push_back(w);
        } else if (toIn) {
            auto [it, added] = inputFor.try_emplace({w.from.node, w.from.port});
            if (added) {
                it->second = addPort(in, w.from, w.to.port);
                outerWires.push_back({w.from, {std::string(groupId), it->second}});
            }
            inner.wires.push_back({{inId, it->second}, w.to});
        } else if (fromIn) {
            auto [it, added] = outputFor.try_emplace({w.from.node, w.from.port});
            if (added) {
                it->second = addPort(out, w.from, w.from.port);
                inner.wires.push_back({w.from, {outId, it->second}});
            }
            outerWires.push_back({{std::string(groupId), it->second}, w.to});
        } else {
            outer.wires.push_back(w);
        }
    }
    inner.nodes.push_back(std::move(in));
    inner.nodes.push_back(std::move(out));
    GraphNode group{std::string(groupId), "groups.group"};
    const double count = static_cast<double>(chosen.size());
    group.at = std::pair(sumX / count, sumY / count);
    setInner(group, inner);
    outer.nodes.push_back(std::move(group));
    std::ranges::move(outerWires, std::back_inserter(outer.wires));
    return outer;
}

std::optional<NodeGraph> withSnippet(NodeGraph graph, const NodeGraph &snippet, std::string_view groupId,
                                     std::pair<double, double> at)
{
    if (snippet.nodes.empty() || !isNodeId(groupId) || nodeOf(graph, groupId))
        return std::nullopt;
    NodeGraph inner = laidOutGraph(snippet);
    double left = 0, right = 0, top = 0;
    bool first = true;
    for (const GraphNode &n : inner.nodes) {
        const auto [x, y] = n.at.value_or(std::pair(0.0, 0.0));
        left = first ? x : std::min(left, x);
        right = first ? x : std::max(right, x);
        top = first ? y : std::min(top, y);
        first = false;
    }
    GraphNode in{freeNodeId(inner, "in"), "groups.input"}, out{freeNodeId(inner, "out"), "groups.output"};
    in.fields["ports"] = json::Json::array();
    out.fields["ports"] = json::Json::array();
    in.at = std::pair(left - kColumn, top);
    out.at = std::pair(right + kColumn, top);
    inner.nodes.push_back(std::move(in));
    inner.nodes.push_back(std::move(out));
    GraphNode group{std::string(groupId), "groups.group"};
    group.at = at;
    setInner(group, inner);
    graph.nodes.push_back(std::move(group));
    return graph;
}

bool foldsUnwiredOutputs(const GraphNode &node)
{
    return node.type == "units.info";
}

std::vector<const FieldSpec *> cardFields(const GraphNode &node)
{
    std::vector<const FieldSpec *> shown;
    const NodeSpec *spec = nodeSpec(node.type);
    if (!spec)
        return shown;
    const auto ports = nodePorts(node);
    for (const FieldSpec &f : spec->fields) {
        const bool isPort = ports && std::ranges::any_of(ports->inputs, [&](const PortSpec &p) { return p.name == f.name; });
        const bool inTitle = (node.type == "lua.code" && f.name == "code") || (node.type == "tags.tag" && f.name == "tag");
        if (!isPort && !inTitle && f.kind != FieldKind::Graph && f.kind != FieldKind::Ports && readsInput(node, f.name))
            shown.push_back(&f);
    }
    return shown;
}

namespace {

const node_math::Operation *calculation(const GraphNode &node)
{
    if (node.type != "math.calculate")
        return nullptr;
    const json::Json op = nodeField(node, "op");
    return node_math::operation(op.isString() ? op.asString() : std::string());
}

}

bool readsInput(const GraphNode &node, std::string_view name)
{
    if (node.type == "tags.tag") {
        if (name == "tag" || name == "before")
            return true;
        const json::Json tag = nodeField(node, "tag");
        const TagSpec *spec = tag.isString() ? nodeTagSpec(tag.asString()) : nullptr;
        if (!spec)
            return false;
        using enum TagValueKind;
        switch (spec->kind) {
        case Number:
        case Integer:
            return name == "value";
        case Alpha:
            return name == "alpha";
        case Colour:
            return name == "colour";
        case Point:
            return name == "point";
        case Clip:
            return name == "point" || name == "point2" || name == "drawing";
        case Font:
        case Style:
        case Raw:
            return name == "text";
        case Fade7:
            return name == "fade";
        }
        return false;
    }
    const NodeSpec *spec = nodeSpec(node.type);
    const FieldSpec *f = spec ? fieldSpec(*spec, name) : nullptr;
    if (!f || !f->shownWhen)
        return true;
    const json::Json value = nodeField(node, f->shownWhen->field);
    return std::ranges::any_of(f->shownWhen->values, [&](const json::Json &v) {
        return v.isNumber() && value.isNumber() ? v.asNumber() == value.asNumber() : v == value;
    });
}

std::string_view inputLabel(const GraphNode &node, std::string_view name)
{
    const node_math::Operation *operation = calculation(node);
    if (!operation)
        return name;
    const auto it = std::ranges::find(operation->inputs, name, &node_math::OperationInput::port);
    return it == operation->inputs.end() ? name : it->label;
}

NodeGraph laidOutGraph(NodeGraph graph)
{
    std::map<std::string, int> depth;
    std::function<int(const std::string &, int)> depthOf = [&](const std::string &id, int guard) {
        if (const auto known = depth.find(id); known != depth.end())
            return known->second;
        int d = 0;
        if (guard < static_cast<int>(graph.nodes.size()))
            for (const GraphWire &w : graph.wires)
                if (w.to.node == id && nodeOf(graph, w.from.node))
                    d = std::max(d, depthOf(w.from.node, guard + 1) + 1);
        depth[id] = d;
        return d;
    };
    std::map<int, double> bottom;
    for (GraphNode &node : graph.nodes) {
        const int column = depthOf(node.id, 0);
        if (node.at)
            continue;
        double &y = bottom.try_emplace(column, kMargin).first->second;
        node.at = std::pair(kMargin + kColumn * column, y);
        y += heightOf(graph, node) + kGap;
    }
    return graph;
}

std::u8string freeGraphName(const core::Document &document, std::u8string_view base)
{
    std::u8string name(base);
    for (int n = 2; !isGraphName(name) || namedGraph(document, name); ++n) {
        if (!isGraphName(base))
            base = u8"graph";
        name = std::u8string(base) + u8" " + wide(std::to_string(n));
    }
    return name;
}

std::expected<core::LineId, CommandRefusal> addGraph(EditSession &session, std::u8string_view name,
                                                     std::u8string_view style, const NodeGraph &graph,
                                                     std::string commandName)
{
    if (!isGraphName(name) || namedGraph(session.document(), name))
        return std::unexpected(CommandRefusal::Invalid);
    std::optional<core::LineId> added;
    Command command;
    command.name = std::move(commandName);
    command.expectedRevision = session.revision();
    command.apply = [&](core::Document &document) {
        const std::vector<DocumentGraph> graphs = documentGraphs(document);
        const std::vector<const core::LineRecord *> lines = document.lines();
        core::LineRecord line = graphLine(name, style, graph);
        if (!graphs.empty())
            added = document.insertLineAfter(graphs.back().line, std::move(line));
        else if (!lines.empty())
            added = document.insertLineBefore(lines.front()->id, std::move(line));
        else
            added = document.appendLine(std::move(line));
        return added.has_value();
    };
    if (auto ran = session.run(command); !ran)
        return std::unexpected(ran.error());
    return *added;
}

std::expected<void, CommandRefusal> editGraph(EditSession &session, core::LineId graphLine, const NodeGraph &graph)
{
    const std::u8string text = wide(graphText(graph));
    return runOnGraphLine(session, graphLine, "Edit graph", [&](core::Document &document) {
        return lineOf(document, graphLine)->text == text || document.setLineText(graphLine, text);
    });
}

std::expected<void, CommandRefusal> setGraphStyle(EditSession &session, core::LineId graphLine, std::u8string_view style)
{
    return runOnGraphLine(session, graphLine, "Edit graph", [&](core::Document &document) {
        return document.editLine(graphLine, [&](core::LineRecord &line) { line.style = std::u8string(style); });
    });
}

std::expected<void, CommandRefusal> renameGraph(EditSession &session, core::LineId graphLine, std::u8string_view name)
{
    if (!isGraphName(name) || namedGraph(session.document(), name, graphLine))
        return std::unexpected(CommandRefusal::Invalid);
    return runOnGraphLine(session, graphLine, "Rename graph", [&](core::Document &document) {
        const std::u8string old = *graphNameOf(*lineOf(document, graphLine));
        std::vector<core::LineId> generated;
        for (const core::LineRecord *line : document.lines())
            if (isGeneratedBy(*line, old))
                generated.push_back(line->id);
        bool done = document.editLine(graphLine, [&](core::LineRecord &line) { line.effect = u8"graph " + std::u8string(name); });
        for (core::LineId id : generated)
            done = done && document.editLine(id, [&](core::LineRecord &line) { line.effect = generatedEffect(name); });
        return done;
    });
}

std::expected<void, CommandRefusal> deleteGraph(EditSession &session, core::LineId graphLine)
{
    return runOnGraphLine(session, graphLine, "Delete graph", [&](core::Document &document) {
        const std::u8string name = *graphNameOf(*lineOf(document, graphLine));
        document.removeLinesIf([&](const core::LineRecord &line) {
            return line.id == graphLine || isGeneratedBy(line, name);
        });
        return true;
    });
}

}
