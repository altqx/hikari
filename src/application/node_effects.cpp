#include "hikari/application/node_effects.h"
#include "hikari/application/node_tags.h"

#include "node_effects_build.h"
#include "node_source_tags.h"

#include "hikari/application/karaoke_layout.h"
#include "hikari/application/karaoke_templates.h"
#include "hikari/application/macro_transaction.h"
#include "hikari/application/node_math.h"
#include "hikari/application/node_random.h"
#include "hikari/application/script_resolution.h"
#include "hikari/application/template_preview.h"
#include "hikari/application/typesetting_line.h"

#include <boost/dynamic_bitset.hpp>

#include <algorithm>
#include <cctype>
#include <atomic>
#include <cctype>
#include <chrono>
#include <cmath>
#include <cstdlib>
#include <deque>
#include <functional>
#include <map>
#include <charconv>
#include <mutex>
#include <numbers>
#include <thread>

namespace hikari::application {

using json::Json;
using karaoke_layout::numberText;
using karaoke_layout::Unit;

struct NodeEffectCache::Store {
    std::mutex mutex;
    std::map<std::string, std::vector<std::pair<std::vector<int>, core::LineRecord>>> lines;
};

NodeEffectCache::NodeEffectCache() : m_store(std::make_unique<Store>()) {}
NodeEffectCache::~NodeEffectCache() = default;

void NodeEffectCache::clear()
{
    std::scoped_lock lock(m_store->mutex);
    m_store->lines.clear();
}

std::size_t NodeEffectCache::size() const
{
    std::scoped_lock lock(m_store->mutex);
    return m_store->lines.size();
}

std::int64_t toCentisecondsMs(double ms)
{
    return (static_cast<std::int64_t>(ms) / 10) * 10;
}

namespace {

NodeColour nodeColour(karaoke_layout::StyleColour c)
{
    return {c.r, c.g, c.b};
}

int lineAlignment(const karaoke_layout::Line &line, const karaoke_layout::StyleInfo &style)
{
    const std::string &h = line.kara.halign, &v = line.kara.valign;
    if (h.empty() || v.empty())
        return style.align;
    return (h == "left" ? 1 : h == "center" ? 2 : 3) + (v == "bottom" ? 0 : v == "middle" ? 3 : 6);
}

enum class Kind {
    ForEach, Repeat, Frames, ClipGradient, Array, Particles, Highlights, InlineFx, Info, SourceTags, Number, Text, Colour, Point, Choose, Calculate, Compare, Progress, Random,
    Retime, Stagger, Tag, Tags, Move, Fade, Transform, Gradient, Shape, TextShape, CombineShapes, AudioPeaks, Join, Build, Emit, Lua
};

const std::map<std::string, Kind, std::less<>> kKinds{
    {"units.for_each", Kind::ForEach}, {"units.repeat", Kind::Repeat},     {"units.frames", Kind::Frames},
    {"units.clip_gradient", Kind::ClipGradient}, {"units.array", Kind::Array}, {"units.particles", Kind::Particles},
    {"units.highlights", Kind::Highlights}, {"units.inline_fx", Kind::InlineFx},
    {"units.info", Kind::Info},        {"units.source_tags", Kind::SourceTags}, {"values.number", Kind::Number},    {"values.text", Kind::Text},
    {"values.colour", Kind::Colour},   {"values.point", Kind::Point},      {"values.choose", Kind::Choose},
    {"math.calculate", Kind::Calculate}, {"math.compare", Kind::Compare},  {"math.progress", Kind::Progress},
    {"math.random", Kind::Random},     {"time.retime", Kind::Retime},      {"time.stagger", Kind::Stagger},
    {"tags.tag", Kind::Tag},           {"tags.tags", Kind::Tags},          {"tags.move", Kind::Move},          {"tags.fade", Kind::Fade},
    {"tags.transform", Kind::Transform}, {"colours.gradient", Kind::Gradient}, {"drawings.shape", Kind::Shape},
    {"drawings.text", Kind::TextShape}, {"drawings.combine", Kind::CombineShapes},
    {"audio.peaks", Kind::AudioPeaks},
    {"text.join", Kind::Join},         {"output.build", Kind::Build},      {"output.emit", Kind::Emit},
    {"lua.code", Kind::Lua}};

enum class Level { Constant, Line, Element };

enum class UnitKind { Line, Syl, Char, Furi };

std::string narrow(std::u8string_view s)
{
    return std::string(s.begin(), s.end());
}

std::u8string wide(std::string_view s)
{
    return std::u8string(s.begin(), s.end());
}

NodeColour colourOf(const Json &value)
{
    const std::string &s = value.asString();
    const auto hex = [&](std::size_t at) { return static_cast<int>(std::stoul(s.substr(at, 2), nullptr, 16)); };
    return {hex(1), hex(3), hex(5)};
}

NodeValue constantOf(const Json &value, PortType type)
{
    switch (type) {
    case PortType::Text:
        return value.isString() ? NodeValue(value.asString()) : NodeValue(std::string());
    case PortType::Colour:
        return value.isString() ? NodeValue(colourOf(value)) : NodeValue(NodeColour{});
    case PortType::Point:
        return value.isArray() ? NodeValue(NodePoint{value.asArray()[0].asNumber(), value.asArray()[1].asNumber()})
                               : NodeValue(NodePoint{});
    case PortType::Bool:
        return NodeValue(value.isBool() && value.asBool());
    case PortType::Tags:
        return NodeValue(NodeTags{});
    case PortType::Drawing:
        return value.isString() ? NodeValue(NodeDrawing{value.asString(), 1}) : NodeValue(NodeDrawing{});
    default:
        return NodeValue(value.isNumber() ? value.asNumber() : 0.0);
    }
}

std::string hexByte(int v)
{
    constexpr char kDigits[] = "0123456789ABCDEF";
    v = std::clamp(v, 0, 255);
    return {kDigits[v >> 4], kDigits[v & 15]};
}

std::string assColour(const NodeColour &c)
{
    return "&H" + hexByte(c.b) + hexByte(c.g) + hexByte(c.r) + "&";
}

std::string assAlpha(double a)
{
    return "&H" + hexByte(static_cast<int>(std::floor(a + 0.5))) + "&";
}

double toThousandths(double v)
{
    return std::floor(v * 1000 + 0.5) / 1000;
}

struct WholeRectangle {
    std::int64_t x1 = 0, y1 = 0, x2 = 0, y2 = 0;
};

std::optional<WholeRectangle> wholeRectangle(const NodeDrawing &d)
{
    if (d.scale < 1)
        return std::nullopt;
    const double scale = std::ldexp(1.0, 1 - d.scale);
    std::vector<std::string_view> tokens;
    const std::string_view s = d.commands;
    for (std::size_t pos = 0; pos < s.size();) {
        while (pos < s.size() && std::isspace(static_cast<unsigned char>(s[pos])))
            ++pos;
        const std::size_t start = pos;
        while (pos < s.size() && !std::isspace(static_cast<unsigned char>(s[pos])))
            ++pos;
        if (pos > start)
            tokens.push_back(s.substr(start, pos - start));
    }
    const auto parseCoord = [&](std::string_view tok) -> std::optional<std::int64_t> {
        if (tok.starts_with('+'))
            tok.remove_prefix(1);
        double v = 0;
        const auto [end, ec] = std::from_chars(tok.data(), tok.data() + tok.size(), v);
        if (ec != std::errc{} || end != tok.data() + tok.size() || !std::isfinite(v))
            return std::nullopt;
        const double scaled = v * scale;
        if (!std::isfinite(scaled) || std::trunc(scaled) != scaled || scaled < -1e15 || scaled > 1e15)
            return std::nullopt;
        return static_cast<std::int64_t>(scaled);
    };
    struct IntPoint {
        std::int64_t x = 0, y = 0;
        bool operator==(const IntPoint &) const = default;
    };
    std::vector<IntPoint> pts;
    char cmd = 0;
    int moves = 0;
    for (std::size_t i = 0; i < tokens.size();) {
        const std::string_view tok = tokens[i];
        if (tok.size() == 1 && std::isalpha(static_cast<unsigned char>(tok[0]))) {
            cmd = tok[0];
            ++i;
            if (cmd == 'm') {
                if (++moves > 1)
                    return std::nullopt;
                continue;
            }
            if (cmd == 'l') {
                if (moves == 0)
                    return std::nullopt;
                continue;
            }
            return std::nullopt;
        }
        if ((cmd != 'm' && cmd != 'l') || i + 1 >= tokens.size() || (cmd == 'm' && !pts.empty()))
            return std::nullopt;
        const auto x = parseCoord(tokens[i]), y = parseCoord(tokens[i + 1]);
        if (!x || !y)
            return std::nullopt;
        pts.push_back({*x, *y});
        i += 2;
    }
    std::vector<IntPoint> clean;
    for (const IntPoint p : pts)
        if (clean.empty() || !(clean.back() == p))
            clean.push_back(p);
    while (clean.size() > 1 && clean.back() == clean.front())
        clean.pop_back();
    bool changed = true;
    while (changed && clean.size() >= 4) {
        changed = false;
        const std::size_t n = clean.size();
        for (std::size_t i = 0; i < n; ++i) {
            const IntPoint prev = clean[(i + n - 1) % n], cur = clean[i], next = clean[(i + 1) % n];
            const bool horiz = prev.y == cur.y && cur.y == next.y &&
                               ((prev.x < cur.x && cur.x < next.x) || (prev.x > cur.x && cur.x > next.x));
            const bool vert = prev.x == cur.x && cur.x == next.x &&
                              ((prev.y < cur.y && cur.y < next.y) || (prev.y > cur.y && cur.y > next.y));
            if (horiz || vert) {
                clean.erase(clean.begin() + static_cast<std::ptrdiff_t>(i));
                changed = true;
                break;
            }
        }
    }
    if (clean.size() != 4)
        return std::nullopt;
    int firstAxis = -1;
    for (std::size_t i = 0; i < 4; ++i) {
        const IntPoint a = clean[i], b = clean[(i + 1) % 4];
        const bool horiz = a.y == b.y && a.x != b.x;
        const bool vert = a.x == b.x && a.y != b.y;
        if (!horiz && !vert)
            return std::nullopt;
        const int axis = horiz ? 0 : 1;
        if (i == 0)
            firstAxis = axis;
        else if (axis != ((firstAxis + static_cast<int>(i)) & 1))
            return std::nullopt;
    }
    const auto [minX, maxX] = std::minmax({clean[0].x, clean[1].x, clean[2].x, clean[3].x});
    const auto [minY, maxY] = std::minmax({clean[0].y, clean[1].y, clean[2].y, clean[3].y});
    return WholeRectangle{minX, minY, maxX, maxY};
}

std::string clipTagOf(std::string_view tag, const NodeDrawing &d)
{
    if (const auto rect = wholeRectangle(d))
        return "\\" + std::string(tag) + "(" + std::to_string(rect->x1) + "," + std::to_string(rect->y1) + "," +
               std::to_string(rect->x2) + "," + std::to_string(rect->y2) + ")";
    const std::string scale = d.scale != 1 ? std::to_string(d.scale) + "," : std::string();
    return "\\" + std::string(tag) + "(" + scale + d.commands + ")";
}

NodeColour gradientAt(const std::vector<NodeValue> &stops, double progress)
{
    const double p = std::clamp(progress, 0.0, 1.0);
    if (stops.size() == 1 || std::isnan(p))
        return std::get<NodeColour>(stops.front());
    const double at = p * double(stops.size() - 1);
    const std::size_t k = std::min(static_cast<std::size_t>(at), stops.size() - 2);
    const double f = at - double(k);
    const NodeColour a = std::get<NodeColour>(stops[k]), b = std::get<NodeColour>(stops[k + 1]);
    const auto channel = [&](int x, int y) { return static_cast<int>(std::floor(x + (y - x) * f + 0.5)); };
    return {channel(a.r, b.r), channel(a.g, b.g), channel(a.b, b.b)};
}

struct PathStop {
    NodePoint at;
    double angle = 0;
};

std::expected<std::vector<PathStop>, std::string> pathStops(const NodeDrawing &drawing, int count)
{
    std::vector<std::string> tokens;
    std::string token;
    for (const char c : drawing.commands + ' ') {
        if (c == ' ' || c == '\t' || c == '\n' || c == '\r') {
            if (!token.empty())
                tokens.push_back(std::move(token));
            token.clear();
        } else {
            token += c;
        }
    }
    const double scale = std::ldexp(1.0, 1 - std::max(1, drawing.scale));
    std::vector<std::pair<NodePoint, NodePoint>> segments;
    NodePoint pen;
    char command = 0;
    std::size_t i = 0;
    const auto coordinate = [&](std::size_t at) -> std::optional<NodePoint> {
        if (at + 1 >= tokens.size())
            return std::nullopt;
        const auto read = [](const std::string &t) -> std::optional<double> {
            double v = 0;
            const auto [end, error] = std::from_chars(t.data(), t.data() + t.size(), v);
            if (error != std::errc() || end != t.data() + t.size() || !std::isfinite(v))
                return std::nullopt;
            return v;
        };
        const auto x = read(tokens[at]), y = read(tokens[at + 1]);
        if (!x || !y)
            return std::nullopt;
        return NodePoint{*x * scale, *y * scale};
    };
    while (i < tokens.size()) {
        if (tokens[i].size() == 1 && std::isalpha(static_cast<unsigned char>(tokens[i][0]))) {
            command = tokens[i][0];
            ++i;
            if (command != 'm' && command != 'n' && command != 'l' && command != 'b')
                return std::unexpected("uses a path command other than m, n, l and b");
            continue;
        }
        if (command == 'b') {
            const auto p1 = coordinate(i), p2 = coordinate(i + 2), p3 = coordinate(i + 4);
            if (!p1 || !p2 || !p3)
                return std::unexpected("has a path that is not drawing commands");
            constexpr int kPieces = 16;
            NodePoint last = pen;
            for (int k = 1; k <= kPieces; ++k) {
                const double t = double(k) / kPieces, u = 1 - t;
                const auto at = [&](double a, double b, double c, double d) {
                    return u * u * u * a + 3 * u * u * t * b + 3 * u * t * t * c + t * t * t * d;
                };
                const NodePoint next{at(pen.x, p1->x, p2->x, p3->x), at(pen.y, p1->y, p2->y, p3->y)};
                segments.emplace_back(last, next);
                last = next;
            }
            pen = *p3;
            i += 6;
            continue;
        }
        const auto p = coordinate(i);
        if (!p || command == 0)
            return std::unexpected("has a path that is not drawing commands");
        if (command == 'l')
            segments.emplace_back(pen, *p);
        pen = *p;
        i += 2;
    }
    double total = 0;
    for (const auto &[a, b] : segments)
        total += std::hypot(b.x - a.x, b.y - a.y);
    if (!(total > 0))
        return std::unexpected("has a path with no length");
    std::vector<PathStop> stops;
    std::size_t at = 0;
    double walked = 0;
    for (int k = 0; k < count; ++k) {
        const double target = count > 1 ? total * k / (count - 1) : 0;
        while (at + 1 < segments.size() &&
               walked + std::hypot(segments[at].second.x - segments[at].first.x,
                                   segments[at].second.y - segments[at].first.y) < target) {
            walked += std::hypot(segments[at].second.x - segments[at].first.x,
                                 segments[at].second.y - segments[at].first.y);
            ++at;
        }
        const auto &[a, b] = segments[at];
        const double length = std::hypot(b.x - a.x, b.y - a.y);
        const double f = length > 0 ? std::clamp((target - walked) / length, 0.0, 1.0) : 0;
        const double angle = std::atan2(-(b.y - a.y), b.x - a.x) * 180 / std::numbers::pi;
        stops.push_back({{toThousandths(a.x + (b.x - a.x) * f), toThousandths(a.y + (b.y - a.y) * f)},
                         toThousandths(angle)});
    }
    return stops;
}

constexpr int kUnwired = -1;

struct CNode {
    const GraphNode *graph = nullptr;
    Kind kind = Kind::Number;
    NodePorts ports;
    struct Input {
        int node = kUnwired;
        int port = 0;
        NodeValue constant;
        bool hasField = false;
    };
    std::vector<Input> inputs;
    int firstSlot = 0;
    Level level = Level::Constant;
    std::string mode;
    bool flag = false;
    bool relative = false;
    bool keepTags = false;
    double number = 0;
    std::string text;
    std::string movePath, moveTiming;
    struct TagRow {
        std::string tag;
        Json value;
        bool input = false;
    };
    std::vector<NodeValue> list;
    std::vector<TagRow> tagRows;
    std::optional<double> start, end;
    std::map<std::string, int, std::less<>> inputIndex, outputIndex;

    int in(std::string_view name) const { return inputIndex.at(std::string(name)); }
};

struct Compiled {
    NodeGraph flat;
    std::vector<CNode> nodes;
    int slots = 0;
    std::vector<int> emits;
    std::vector<int> lua;
    std::vector<std::vector<int>> emitLua;
    std::map<int, std::vector<int>> buildLua;
    std::map<int, std::vector<int>> buildMoveLua;
    bool chars = false, furi = false, audio = false;
    std::vector<std::string> emitSignature;
    std::vector<NodeEffectProblem> problems;
};

std::string upstreamSignature(const Compiled &c, int node, std::set<int> &seen)
{
    if (!seen.insert(node).second)
        return {};
    const CNode &n = c.nodes[node];
    std::string out = n.graph->id + '|' + n.graph->type + '|' + n.graph->fields.dump() + '|';
    if (n.kind == Kind::Lua)
        out += n.text + '|';
    for (const CNode::Input &in : n.inputs)
        if (in.node != kUnwired)
            out += c.nodes[in.node].graph->id + '.' + std::to_string(in.port) + ';';
    out += '\n';
    for (const CNode::Input &in : n.inputs)
        if (in.node != kUnwired)
            out += upstreamSignature(c, in.node, seen);
    return out;
}

Compiled compile(const NodeGraph &flat)
{
    Compiled c;
    c.flat = flat;
    std::map<std::string, int, std::less<>> index;
    for (const GraphNode &g : c.flat.nodes) {
        CNode n;
        n.graph = &g;
        const PluginNode *plugin = pluginNode(g.type);
        const auto kind = kKinds.find(g.type);
        auto ports = nodePorts(g);
        if (!ports || (!plugin && kind == kKinds.end())) {
            c.problems.push_back({g.id, std::nullopt,
                                  ports ? "has the unknown type \"" + g.type + "\"" : ports.error().message});
            return c;
        }
        n.kind = plugin ? Kind::Lua : kind->second;
        n.ports = *std::move(ports);
        for (std::size_t i = 0; i < n.ports.inputs.size(); ++i) {
            const PortSpec &p = n.ports.inputs[i];
            n.inputIndex[p.name] = static_cast<int>(i);
            CNode::Input in;
            const NodeSpec *spec = nodeSpec(g.type);
            in.hasField = spec && fieldSpec(*spec, p.name) && !nodeField(g, p.name).isNull();
            in.constant = constantOf(nodeField(g, p.name), p.type);
            n.inputs.push_back(std::move(in));
        }
        for (std::size_t i = 0; i < n.ports.outputs.size(); ++i)
            n.outputIndex[n.ports.outputs[i].name] = static_cast<int>(i);
        n.firstSlot = c.slots;
        c.slots += static_cast<int>(std::max<std::size_t>(1, n.ports.outputs.size()));
        const auto text = [&](std::string_view name) {
            const Json v = nodeField(g, name);
            return v.isString() ? v.asString() : std::string();
        };
        switch (n.kind) {
        case Kind::ForEach:
            n.mode = text("unit");
            n.flag = nodeField(g, "skip_blank").asBool();
            n.keepTags = nodeField(g, "keep_tags").asBool();
            c.chars = c.chars || n.mode == "char";
            c.furi = c.furi || n.mode == "furi";
            break;
        case Kind::Frames:
            if (const Json v = nodeField(g, "start"); v.isNumber())
                n.start = v.asNumber();
            if (const Json v = nodeField(g, "end"); v.isNumber())
                n.end = v.asNumber();
            break;
        case Kind::AudioPeaks:
            c.audio = true;
            if (const Json v = nodeField(g, "start"); v.isNumber())
                n.start = v.asNumber();
            if (const Json v = nodeField(g, "end"); v.isNumber())
                n.end = v.asNumber();
            n.mode = text("anchor");
            n.number = nodeField(g, "smoothing").asNumber();
            break;
        case Kind::Choose: {
            n.mode = text("type");
            const PortType type = n.ports.outputs.front().type;
            for (const Json &v : nodeField(g, "values").asArray())
                n.list.push_back(constantOf(v, type));
            break;
        }
        case Kind::Gradient:
        case Kind::ClipGradient:
            n.mode = text("direction");
            for (const Json &v : nodeField(g, "colours").asArray())
                n.list.push_back(colourOf(v));
            break;
        case Kind::Array:
            n.mode = text("shape");
            n.relative = nodeField(g, "relative").asBool();
            break;
        case Kind::Particles:
            n.mode = text("area");
            n.text = text("scope");
            n.number = nodeField(g, "seed").asNumber();
            break;
        case Kind::Highlights:
            n.flag = nodeField(g, "skip_blank").asBool();
            break;
        case Kind::InlineFx:
            n.text = text("fx");
            break;
        case Kind::Calculate:
            n.mode = text("op");
            n.text = text("ease");
            break;
        case Kind::Compare:
        case Kind::CombineShapes:
            n.mode = text("op");
            break;
        case Kind::Progress:
            n.mode = text("ease");
            break;
        case Kind::Random:
            n.mode = text("scope");
            n.number = nodeField(g, "seed").asNumber();
            break;
        case Kind::Retime:
            n.mode = text("mode");
            break;
        case Kind::Stagger:
            n.mode = text("from");
            break;
        case Kind::Tag:
            n.mode = text("tag");
            n.text = text("drawing");
            for (const Json &v : nodeField(g, "fade").asArray())
                n.list.push_back(v.asNumber());
            break;
        case Kind::Tags:
            for (const Json &row : nodeField(g, "tags").asArray()) {
                const Json *t = row.find("tag");
                const std::string tag = t && t->isString() ? t->asString() : std::string();
                const Json *val = row.find("value");
                const Json *asInput = row.find("input");
                const Json value = val ? *val : nodeTagDefaultValue(tag);
                const bool input = asInput && asInput->isBool() && asInput->asBool();
                if (input)
                    n.inputs[n.in(tag)].constant = constantOf(value, n.ports.inputs[n.in(tag)].type);
                n.tagRows.push_back({tag, value, input});
            }
            break;
        case Kind::Move:
            n.flag = nodeField(g, "timed").asBool();
            n.relative = nodeField(g, "relative").asBool();
            n.mode = text("mode");
            n.movePath = text("path");
            n.text = text("path_expression");
            n.moveTiming = text("timing");
            break;
        case Kind::Transform:
            n.flag = nodeField(g, "timed").asBool();
            break;
        case Kind::Shape:
            n.text = text("shape");
            n.number = nodeField(g, "scale").asNumber();
            break;
        case Kind::Join:
            n.mode = text("unit_text");
            break;
        case Kind::Build:
            n.mode = text("per");
            n.text = text("scope");
            n.number = nodeField(g, "seed").asNumber();
            break;
        case Kind::Emit:
            n.mode = text("unit_text");
            n.number = nodeField(g, "order").asNumber();
            break;
        case Kind::Lua:
            n.text = plugin ? plugin->code : text("code");
            break;
        default:
            break;
        }
        index[g.id] = static_cast<int>(c.nodes.size());
        c.nodes.push_back(std::move(n));
    }
    for (const GraphWire &w : c.flat.wires) {
        CNode &to = c.nodes[index.at(w.to.node)];
        const int from = index.at(w.from.node);
        CNode::Input &in = to.inputs[to.in(w.to.port)];
        in.node = from;
        in.port = c.nodes[from].outputIndex.at(w.from.port);
    }

    std::vector<int> state(c.nodes.size(), 0);
    std::function<void(int)> level = [&](int i) {
        if (state[i])
            return;
        state[i] = 1;
        CNode &n = c.nodes[i];
        if (n.kind == Kind::Build)
            n.level = Level::Element;
        Level l = Level::Constant;
        for (const CNode::Input &in : n.inputs)
            if (in.node != kUnwired) {
                level(in.node);
                l = std::max(l, c.nodes[in.node].level);
            }
        switch (n.kind) {
        case Kind::ForEach:
        case Kind::Repeat:
        case Kind::Frames:
        case Kind::ClipGradient:
        case Kind::Array:
        case Kind::Particles:
        case Kind::Highlights:
        case Kind::InlineFx:
        case Kind::Info:
        case Kind::SourceTags:
        case Kind::AudioPeaks:
        case Kind::Retime:
        case Kind::Lua:
        case Kind::TextShape:
        case Kind::Build:
            l = Level::Element;
            break;
        case Kind::Random:
            l = (n.mode == "graph" || n.mode == "line") ? std::max(l, Level::Line) : Level::Element;
            break;
        case Kind::Move:
            if (n.mode == "pieces" || n.relative)
                l = Level::Element;
            break;
        case Kind::Join:
            l = Level::Line;
            break;
        default:
            break;
        }
        n.level = l;
    };
    for (std::size_t i = 0; i < c.nodes.size(); ++i)
        level(static_cast<int>(i));

    for (std::size_t i = 0; i < c.nodes.size(); ++i) {
        if (c.nodes[i].kind == Kind::Emit)
            c.emits.push_back(static_cast<int>(i));
        if (c.nodes[i].kind == Kind::Lua || isLuaNode(*c.nodes[i].graph))
            c.lua.push_back(static_cast<int>(i));
    }
    std::stable_sort(c.emits.begin(), c.emits.end(),
                     [&](int a, int b) { return c.nodes[a].number < c.nodes[b].number; });
    const auto collectLua = [&](int start, bool fromBuild, bool moveExpr) {
        std::vector<int> lua;
        std::set<int> visited;
        std::function<void(int)> walk = [&](int i) {
            if (!visited.insert(i).second)
                return;
            if (i != start && c.nodes[i].kind == Kind::Build)
                return;
            const CNode &n = c.nodes[i];
            for (std::size_t k = 0; k < n.inputs.size(); ++k) {
                if (fromBuild && i == start && n.ports.inputs[k].name == "units")
                    continue;
                if (n.inputs[k].node != kUnwired)
                    walk(n.inputs[k].node);
            }
            if (moveExpr ? (n.kind == Kind::Move && isLuaNode(*n.graph)) : n.kind == Kind::Lua)
                lua.push_back(i);
        };
        walk(start);
        return lua;
    };
    for (std::size_t i = 0; i < c.nodes.size(); ++i)
        if (c.nodes[i].kind == Kind::Build) {
            c.buildLua.emplace(static_cast<int>(i), collectLua(static_cast<int>(i), true, false));
            if (auto moves = collectLua(static_cast<int>(i), true, true); !moves.empty())
                c.buildMoveLua.emplace(static_cast<int>(i), std::move(moves));
        }
    for (const int e : c.emits) {
        std::set<int> seen;
        c.emitSignature.push_back(upstreamSignature(c, e, seen));
        c.emitLua.push_back(collectLua(e, false, false));
    }
    return c;
}

struct Loop {
    int node = 0;
    int index = 1, count = 1;
    double start = 0, end = 0;
    NodePoint from, to;
    double value = 0;
};

struct Element {
    UnitKind kind = UnitKind::Syl;
    int syl = 0, ch = -1, furi = -1;
    int index = 1, count = 1;
    std::vector<Loop> loops;
    const Unit *timed = nullptr;
    const node_build::BuiltLine *built = nullptr;
    int pieceOwner = kUnwired;
    std::optional<std::pair<double, double>> pieceSpan;
    bool keepTags = false;
};

using Memo = std::vector<std::optional<NodeValue>>;

struct RunProblems {
    std::vector<NodeEffectProblem> &out;
    core::LineId line;

    void add(const std::string &node, std::string message, ProblemSeverity severity = ProblemSeverity::Error)
    {
        NodeEffectProblem p{node, line, std::move(message), severity};
        if (std::ranges::find(out, p) == out.end())
            out.push_back(std::move(p));
    }
};

struct Generated {
    std::vector<int> key;
    core::LineRecord line;
};

class Evaluator {
public:
    Evaluator(const Compiled &c, const karaoke_layout::Line &line, std::u8string_view name, std::int64_t seed,
              const NodeEffectOptions &options, karaoke_layout::ExtentsCache *extents, std::mutex *extentsMutex,
              double playResX, double playResY, double xFactor, std::atomic<bool> &luaStopped, RunProblems &problems,
              NodeValueTrace *trace)
        : m_c(c), m_line(line), m_name(name), m_seed(seed), m_lua(options.lua), m_audio(options.audio),
          m_glyphs(options.glyphs), m_extents(extents), m_extentsMutex(extentsMutex), m_playResX(playResX),
          m_playResY(playResY), m_xFactor(xFactor), m_stop(options.progress ? &options.progress->stop : nullptr),
          m_luaStopped(luaStopped), m_problems(problems), m_trace(trace),
          m_lineMemo(static_cast<std::size_t>(c.slots))
    {
    }

    bool emit(int emitRank, std::vector<Generated> &out);

private:
    const Unit &unitOf(const Element &e) const
    {
        if (e.timed)
            return *e.timed;
        switch (e.kind) {
        case UnitKind::Line:
            return m_line.line;
        case UnitKind::Char:
            return m_line.chars[e.syl][e.ch];
        case UnitKind::Furi:
            return m_line.furi[e.furi];
        case UnitKind::Syl:
            break;
        }
        return m_line.syls[e.syl];
    }

    std::vector<Element> expand(int node)
    {
        const CNode &n = m_c.nodes[node];
        std::vector<Element> out;
        if (n.kind == Kind::ForEach) {
            std::vector<Element> all;
            if (n.mode == "line") {
                all.push_back({UnitKind::Line, 0, -1, -1, 1, 1, {}});
            } else if (n.mode == "furi") {
                for (std::size_t f = 0; f < m_line.furi.size(); ++f)
                    if (!n.flag || !m_line.furi[f].blank)
                        all.push_back({UnitKind::Furi, m_line.furi[f].i > 0 ? int(m_line.furi[f].i) : 0, -1, int(f),
                                       1, 1, {}});
            } else {
                for (std::size_t s = 1; s < m_line.syls.size(); ++s) {
                    if (n.flag && m_line.syls[s].blank)
                        continue;
                    if (n.mode == "syl") {
                        all.push_back({UnitKind::Syl, int(s), -1, -1, 1, 1, {}});
                        continue;
                    }
                    for (std::size_t ch = 0; ch < m_line.chars[s].size(); ++ch)
                        if (!n.flag || !m_line.chars[s][ch].blank)
                            all.push_back({UnitKind::Char, int(s), int(ch), -1, 1, 1, {}});
                }
            }
            for (std::size_t i = 0; i < all.size(); ++i) {
                all[i].index = static_cast<int>(i) + 1;
                all[i].count = static_cast<int>(all.size());
                all[i].keepTags = n.keepTags;
            }
            return all;
        }
        if (n.kind == Kind::Build)
            return build(node);
        const int parent = n.inputs[n.in("units")].node;
        for (const Element &p : expand(parent)) {
            if (n.kind == Kind::InlineFx) {
                if (inlineFxOf(p) == n.text)
                    out.push_back(p);
                continue;
            }
            if (n.kind == Kind::Highlights) {
                highlights(node, p, out);
                continue;
            }
            Memo memo(static_cast<std::size_t>(m_c.slots));
            if (n.kind == Kind::Repeat) {
                const double count = number(node, "count", p, memo);
                const int times = std::isfinite(count) ? std::max(0, static_cast<int>(count)) : 0;
                for (int j = 1; j <= times; ++j) {
                    Element e = p;
                    e.loops.push_back({node, j, times, 0, 0});
                    out.push_back(std::move(e));
                }
                continue;
            }
            if (n.kind == Kind::ClipGradient) {
                strips(node, p, memo, out);
                continue;
            }
            if (n.kind == Kind::Array) {
                copies(node, p, memo, out);
                continue;
            }
            if (n.kind == Kind::Particles) {
                particles(node, p, memo, out);
                continue;
            }
            const Unit &u = unitOf(p);
            const double lineStart = static_cast<double>(m_line.macro.startMs);
            const bool wiredStart = n.inputs[n.in("start")].node != kUnwired;
            const bool wiredEnd = n.inputs[n.in("end")].node != kUnwired;
            const double start = wiredStart || n.start ? number(node, "start", p, memo) : lineStart + u.relStart;
            const double end = wiredEnd || n.end ? number(node, "end", p, memo) : lineStart + u.relEnd;
            const double step = number(node, "step", p, memo);
            if (!(step >= 1) || !std::isfinite(start) || !std::isfinite(end)) {
                m_problems.add(n.graph->id, "has a step below 1 ms or a time that is not a number");
                continue;
            }
            const int count = end > start ? static_cast<int>(std::ceil((end - start) / step)) : 0;
            for (int k = 0; k < count; ++k) {
                Element e = p;
                e.loops.push_back({node, k + 1, count, start + k * step, std::min(start + (k + 1) * step, end)});
                out.push_back(std::move(e));
            }
        }
        return out;
    }

    Loop loopAt(int node, int index, int count) const
    {
        Loop l;
        l.node = node;
        l.index = index;
        l.count = count;
        return l;
    }

    const std::string &inlineFxOf(const Element &e) const
    {
        static const std::string kNone;
        if (e.kind == UnitKind::Furi)
            return static_cast<std::size_t>(e.furi) < m_line.karaFuri.size() ? m_line.karaFuri[e.furi].inlineFx : kNone;
        if (e.kind == UnitKind::Line || static_cast<std::size_t>(e.syl) >= m_line.karaSyllables.size())
            return kNone;
        return m_line.karaSyllables[e.syl].inlineFx;
    }

    void highlights(int node, const Element &p, std::vector<Element> &out)
    {
        const CNode &n = m_c.nodes[node];
        const Unit &u = unitOf(p);
        const bool syllable = p.kind == UnitKind::Syl || p.kind == UnitKind::Char;
        const auto blank = [&](double duration) { return m_line.karaOK ? u.blank : duration <= 0; };
        if (!syllable || static_cast<std::size_t>(p.syl) >= m_line.karaSyllables.size()) {
            if (n.flag && blank(u.duration))
                return;
            Element e = p;
            e.loops.push_back(loopAt(node, 1, 1));
            out.push_back(std::move(e));
            return;
        }
        const std::vector<karaoke_layout::Highlight> &all = m_line.karaSyllables[p.syl].highlights;
        const int count = static_cast<int>(all.size());
        for (int k = 0; k < count; ++k) {
            const karaoke_layout::Highlight &h = all[k];
            if (n.flag && blank(h.duration))
                continue;
            Unit &t = m_timed.emplace_back(u);
            t.start = t.relStart = h.start;
            t.end = t.relEnd = h.end;
            t.duration = h.duration;
            t.kdur = h.duration / 10;
            t.mid = h.start + h.duration / 2;
            t.blank = u.blank || (!m_line.karaOK && h.duration <= 0);
            Element e = p;
            e.timed = &t;
            e.loops.push_back(loopAt(node, k + 1, count));
            out.push_back(std::move(e));
        }
    }

    void strips(int node, const Element &p, Memo &memo, std::vector<Element> &out)
    {
        const CNode &n = m_c.nodes[node];
        const double strips = number(node, "strips", p, memo), pad = number(node, "padding", p, memo);
        if (!(strips >= 1) || !std::isfinite(strips) || !std::isfinite(pad)) {
            m_problems.add(n.graph->id, "has fewer than 1 strip or a padding that is not a number");
            return;
        }
        const Unit &u = unitOf(p);
        const double left = std::floor(u.left - pad), right = std::ceil(u.right + pad);
        const double top = std::floor(u.top - pad), bottom = std::ceil(u.bottom + pad);
        const bool across = n.mode != "down";
        const double lo = across ? left : top, hi = across ? right : bottom;
        const int count = static_cast<int>(strips);
        const auto edge = [&](int k) { return std::floor(lo + (hi - lo) * k / count + 0.5); };
        for (int k = 0; k < count; ++k) {
            Element e = p;
            Loop l = loopAt(node, k + 1, count);
            l.from = across ? NodePoint{edge(k), top} : NodePoint{left, edge(k)};
            l.to = across ? NodePoint{edge(k + 1), bottom} : NodePoint{right, edge(k + 1)};
            l.value = count > 1 ? double(k) / double(count - 1) : 0.0;
            e.loops.push_back(l);
            out.push_back(std::move(e));
        }
    }

    void copies(int node, const Element &p, Memo &memo, std::vector<Element> &out)
    {
        const CNode &n = m_c.nodes[node];
        double rot = 0, cosR = 1, sinR = 0, scaleFactor = 1;
        if (n.relative) {
            rot = number(node, "rotation", p, memo);
            const double sc = number(node, "scale", p, memo);
            if (!std::isfinite(rot) || !std::isfinite(sc)) {
                m_problems.add(n.graph->id, "has a rotation or scale that is not a number");
                return;
            }
            const double rad = rot * std::numbers::pi / 180.0;
            cosR = std::cos(rad);
            sinR = std::sin(rad);
            scaleFactor = sc / 100.0;
        }
        const auto place = [&](int index, int count, NodePoint offset, double angle) {
            if (n.relative) {
                offset = {toThousandths((offset.x * cosR + offset.y * sinR) * scaleFactor),
                          toThousandths((-offset.x * sinR + offset.y * cosR) * scaleFactor)};
                angle = toThousandths(angle + rot);
            }
            Element e = p;
            Loop l = loopAt(node, index, count);
            l.from = offset;
            l.value = angle;
            e.loops.push_back(l);
            out.push_back(std::move(e));
        };
        if (n.mode == "grid") {
            const int columns = static_cast<int>(nodeField(*n.graph, "columns").asNumber());
            const int rows = static_cast<int>(nodeField(*n.graph, "rows").asNumber());
            const Json spacing = nodeField(*n.graph, "spacing");
            const double dx = spacing.asArray()[0].asNumber(), dy = spacing.asArray()[1].asNumber();
            for (int r = 0; r < rows; ++r)
                for (int c = 0; c < columns; ++c)
                    place(r * columns + c + 1, rows * columns,
                          {toThousandths((c - (columns - 1) / 2.0) * dx), toThousandths((r - (rows - 1) / 2.0) * dy)},
                          0);
            return;
        }
        const double wanted = number(node, "count", p, memo);
        if (!(wanted >= 1) || !std::isfinite(wanted)) {
            m_problems.add(n.graph->id, "has fewer than 1 copy");
            return;
        }
        const int count = static_cast<int>(wanted);
        if (n.mode == "circle") {
            const double radius = number(node, "radius", p, memo);
            const double first = nodeField(*n.graph, "start_angle").asNumber();
            for (int k = 0; k < count; ++k) {
                const double degrees = first + 360.0 * k / count;
                const double rad = degrees * std::numbers::pi / 180;
                place(k + 1, count, {toThousandths(radius * std::cos(rad)), toThousandths(-radius * std::sin(rad))},
                      toThousandths(degrees));
            }
            return;
        }
        const auto stops = pathStops(get<NodeDrawing>(node, "path", p, memo), count);
        if (!stops) {
            m_problems.add(n.graph->id, stops.error());
            return;
        }
        for (int k = 0; k < count; ++k)
            place(k + 1, count, (*stops)[static_cast<std::size_t>(k)].at, (*stops)[static_cast<std::size_t>(k)].angle);
    }

    void particles(int node, const Element &p, Memo &memo, std::vector<Element> &out)
    {
        const CNode &n = m_c.nodes[node];
        const double wanted = number(node, "count", p, memo);
        const double width = number(node, "width", p, memo), height = number(node, "height", p, memo);
        if (!(wanted >= 0) || !std::isfinite(wanted) || !std::isfinite(width) || !std::isfinite(height)) {
            m_problems.add(n.graph->id, "has a count, width or height that is not a number");
            return;
        }
        const int count = static_cast<int>(wanted);
        const std::uint64_t base = seeded(n, p, n.text);
        for (int k = 0; k < count; ++k) {
            const std::uint64_t h = node_random::mix(base, static_cast<std::uint64_t>(k + 1));
            const double a = node_random::unitDraw(node_random::mix(h, 1));
            const double b = node_random::unitDraw(node_random::mix(h, 2));
            NodePoint at{(a - 0.5) * width, (b - 0.5) * height};
            if (n.mode == "ellipse") {
                const double r = std::sqrt(a), turn = 2 * std::numbers::pi * b;
                at = {width / 2 * r * std::cos(turn), height / 2 * r * std::sin(turn)};
            }
            Element e = p;
            Loop l = loopAt(node, k + 1, count);
            l.from = {toThousandths(at.x), toThousandths(at.y)};
            l.value = node_random::unitDraw(node_random::mix(h, 3));
            e.loops.push_back(l);
            out.push_back(std::move(e));
        }
    }

    std::uint64_t seeded(const CNode &n, const Element &e, std::string_view scopeName) const
    {
        const node_random::Scope baseScope = node_random::scope(scopeName).value_or(node_random::Scope::Element);
        const node_random::Scope scope = node_build::effectiveScope(baseScope, m_seedCtx);
        std::vector<std::pair<int, int>> loops;
        if (scope == node_random::Scope::Element) {
            loops.reserve(e.loops.size());
            for (const Loop &l : e.loops)
                loops.emplace_back(l.node, l.index);
        }
        const node_random::Place place{m_line.macro.startMs, m_line.macro.text, static_cast<int>(e.kind),
                                       e.syl, e.ch, e.furi, loops};
        return node_random::seed(scope, place, node_build::effectiveGraphSeed(m_seed, m_seedCtx),
                                 static_cast<int>(n.number), n.graph->id);
    }

    NodeValue loopOutput(const CNode &n, const Loop &loop, std::string_view name, const Element &e) const
    {
        if (name == "index")
            return double(loop.index);
        if (name == "count")
            return double(loop.count);
        switch (n.kind) {
        case Kind::ClipGradient:
            if (name == "progress")
                return loop.value;
            if (name == "clip")
                return NodeTags{"\\clip(" + numberText(loop.from.x) + "," + numberText(loop.from.y) + "," +
                                numberText(loop.to.x) + "," + numberText(loop.to.y) + ")"};
            if (name == "colour")
                return gradientAt(n.list, loop.value);
            return name == "from" ? loop.from : loop.to;
        case Kind::Array:
        case Kind::Particles: {
            if (name == "offset")
                return loop.from;
            if (name == "position") {
                const Unit &u = unitOf(e);
                return NodePoint{u.x + loop.from.x, u.y + loop.from.y};
            }
            return loop.value;
        }
        default:
            break;
        }
        if (name == "start")
            return loop.start;
        if (name == "end")
            return loop.end;
        return loop.count > 1 ? double(loop.index - 1) / double(loop.count - 1) : 0.0;
    }

    const Loop *loopOf(const Element &e, int node) const
    {
        for (const Loop &l : e.loops)
            if (l.node == node)
                return &l;
        return nullptr;
    }

    NodeValue input(int node, std::string_view port, const Element &e, Memo &memo)
    {
        const CNode::Input &in = m_c.nodes[node].inputs[m_c.nodes[node].in(port)];
        if (in.node == kUnwired)
            return in.constant;
        return value(in.node, in.port, e, memo);
    }

    bool wired(int node, std::string_view port) const
    {
        return m_c.nodes[node].inputs[m_c.nodes[node].in(port)].node != kUnwired;
    }

    double number(int node, std::string_view port, const Element &e, Memo &memo)
    {
        const NodeValue v = input(node, port, e, memo);
        if (const double *d = std::get_if<double>(&v))
            return *d;
        if (const bool *b = std::get_if<bool>(&v))
            return *b ? 1 : 0;
        return 0;
    }

    template <class T> T get(int node, std::string_view port, const Element &e, Memo &memo)
    {
        NodeValue v = input(node, port, e, memo);
        if (T *t = std::get_if<T>(&v))
            return std::move(*t);
        return T{};
    }

    NodeValue value(int node, int port, const Element &e, Memo &memo)
    {
        const CNode &n = m_c.nodes[node];
        const std::size_t slot = static_cast<std::size_t>(n.firstSlot + port);
        Memo &cache = n.level == Level::Element ? memo : m_lineMemo;
        if (cache[slot])
            return *cache[slot];
        NodeValue v = compute(node, port, e, memo);
        if (n.kind != Kind::Info && n.kind != Kind::SourceTags)
            cache[slot] = v;
        if (m_trace && port < static_cast<int>(n.ports.outputs.size())) {
            const auto *tags = std::get_if<NodeTags>(&v);
            if (!tags || tags->text.find(node_build::kMoveSentinel) == std::string::npos)
                m_trace->values[n.graph->id].try_emplace(n.ports.outputs[static_cast<std::size_t>(port)].name, v);
        }
        return v;
    }

    NodeValue compute(int node, int port, const Element &e, Memo &memo);
    NodeValue info(std::string_view port, const Element &e) const;
    std::string sourceTagsOf(const Element &e) const;
    NodeValue sourceTag(std::string_view port, const Element &e) const;
    NodeValue join(int node, const Element &e);
    std::vector<Element> build(int node);
    NodeValue lua(int node, int port, const Element &e, Memo &memo);
    NodeValue audioPeak(int node, int port, const Element &e, Memo &memo);
    NodeValue textShape(int node, int port, const Element &e, Memo &memo);
    bool luaBatch(int node, const std::vector<Element> &elements, std::vector<Memo> &memos);

    const Compiled &m_c;
    const karaoke_layout::Line &m_line;
    std::u8string_view m_name;
    std::int64_t m_seed;
    node_build::SeedContext m_seedCtx;
    LuaNodePort *m_lua;
    std::optional<const DisplayAudio *> m_audio;
    shape::GlyphOutlinePort *m_glyphs;
    karaoke_layout::ExtentsCache *m_extents;
    std::mutex *m_extentsMutex;
    double m_playResX = 0, m_playResY = 0, m_xFactor = 1;
    const std::atomic<bool> *m_stop;
    std::map<std::string, shape::TextOutline, std::less<>> m_outlines;
    std::atomic<bool> &m_luaStopped;
    RunProblems &m_problems;
    NodeValueTrace *m_trace;
    Memo m_lineMemo;
    std::deque<Unit> m_timed;
    std::deque<node_build::BuiltLine> m_built;
    std::optional<node_build::PieceMove> *m_activePieceMove = nullptr;
    std::map<int, std::vector<std::vector<NodePoint>>> m_moveLuaPaths;
    std::size_t m_pieceIndex = 0;
};

NodeValue Evaluator::info(std::string_view port, const Element &e) const
{
    const Unit &u = unitOf(e);
    const Unit &l = m_line.line;
    const karaoke_layout::StyleInfo &s = *m_line.style;
    static const std::map<std::string_view, std::function<NodeValue(const Unit &, const Unit &,
                                                                             const karaoke_layout::StyleInfo &,
                                                                             const karaoke_layout::Line &)>>
        kFields{
            {"text", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.text); }},
            {"i", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.i); }},
            {"n", [](auto &, auto &, auto &, auto &line) { return NodeValue(double(line.syln)); }},
            {"start", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.start); }},
            {"end", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.end); }},
            {"duration", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.duration); }},
            {"kdur", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.kdur); }},
            {"mid", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.mid); }},
            {"left", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.left); }},
            {"center", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.center); }},
            {"right", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.right); }},
            {"width", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.width); }},
            {"top", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.top); }},
            {"middle", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.middle); }},
            {"bottom", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.bottom); }},
            {"height", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.height); }},
            {"x", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.x); }},
            {"y", [](auto &u, auto &, auto &, auto &) { return NodeValue(u.y); }},
            {"position", [](auto &u, auto &, auto &, auto &) { return NodeValue(NodePoint{u.x, u.y}); }},
            {"layer", [](auto &, auto &, auto &, auto &line) { return NodeValue(double(line.macro.layer)); }},
            {"line_index", [](auto &, auto &, auto &, auto &line) { return NodeValue(line.li); }},
            {"line_start", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.start); }},
            {"line_end", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.end); }},
            {"line_duration", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.duration); }},
            {"line_left", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.left); }},
            {"line_center", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.center); }},
            {"line_right", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.right); }},
            {"line_width", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.width); }},
            {"line_top", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.top); }},
            {"line_middle", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.middle); }},
            {"line_bottom", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.bottom); }},
            {"line_height", [](auto &, auto &l, auto &, auto &) { return NodeValue(l.height); }},
            {"style_fontsize", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.fontsize); }},
            {"style_scale_x", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.scaleX); }},
            {"style_scale_y", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.scaleY); }},
            {"style_spacing", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.spacing); }},
            {"style_angle", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.angle); }},
            {"style_outline", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.outline); }},
            {"style_shadow", [](auto &, auto &, auto &s, auto &) { return NodeValue(s.shadow); }},
            {"style_alignment", [](auto &, auto &, auto &s, auto &) { return NodeValue(double(s.align)); }},
            {"style_primary", [](auto &, auto &, auto &s, auto &) { return NodeValue(nodeColour(s.primary)); }},
            {"style_secondary", [](auto &, auto &, auto &s, auto &) { return NodeValue(nodeColour(s.secondary)); }},
            {"style_outline_colour",
             [](auto &, auto &, auto &s, auto &) { return NodeValue(nodeColour(s.outlineColour)); }},
            {"style_back", [](auto &, auto &, auto &s, auto &) { return NodeValue(nodeColour(s.back)); }},
            {"line_alignment", [](auto &, auto &, auto &s, auto &line) { return NodeValue(double(lineAlignment(line, s))); }},
        };
    return kFields.at(port)(u, l, s, m_line);
}

std::string Evaluator::sourceTagsOf(const Element &e) const
{
    const auto unit = e.kind == UnitKind::Line ? node_source_tags::SourceUnit::Line
                    : e.kind == UnitKind::Char ? node_source_tags::SourceUnit::Char
                    : e.kind == UnitKind::Furi ? node_source_tags::SourceUnit::Furi
                                               : node_source_tags::SourceUnit::Syl;
    const std::string_view sylRaw =
        e.syl >= 0 && static_cast<std::size_t>(e.syl) < m_line.syls.size() ? m_line.syls[e.syl].raw : std::string_view();
    std::size_t charOffset = 0;
    if (e.kind == UnitKind::Char && e.syl >= 0 && static_cast<std::size_t>(e.syl) < m_line.chars.size())
        for (int i = 0; i < e.ch && static_cast<std::size_t>(i) < m_line.chars[e.syl].size(); ++i)
            charOffset += m_line.chars[e.syl][i].text.size();
    return node_source_tags::unitSourceTags(m_line.macro.text, unit, e.syl, sylRaw, charOffset);
}

NodeValue Evaluator::sourceTag(std::string_view port, const Element &e) const
{
    const Unit &u = unitOf(e);
    const node_source_tags::SourceTagValues v =
        node_source_tags::readSourceTags(sourceTagsOf(e), *m_line.style, u.x, u.y);
    if (port == "position")
        return v.position;
    if (port == "origin")
        return v.origin;
    if (port == "primary")
        return v.primary;
    if (port == "secondary")
        return v.secondary;
    if (port == "outline")
        return v.outline;
    if (port == "back")
        return v.back;
    if (port == "primary_alpha")
        return v.primaryAlpha;
    if (port == "secondary_alpha")
        return v.secondaryAlpha;
    if (port == "outline_alpha")
        return v.outlineAlpha;
    if (port == "back_alpha")
        return v.backAlpha;
    if (port == "size")
        return v.size;
    if (port == "scale_x")
        return v.scaleX;
    if (port == "scale_y")
        return v.scaleY;
    if (port == "rotation")
        return v.rotation;
    if (port == "alignment")
        return v.alignment;
    return v.hasPosition;
}

NodeValue Evaluator::join(int node, const Element &)
{
    const CNode &n = m_c.nodes[node];
    std::string out;
    for (const Element &sub : expand(n.inputs[n.in("units")].node)) {
        Memo memo(static_cast<std::size_t>(m_c.slots));
        std::string tags = get<NodeTags>(node, "tags", sub, memo).text;
        if (sub.keepTags)
            tags = node_source_tags::mergeSourceAndGraphTags(sourceTagsOf(sub), tags);
        if (!tags.empty())
            out += "{" + tags + "}";
        if (wired(node, "text"))
            out += get<std::string>(node, "text", sub, memo);
        else if (n.mode != "none")
            out += n.mode == "raw" ? unitOf(sub).raw : unitOf(sub).text;
    }
    return out;
}

std::vector<Element> Evaluator::build(int node)
{
    const CNode &n = m_c.nodes[node];
    struct ScopeGuard {
        node_build::SeedContext &ctx;
        Memo &lineMemo;
        std::optional<node_build::PieceMove> *&activeMove;
        std::map<int, std::vector<std::vector<NodePoint>>> &movePaths;
        std::size_t &pieceIndex;
        node_build::SeedContext prevCtx;
        Memo prevMemo;
        std::optional<node_build::PieceMove> *prevActiveMove;
        std::map<int, std::vector<std::vector<NodePoint>>> prevMovePaths;
        std::size_t prevPieceIndex;
        ~ScopeGuard()
        {
            ctx = prevCtx;
            lineMemo = std::move(prevMemo);
            activeMove = prevActiveMove;
            movePaths = std::move(prevMovePaths);
            pieceIndex = prevPieceIndex;
        }
    };
    const auto buildScope = node_random::scope(n.text).value_or(node_random::Scope::Element);
    ScopeGuard guard{m_seedCtx, m_lineMemo, m_activePieceMove, m_moveLuaPaths, m_pieceIndex,
                     m_seedCtx, Memo(static_cast<std::size_t>(m_c.slots)), m_activePieceMove, {}, m_pieceIndex};
    std::swap(m_lineMemo, guard.prevMemo);
    std::swap(m_moveLuaPaths, guard.prevMovePaths);
    m_activePieceMove = nullptr;
    m_seedCtx = {guard.prevCtx.seedOffset + static_cast<std::uint64_t>(static_cast<std::int64_t>(n.number)),
                 buildScope, n.mode};

    const std::vector<Element> pieces = expand(n.inputs[n.in("units")].node);
    if (pieces.empty())
        return {};
    std::vector<node_build::PieceTiming> timings;
    timings.reserve(pieces.size());
    const double lineStart = static_cast<double>(m_line.macro.startMs);
    for (const Element &p : pieces) {
        double s = 0, e = 0;
        bool fromFrames = false;
        for (auto it = p.loops.rbegin(); it != p.loops.rend(); ++it) {
            if (m_c.nodes[it->node].kind == Kind::Frames) {
                s = it->start;
                e = it->end;
                fromFrames = true;
                break;
            }
        }
        if (!fromFrames) {
            const Unit &u = unitOf(p);
            s = lineStart + u.relStart;
            e = lineStart + u.relEnd;
        }
        timings.push_back({{static_cast<int>(p.kind), p.syl, p.ch, p.furi}, s, e});
    }

    const std::vector<node_build::PieceGroup> groups = node_build::groupPieces(timings, n.mode);
    const auto luaIt = m_c.buildLua.find(node);
    std::vector<Element> out;
    out.reserve(groups.size());
    for (const node_build::PieceGroup &g : groups) {
        if (!g.valid) {
            m_problems.add(n.graph->id, "got a piece time that is not a number");
            continue;
        }
        std::vector<Element> groupElems;
        groupElems.reserve(g.pieces.size());
        for (std::size_t k = 0; k < g.pieces.size(); ++k) {
            Element pe = pieces[g.pieces[k]];
            pe.pieceOwner = node;
            pe.pieceSpan = g.offsets[k];
            groupElems.push_back(std::move(pe));
        }
        std::vector<Memo> memos(groupElems.size(), Memo(static_cast<std::size_t>(m_c.slots)));
        if (luaIt != m_c.buildLua.end()) {
            for (const int lua : luaIt->second)
                if (!luaBatch(lua, groupElems, memos))
                    return {};
        }
        m_moveLuaPaths.clear();
        if (const auto moveLuaIt = m_c.buildMoveLua.find(node); moveLuaIt != m_c.buildMoveLua.end()) {
            const auto unitFields = node_build::moveUnitInfoFields();
            for (const int moveNode : moveLuaIt->second) {
                const CNode &mn = m_c.nodes[moveNode];
                std::vector<node_build::MoveLuaPiece> luaPieces;
                luaPieces.reserve(groupElems.size());
                for (std::size_t k = 0; k < groupElems.size(); ++k) {
                    const double tStart = mn.flag ? number(moveNode, "t1", groupElems[k], memos[k])
                                                  : groupElems[k].pieceSpan->first;
                    const double tEnd = mn.flag ? number(moveNode, "t2", groupElems[k], memos[k])
                                                : groupElems[k].pieceSpan->second;
                    std::vector<NodeValue> uvals;
                    uvals.reserve(unitFields.size());
                    for (const auto &[fname, _] : unitFields)
                        uvals.push_back(info(fname, groupElems[k]));
                    luaPieces.push_back({double(k + 1), double(groupElems.size()), tStart, tEnd, std::move(uvals)});
                }
                bool stops = false;
                auto res = node_build::evalMovePathExpression(m_lua, mn.graph->id, mn.text, luaPieces, stops);
                if (!res) {
                    if (stops)
                        m_luaStopped = true;
                    m_problems.add(mn.graph->id, res.error());
                    if (stops)
                        return {};
                } else {
                    m_moveLuaPaths.emplace(moveNode, std::move(*res));
                }
            }
        }
        node_build::BuiltLine &built = m_built.emplace_back();
        built.startMs = g.startMs;
        built.endMs = g.endMs;
        built.pieces.reserve(groupElems.size());
        for (std::size_t k = 0; k < groupElems.size(); ++k) {
            const Element &pe = groupElems[k];
            Memo &memo = memos[k];
            node_build::BuiltPiece bp;
            m_pieceIndex = k;
            m_activePieceMove = &bp.move;
            bp.tags = get<NodeTags>(node, "tags", pe, memo).text;
            m_activePieceMove = nullptr;
            if (bp.move)
                built.hasPieceMoves = true;
            if (pe.keepTags)
                bp.tags = node_source_tags::mergeSourceAndGraphTags(sourceTagsOf(pe), bp.tags);
            if (wired(node, "text")) {
                bp.hasExplicitText = true;
                bp.text = get<std::string>(node, "text", pe, memo);
            } else if (wired(node, "drawing")) {
                bp.drawing = get<NodeDrawing>(node, "drawing", pe, memo);
            } else {
                const Unit &u = unitOf(pe);
                bp.unitText = u.text;
                bp.unitRaw = u.raw;
            }
            built.pieces.push_back(std::move(bp));
        }
        Element elem;
        if (n.mode == "unit") {
            const Element &first = pieces[g.pieces.front()];
            elem.kind = first.kind;
            elem.syl = first.syl;
            elem.ch = first.ch;
            elem.furi = first.furi;
            elem.index = first.index;
            elem.count = first.count;
        } else {
            elem.kind = UnitKind::Line;
        }
        elem.built = &built;
        out.push_back(std::move(elem));
    }
    return out;
}

shape::Contours contoursAt(const NodeDrawing &d)
{
    shape::Contours contours = shape::readDrawing(d.commands);
    if (d.scale > 1) {
        const double unit = std::ldexp(1.0, 1 - d.scale);
        for (shape::Contour &c : contours)
            for (shape::Point &p : c)
                p = {p.x * unit, p.y * unit};
    }
    return contours;
}

NodeDrawing combinedShape(std::string_view op, const NodeDrawing &a, const NodeDrawing &b)
{
    const shape::Combine how = op == "subtract"    ? shape::Combine::Subtract
                               : op == "intersect" ? shape::Combine::Intersect
                               : op == "exclude"   ? shape::Combine::Exclude
                                                   : shape::Combine::Unite;
    return {shape::writeDrawing(shape::combine(contoursAt(a), contoursAt(b), how)), 1};
}

bool styleFlag(const std::vector<std::string> &fields, std::size_t at)
{
    if (at >= fields.size())
        return false;
    const double v = std::strtod(fields[at].c_str(), nullptr);
    return v == -1 || v == 1 || v >= 700;
}

shape::GlyphStyle glyphStyleOf(const karaoke_layout::StyleInfo &s)
{
    shape::GlyphStyle g;
    g.family = s.fields.size() > 1 ? s.fields[1] : std::string();
    g.size = s.fontsize;
    g.bold = styleFlag(s.fields, 7);
    g.italic = styleFlag(s.fields, 8);
    g.underline = styleFlag(s.fields, 9);
    g.strikeOut = styleFlag(s.fields, 10);
    g.scaleX = s.scaleX;
    g.scaleY = s.scaleY;
    g.spacing = s.spacing;
    return g;
}

NodeValue Evaluator::compute(int node, int port, const Element &e, Memo &memo)
{
    const CNode &n = m_c.nodes[node];
    const auto num = [&](std::string_view name) { return number(node, name, e, memo); };
    const auto before = [&]() { return get<NodeTags>(node, "before", e, memo).text; };
    switch (n.kind) {
    case Kind::ForEach:
        return double(port == 1 ? e.index : e.count);
    case Kind::Repeat:
    case Kind::Frames:
    case Kind::ClipGradient:
    case Kind::Array:
    case Kind::Particles:
    case Kind::Highlights: {
        const Loop *loop = loopOf(e, node);
        if (!loop) {
            m_problems.add(n.graph->id, "was read outside its units");
            return constantOf(Json(), n.ports.outputs[port].type);
        }
        const std::string &name = n.ports.outputs[port].name;
        if (n.kind == Kind::Repeat)
            return double(name == "j" ? loop->index : loop->count);
        return loopOutput(n, *loop, name, e);
    }
    case Kind::Info:
        return info(n.ports.outputs[port].name, e);
    case Kind::SourceTags:
        return sourceTag(n.ports.outputs[port].name, e);
    case Kind::Number:
    case Kind::Text:
    case Kind::Colour:
        return constantOf(nodeField(*n.graph, "value"), n.ports.outputs.front().type);
    case Kind::Point:
        return NodePoint{num("x"), num("y")};
    case Kind::Choose: {
        const double index = num("index");
        if (!std::isfinite(index) || n.list.empty()) {
            m_problems.add(n.graph->id, "has no value at that place");
            return n.list.empty() ? constantOf(Json(), n.ports.outputs.front().type) : n.list.front();
        }
        const auto count = static_cast<std::int64_t>(n.list.size());
        const auto k = static_cast<std::int64_t>(std::floor(index)) - 1;
        return n.list[static_cast<std::size_t>(((k % count) + count) % count)];
    }
    case Kind::Calculate: {
        node_math::Operands in{.ease = n.text};
        const node_math::Operation *op = node_math::operation(n.mode);
        for (const node_math::OperationInput &input : op ? op->inputs : std::span<const node_math::OperationInput>{}) {
            if (node_math::pointInput(input.port)) {
                const NodePoint p = get<NodePoint>(node, input.port, e, memo);
                node_math::pointInput(in, input.port) = {p.x, p.y};
            } else {
                node_math::numberInput(in, input.port) = num(input.port);
            }
        }
        node_math::Result r = node_math::calculated(n.mode, in);
        if (r.problem)
            m_problems.add(n.graph->id, std::move(*r.problem));
        return r.value;
    }
    case Kind::Compare: {
        const double a = num("a"), b = num("b");
        const std::string &op = n.mode;
        return op == "less"               ? a < b
               : op == "less_or_equal"    ? a <= b
               : op == "equal"            ? a == b
               : op == "not_equal"        ? a != b
               : op == "greater_or_equal" ? a >= b
                                          : a > b;
    }
    case Kind::Progress: {
        const double index = num("index"), count = num("count");
        return node_math::eased(count > 1 ? (index - 1) / (count - 1) : 0.0, n.mode);
    }
    case Kind::Random: {
        const double lo = num("min"), hi = num("max"), step = num("step");
        const double u = node_random::unitDraw(seeded(n, e, n.mode));
        if (step > 0) {
            const double steps = std::floor((hi - lo) / step);
            return lo + std::floor(u * (steps + 1)) * step;
        }
        return lo + u * (hi - lo);
    }
    case Kind::Retime: {
        const Unit &u = unitOf(e);
        const double ls = static_cast<double>(m_line.macro.startMs), le = static_cast<double>(m_line.macro.endMs);
        const double a = num("start_offset"), b = num("end_offset");
        const double ss = u.relStart, se = u.relEnd, dur = u.relEnd - u.relStart;
        const std::string &m = n.mode;
        double s = ls, t = le;
        if (m == "syl")
            s = ls + ss + a, t = ls + se + b;
        else if (m == "presyl")
            s = ls + ss + a, t = ls + ss + b;
        else if (m == "postsyl")
            s = ls + se + a, t = ls + se + b;
        else if (m == "line")
            s = ls + a, t = le + b;
        else if (m == "preline")
            s = ls + a, t = ls + b;
        else if (m == "postline")
            s = le + a, t = le + b;
        else if (m == "start2syl")
            s = ls + a, t = ls + ss + b;
        else if (m == "syl2end")
            s = ls + se + a, t = le + b;
        else if (m == "set")
            s = a, t = b;
        else if (m == "sylpct")
            s = ls + ss + a * dur / 100, t = ls + ss + b * dur / 100;
        return port == 0 ? s : t;
    }
    case Kind::Stagger: {
        const double index = num("index"), count = num("count"), step = num("step");
        if (n.mode == "end")
            return (count - index) * step;
        if (n.mode == "centre")
            return std::fabs(index - (count + 1) / 2) * step;
        return (index - 1) * step;
    }
    case Kind::Tag: {
        const std::string &tag = n.mode;
        std::string out = before();
        if (tag == "raw")
            return NodeTags{out + get<std::string>(node, "text", e, memo)};
        if (tag == "fn" || tag == "r")
            return NodeTags{out + "\\" + tag + get<std::string>(node, "text", e, memo)};
        if (tag == "pos" || tag == "org") {
            const NodePoint p = get<NodePoint>(node, "point", e, memo);
            return NodeTags{out + "\\" + tag + "(" + numberText(p.x) + "," + numberText(p.y) + ")"};
        }
        if (tag == "clip" || tag == "iclip") {
            if (wired(node, "drawing") || !n.text.empty())
                return NodeTags{out + clipTagOf(tag, get<NodeDrawing>(node, "drawing", e, memo))};
            const NodePoint a = get<NodePoint>(node, "point", e, memo), b = get<NodePoint>(node, "point2", e, memo);
            return NodeTags{out + "\\" + tag + "(" + numberText(a.x) + "," + numberText(a.y) + "," +
                            numberText(b.x) + "," + numberText(b.y) + ")"};
        }
        if (tag == "fade") {
            std::string args;
            for (std::size_t k = 0; k < n.list.size(); ++k) {
                if (k)
                    args += ',';
                args += numberText(std::get<double>(n.list[k]));
            }
            return NodeTags{out + "\\fade(" + args + ")"};
        }
        if (tag == "c" || (tag.size() == 2 && tag[1] == 'c'))
            return NodeTags{out + "\\" + tag + assColour(get<NodeColour>(node, "colour", e, memo))};
        if (tag == "alpha" || (tag.size() == 2 && tag[1] == 'a'))
            return NodeTags{out + "\\" + tag + assAlpha(num("alpha"))};
        return NodeTags{out + "\\" + tag + numberText(num("value"))};
    }
    case Kind::Tags: {
        std::string out = before();
        for (const CNode::TagRow &row : n.tagRows) {
            const TagSpec *spec = nodeTagSpec(row.tag);
            if (!spec)
                continue;
            const bool fromPort = row.input && wired(node, row.tag);
            switch (spec->kind) {
            case TagValueKind::Raw:
                out += fromPort ? get<std::string>(node, row.tag, e, memo) : row.value.asString();
                break;
            case TagValueKind::Font:
            case TagValueKind::Style:
                out += "\\" + row.tag + (fromPort ? get<std::string>(node, row.tag, e, memo) : row.value.asString());
                break;
            case TagValueKind::Point: {
                const NodePoint p = fromPort ? get<NodePoint>(node, row.tag, e, memo)
                                             : NodePoint{row.value.asArray()[0].asNumber(), row.value.asArray()[1].asNumber()};
                out += "\\" + row.tag + "(" + numberText(p.x) + "," + numberText(p.y) + ")";
                break;
            }
            case TagValueKind::Clip:
                if (fromPort) {
                    out += clipTagOf(row.tag, get<NodeDrawing>(node, row.tag, e, memo));
                } else if (row.value.isString()) {
                    out += "\\" + row.tag + "(" + row.value.asString() + ")";
                } else {
                    const auto &a = row.value.asArray();
                    out += "\\" + row.tag + "(" + numberText(a[0].asNumber()) + "," + numberText(a[1].asNumber()) + "," +
                           numberText(a[2].asNumber()) + "," + numberText(a[3].asNumber()) + ")";
                }
                break;
            case TagValueKind::Fade7:
                if (fromPort) {
                    out += "\\fade(" + get<std::string>(node, row.tag, e, memo) + ")";
                } else {
                    std::string args;
                    for (std::size_t k = 0; k < row.value.asArray().size(); ++k) {
                        if (k)
                            args += ',';
                        args += numberText(row.value.asArray()[k].asNumber());
                    }
                    out += "\\fade(" + args + ")";
                }
                break;
            case TagValueKind::Colour:
                out += "\\" + row.tag + assColour(fromPort ? get<NodeColour>(node, row.tag, e, memo) : colourOf(row.value));
                break;
            case TagValueKind::Alpha:
                out += "\\" + row.tag + assAlpha(fromPort ? num(row.tag) : row.value.asNumber());
                break;
            case TagValueKind::Number:
            case TagValueKind::Integer:
                out += "\\" + row.tag + numberText(fromPort ? num(row.tag) : row.value.asNumber());
                break;
            }
        }
        return NodeTags{std::move(out)};
    }
    case Kind::Move: {
        const auto relativePlace = [&]() {
            const Unit &u = unitOf(e);
            const double rot = num("rotation"), sc = num("scale");
            const double rad = rot * std::numbers::pi / 180.0;
            const double c = std::cos(rad), s = std::sin(rad), k = sc / 100.0;
            return [u, c, s, k](NodePoint o) -> NodePoint {
                return {u.x + toThousandths((o.x * c + o.y * s) * k),
                        u.y + toThousandths((-o.x * s + o.y * c) * k)};
            };
        };
        if (n.mode == "pieces") {
            if (!m_activePieceMove) {
                m_problems.add(n.graph->id, "moves pieces only inside a Build");
                return NodeTags{before()};
            }
            const double tStart = n.flag ? num("t1") : (e.pieceSpan ? e.pieceSpan->first : 0.0);
            const double tEnd = n.flag ? num("t2") : (e.pieceSpan ? e.pieceSpan->second : 0.0);
            if (!std::isfinite(tStart) || !std::isfinite(tEnd)) {
                m_problems.add(n.graph->id, "got a time that is not a number");
                return NodeTags{before()};
            }
            std::vector<NodePoint> points;
            if (isLuaNode(*n.graph)) {
                const auto it = m_moveLuaPaths.find(node);
                if (it == m_moveLuaPaths.end() || m_pieceIndex >= it->second.size())
                    return NodeTags{before()};
                points = it->second[m_pieceIndex];
            } else {
                const auto parsed = parseMovePath(n.movePath);
                if (!parsed) {
                    m_problems.add(n.graph->id, parsed.error());
                    return NodeTags{before()};
                }
                points.reserve(parsed->size());
                if (n.relative) {
                    const auto place = relativePlace();
                    for (const auto &[px, py] : *parsed)
                        points.push_back(place({px, py}));
                } else {
                    for (const auto &[px, py] : *parsed)
                        points.push_back({px, py});
                }
            }
            *m_activePieceMove = node_build::PieceMove{n.graph->id, std::move(points), n.moveTiming, tStart, tEnd};
            return NodeTags{before() + std::string(1, node_build::kMoveSentinel)};
        }
        NodePoint a = get<NodePoint>(node, "from", e, memo), b = get<NodePoint>(node, "to", e, memo);
        if (n.relative) {
            const auto place = relativePlace();
            a = place(a);
            b = place(b);
        }
        std::string out = before() + "\\move(" + numberText(a.x) + "," + numberText(a.y) + "," + numberText(b.x) +
                          "," + numberText(b.y);
        if (n.flag)
            out += "," + numberText(num("t1")) + "," + numberText(num("t2"));
        return NodeTags{out + ")"};
    }
    case Kind::Fade:
        return NodeTags{before() + "\\fad(" + numberText(num("fade_in")) + "," + numberText(num("fade_out")) + ")"};
    case Kind::Transform: {
        std::string out = before() + "\\t(";
        if (n.flag)
            out += numberText(num("t1")) + "," + numberText(num("t2")) + ",";
        if (const double accel = num("accel"); accel != 1)
            out += numberText(accel) + ",";
        return NodeTags{out + get<NodeTags>(node, "tags", e, memo).text + ")"};
    }
    case Kind::Gradient:
        return gradientAt(n.list, num("progress"));
    case Kind::Shape:
        return NodeDrawing{n.text, static_cast<int>(n.number)};
    case Kind::TextShape:
        return textShape(node, port, e, memo);
    case Kind::CombineShapes:
        return combinedShape(n.mode, get<NodeDrawing>(node, "a", e, memo), get<NodeDrawing>(node, "b", e, memo));
    case Kind::AudioPeaks:
        return audioPeak(node, port, e, memo);
    case Kind::Join:
        return join(node, e);
    case Kind::Build:
        if (e.pieceOwner != node || !e.pieceSpan) {
            m_problems.add(n.graph->id, "was read outside its units");
            return 0.0;
        }
        return n.ports.outputs[port].name == "piece_start" ? e.pieceSpan->first : e.pieceSpan->second;
    case Kind::Lua:
        return lua(node, port, e, memo);
    case Kind::Emit:
        break;
    }
    return 0.0;
}

NodeValue Evaluator::audioPeak(int node, int port, const Element &e, Memo &memo)
{
    const CNode &n = m_c.nodes[node];
    if (!m_audio) {
        m_problems.add(n.graph->id, "No audio to read, so the levels are 0.", ProblemSeverity::Warning);
        return 0.0;
    }
    if (!*m_audio || (*m_audio)->sampleRate() <= 0) {
        m_problems.add(n.graph->id, "waits for the audio to open, so it gives 0", ProblemSeverity::Warning);
        return 0.0;
    }
    const Unit &u = unitOf(e);
    const double lineStart = static_cast<double>(m_line.macro.startMs);
    const double start = wired(node, "start") || n.start ? number(node, "start", e, memo) : lineStart + u.relStart;
    const double end = wired(node, "end") || n.end ? number(node, "end", e, memo) : lineStart + u.relEnd;
    if (!std::isfinite(start) || !std::isfinite(end) || end < start || (n.mode == "span" && end <= start))
        return 0.0;
    const double smooth = std::max(0.0, n.number);
    const auto averageBuckets = [&](const AudioPeakBuckets &b) {
        double sumLevel = 0, sumLow = 0, sumHigh = 0;
        for (std::size_t k = 0; k < b.min.size(); ++k) {
            const double lo = b.min[k] / 32768.0, hi = b.max[k] / 32768.0;
            sumLow += lo;
            sumHigh += hi;
            sumLevel += std::max(std::fabs(lo), std::fabs(hi));
        }
        const double count = static_cast<double>(b.min.size());
        return port == 0 ? sumLevel / count : port == 1 ? sumLow / count : sumHigh / count;
    };
    if (n.mode == "span") {
        if (smooth <= 0) {
            const auto peaks = audioPeaks(**m_audio, static_cast<std::int64_t>(std::max(0.0, start)),
                                          static_cast<std::int64_t>(std::max(1.0, end)), 1);
            if (!peaks) {
                m_problems.add(n.graph->id, "reads a span too long while the audio is still loading, so it gives 0",
                               ProblemSeverity::Warning);
                return 0.0;
            }
            return averageBuckets(*peaks);
        }
        const int samples = std::clamp(static_cast<int>(std::llround(smooth / 10.0)) + 1, 3, 65);
        double sumLevel = 0, sumLow = 0, sumHigh = 0;
        for (int k = 0; k < samples; ++k) {
            const double dt = -smooth / 2.0 + smooth * k / (samples - 1);
            const double s0 = start + dt, e0 = end + dt;
            if (e0 <= 0.0)
                continue;
            const auto loMs = static_cast<std::int64_t>(std::max(0.0, s0));
            const auto hiMs = static_cast<std::int64_t>(std::max(double(loMs + 1), e0));
            const auto peaks = audioPeaks(**m_audio, loMs, hiMs, 1);
            if (!peaks) {
                m_problems.add(n.graph->id, "reads a span too long while the audio is still loading, so it gives 0",
                               ProblemSeverity::Warning);
                return 0.0;
            }
            const double lo = peaks->min.front() / 32768.0, hi = peaks->max.front() / 32768.0;
            sumLow += lo;
            sumHigh += hi;
            sumLevel += std::max(std::fabs(lo), std::fabs(hi));
        }
        return (port == 0 ? sumLevel : port == 1 ? sumLow : sumHigh) / samples;
    }
    const double moment = n.mode == "start" ? start : n.mode == "end" ? end : (start + end) / 2.0;
    const double window = std::max(10.0, smooth);
    const double winStart = moment - window / 2.0, winEnd = moment + window / 2.0;
    if (winEnd <= 0.0)
        return 0.0;
    const int buckets = smooth <= 10.0 ? 1 : std::clamp(static_cast<int>(std::llround(window / 10.0)), 1, 256);
    const auto loMs = static_cast<std::int64_t>(std::max(0.0, winStart));
    const auto hiMs = static_cast<std::int64_t>(std::max(double(loMs + 1), winEnd));
    const auto peaks = audioPeaks(**m_audio, loMs, hiMs, buckets);
    if (!peaks) {
        m_problems.add(n.graph->id, "reads a span too long while the audio is still loading, so it gives 0",
                       ProblemSeverity::Warning);
        return 0.0;
    }
    return averageBuckets(*peaks);
}

NodeValue Evaluator::textShape(int node, int port, const Element &e, Memo &memo)
{
    const CNode &n = m_c.nodes[node];
    const std::string text = wired(node, "text") ? get<std::string>(node, "text", e, memo) : unitOf(e).text;
    auto found = m_outlines.find(text);
    if (found == m_outlines.end()) {
        std::optional<shape::TextOutline> outline;
        if (!m_glyphs)
            m_problems.add(n.graph->id, "has no fonts to draw with, so it gives an empty drawing");
        else if (outline = m_glyphs->outline(glyphStyleOf(*m_line.style), text); !outline)
            m_problems.add(n.graph->id, "can't read the Style's font \"" + glyphStyleOf(*m_line.style).family +
                                            "\", so it gives an empty drawing");
        found = m_outlines.emplace(text, outline.value_or(shape::TextOutline{})).first;
    }
    const shape::TextOutline &o = found->second;
    if (port == 1)
        return o.width;
    if (port == 2)
        return o.height;
    return NodeDrawing{o.drawing, 1};
}

NodeValue Evaluator::lua(int node, int port, const Element &e, Memo &memo)
{
    std::vector<Element> one{e};
    std::vector<Memo> memos{memo};
    if (!luaBatch(node, one, memos))
        return constantOf(Json(), m_c.nodes[node].ports.outputs[port].type);
    memo = std::move(memos.front());
    return *memo[static_cast<std::size_t>(m_c.nodes[node].firstSlot + port)];
}

bool Evaluator::luaBatch(int node, const std::vector<Element> &elements, std::vector<Memo> &memos)
{
    const CNode &n = m_c.nodes[node];
    if (!m_lua) {
        m_problems.add(n.graph->id, "has no Lua helper to run it");
        return false;
    }
    LuaNodePort::Call call{n.graph->id, n.text, n.ports.inputs, n.ports.outputs, {}};
    for (std::size_t i = 0; i < elements.size(); ++i) {
        std::vector<NodeValue> row;
        for (const PortSpec &p : n.ports.inputs)
            row.push_back(input(node, p.name, elements[i], memos[i]));
        call.rows.push_back(std::move(row));
    }
    auto result = m_lua->run(call);
    if (!result) {
        m_problems.add(n.graph->id, result.error().message);
        if (result.error().stopsRun)
            m_luaStopped = true;
        return false;
    }
    if (result->size() != elements.size()) {
        m_problems.add(n.graph->id, "gave a wrong number of rows");
        return false;
    }
    for (std::size_t i = 0; i < elements.size(); ++i) {
        if ((*result)[i].size() != n.ports.outputs.size()) {
            m_problems.add(n.graph->id, "gave a wrong number of outputs");
            return false;
        }
        for (std::size_t k = 0; k < n.ports.outputs.size(); ++k)
            memos[i][static_cast<std::size_t>(n.firstSlot) + k] = (*result)[i][k];
    }
    return true;
}

bool Evaluator::emit(int emitRank, std::vector<Generated> &out)
{
    const int node = m_c.emits[emitRank];
    const CNode &n = m_c.nodes[node];
    const std::vector<Element> elements = expand(n.inputs[n.in("units")].node);
    std::vector<Memo> memos(elements.size(), Memo(static_cast<std::size_t>(m_c.slots)));
    for (const int lua : m_c.emitLua[emitRank])
        if (!elements.empty() && !luaBatch(lua, elements, memos))
            return false;
    const std::u8string effect = generatedEffect(m_name);
    for (std::size_t i = 0; i < elements.size(); ++i) {
        if (m_stop && *m_stop)
            return false;
        const Element &e = elements[i];
        Memo &memo = memos[i];
        if (!std::get<bool>(input(node, "when", e, memo)))
            continue;
        const double start = wired(node, "start") ? number(node, "start", e, memo)
                                                  : e.built ? double(e.built->startMs) : double(m_line.macro.startMs);
        const double end = wired(node, "end") ? number(node, "end", e, memo)
                                              : e.built ? double(e.built->endMs) : double(m_line.macro.endMs);
        const double layer = number(node, "layer", e, memo);
        if (!std::isfinite(start) || !std::isfinite(end) || !std::isfinite(layer)) {
            m_problems.add(n.graph->id, "got a time or Layer that is not a number");
            continue;
        }
        std::string tags = get<NodeTags>(node, "tags", e, memo).text;
        std::string text;
        bool formattedBuilt = false;
        if (wired(node, "text")) {
            text = get<std::string>(node, "text", e, memo);
        } else if (wired(node, "drawing")) {
            const NodeDrawing d = get<NodeDrawing>(node, "drawing", e, memo);
            tags += "\\p" + std::to_string(d.scale);
            text = d.commands;
        } else if (e.built) {
            text = node_build::formatBuiltLineWithMoves(
                *e.built, tags, n.mode, m_line, m_extents, m_extentsMutex, m_playResX, m_playResY, m_xFactor,
                [&](const std::string &id, std::string msg) { m_problems.add(id, std::move(msg)); },
                m_trace ? std::function<void(const std::string &, const std::string &)>(
                              [&](const std::string &id, const std::string &resolved) {
                                  m_trace->values[id].try_emplace("tags", NodeTags{resolved});
                              })
                        : std::function<void(const std::string &, const std::string &)>{});
            formattedBuilt = true;
        } else if (n.mode != "none") {
            text = n.mode == "raw" ? unitOf(e).raw : unitOf(e).text;
        }
        if (e.keepTags && !formattedBuilt)
            tags = node_source_tags::mergeSourceAndGraphTags(sourceTagsOf(e), tags);
        MacroDialogueLine d = m_line.macro;
        d.id = 0;
        d.generatedFrom = m_line.macro.id;
        d.comment = false;
        d.layer = static_cast<int>(layer);
        d.startMs = toCentisecondsMs(start);
        d.endMs = toCentisecondsMs(end);
        d.style = narrow(unitOf(e).style);
        d.effect = narrow(effect);
        d.text = formattedBuilt ? std::move(text) : (tags.empty() ? std::string() : "{" + tags + "}") + text;
        d.translation.clear();
        std::vector<int> key;
        key.push_back(e.kind == UnitKind::Line ? 0 : e.kind == UnitKind::Furi ? 2 : 1);
        key.push_back(e.kind == UnitKind::Furi ? e.furi : e.syl);
        key.push_back(emitRank);
        key.push_back(e.ch);
        for (const Loop &l : e.loops)
            key.push_back(l.index);
        out.push_back({std::move(key), lineOfMacro(d)});
    }
    return true;
}

struct LineResult {
    std::vector<Generated> lines;
    std::vector<NodeEffectProblem> problems;
};

std::string audioState(const std::optional<const DisplayAudio *> &audio)
{
    if (!audio)
        return "none";
    if (!*audio)
        return "opening";
    const DisplayAudio &a = **audio;
    return std::to_string(reinterpret_cast<std::uintptr_t>(&a)) + ' ' + std::to_string(a.sampleRate()) + ' ' +
           std::to_string(a.sampleCount()) + ' ' + std::to_string(a.decoded()) + (a.finished() ? " done" : "");
}

std::string cacheKey(const Compiled &c, int emitRank, const karaoke_layout::Line &line, std::u8string_view name,
                     const std::string &audio)
{
    return narrow(name) + '\x1e' + std::to_string(c.flat.seed) + '\x1e' + c.emitSignature[emitRank] + '\x1e' +
           line.signature + '\x1e' + audio;
}

}

bool isTypesettingSource(const core::LineRecord &line)
{
    return !graphNameOf(line) && !templateKindOf(line) && !isGeneratedLine(line) && !line.effect.starts_with(u8"fx ");
}

std::vector<const core::LineRecord *> graphCandidates(const core::Document &document, std::u8string_view style,
                                                      const NodeGraph &graph)
{
    std::vector<const core::LineRecord *> out;
    for (const core::LineRecord *l : document.lines())
        if (graph.target == GraphTarget::Lines ? isTypesettingSource(*l)
                                               : isKaraokeLine(*l) && (graph.allStyles || l->style == style))
            out.push_back(l);
    return out;
}

GraphChoice storedChoice(const core::Document &document, std::u8string_view name, std::u8string_view style,
                         const NodeGraph &graph)
{
    const bool typesetting = graph.target == GraphTarget::Lines;
    const auto &refs = typesetting ? graph.sources : graph.skip;
    const ResolvedLineRefs found = resolveLineRefs(graphCandidates(document, style, graph), refs);
    GraphChoice choice{{found.lines.begin(), found.lines.end()}, found.missing};
    if (!typesetting || !refs.empty())
        return choice;
    std::optional<core::LineId> last;
    for (const core::LineRecord *l : document.lines()) {
        if (isGeneratedBy(*l, name)) {
            if (const auto owner = l->generatedFrom.value != 0 ? std::optional(l->generatedFrom) : last)
                choice.lines.insert(*owner);
            continue;
        }
        last = isTypesettingSource(*l) ? std::optional(l->id) : std::nullopt;
    }
    return choice;
}

std::optional<std::set<core::LineId>> chosenSources(const core::Document &document, std::u8string_view name,
                                                    std::u8string_view style, const NodeGraph &graph)
{
    GraphChoice choice = storedChoice(document, name, style, graph);
    if (graph.target == GraphTarget::Lines)
        return std::move(choice.lines);
    if (choice.lines.empty())
        return std::nullopt;
    std::set<core::LineId> kept;
    for (const core::LineRecord *l : graphCandidates(document, style, graph))
        if (!choice.lines.contains(l->id))
            kept.insert(l->id);
    return kept;
}

NodeEffectRun runNodeEffect(const core::Document &document, std::u8string_view name, std::u8string_view style,
                            const NodeGraph &graph, const NodeEffectOptions &options)
{
    const auto began = std::chrono::steady_clock::now();
    const PluginNodesHeld plugins;
    NodeEffectRun run;
    run.name = std::u8string(name);
    run.complete = !options.sources.has_value();
    run.typesetting = graph.target == GraphTarget::Lines;
    const auto finish = [&]() -> NodeEffectRun {
        run.seconds = std::chrono::duration<double>(std::chrono::steady_clock::now() - began).count();
        return std::move(run);
    };
    if (!isGraphName(name)) {
        run.problems.push_back({{}, std::nullopt, "\"" + narrow(name) + "\" cannot name a graph"});
        return finish();
    }
    for (const GraphProblem &p : validateGraph(graph))
        run.problems.push_back({p.node, std::nullopt, p.port.empty() ? p.message : p.port + " " + p.message});
    if (!options.measure)
        run.problems.push_back({{}, std::nullopt, "no text measurement is available"});
    const bool typesetting = graph.target == GraphTarget::Lines;
    if (typesetting && !options.sources)
        run.problems.push_back({{}, std::nullopt, "targets the Lines you choose, and none were chosen"});
    if (!run.problems.empty())
        return finish();
    const Compiled compiled = compile(*flattenGraph(graph));
    run.problems = compiled.problems;
    if (!run.problems.empty())
        return finish();
    if (!options.trustLua) {
        for (const int lua : compiled.lua)
            if (!pluginOfNodeType(compiled.nodes[lua].graph->type))
                run.problems.push_back({compiled.nodes[lua].graph->id, std::nullopt,
                                        "runs only once you trust this Document's Lua"});
        if (!run.problems.empty())
            return finish();
    }
    run.ran = true;

    karaoke_layout::ExtentsCache extents(*options.measure);
    karaoke_layout::Layout layout(document, extents, options.video);
    if (lacksScriptResolution(writtenScriptResolution(document)))
        run.resolution = layoutResolution(document, options.video);
    std::size_t info = 0, styles = 0;
    for (const auto &section : document.sections())
        for (const auto &record : section.records) {
            if (section.kind == core::SectionKind::ScriptInfo && std::holds_alternative<core::PropertyRecord>(record))
                ++info;
            if (section.kind == core::SectionKind::Styles && std::holds_alternative<core::StyleRecord>(record))
                ++styles;
        }
    double li = static_cast<double>(info + styles + layout.furiganaStylesAdded());
    const bool karaOK = karaoke_templates::documentMode(document, options.newDocument ? karaoke_templates::Mode::KaraOK
                                                                                      : karaoke_templates::Mode::Stock) ==
                        karaoke_templates::Mode::KaraOK;
    std::vector<karaoke_layout::Line> lines;
    std::vector<std::vector<std::string>> layoutProblems;
    for (const core::LineRecord *l : document.lines()) {
        if (isGeneratedBy(*l, name))
            continue;
        li += 1;
        if (typesetting ? !isTypesettingSource(*l)
                        : !isKaraokeLine(*l) || (!graph.allStyles && l->style != style))
            continue;
        if (options.sources && !options.sources->contains(l->id))
            continue;
        std::vector<std::string> problems;
        lines.push_back(layout.line(macroLineOf(*l), li, {.chars = compiled.chars, .karaOK = karaOK}, problems));
        if (typesetting)
            placeTypesettingLine(lines.back());
        layoutProblems.push_back(std::move(problems));
        run.sources.push_back(l->id);
    }

    std::vector<LineResult> results(lines.size());
    std::vector<std::atomic<std::int64_t>> nanos(compiled.emits.size());
    std::vector<std::atomic<std::size_t>> counts(compiled.emits.size());
    std::atomic<bool> luaStopped = false;
    const std::string audio = compiled.audio ? audioState(options.audio) : std::string();
    const auto stopped = [&] { return luaStopped || (options.progress && options.progress->stop); };
    if (options.progress)
        options.progress->total = lines.size();
    std::mutex extentsMutex;
    const auto work = [&](std::size_t i) {
        if (stopped())
            return;
        LineResult &r = results[i];
        RunProblems problems{r.problems, core::LineId{lines[i].macro.id}};
        for (const std::string &p : layoutProblems[i])
            problems.add({}, p);
        Evaluator eval(compiled, lines[i], name, graph.seed, options, &extents, &extentsMutex, layout.resX(),
                       layout.resY(), layout.xFactor(), luaStopped, problems, i == 0 ? options.trace : nullptr);
        for (std::size_t k = 0; k < compiled.emits.size() && !luaStopped; ++k) {
            const auto t0 = std::chrono::steady_clock::now();
            std::vector<Generated> out;
            const std::string key =
                options.cache ? cacheKey(compiled, static_cast<int>(k), lines[i], name, audio) + (typesetting ? "\x1eL" : "")
                              : "";
            bool cached = false;
            if (options.cache) {
                auto &store = options.cache->store();
                std::scoped_lock lock(store.mutex);
                if (const auto it = store.lines.find(key); it != store.lines.end()) {
                    for (const auto &[order, line] : it->second)
                        out.push_back({order, line});
                    cached = true;
                }
            }
            if (!cached) {
                const std::size_t before = r.problems.size();
                eval.emit(static_cast<int>(k), out);
                if (options.cache && r.problems.size() == before) {
                    auto &store = options.cache->store();
                    std::scoped_lock lock(store.mutex);
                    auto &entry = store.lines[key];
                    for (const Generated &g : out)
                        entry.emplace_back(g.key, g.line);
                }
            }
            for (Generated &g : out)
                g.line.generatedFrom = core::LineId{lines[i].macro.id};
            counts[k] += out.size();
            nanos[k] += std::chrono::duration_cast<std::chrono::nanoseconds>(std::chrono::steady_clock::now() - t0)
                            .count();
            for (Generated &g : out)
                r.lines.push_back(std::move(g));
        }
        std::stable_sort(r.lines.begin(), r.lines.end(),
                         [](const Generated &a, const Generated &b) { return a.key < b.key; });
        if (options.progress)
            ++options.progress->done;
    };

    unsigned threads = options.threads ? options.threads : std::max(1u, std::thread::hardware_concurrency());
    if (!compiled.lua.empty())
        threads = 1;
    threads = static_cast<unsigned>(std::min<std::size_t>(threads, lines.size()));
    if (threads <= 1) {
        for (std::size_t i = 0; i < lines.size(); ++i)
            work(i);
    } else {
        std::atomic<std::size_t> next = 0;
        std::vector<std::jthread> pool;
        for (unsigned t = 0; t < threads; ++t)
            pool.emplace_back([&] {
                for (std::size_t i; (i = next++) < lines.size();)
                    work(i);
            });
    }

    std::set<std::u8string> missing;
    for (std::size_t i = 0; i < lines.size(); ++i) {
        for (NodeEffectProblem &p : results[i].problems)
            if (std::ranges::find(run.problems, p) == run.problems.end())
                run.problems.push_back(std::move(p));
        if (!results[i].lines.empty())
            run.applied.insert(core::LineId{lines[i].macro.id});
        for (Generated &g : results[i].lines) {
            if (layout.addedStyle(g.line.style) && missing.insert(g.line.style).second)
                run.styles.push_back(*layout.addedStyle(g.line.style));
            run.lines.push_back(std::move(g.line));
        }
    }
    for (std::size_t k = 0; k < compiled.emits.size(); ++k)
        run.emits.push_back({compiled.nodes[compiled.emits[k]].graph->id, counts[k].load(),
                             static_cast<double>(nanos[k].load()) / 1e9});
    if (stopped()) {
        run.ran = false;
        run.applied.clear();
        run.lines.clear();
        run.styles.clear();
    }
    return finish();
}

std::expected<NodeEffectRun, GraphProblem> runDocumentGraph(const core::Document &document, core::LineId graphLine,
                                                            const NodeEffectOptions &options)
{
    for (const DocumentGraph &g : documentGraphs(document)) {
        if (g.line != graphLine)
            continue;
        if (!g.graph)
            return std::unexpected(g.graph.error());
        return runNodeEffect(document, g.name, g.style, *g.graph, options);
    }
    return std::unexpected(GraphProblem{{}, {}, "the Line is not a graph Line"});
}

namespace {

bool sameOutput(const core::LineRecord &a, const core::LineRecord &b)
{
    return a.layer.value == b.layer.value && a.start.value == b.start.value && a.end.value == b.end.value &&
           a.style == b.style && a.actor == b.actor && a.marginLeft.value == b.marginLeft.value &&
           a.marginRight.value == b.marginRight.value && a.marginVertical.value == b.marginVertical.value &&
           a.text == b.text;
}

bool applyTypesetting(core::Document &document, const NodeEffectRun &run)
{
    const std::set<core::LineId> sources(run.sources.begin(), run.sources.end());
    std::set<core::LineId> old;
    std::optional<core::LineId> following;
    for (const core::LineRecord *l : document.lines()) {
        if (!isGeneratedBy(*l, run.name)) {
            following = sources.contains(l->id) ? std::optional(l->id) : std::nullopt;
            continue;
        }
        const std::optional<core::LineId> owner =
            l->generatedFrom.value != 0 ? std::optional(l->generatedFrom) : following;
        if (owner && sources.contains(*owner))
            old.insert(l->id);
    }
    if (old.empty() && run.lines.empty())
        return false;
    for (const auto &fields : run.styles)
        document.appendStyle(fields);
    std::map<core::LineId, core::LineId> lastOf;
    for (const core::LineRecord &line : run.lines) {
        const auto at = lastOf.find(line.generatedFrom);
        const core::LineId after = at != lastOf.end() ? at->second : line.generatedFrom;
        const auto id = document.insertLineAfter(after, line);
        if (!id)
            return false;
        lastOf[line.generatedFrom] = *id;
    }
    document.removeLinesIf([&](const core::LineRecord &l) { return old.contains(l.id); });
    for (const core::LineId id : run.applied)
        document.editLine(id, [](core::LineRecord &line) { line.comment = true; });
    return true;
}

bool applyRunLines(core::Document &document, const NodeEffectRun &run, const NodeEffectRun *owners)
{
    if (run.typesetting)
        return applyTypesetting(document, run);
    std::map<core::LineId, core::LineId> ownerOf;
    if (owners) {
        boost::dynamic_bitset<> used(owners->lines.size());
        for (const core::LineRecord *l : document.lines()) {
            if (!isGeneratedBy(*l, run.name) || l->generatedFrom.value != 0)
                continue;
            for (std::size_t k = 0; k < owners->lines.size(); ++k)
                if (!used[k] && sameOutput(*l, owners->lines[k])) {
                    used[k] = true;
                    ownerOf[l->id] = owners->lines[k].generatedFrom;
                    break;
                }
        }
    }
    const std::set<core::LineId> sources(run.sources.begin(), run.sources.end());
    std::set<core::LineId> old;
    std::optional<core::LineId> anchor;
    for (const core::LineRecord *l : document.lines()) {
        if (!isGeneratedBy(*l, run.name))
            continue;
        const auto owner = ownerOf.find(l->id);
        const core::LineId source = owner != ownerOf.end() ? owner->second : l->generatedFrom;
        if (!run.complete && !sources.contains(source))
            continue;
        old.insert(l->id);
        if (!anchor)
            anchor = l->id;
    }
    if (old.empty() && run.lines.empty())
        return false;
    for (const auto &fields : run.styles)
        document.appendStyle(fields);
    for (const core::LineRecord &line : run.lines) {
        if (!(anchor ? document.insertLineBefore(*anchor, line) : document.appendLine(line)))
            return false;
    }
    document.removeLinesIf([&](const core::LineRecord &l) { return old.contains(l.id); });
    for (const core::LineRecord *l : document.lines())
        if (run.applied.contains(l->id) && (!l->comment || l->effect != u8"karaoke"))
            document.editLine(l->id, [](core::LineRecord &line) {
                line.comment = true;
                line.effect = u8"karaoke";
            });
    return true;
}

}

bool applyNodeEffect(core::Document &document, const NodeEffectRun &run, const NodeEffectRun *owners)
{
    if (!run.ran || !applyRunLines(document, run, owners))
        return false;
    if (run.resolution && !run.lines.empty())
        stampScriptResolution(document, *run.resolution);
    return true;
}

std::expected<void, CommandRefusal> applyNodeEffect(EditSession &session, const NodeEffectRun &run,
                                                    const NodeEffectRun *owners)
{
    Command command;
    command.name = "Apply node effect";
    command.expectedRevision = session.revision();
    command.apply = [&](core::Document &document) { return applyNodeEffect(document, run, owners); };
    return session.run(command);
}

namespace {

struct Scalar {
    std::optional<NodeValue> constant;
    std::string lua;
    bool var = false;
};

struct PointSym {
    Scalar x, y;
};

using Sym = std::variant<Scalar, PointSym, NodeTags, NodeDrawing>;

enum class Scope { Line, Unit };

struct Context {
    Scope scope = Scope::Unit;
    int loop = kUnwired;
};

std::string luaString(std::string_view s)
{
    std::string out = "\"";
    for (const char c : s) {
        if (c == '"' || c == '\\')
            out += '\\';
        out += c == '\n' ? std::string("\\n") : std::string(1, c);
    }
    return out + "\"";
}

Scalar luaScalar(std::string code)
{
    return {std::nullopt, std::move(code), false};
}

Scalar variable(std::string_view name)
{
    return {std::nullopt, "$" + std::string(name), true};
}

std::string operand(const Scalar &s)
{
    if (!s.constant)
        return s.var ? "(" + s.lua + ")" : s.lua;
    if (const auto *v = std::get_if<double>(&*s.constant))
        return *v < 0 ? "(" + numberText(*v) + ")" : numberText(*v);
    if (const auto *b = std::get_if<bool>(&*s.constant))
        return *b ? "true" : "false";
    if (const auto *t = std::get_if<std::string>(&*s.constant))
        return luaString(*t);
    if (const auto *c = std::get_if<NodeColour>(&*s.constant))
        return luaString(assColour(*c));
    return "nil";
}

std::optional<double> constantNumber(const Scalar &s)
{
    if (s.constant)
        if (const auto *v = std::get_if<double>(&*s.constant))
            return *v;
    return std::nullopt;
}

bool templateSafe(std::string_view text)
{
    return text.find('!') == std::string_view::npos && text.find('$') == std::string_view::npos;
}

bool isLineTemplateKeyword(std::string_view word)
{
    constexpr std::string_view kKeywords[] = {"pre-line", "line", "syl", "furi", "char", "all", "repeat",
                                              "loop", "notext", "keeptags", "noblank", "multi", "fx", "fxgroup"};
    return std::ranges::find(kKeywords, word) != std::end(kKeywords);
}

std::string templateId(std::u8string_view graph, std::string_view emit)
{
    std::string out;
    for (const char c : narrow(graph) + "_" + std::string(emit)) {
        const auto u = static_cast<unsigned char>(c);
        out += std::isalnum(u) && u < 0x80 ? static_cast<char>(std::tolower(u)) : '_';
    }
    return isLineTemplateKeyword(out) ? out + "_" : out;
}

class TemplateWriter {
public:
    TemplateWriter(const Compiled &c, std::u8string_view name, bool allStyles, TemplateFormat format)
        : m_c(c), m_name(name), m_allStyles(allStyles), m_karaOK(format == TemplateFormat::KaraOK)
    {
    }

    std::vector<TemplateLine> lines()
    {
        std::vector<TemplateLine> out;
        for (const int emit : m_c.emits)
            if (auto more = emitLines(emit))
                out.insert(out.end(), more->begin(), more->end());
        return out;
    }

    std::vector<NodeEffectProblem> problems;

private:
    const CNode &node(int i) const { return m_c.nodes[static_cast<std::size_t>(i)]; }
    const CNode::Input &wire(int i, std::string_view port) const { return node(i).inputs[node(i).in(port)]; }
    bool wired(int i, std::string_view port) const { return wire(i, port).node != kUnwired; }

    std::nullopt_t refuse(int i, std::string message)
    {
        NodeEffectProblem p{node(i).graph->id, std::nullopt, std::move(message)};
        if (std::ranges::find(problems, p) == problems.end())
            problems.push_back(std::move(p));
        return std::nullopt;
    }

    std::optional<Sym> input(int i, std::string_view port, const Context &ctx)
    {
        const CNode::Input &in = wire(i, port);
        if (in.node != kUnwired)
            return output(in.node, in.port, ctx);
        if (const auto *p = std::get_if<NodePoint>(&in.constant))
            return PointSym{Scalar{p->x}, Scalar{p->y}};
        if (const auto *t = std::get_if<NodeTags>(&in.constant))
            return *t;
        if (const auto *d = std::get_if<NodeDrawing>(&in.constant))
            return *d;
        return Scalar{in.constant};
    }

    template <typename T> std::optional<T> get(int i, std::string_view port, const Context &ctx)
    {
        auto sym = input(i, port, ctx);
        if (!sym)
            return std::nullopt;
        if (auto *v = std::get_if<T>(&*sym))
            return std::move(*v);
        return refuse(i, "reads " + std::string(port) + " of a type the template can't write");
    }

    std::optional<std::string> text(int i, const Scalar &s, PortType type)
    {
        if (s.constant) {
            if (const auto *v = std::get_if<double>(&*s.constant))
                return type == PortType::Alpha ? assAlpha(*v) : numberText(*v);
            if (const auto *c = std::get_if<NodeColour>(&*s.constant))
                return assColour(*c);
            if (const auto *t = std::get_if<std::string>(&*s.constant)) {
                if (!templateSafe(*t))
                    return refuse(i, "writes a ! or $, which the templater reads as code");
                return *t;
            }
            return refuse(i, "writes a value the template can't hold");
        }
        if (s.var && type != PortType::Alpha)
            return s.lua;
        if (type == PortType::Alpha)
            return "!string.format(\"&H%02X&\", math.max(0, math.min(255, math.floor(" + operand(s) + " + 0.5))))!";
        return "!" + s.lua + "!";
    }

    std::optional<std::string> textOf(int i, std::string_view port, PortType type, const Context &ctx)
    {
        auto s = get<Scalar>(i, port, ctx);
        return s ? text(i, *s, type) : std::nullopt;
    }

    std::optional<std::string> pointText(int i, std::string_view port, const Context &ctx)
    {
        auto p = get<PointSym>(i, port, ctx);
        if (!p)
            return std::nullopt;
        auto x = text(i, p->x, PortType::Number), y = text(i, p->y, PortType::Number);
        if (!x || !y)
            return std::nullopt;
        return *x + "," + *y;
    }

    std::optional<Sym> output(int i, int port, const Context &ctx)
    {
        const CNode &n = node(i);
        const std::string &name = n.ports.outputs[static_cast<std::size_t>(port)].name;
        switch (n.kind) {
        case Kind::Repeat:
            if (i != ctx.loop)
                return refuse(i, "is read outside its units");
            if (name == "j")
                return luaScalar("j");
            if (name == "count")
                return luaScalar("maxj");
            return refuse(i, "gives its units only to an Emit");
        case Kind::Info:
            return info(i, name, ctx);
        case Kind::SourceTags:
            return refuse(i, "Keeping the source Line's tags has no template form: the templater doesn't read them back.");
        case Kind::Number:
        case Kind::Text:
        case Kind::Colour:
            return Scalar{constantOf(nodeField(*n.graph, "value"), n.ports.outputs.front().type)};
        case Kind::Point: {
            auto x = get<Scalar>(i, "x", ctx), y = get<Scalar>(i, "y", ctx);
            if (!x || !y)
                return std::nullopt;
            return PointSym{std::move(*x), std::move(*y)};
        }
        case Kind::Choose:
            return choose(i, ctx);
        case Kind::Calculate:
            return calculate(i, ctx);
        case Kind::Stagger:
            return stagger(i, ctx);
        case Kind::Progress:
            return progress(i, ctx);
        case Kind::Tag:
            return tag(i, ctx);
        case Kind::Tags:
            return tags(i, ctx);
        case Kind::Move:
            return move(i, ctx);
        case Kind::Fade: {
            auto in = textOf(i, "fade_in", PortType::Time, ctx), out = textOf(i, "fade_out", PortType::Time, ctx);
            auto before = get<NodeTags>(i, "before", ctx);
            if (!in || !out || !before)
                return std::nullopt;
            return NodeTags{before->text + "\\fad(" + *in + "," + *out + ")"};
        }
        case Kind::Transform:
            return transform(i, ctx);
        case Kind::Shape:
            if (!templateSafe(n.text))
                return refuse(i, "writes a ! or $, which the templater reads as code");
            return NodeDrawing{n.text, static_cast<int>(n.number)};
        case Kind::ForEach:
            return refuse(i, "gives a unit's place among the units, which has no templater variable");
        case Kind::ClipGradient:
        case Kind::Array:
        case Kind::Particles:
        case Kind::Build:
            return refuse(i, unitsRefusal(n.kind));
        case Kind::Highlights:
            return refuse(i, "gives a highlight's place among the highlights, which has no templater variable");
        case Kind::Retime:
            return refuse(i, "gives times only to an Emit's start and end");
        case Kind::Join:
            return refuse(i, "gives text only to the Emit of its Line");
        case Kind::Random:
            return refuse(i, "draws numbers the templater can't draw again");
        case Kind::Lua:
            return refuse(i, "runs in HikariSub's Lua helper, not in the templater");
        case Kind::AudioPeaks:
            return refuse(i, "reads the audio, which the templater can't");
        case Kind::TextShape:
            return refuse(i, "draws text with HikariSub's fonts, which the templater can't");
        case Kind::CombineShapes:
            return refuse(i, "combines drawings, which the templater can't");
        default:
            return refuse(i, "has no template form");
        }
    }

    std::optional<Sym> info(int i, const std::string &port, const Context &ctx)
    {
        static const std::map<std::string_view, std::string_view> kVariables{
            {"i", "i"},           {"n", "syln"},          {"start", "start"},     {"end", "end"},
            {"duration", "dur"},  {"kdur", "kdur"},       {"mid", "mid"},         {"left", "left"},
            {"center", "center"}, {"right", "right"},     {"width", "width"},     {"top", "top"},
            {"middle", "middle"}, {"bottom", "bottom"},   {"height", "height"},   {"x", "x"},
            {"y", "y"},           {"layer", "layer"},     {"line_index", "li"},   {"line_start", "lstart"},
            {"line_end", "lend"}, {"line_duration", "ldur"}, {"line_left", "lleft"}, {"line_center", "lcenter"},
            {"line_right", "lright"}, {"line_width", "lwidth"}, {"line_top", "ltop"}, {"line_middle", "lmiddle"},
            {"line_bottom", "lbottom"}, {"line_height", "lheight"}};
        static const std::map<std::string_view, std::string_view> kStyle{
            {"style_fontsize", "fontsize"}, {"style_scale_x", "scale_x"}, {"style_scale_y", "scale_y"},
            {"style_spacing", "spacing"},   {"style_angle", "angle"},     {"style_outline", "outline"},
            {"style_shadow", "shadow"},     {"style_alignment", "align"}};
        if (m_karaOK && m_unit == "char" && port == "i")
            return luaScalar("syll.i");
        if (const auto v = kVariables.find(port); v != kVariables.end())
            return variable(v->second);
        if (const auto s = kStyle.find(port); s != kStyle.end())
            return luaScalar("orgline.styleref." + std::string(s->second));
        if (port == "text")
            return luaScalar(ctx.scope == Scope::Line ? "orgline.text_stripped" : "syl.text_stripped");
        if (port == "position")
            return PointSym{variable("x"), variable("y")};
        return refuse(i, "gives " + port + ", which has no templater variable");
    }

    std::optional<Sym> choose(int i, const Context &ctx)
    {
        const CNode &n = node(i);
        auto index = get<Scalar>(i, "index", ctx);
        if (!index)
            return std::nullopt;
        if (n.list.empty())
            return refuse(i, "has no values");
        const auto count = static_cast<std::int64_t>(n.list.size());
        if (const auto k = constantNumber(*index)) {
            if (!std::isfinite(*k))
                return refuse(i, "has no value at that place");
            const auto at = static_cast<std::int64_t>(std::floor(*k)) - 1;
            return Scalar{n.list[static_cast<std::size_t>(((at % count) + count) % count)]};
        }
        std::string table = "({";
        for (std::size_t k = 0; k < n.list.size(); ++k)
            table += (k ? ", " : "") + operand(Scalar{n.list[k]});
        return luaScalar(table + "})[(math.floor(" + operand(*index) + ") - 1) % " + std::to_string(count) + " + 1]");
    }

    std::optional<Sym> calculate(int i, const Context &ctx)
    {
        const CNode &n = node(i);
        const node_math::Operation *op = node_math::operation(n.mode);
        if (!op)
            return std::nullopt;
        node_math::Operands constants{.ease = n.text};
        node_math::LuaOperands lua{.ease = n.text};
        bool constant = true;
        const auto take = [&](const Scalar &s, double &value, std::string &text) {
            const auto c = constantNumber(s);
            constant = constant && c.has_value();
            value = c.value_or(0);
            text = operand(s);
        };
        for (const node_math::OperationInput &input : op->inputs) {
            if (node_math::pointInput(input.port)) {
                auto p = get<PointSym>(i, input.port, ctx);
                if (!p)
                    return std::nullopt;
                node_math::Point &value = node_math::pointInput(constants, input.port);
                node_math::LuaPoint &text = node_math::pointInput(lua, input.port);
                take(p->x, value.x, text.x);
                take(p->y, value.y, text.y);
            } else if (auto s = get<Scalar>(i, input.port, ctx)) {
                take(*s, node_math::numberInput(constants, input.port), node_math::numberInput(lua, input.port));
            } else {
                return std::nullopt;
            }
        }
        if (constant)
            return Scalar{node_math::calculated(n.mode, constants).value};
        return luaScalar(node_math::luaOf(n.mode, lua));
    }

    std::optional<Sym> stagger(int i, const Context &ctx)
    {
        auto index = get<Scalar>(i, "index", ctx), count = get<Scalar>(i, "count", ctx), step = get<Scalar>(i, "step", ctx);
        if (!index || !count || !step)
            return std::nullopt;
        const std::string &from = node(i).mode;
        const std::string x = operand(*index), n = operand(*count), s = operand(*step);
        if (from == "end")
            return luaScalar("((" + n + " - " + x + ") * " + s + ")");
        if (from == "centre")
            return luaScalar("(math.abs(" + x + " - (" + n + " + 1) / 2) * " + s + ")");
        return luaScalar("((" + x + " - 1) * " + s + ")");
    }

    std::optional<Sym> progress(int i, const Context &ctx)
    {
        auto index = get<Scalar>(i, "index", ctx), count = get<Scalar>(i, "count", ctx);
        if (!index || !count)
            return std::nullopt;
        const std::string &ease = node(i).mode;
        if (const auto x = constantNumber(*index), n = constantNumber(*count); x && n)
            return Scalar{node_math::eased(*n > 1 ? (*x - 1) / (*n - 1) : 0.0, ease)};
        const std::string curve = ease == "in"       ? "t * t"
                                  : ease == "out"    ? "1 - (1 - t) * (1 - t)"
                                  : ease == "in_out" ? "(t < 0.5 and 2 * t * t or 1 - 2 * (1 - t) * (1 - t))"
                                                     : "t";
        return luaScalar("(function(i, n) local t = n > 1 and (i - 1) / (n - 1) or 0; t = math.max(0, math.min(1, t)); "
                         "return " + curve + " end)(" + operand(*index) + ", " + operand(*count) + ")");
    }

    std::optional<Sym> tag(int i, const Context &ctx)
    {
        const std::string &tag = node(i).mode;
        auto before = get<NodeTags>(i, "before", ctx);
        if (!before)
            return std::nullopt;
        std::optional<std::string> arg;
        if (tag == "raw")
            arg = textOf(i, "text", PortType::Text, ctx);
        else if (tag == "fn" || tag == "r")
            arg = textOf(i, "text", PortType::Text, ctx).transform([&](std::string t) { return "\\" + tag + t; });
        else if (tag == "pos" || tag == "org")
            arg = pointText(i, "point", ctx).transform([&](std::string p) { return "\\" + tag + "(" + p + ")"; });
        else if ((tag == "clip" || tag == "iclip") && (wired(i, "drawing") || !node(i).text.empty())) {
            if (wired(i, "drawing")) {
                if (auto d = get<NodeDrawing>(i, "drawing", ctx))
                    arg = clipTagOf(tag, *d);
            } else if (!templateSafe(node(i).text)) {
                return refuse(i, "writes a ! or $, which the templater reads as code");
            } else {
                arg = "\\" + tag + "(" + node(i).text + ")";
            }
        } else if (tag == "clip" || tag == "iclip") {
            auto a = pointText(i, "point", ctx), b = pointText(i, "point2", ctx);
            if (a && b)
                arg = "\\" + tag + "(" + *a + "," + *b + ")";
        } else if (tag == "fade") {
            std::string args;
            for (std::size_t k = 0; k < node(i).list.size(); ++k) {
                if (k)
                    args += ',';
                args += numberText(std::get<double>(node(i).list[k]));
            }
            arg = "\\fade(" + args + ")";
        } else if (tag == "c" || (tag.size() == 2 && tag[1] == 'c'))
            arg = textOf(i, "colour", PortType::Colour, ctx).transform([&](std::string c) { return "\\" + tag + c; });
        else if (tag == "alpha" || (tag.size() == 2 && tag[1] == 'a'))
            arg = textOf(i, "alpha", PortType::Alpha, ctx).transform([&](std::string a) { return "\\" + tag + a; });
        else
            arg = textOf(i, "value", PortType::Number, ctx).transform([&](std::string v) { return "\\" + tag + v; });
        if (!arg)
            return std::nullopt;
        return NodeTags{before->text + *arg};
    }

    std::optional<Sym> tags(int i, const Context &ctx)
    {
        auto before = get<NodeTags>(i, "before", ctx);
        if (!before)
            return std::nullopt;
        std::string out = before->text;
        for (const CNode::TagRow &row : node(i).tagRows) {
            const TagSpec *spec = nodeTagSpec(row.tag);
            if (!spec)
                return refuse(i, "holds an unknown tag");
            const bool fromPort = row.input && wired(i, row.tag);
            std::optional<std::string> part;
            switch (spec->kind) {
            case TagValueKind::Raw:
                if (fromPort)
                    part = textOf(i, row.tag, PortType::Text, ctx);
                else if (!templateSafe(row.value.asString()))
                    return refuse(i, "writes a ! or $, which the templater reads as code");
                else
                    part = row.value.asString();
                break;
            case TagValueKind::Font:
            case TagValueKind::Style:
                if (fromPort)
                    part = textOf(i, row.tag, PortType::Text, ctx).transform([&](std::string t) { return "\\" + row.tag + t; });
                else if (!templateSafe(row.value.asString()))
                    return refuse(i, "writes a ! or $, which the templater reads as code");
                else
                    part = "\\" + row.tag + row.value.asString();
                break;
            case TagValueKind::Point:
                if (fromPort) {
                    part = pointText(i, row.tag, ctx).transform([&](std::string p) { return "\\" + row.tag + "(" + p + ")"; });
                } else {
                    const auto &a = row.value.asArray();
                    part = "\\" + row.tag + "(" + numberText(a[0].asNumber()) + "," + numberText(a[1].asNumber()) + ")";
                }
                break;
            case TagValueKind::Clip:
                if (fromPort) {
                    if (auto d = get<NodeDrawing>(i, row.tag, ctx))
                        part = clipTagOf(row.tag, *d);
                } else if (row.value.isString()) {
                    if (!templateSafe(row.value.asString()))
                        return refuse(i, "writes a ! or $, which the templater reads as code");
                    part = "\\" + row.tag + "(" + row.value.asString() + ")";
                } else {
                    const auto &a = row.value.asArray();
                    part = "\\" + row.tag + "(" + numberText(a[0].asNumber()) + "," + numberText(a[1].asNumber()) + "," +
                           numberText(a[2].asNumber()) + "," + numberText(a[3].asNumber()) + ")";
                }
                break;
            case TagValueKind::Fade7:
                if (fromPort) {
                    part = textOf(i, row.tag, PortType::Text, ctx).transform([](std::string t) { return "\\fade(" + t + ")"; });
                } else {
                    std::string args;
                    for (std::size_t k = 0; k < row.value.asArray().size(); ++k) {
                        if (k)
                            args += ',';
                        args += numberText(row.value.asArray()[k].asNumber());
                    }
                    part = "\\fade(" + args + ")";
                }
                break;
            case TagValueKind::Colour:
                part = fromPort ? textOf(i, row.tag, PortType::Colour, ctx).transform([&](std::string c) { return "\\" + row.tag + c; })
                                : std::optional("\\" + row.tag + assColour(colourOf(row.value)));
                break;
            case TagValueKind::Alpha:
                part = fromPort ? textOf(i, row.tag, PortType::Alpha, ctx).transform([&](std::string a) { return "\\" + row.tag + a; })
                                : std::optional("\\" + row.tag + assAlpha(row.value.asNumber()));
                break;
            case TagValueKind::Number:
            case TagValueKind::Integer:
                part = fromPort ? textOf(i, row.tag, PortType::Number, ctx).transform([&](std::string v) { return "\\" + row.tag + v; })
                                : std::optional("\\" + row.tag + numberText(row.value.asNumber()));
                break;
            }
            if (!part)
                return std::nullopt;
            out += *part;
        }
        return NodeTags{std::move(out)};
    }

    std::optional<Sym> move(int i, const Context &ctx)
    {
        if (node(i).mode == "pieces")
            return refuse(i, "moves pieces inside a Build, which a template can't write yet");
        auto before = get<NodeTags>(i, "before", ctx);
        if (!before)
            return std::nullopt;
        std::optional<std::string> from, to;
        if (node(i).relative) {
            auto a = get<PointSym>(i, "from", ctx), b = get<PointSym>(i, "to", ctx);
            auto rot = get<Scalar>(i, "rotation", ctx), sc = get<Scalar>(i, "scale", ctx);
            if (!a || !b || !rot || !sc)
                return std::nullopt;
            const auto place = [&](const PointSym &p) -> std::string {
                const auto ox = constantNumber(p.x), oy = constantNumber(p.y);
                const auto r = constantNumber(*rot), s = constantNumber(*sc);
                if (ox && oy && r && s) {
                    const double rad = *r * std::numbers::pi / 180.0;
                    const double c = std::cos(rad), sn = std::sin(rad), k = *s / 100.0;
                    const double dx = toThousandths((*ox * c + *oy * sn) * k);
                    const double dy = toThousandths((-*ox * sn + *oy * c) * k);
                    const auto axis = [](std::string_view var, double d) {
                        if (d == 0)
                            return std::string(var);
                        return "!" + std::string(var) + (d < 0 ? " - " + numberText(-d) : " + " + numberText(d)) + "!";
                    };
                    return axis("$x", dx) + "," + axis("$y", dy);
                }
                const std::string px = operand(p.x), py = operand(p.y), pr = operand(*rot), ps = operand(*sc);
                const auto expr = [&](std::string_view var, std::string_view formula) {
                    return "!" + std::string(var) +
                           " + (function(ox, oy, r, s) local rad = r * math.pi / 180; return math.floor(((" +
                           std::string(formula) + ") * (s / 100)) * 1000 + 0.5) / 1000 end)(" + px + ", " + py + ", " +
                           pr + ", " + ps + ")!";
                };
                return expr("$x", "ox * math.cos(rad) + oy * math.sin(rad)") + "," +
                       expr("$y", "-ox * math.sin(rad) + oy * math.cos(rad)");
            };
            from = place(*a);
            to = place(*b);
        } else {
            from = pointText(i, "from", ctx);
            to = pointText(i, "to", ctx);
        }
        if (!from || !to)
            return std::nullopt;
        std::string out = before->text + "\\move(" + *from + "," + *to;
        if (node(i).flag) {
            auto t1 = textOf(i, "t1", PortType::Time, ctx), t2 = textOf(i, "t2", PortType::Time, ctx);
            if (!t1 || !t2)
                return std::nullopt;
            out += "," + *t1 + "," + *t2;
        }
        return NodeTags{out + ")"};
    }

    std::optional<Sym> transform(int i, const Context &ctx)
    {
        auto before = get<NodeTags>(i, "before", ctx), tags = get<NodeTags>(i, "tags", ctx);
        auto accel = get<Scalar>(i, "accel", ctx);
        if (!before || !tags || !accel)
            return std::nullopt;
        std::string out = before->text + "\\t(";
        if (node(i).flag) {
            auto t1 = textOf(i, "t1", PortType::Time, ctx), t2 = textOf(i, "t2", PortType::Time, ctx);
            if (!t1 || !t2)
                return std::nullopt;
            out += *t1 + "," + *t2 + ",";
        }
        const auto a = constantNumber(*accel);
        if (!a)
            return refuse(i, "takes an acceleration that is not a constant");
        if (*a != 1)
            out += numberText(*a) + ",";
        return NodeTags{out + tags->text + ")"};
    }

    static std::string unitsRefusal(Kind kind)
    {
        switch (kind) {
        case Kind::ClipGradient:
            return "cuts units into gradient strips, which a template can't write";
        case Kind::Array:
            return "copies units on a grid, circle or path, which a template can't write";
        case Kind::Particles:
            return "places units at random, which the templater can't repeat";
        case Kind::Build:
            return "builds one Line from pieces, which a template can't write yet";
        case Kind::Repeat:
            return "repeats inside another repeat, which a template can't";
        default:
            return "gives units the templater can't go through";
        }
    }

    struct Units {
        int forEach = kUnwired;
        std::string unit;
        bool skipBlank = false;
        int loop = kUnwired;
        int count = 1;
        bool multi = false;
        std::optional<std::string> fx;
    };

    std::optional<Units> unitsOf(int emit)
    {
        int at = wire(emit, "units").node;
        if (at == kUnwired)
            return refuse(emit, "has no units");
        Units u;
        if (node(at).kind == Kind::Repeat) {
            const auto count = get<Scalar>(at, "count", {}).and_then([](const Scalar &s) { return constantNumber(s); });
            if (!count || *count < 1 || *count != std::floor(*count))
                return refuse(at, "repeats a number of times that is not a constant whole number above 0");
            u.loop = at;
            u.count = static_cast<int>(*count);
            at = wire(at, "units").node;
            if (at == kUnwired)
                return refuse(u.loop, "has no units");
        }
        int highlights = kUnwired, inlineFx = kUnwired;
        while (node(at).kind == Kind::Highlights || node(at).kind == Kind::InlineFx) {
            int &seen = node(at).kind == Kind::Highlights ? highlights : inlineFx;
            if (seen != kUnwired)
                return refuse(at, node(at).kind == Kind::Highlights
                                      ? "gives highlights of highlights, which a template can't"
                                      : "keeps units by a second inline-fx, which a template can't");
            seen = at;
            at = wire(at, "units").node;
            if (at == kUnwired)
                return refuse(seen, "has no units");
        }
        if (node(at).kind == Kind::Repeat && (highlights != kUnwired || inlineFx != kUnwired))
            return refuse(at, "repeats before the highlights or inline-fx after it, which a template can't");
        if (node(at).kind != Kind::ForEach)
            return refuse(at, unitsRefusal(node(at).kind));
        u.forEach = at;
        u.unit = node(at).mode;
        u.skipBlank = node(at).flag;
        if (node(at).keepTags)
            return refuse(at, "Keeping the source Line's tags has no template form: the templater doesn't read them back.");
        if (u.unit == "line" && highlights != kUnwired)
            return refuse(highlights, "gives a Line's highlights, which a line template can't");
        if (u.unit == "line" && inlineFx != kUnwired)
            return refuse(inlineFx, "keeps Lines by inline-fx, which a line template can't");
        if (highlights != kUnwired) {
            if (node(highlights).flag != u.skipBlank)
                return refuse(highlights, "leaves out blank highlights only when its For each leaves out blank "
                                          "units, as a template's noblank does both");
            u.multi = true;
        }
        if (inlineFx != kUnwired) {
            const std::string &name = node(inlineFx).text;
            if (std::ranges::any_of(name, [](unsigned char c) { return std::isspace(c); }))
                return refuse(inlineFx, "keeps an inline-fx with a space in its name, which a template can't name");
            u.fx = name;
        }
        return u;
    }

    std::optional<std::string> retime(int emit, const Context &ctx)
    {
        const CNode::Input &start = wire(emit, "start"), &end = wire(emit, "end");
        if (start.node == kUnwired && end.node == kUnwired)
            return std::string();
        if (start.node == kUnwired || start.node != end.node || node(start.node).kind != Kind::Retime || start.port != 0 ||
            end.port != 1)
            return refuse(emit, "takes its start and end from something other than one Retime node");
        const int r = start.node;
        const std::string &mode = node(r).mode;
        if (ctx.scope == Scope::Line && mode != "line" && mode != "preline" && mode != "postline" && mode != "set")
            return refuse(r, "times a Line by a syllable");
        auto a = get<Scalar>(r, "start_offset", ctx), b = get<Scalar>(r, "end_offset", ctx);
        if (!a || !b)
            return std::nullopt;
        return "!retime(" + luaString(mode) + ", " + operand(*a) + ", " + operand(*b) + ")!";
    }

    static std::string textModifier(const std::string &unitText)
    {
        return unitText == "raw" ? "keeptags" : unitText == "none" ? "notext" : "";
    }

    std::optional<std::vector<TemplateLine>> emitLines(int emit)
    {
        const CNode &n = node(emit);
        const auto units = unitsOf(emit);
        if (!units)
            return std::nullopt;
        m_unit = units->unit;
        const Context ctx{units->unit == "line" ? Scope::Line : Scope::Unit, units->loop};
        const auto when = get<Scalar>(emit, "when", ctx);
        const auto layer = get<Scalar>(emit, "layer", ctx).and_then([](const Scalar &s) { return constantNumber(s); });
        auto times = retime(emit, ctx);
        auto tags = get<NodeTags>(emit, "tags", ctx);
        if (when && !when->constant)
            refuse(emit, "writes Lines on a condition, which a template can't");
        if (!layer)
            refuse(emit, "takes a Layer that is not a constant");
        if (!when || !when->constant || !layer || !times || !tags)
            return std::nullopt;
        if (!std::get<bool>(*when->constant))
            return std::vector<TemplateLine>{};

        std::vector<std::string> modifiers;
        const auto addModifier = [&](std::string m) {
            if (!m.empty())
                modifiers.push_back(std::move(m));
        };
        std::string body, joinText;
        bool joined = false;
        if (ctx.scope == Scope::Line) {
            if (units->skipBlank)
                return refuse(units->forEach, "leaves out blank Lines, which a line template can't");
            if (wired(emit, "drawing"))
                return refuse(emit, "draws in place of a Line's text, which a line template can't");
            if (wired(emit, "text")) {
                const int j = wire(emit, "text").node;
                if (node(j).kind != Kind::Join)
                    return refuse(emit, "writes a Line's text from something other than a Join of its syllables");
                const int syls = wire(j, "units").node;
                if (syls == kUnwired || node(syls).kind != Kind::ForEach || node(syls).mode != "syl" || node(syls).flag)
                    return refuse(j, "joins something other than every syllable of the Line");
                if (node(syls).keepTags)
                    return refuse(syls, "Keeping the source Line's tags has no template form: the templater doesn't read them back.");
                if (wired(j, "text"))
                    return refuse(j, "joins text of its own, which a line template can't");
                auto jtags = get<NodeTags>(j, "tags", Context{Scope::Unit, units->loop});
                if (!jtags)
                    return std::nullopt;
                addModifier(textModifier(node(j).mode));
                joinText = jtags->text.empty() ? std::string() : "{" + jtags->text + "}";
                joined = true;
            } else if (n.mode == "none") {
                return refuse(emit, "writes a Line without text, which a line template can't");
            } else {
                addModifier(textModifier(n.mode));
            }
        } else if (wired(emit, "text")) {
            auto t = textOf(emit, "text", PortType::Text, ctx);
            if (!t)
                return std::nullopt;
            body = *t;
            addModifier("notext");
        } else if (wired(emit, "drawing")) {
            auto d = get<NodeDrawing>(emit, "drawing", ctx);
            if (!d)
                return std::nullopt;
            tags->text += "\\p" + std::to_string(d->scale);
            body = d->commands;
            addModifier("notext");
        } else {
            addModifier(textModifier(n.mode));
        }
        if (units->count != 1)
            addModifier("loop " + std::to_string(units->count));
        if (units->multi)
            addModifier("multi");
        const std::string group = templateId(m_name, n.graph->id);
        if (units->fx)
            addModifier(units->fx->empty() ? "fxgroup " + group : "fx " + *units->fx);
        if (m_allStyles)
            addModifier("all");

        const std::string preLine = m_karaOK ? "line" : "pre-line";
        std::string head;
        if (ctx.scope == Scope::Line)
            head = joined ? preLine + " " + templateId(m_name, n.graph->id) : preLine;
        else if (units->unit == "furi")
            head = units->skipBlank ? "furi noblank" : "furi";
        else if (m_karaOK && units->unit == "char")
            head = units->skipBlank ? "char noblank" : "char";
        else
            head = std::string(units->skipBlank ? "syl noblank" : "syl") + (units->unit == "char" ? " char" : "");
        for (const std::string &m : modifiers)
            head += " " + m;
        const int layerValue = static_cast<int>(*layer);
        const std::string text = *times + (tags->text.empty() ? std::string() : "{" + tags->text + "}") + body;
        std::vector<TemplateLine> out;
        if (units->fx && units->fx->empty())
            out.push_back({0, wide(std::string(units->unit == "furi"               ? "code furi"
                                               : m_karaOK && units->unit == "char" ? "code char"
                                                                                   : "code syl") +
                                   (m_allStyles ? " all" : "")),
                           wide("fxgroup[" + luaString(group) + "] = (syl.inline_fx == \"\")")});
        out.push_back({layerValue, wide("template " + head), wide(text)});
        if (joined)
            out.push_back({layerValue, wide(std::string(m_karaOK ? "template lsyl " : "template line ") +
                                            templateId(m_name, n.graph->id)),
                           wide(joinText)});
        return out;
    }

    const Compiled &m_c;
    std::u8string_view m_name;
    bool m_allStyles = false;
    bool m_karaOK = false;
    std::string m_unit;
};

}

std::expected<std::vector<TemplateLine>, std::vector<NodeEffectProblem>>
exportTemplateLines(const NodeGraph &graph, std::u8string_view name, TemplateFormat format)
{
    const PluginNodesHeld plugins;
    std::vector<NodeEffectProblem> problems;
    for (const GraphProblem &p : validateGraph(graph))
        problems.push_back({p.node, std::nullopt, p.port.empty() ? p.message : p.port + " " + p.message});
    if (!problems.empty())
        return std::unexpected(std::move(problems));
    const Compiled compiled = compile(*flattenGraph(graph));
    if (!compiled.problems.empty())
        return std::unexpected(compiled.problems);
    TemplateWriter writer(compiled, name, graph.allStyles, format);
    std::vector<TemplateLine> lines = writer.lines();
    if (!writer.problems.empty())
        return std::unexpected(std::move(writer.problems));
    return lines;
}

std::expected<void, std::vector<NodeEffectProblem>> exportTemplateLines(EditSession &session, core::LineId graphLine,
                                                                        TemplateFormat format)
{
    const auto refused = [](std::string message) {
        return std::unexpected(std::vector<NodeEffectProblem>{{{}, std::nullopt, std::move(message)}});
    };
    for (const DocumentGraph &g : documentGraphs(session.document())) {
        if (g.line != graphLine)
            continue;
        if (!g.graph)
            return std::unexpected(std::vector<NodeEffectProblem>{{g.graph.error().node, std::nullopt, g.graph.error().message}});
        auto lines = exportTemplateLines(*g.graph, g.name, format);
        if (!lines)
            return std::unexpected(std::move(lines.error()));
        Command command;
        command.name = "Export as template lines";
        command.expectedRevision = session.revision();
        command.apply = [&](core::Document &document) {
            const std::vector<const core::LineRecord *> all = document.lines();
            const auto at = std::ranges::find(all, graphLine, &core::LineRecord::id);
            if (at == all.end())
                return false;
            const core::LineRecord source = **at;
            core::LineId after = graphLine;
            for (const TemplateLine &t : *lines) {
                core::LineRecord line = source;
                line.layer = core::IntField{wide(std::to_string(t.layer)), t.layer};
                line.effect = t.effect;
                line.text = t.text;
                const auto added = document.insertLineAfter(after, std::move(line));
                if (!added)
                    return false;
                after = *added;
            }
            if (format == TemplateFormat::KaraOK) {
                const auto key = karaoke_templates::kModeKey, value = karaoke_templates::kModeKaraOK;
                if (!document.setScriptInfo(std::u8string(key.begin(), key.end()),
                                            std::u8string(value.begin(), value.end())))
                    return false;
            }
            return true;
        };
        if (!session.run(command))
            return refused("the file did not take the template Lines");
        return {};
    }
    return refused("the Line is not a graph Line");
}

}
