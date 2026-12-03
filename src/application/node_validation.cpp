#include "hikari/application/node_graph.h"
#include "hikari/application/node_tags.h"

#include <algorithm>
#include <charconv>
#include <cmath>
#include <functional>
#include <map>
#include <set>

namespace hikari::application {

using json::Json;

bool isNodeId(std::string_view id)
{
    return !id.empty() && std::ranges::all_of(id, [](char c) {
        return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') || c == '_' || c == '-';
    });
}

namespace {

bool isColour(const Json &value)
{
    if (!value.isString() || value.asString().size() != 7 || value.asString()[0] != '#')
        return false;
    return std::ranges::all_of(value.asString().substr(1), [](char c) {
        return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F');
    });
}

bool isInteger(const Json &value)
{
    return value.isInt() || (value.isNumber() && std::isfinite(value.asNumber()) &&
                             value.asNumber() == std::floor(value.asNumber()));
}

std::optional<std::string> fieldProblem(const FieldSpec &f, const Json &value)
{
    if (value.isNull() && f.fallback.isNull() && (f.kind == FieldKind::Time || f.kind == FieldKind::Number))
        return std::nullopt;
    const auto ranged = [&](double v) -> std::optional<std::string> {
        if (!std::isfinite(v))
            return "is not a finite number";
        if (f.minimum && v < *f.minimum)
            return "is below its minimum";
        if (f.maximum && v > *f.maximum)
            return "is above its maximum";
        return std::nullopt;
    };
    switch (f.kind) {
    case FieldKind::Number:
    case FieldKind::Time:
        if (!value.isNumber())
            return "is not a number";
        return ranged(value.asNumber());
    case FieldKind::Integer:
        if (!isInteger(value))
            return "is not a whole number";
        return ranged(value.asNumber());
    case FieldKind::Alpha:
        if (!isInteger(value) || value.asNumber() < 0 || value.asNumber() > 255)
            return "is not an alpha from 0 to 255";
        return std::nullopt;
    case FieldKind::Text:
        return value.isString() ? std::nullopt : std::optional<std::string>("is not text");
    case FieldKind::Bool:
        return value.isBool() ? std::nullopt : std::optional<std::string>("is not true or false");
    case FieldKind::Colour:
        return isColour(value) ? std::nullopt : std::optional<std::string>("is not a colour as #RRGGBB");
    case FieldKind::Point:
        if (!value.isArray() || value.asArray().size() != 2 || !value.asArray()[0].isNumber() ||
            !value.asArray()[1].isNumber())
            return "is not a point as [x, y]";
        return std::nullopt;
    case FieldKind::Choice:
        if (!value.isString() || std::ranges::find(f.choices, value.asString()) == f.choices.end())
            return "is not one of its choices";
        return std::nullopt;
    case FieldKind::List:
    case FieldKind::Ports:
        return value.isArray() ? std::nullopt : std::optional<std::string>("is not a list");
    case FieldKind::Graph:
        return value.isObject() ? std::nullopt : std::optional<std::string>("is not a graph object");
    }
    return std::nullopt;
}

std::optional<std::string> listProblem(const GraphNode &node)
{
    if (node.type == "colours.gradient") {
        const Json stops = nodeField(node, "colours");
        if (stops.asArray().empty())
            return "has no colour";
        for (const Json &stop : stops.asArray())
            if (!isColour(stop))
                return "holds a value that is not a colour as #RRGGBB";
        return std::nullopt;
    }
    if (node.type == "tags.tag") {
        if (const Json *fade = node.fields.find("fade"))
            return nodeTagValueProblem(*nodeTagSpec("fade"), *fade);
        return std::nullopt;
    }
    if (node.type == "tags.tags") {
        const Json rows = nodeField(node, "tags");
        for (const Json &row : rows.asArray()) {
            if (!row.isObject())
                return "holds a row that is not an object";
            for (const Json::Member &m : row.asObject())
                if (m.key != "tag" && m.key != "value" && m.key != "input")
                    return "has an unknown key \"" + m.key + "\"";
            const Json *tag = row.find("tag");
            if (!tag || !tag->isString())
                return "holds a row without a tag";
            const TagSpec *spec = nodeTagSpec(tag->asString());
            if (!spec)
                return "holds an unknown tag \"" + tag->asString() + "\"";
            if (const Json *asInput = row.find("input"); asInput && !asInput->isBool())
                return "has an input flag that is not true or false";
            const Json *val = row.find("value");
            if (!val) {
                const Json *asInput = row.find("input");
                if (asInput && asInput->isBool() && asInput->asBool())
                    continue;
                return "holds a row without a value";
            }
            if (auto why = nodeTagValueProblem(*spec, *val))
                return tag->asString() + " " + *why;
        }
        return std::nullopt;
    }
    if (node.type != "values.choose")
        return std::nullopt;
    const Json values = nodeField(node, "values");
    const Json type = nodeField(node, "type");
    if (values.asArray().empty())
        return "has no value";
    for (const Json &v : values.asArray()) {
        const std::string &t = type.isString() ? type.asString() : std::string();
        const bool ok = t == "text"     ? v.isString()
                        : t == "colour" ? isColour(v)
                        : t == "alpha"  ? isInteger(v) && v.asNumber() >= 0 && v.asNumber() <= 255
                                        : v.isNumber() && std::isfinite(v.asNumber());
        if (!ok)
            return "holds a value that is not of its type";
    }
    return std::nullopt;
}

constexpr std::string_view kLoopNodes[] = {"units.repeat", "units.frames", "units.clip_gradient", "units.array",
                                           "units.particles", "units.highlights", "units.inline_fx"};

bool isLoopNode(std::string_view type)
{
    return std::ranges::find(kLoopNodes, type) != std::end(kLoopNodes);
}

bool needsUnits(std::string_view type)
{
    return isLoopNode(type) || type == "text.join" || type == "output.build" || type == "output.emit";
}

int sourceStage(const GraphNode &node, std::string_view port)
{
    return node.type == "output.build" && port == "units" ? 1 : 0;
}

int targetStage(const GraphNode &node, std::string_view port)
{
    return node.type == "output.build" && port != "units" ? 1 : 0;
}
constexpr std::string_view kLuaTypes[] = {"Number", "Text", "Colour", "Alpha", "Time", "Point", "Bool", "Tags"};

struct Level {
    std::vector<GraphProblem> &problems;

    void add(std::string node, std::string port, std::string message)
    {
        problems.push_back({std::move(node), std::move(port), std::move(message)});
    }

    void check(const NodeGraph &graph, const std::string &prefix, bool inGroup)
    {
        std::map<std::string, const GraphNode *> byId;
        std::map<std::string, NodePorts> ports;
        int inputs = 0, outputs = 0;
        for (const GraphNode &node : graph.nodes) {
            const std::string id = prefix + node.id;
            if (!isNodeId(node.id)) {
                add(id, {}, "has an id that is not letters, digits, '_' and '-'");
                continue;
            }
            if (!byId.emplace(node.id, &node).second) {
                add(id, {}, "has an id another node has");
                continue;
            }
            if (node.bypass) {
                if (auto resolved = nodePorts(node))
                    ports.emplace(node.id, std::move(*resolved));
                continue;
            }
            const NodeSpec *spec = nodeSpec(node.type);
            if (!spec) {
                add(id, {}, pluginNodeProblem(node.type).value_or("has the unknown type \"" + node.type + "\""));
                continue;
            }
            bool fieldsOk = true;
            for (const Json::Member &m : node.fields.asObject()) {
                const FieldSpec *f = fieldSpec(*spec, m.key);
                if (!f && pluginOfNodeType(node.type))
                    continue;
                if (!f) {
                    add(id, m.key, "is not a field of " + spec->id);
                    fieldsOk = false;
                } else if (auto why = fieldProblem(*f, m.value)) {
                    add(id, m.key, *why);
                    fieldsOk = false;
                }
            }
            if (!fieldsOk)
                continue;
            if (auto why = listProblem(node))
                add(id,
                    node.type == "values.choose" ? "values"
                    : node.type == "tags.tag"    ? "fade"
                    : node.type == "tags.tags"   ? "tags"
                                                 : "colours",
                    *why);
            if (node.type == "groups.input" || node.type == "groups.output") {
                if (!inGroup)
                    add(id, {}, "belongs inside a group");
                if ((node.type == "groups.input" ? ++inputs : ++outputs) > 1)
                    add(id, {}, "is a second " + spec->id + " in one group");
            }
            if (node.type == "lua.code" && nodeField(node, "code").asString().empty())
                add(id, "code", "is empty");
            if (node.type == "tags.move" && nodeField(node, "mode") == Json("pieces")) {
                const Json expr = nodeField(node, "path_expression");
                const bool hasExpr = expr.isString() &&
                                     expr.asString().find_first_not_of(" \t\r\n") != std::string::npos;
                if (!hasExpr) {
                    const Json path = nodeField(node, "path");
                    if (auto parsed = parseMovePath(path.isString() ? std::string_view(path.asString()) : std::string_view{});
                        !parsed)
                        add(id, "path", parsed.error());
                }
            }
            auto resolved = nodePorts(node);
            if (!resolved) {
                GraphProblem p = resolved.error();
                p.node = prefix + p.node;
                problems.push_back(std::move(p));
                continue;
            }
            if (node.type == "lua.code")
                for (const auto &list : {resolved->inputs, resolved->outputs})
                    for (const PortSpec &p : list)
                        if (std::ranges::find(kLuaTypes, portTypeName(p.type)) == std::end(kLuaTypes))
                            add(id, p.name, "is of a type Lua cannot take");
            if (node.type == "groups.group") {
                const std::size_t before = problems.size();
                Json inner = nodeField(node, "graph");
                Json whole = Json::object({{"format", Json(kNodeGraphFormat)}});
                for (const Json::Member &m : inner.asObject())
                    whole[m.key] = m.value;
                auto graphInside = graphFromJson(whole);
                if (!graphInside) {
                    GraphProblem p = graphInside.error();
                    p.node = p.node.empty() ? id : id + "/" + p.node;
                    problems.push_back(std::move(p));
                } else {
                    check(*graphInside, id + "/", true);
                }
                if (problems.size() != before)
                    continue;
            }
            ports.emplace(node.id, std::move(*resolved));
        }

        std::set<std::pair<std::string, std::string>> fed;
        for (const GraphWire &w : graph.wires) {
            const std::string to = prefix + w.to.node;
            const auto fromNode = ports.find(w.from.node);
            const auto toNode = ports.find(w.to.node);
            if (!byId.contains(w.from.node)) {
                add(to, w.to.port, "is wired from the unknown node \"" + prefix + w.from.node + "\"");
                continue;
            }
            if (!byId.contains(w.to.node)) {
                add(prefix + w.from.node, w.from.port, "is wired to the unknown node \"" + to + "\"");
                continue;
            }
            if (fromNode == ports.end() || toNode == ports.end()) {
                fed.emplace(w.to.node, w.to.port);
                continue;
            }
            const auto out = std::ranges::find(fromNode->second.outputs, w.from.port, &PortSpec::name);
            const auto in = std::ranges::find(toNode->second.inputs, w.to.port, &PortSpec::name);
            if (out == fromNode->second.outputs.end()) {
                add(prefix + w.from.node, w.from.port, "is not an output");
                continue;
            }
            if (in == toNode->second.inputs.end()) {
                add(to, w.to.port, "is not an input");
                continue;
            }
            if (!fed.emplace(w.to.node, w.to.port).second)
                add(to, w.to.port, "has a second wire");
            if (!portTypesConnect(out->type, in->type))
                add(to, w.to.port,
                    "takes " + std::string(portTypeName(in->type)) + ", not " + std::string(portTypeName(out->type)));
        }
        for (const GraphNode &node : graph.nodes) {
            if (node.bypass)
                continue;
            if (needsUnits(node.type) && ports.contains(node.id) && !fed.contains({node.id, "units"}))
                add(prefix + node.id, "units", "needs units wired in");
            if (node.type == "units.array" && ports.contains(node.id) && nodeField(node, "shape") == Json("path") &&
                !fed.contains({node.id, "path"}))
                add(prefix + node.id, "path", "needs a drawing wired in for a path");
        }
    }
};

bool isDomainNode(const GraphNode &node)
{
    return node.type == "units.for_each" || isLoopNode(node.type);
}

struct Flow {
    const NodeGraph &graph;
    std::vector<GraphProblem> &problems;
    std::map<std::string, const GraphNode *> byId;

    std::optional<GraphEnd> feeding(const std::string &node, std::string_view port) const
    {
        for (const GraphWire &w : graph.wires)
            if (w.to.node == node && w.to.port == port)
                return w.from;
        return std::nullopt;
    }

    std::set<std::string> chainFrom(const std::string &node) const
    {
        std::set<std::string> chain, seen;
        bool collapsed = false;
        for (std::optional<GraphEnd> at = feeding(node, "units"); at && seen.insert(at->node).second;
             at = feeding(at->node, "units")) {
            const GraphNode *src = byId.at(at->node);
            if (src->type == "output.build") {
                if (nodeField(*src, "per") != Json("unit"))
                    break;
                collapsed = true;
                continue;
            }
            if (!collapsed || src->type == "units.for_each")
                chain.insert(at->node);
        }
        return chain;
    }

    bool cycles()
    {
        using Vertex = std::pair<std::string, int>;
        std::map<Vertex, int> state;
        std::function<bool(const Vertex &)> visit = [&](const Vertex &v) {
            int &s = state[v];
            if (s == 1) {
                problems.push_back({v.first, {}, "is wired into a loop"});
                return true;
            }
            if (s == 2)
                return false;
            s = 1;
            const GraphNode *node = byId.at(v.first);
            if (v.second == 1 && node->type == "output.build" && visit({v.first, 0}))
                return true;
            for (const GraphWire &w : graph.wires) {
                if (w.to.node != v.first || targetStage(*node, w.to.port) != v.second)
                    continue;
                const GraphNode *from = byId.at(w.from.node);
                if (visit({w.from.node, sourceStage(*from, w.from.port)}))
                    return true;
            }
            state[v] = 2;
            return false;
        };
        for (const GraphNode &node : graph.nodes) {
            if (visit({node.id, 0}))
                return true;
            if (node.type == "output.build" && visit({node.id, 1}))
                return true;
        }
        return false;
    }

    void reads(const std::string &consumer, std::string_view port, const std::set<std::string> &domain,
               std::set<std::pair<std::string, std::string>> &seen)
    {
        const auto from = feeding(consumer, port);
        if (!from || from->port == "units" || !seen.emplace(consumer, std::string(port)).second)
            return;
        const GraphNode *source = byId.at(from->node);
        if (isDomainNode(*source) || source->type == "output.build") {
            if (!domain.contains(source->id))
                problems.push_back({consumer, std::string(port),
                                    "reads " + source->id + "." + from->port + " outside its units"});
            return;
        }
        if (source->type == "text.join")
            return;
        if (auto ports = nodePorts(*source))
            for (const PortSpec &in : ports->inputs)
                reads(source->id, in.name, domain, seen);
    }

    void scopes()
    {
        for (const GraphNode &node : graph.nodes) {
            const bool own = node.type == "output.emit" || node.type == "output.build" || node.type == "text.join";
            if (!own && !isLoopNode(node.type))
                continue;
            std::set<std::string> domain = chainFrom(node.id);
            if (node.type == "output.build")
                domain.insert(node.id);
            const auto ports = nodePorts(node);
            std::set<std::pair<std::string, std::string>> seen;
            for (const PortSpec &in : ports->inputs)
                if (in.name != "units")
                    reads(node.id, in.name, domain, seen);
        }
    }
};

}

bool isLuaNode(const GraphNode &node)
{
    if (node.type == "lua.code")
        return true;
    if (node.type != "tags.move" || nodeField(node, "mode") != Json("pieces"))
        return false;
    const Json expr = nodeField(node, "path_expression");
    return expr.isString() && expr.asString().find_first_not_of(" \t\r\n") != std::string::npos;
}

std::expected<std::vector<std::pair<double, double>>, std::string> parseMovePath(std::string_view text)
{
    auto trim = [](std::string_view s) {
        while (!s.empty() && (s.front() == ' ' || s.front() == '\t' || s.front() == '\r' || s.front() == '\n'))
            s.remove_prefix(1);
        while (!s.empty() && (s.back() == ' ' || s.back() == '\t' || s.back() == '\r' || s.back() == '\n'))
            s.remove_suffix(1);
        return s;
    };
    text = trim(text);
    if (text.empty())
        return std::unexpected("needs at least two points as x1, y1, x2, y2…");
    std::vector<double> values;
    for (std::size_t pos = 0;;) {
        const std::size_t comma = text.find(',', pos);
        const std::string_view token = trim(text.substr(pos, comma == std::string_view::npos ? comma : comma - pos));
        if (token.empty())
            return std::unexpected("has an empty coordinate in the path");
        std::string_view num = token;
        if (num.starts_with('+'))
            num.remove_prefix(1);
        double v = 0;
        const auto [end, ec] = std::from_chars(num.data(), num.data() + num.size(), v);
        if (ec != std::errc{} || end != num.data() + num.size() || !std::isfinite(v))
            return std::unexpected("has a coordinate that is not a finite number");
        values.push_back(v);
        if (comma == std::string_view::npos)
            break;
        pos = comma + 1;
    }
    if (values.size() < 4 || (values.size() % 2) != 0)
        return std::unexpected("needs at least two points as x1, y1, x2, y2…");
    std::vector<std::pair<double, double>> points;
    points.reserve(values.size() / 2);
    for (std::size_t i = 0; i < values.size(); i += 2)
        points.emplace_back(values[i], values[i + 1]);
    return points;
}

bool wireMakesLoop(const NodeGraph &graph, const GraphWire &wire)
{
    std::map<std::string, const GraphNode *, std::less<>> byId;
    for (const GraphNode &n : graph.nodes)
        byId.emplace(n.id, &n);
    const auto fromIt = byId.find(wire.from.node), toIt = byId.find(wire.to.node);
    if (fromIt == byId.end() || toIt == byId.end())
        return false;
    using Vertex = std::pair<std::string, int>;
    const Vertex goal{wire.from.node, sourceStage(*fromIt->second, wire.from.port)};
    const Vertex start{wire.to.node, targetStage(*toIt->second, wire.to.port)};
    std::set<Vertex> reached;
    std::function<bool(const Vertex &)> downstream = [&](const Vertex &v) {
        if (v == goal)
            return true;
        if (!reached.insert(v).second)
            return false;
        const auto cur = byId.find(v.first);
        if (cur == byId.end())
            return false;
        if (v.second == 0 && cur->second->type == "output.build" && downstream({v.first, 1}))
            return true;
        for (const GraphWire &w : graph.wires) {
            if (w.from.node != v.first)
                continue;
            if (w.to.node == wire.to.node && w.to.port == wire.to.port)
                continue;
            if (sourceStage(*cur->second, w.from.port) != v.second)
                continue;
            const auto next = byId.find(w.to.node);
            if (next != byId.end() && downstream({w.to.node, targetStage(*next->second, w.to.port)}))
                return true;
        }
        return false;
    };
    return downstream(start);
}

std::vector<GraphProblem> validateGraph(const NodeGraph &graph)
{
    std::vector<GraphProblem> problems;
    if (graph.format < 1 || graph.format > kNodeGraphFormat)
        problems.push_back({{}, {}, "the graph format " + std::to_string(graph.format) + " is not one this HikariSub reads"});
    Level{problems}.check(graph, {}, false);
    if (!problems.empty())
        return problems;
    auto flat = flattenGraph(graph);
    if (!flat) {
        problems.push_back(flat.error());
        return problems;
    }
    Flow flow{*flat, problems, {}};
    for (const GraphNode &node : flat->nodes)
        flow.byId.emplace(node.id, &node);
    if (flow.cycles())
        return problems;
    flow.scopes();
    for (const GraphNode &node : flat->nodes) {
        if (needsUnits(node.type) && !flow.feeding(node.id, "units"))
            problems.push_back({node.id, "units", "needs units wired in"});
        if (node.type == "units.array" && nodeField(node, "shape") == Json("path") && !flow.feeding(node.id, "path"))
            problems.push_back({node.id, "path", "needs a drawing wired in for a path"});
    }
    if (std::ranges::none_of(flat->nodes, [](const GraphNode &n) { return n.type == "output.emit"; }))
        problems.push_back({{}, {}, "the graph has no Emit node, so it writes no Line"});
    return problems;
}

}
