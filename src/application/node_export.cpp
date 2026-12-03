#include "node_effects_internal.h"
#include "node_export_runtime.h"

#include "hikari/application/karaoke_layout.h"
#include "hikari/application/karaoke_templates.h"
#include "hikari/application/node_catalogue.h"
#include "hikari/application/node_math.h"
#include "hikari/application/node_random.h"
#include "hikari/application/node_tags.h"

#include <algorithm>
#include <cctype>
#include <cmath>
#include <cstdint>
#include <limits>
#include <map>
#include <numbers>
#include <optional>
#include <string>
#include <string_view>
#include <variant>
#include <vector>

namespace hikari::application {

using karaoke_layout::numberText;
using namespace node_effects_detail;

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
    UnitKind unitKind = UnitKind::Syl;
    int highlights = kUnwired;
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

UnitKind unitKindOf(std::string_view unit)
{
    if (unit == "line")
        return UnitKind::Line;
    if (unit == "char")
        return UnitKind::Char;
    if (unit == "furi")
        return UnitKind::Furi;
    return UnitKind::Syl;
}

int scopeCode(std::string_view name)
{
    return static_cast<int>(node_random::scope(name).value_or(node_random::Scope::Element));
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
        if (m_needsRuntime && problems.empty())
            out.insert(out.begin(), TemplateLine{0, u8"code once", wide(kNodeExportRuntimeLua)});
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

    std::string seedArgs(int i, std::string_view scopeName, const Context &ctx)
    {
        m_needsRuntime = true;
        const int sc = scopeCode(scopeName);
        const auto gs = static_cast<std::uint64_t>(m_c.flat.seed);
        const auto gl = static_cast<std::uint32_t>(gs & 0xFFFFFFFFULL);
        const auto gh = static_cast<std::uint32_t>(gs >> 32);
        const int nseed = static_cast<int>(node(i).number);
        std::string loops = "nil";
        if (sc == static_cast<int>(node_random::Scope::Element) &&
            (ctx.highlights != kUnwired || ctx.loop != kUnwired)) {
            loops = "{";
            if (ctx.highlights != kUnwired)
                loops += std::to_string(ctx.highlights) + ",hk_hl(basesyl,syl)";
            if (ctx.loop != kUnwired) {
                if (loops.size() > 1)
                    loops += ",";
                loops += std::to_string(ctx.loop) + ",j";
            }
            loops += "}";
        }
        return std::to_string(sc) + "," + std::to_string(gl) + "," + std::to_string(gh) + "," +
               std::to_string(nseed) + "," + luaString(node(i).graph->id) + "," +
               std::to_string(static_cast<int>(ctx.unitKind)) + ",orgline,basesyl,syl,syll," + loops;
    }

    std::string particleCall(int i, const Context &parent, int part, const std::string &w, const std::string &ht)
    {
        const int area = node(i).mode == "ellipse" ? 1 : 0;
        return "hk_particle(" + seedArgs(i, node(i).text, parent) + ",j," + std::to_string(area) + "," + w + "," + ht +
               "," + std::to_string(part) + ")";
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
        case Kind::Particles: {
            if (i != ctx.loop)
                return refuse(i, "is read outside its units");
            if (name == "index")
                return luaScalar("j");
            if (name == "count")
                return luaScalar("maxj");
            const Context parent{ctx.scope, ctx.unitKind, ctx.highlights, kUnwired};
            if (name == "random")
                return luaScalar(particleCall(i, parent, 3, "0", "0"));
            if (name == "offset" || name == "position") {
                auto w = get<Scalar>(i, "width", parent), ht = get<Scalar>(i, "height", parent);
                if (!w || !ht)
                    return std::nullopt;
                const std::string ws = operand(*w), hs = operand(*ht);
                Scalar ox = luaScalar(particleCall(i, parent, 1, ws, hs));
                Scalar oy = luaScalar(particleCall(i, parent, 2, ws, hs));
                if (name == "position")
                    return PointSym{luaScalar("(" + operand(variable("x")) + " + " + ox.lua + ")"),
                                    luaScalar("(" + operand(variable("y")) + " + " + oy.lua + ")")};
                return PointSym{std::move(ox), std::move(oy)};
            }
            return refuse(i, "gives its units only to an Emit");
        }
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
        case Kind::Random: {
            auto lo = get<Scalar>(i, "min", ctx), hi = get<Scalar>(i, "max", ctx), step = get<Scalar>(i, "step", ctx);
            if (!lo || !hi || !step)
                return std::nullopt;
            return luaScalar("hk_rand(" + seedArgs(i, n.mode, ctx) + "," + operand(*lo) + "," + operand(*hi) + "," +
                             operand(*step) + ")");
        }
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
        case Kind::Build:
            return refuse(i, unitsRefusal(n.kind));
        case Kind::Highlights:
            return refuse(i, "gives a highlight's place among the highlights, which has no templater variable");
        case Kind::Retime:
            return refuse(i, "gives times only to an Emit's start and end");
        case Kind::Join:
            return refuse(i, "gives text only to the Emit of its Line");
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
                arg = clipTagOf(tag, NodeDrawing{node(i).text, 1});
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
                    part = clipTagOf(row.tag, NodeDrawing{row.value.asString(), 1});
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
            return "places particles inside another loop, which a template can't";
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
        int highlights = kUnwired;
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
        if (node(at).kind == Kind::Repeat || node(at).kind == Kind::Particles) {
            const bool isParticles = node(at).kind == Kind::Particles;
            const auto count = get<Scalar>(at, "count", {}).and_then([](const Scalar &s) { return constantNumber(s); });
            if (!count || *count < 1 || *count != std::floor(*count) ||
                *count > static_cast<double>(std::numeric_limits<int>::max()))
                return refuse(at, isParticles
                                      ? "places a number of particles that is not a constant whole number above 0"
                                      : "repeats a number of times that is not a constant whole number above 0");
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
        if ((node(at).kind == Kind::Repeat || node(at).kind == Kind::Particles) &&
            (highlights != kUnwired || inlineFx != kUnwired))
            return refuse(at, node(at).kind == Kind::Particles
                                  ? "places particles before the highlights or inline-fx after it, which a template can't"
                                  : "repeats before the highlights or inline-fx after it, which a template can't");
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
            u.highlights = highlights;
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
        const Context ctx{units->unit == "line" ? Scope::Line : Scope::Unit, unitKindOf(units->unit),
                          units->highlights, units->loop};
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
                auto jtags = get<NodeTags>(j, "tags", Context{Scope::Unit, UnitKind::Syl, kUnwired, units->loop});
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
    bool m_needsRuntime = false;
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
