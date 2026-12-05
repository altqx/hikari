#include "hikari/application/node_math.h"

#include <algorithm>
#include <array>
#include <cmath>
#include <numbers>

namespace hikari::application::node_math {

namespace {

constexpr OperationInput kTwo[] = {{"a", "a"}, {"b", "b"}};
constexpr OperationInput kOne[] = {{"a", "a"}};
constexpr OperationInput kClamp[] = {{"a", "value"}, {"b", "low"}, {"c", "high"}};
constexpr OperationInput kLerp[] = {{"a", "a"}, {"b", "b"}, {"c", "t"}};
constexpr OperationInput kMapRange[] = {
    {"a", "value"}, {"b", "from low"}, {"c", "from high"}, {"d", "to low"}, {"e", "to high"}};
constexpr OperationInput kSnap[] = {{"a", "value"}, {"b", "step"}};
constexpr OperationInput kAtan2[] = {{"a", "y"}, {"b", "x"}};
constexpr OperationInput kPoints[] = {{"p", "from"}, {"q", "to"}};
constexpr OperationInput kWave[] = {{"a", "phase"}, {"b", "low"}, {"c", "high"}};
constexpr OperationInput kEase[] = {{"a", "t"}};

constexpr std::array kOperations{
    Operation{"add", kTwo},           Operation{"subtract", kTwo},     Operation{"multiply", kTwo},
    Operation{"divide", kTwo},        Operation{"modulo", kTwo},       Operation{"power", kTwo},
    Operation{"minimum", kTwo},       Operation{"maximum", kTwo},      Operation{"floor", kOne},
    Operation{"ceil", kOne},          Operation{"round", kOne},        Operation{"absolute", kOne},
    Operation{"negate", kOne},        Operation{"sine", kOne},         Operation{"cosine", kOne},
    Operation{"clamp", kClamp},       Operation{"lerp", kLerp},        Operation{"map_range", kMapRange},
    Operation{"snap", kSnap},         Operation{"sign", kOne},         Operation{"fraction", kOne},
    Operation{"square_root", kOne},   Operation{"log", kOne},          Operation{"exp", kOne},
    Operation{"tangent", kOne},       Operation{"atan2", kAtan2},      Operation{"distance", kPoints},
    Operation{"angle", kPoints},      Operation{"wave_sine", kWave},   Operation{"wave_triangle", kWave},
    Operation{"wave_square", kWave},  Operation{"wave_saw", kWave},    Operation{"ease", kEase, true},
};

double millionths(double v)
{
    return std::floor(v * 1e6 + 0.5) / 1e6;
}

std::string luaMillionths(const std::string &v)
{
    return "(math.floor(" + v + " * 1e6 + 0.5) / 1e6)";
}

double degrees(double radians)
{
    return radians * 180 / std::numbers::pi;
}

double waveShape(std::string_view op, double phase)
{
    const double f = phase - std::floor(phase);
    if (op == "wave_sine")
        return millionths((1 - std::cos(f * 2 * std::numbers::pi)) / 2);
    if (op == "wave_triangle")
        return f < 0.5 ? 2 * f : 2 - 2 * f;
    if (op == "wave_square")
        return f < 0.5 ? 0 : 1;
    return f;
}

std::string luaWaveShape(std::string_view op)
{
    if (op == "wave_sine")
        return luaMillionths("((1 - math.cos(f * 2 * math.pi)) / 2)");
    if (op == "wave_triangle")
        return "(f < 0.5 and 2 * f or 2 - 2 * f)";
    if (op == "wave_square")
        return "(f < 0.5 and 0 or 1)";
    return "f";
}

std::string call(std::string_view params, std::string_view body, std::initializer_list<std::string> args)
{
    std::string out = "(function(" + std::string(params) + ") " + std::string(body) + " end)(";
    bool first = true;
    for (const std::string &a : args) {
        out += (first ? "" : ", ") + a;
        first = false;
    }
    return out + ")";
}

}

bool pointInput(std::string_view port)
{
    return port == "p" || port == "q";
}

double &numberInput(Operands &in, std::string_view port)
{
    return port == "a" ? in.a : port == "b" ? in.b : port == "c" ? in.c : port == "d" ? in.d : in.e;
}

std::string &numberInput(LuaOperands &in, std::string_view port)
{
    return port == "a" ? in.a : port == "b" ? in.b : port == "c" ? in.c : port == "d" ? in.d : in.e;
}

Point &pointInput(Operands &in, std::string_view port)
{
    return port == "p" ? in.p : in.q;
}

LuaPoint &pointInput(LuaOperands &in, std::string_view port)
{
    return port == "p" ? in.p : in.q;
}

std::span<const Operation> operations()
{
    return kOperations;
}

const Operation *operation(std::string_view name)
{
    const auto it = std::ranges::find(kOperations, name, &Operation::name);
    return it == kOperations.end() ? nullptr : &*it;
}

double eased(double t, std::string_view ease)
{
    t = std::clamp(t, 0.0, 1.0);
    if (ease == "in")
        return t * t;
    if (ease == "out")
        return 1 - (1 - t) * (1 - t);
    if (ease == "in_out")
        return t < 0.5 ? 2 * t * t : 1 - 2 * (1 - t) * (1 - t);
    return t;
}

std::string luaEased(std::string_view t, std::string_view ease)
{
    const std::string curve = ease == "in"       ? "t * t"
                              : ease == "out"    ? "1 - (1 - t) * (1 - t)"
                              : ease == "in_out" ? "(t < 0.5 and 2 * t * t or 1 - 2 * (1 - t) * (1 - t))"
                                                 : "t";
    return call("t", "t = math.max(0, math.min(1, t)); return " + curve, {std::string(t)});
}

Result calculated(std::string_view op, const Operands &in)
{
    const double a = in.a, b = in.b, c = in.c;
    if (op == "add")
        return {a + b};
    if (op == "subtract")
        return {a - b};
    if (op == "multiply")
        return {a * b};
    if (op == "divide")
        return {a / b};
    if (op == "modulo")
        return {a - std::floor(a / b) * b};
    if (op == "power")
        return {std::pow(a, b)};
    if (op == "minimum")
        return {std::min(a, b)};
    if (op == "maximum")
        return {std::max(a, b)};
    if (op == "floor")
        return {std::floor(a)};
    if (op == "ceil")
        return {std::ceil(a)};
    if (op == "round")
        return {std::floor(a + 0.5)};
    if (op == "absolute")
        return {std::fabs(a)};
    if (op == "sine" || op == "cosine") {
        const double radians = a * std::numbers::pi / 180;
        return {millionths(op == "sine" ? std::sin(radians) : std::cos(radians))};
    }
    if (op == "clamp")
        return {std::min(std::max(a, b), c)};
    if (op == "lerp")
        return {a + (b - a) * c};
    if (op == "map_range")
        return {in.d + (a - b) * (in.e - in.d) / (c - b)};
    if (op == "snap")
        return {b > 0 ? std::floor(a / b + 0.5) * b : a};
    if (op == "sign")
        return {a > 0 ? 1.0 : a < 0 ? -1.0 : 0.0};
    if (op == "fraction")
        return {a - std::floor(a)};
    if (op == "square_root") {
        if (a < 0)
            return {0, "takes the square root of a negative number, so it gives 0"};
        return {std::sqrt(a)};
    }
    if (op == "log") {
        if (a <= 0)
            return {0, "takes the log of 0 or less, so it gives 0"};
        return {millionths(std::log(a))};
    }
    if (op == "exp")
        return {millionths(std::exp(a))};
    if (op == "tangent")
        return {millionths(std::tan(a * std::numbers::pi / 180))};
    if (op == "atan2")
        return {millionths(degrees(std::atan2(a, b)))};
    if (op == "distance") {
        const double dx = in.q.x - in.p.x, dy = in.q.y - in.p.y;
        return {std::sqrt(dx * dx + dy * dy)};
    }
    if (op == "angle")
        return {millionths(degrees(std::atan2(in.p.y - in.q.y, in.q.x - in.p.x)))};
    if (op.starts_with("wave_"))
        return {b + (c - b) * waveShape(op, a)};
    if (op == "ease")
        return {eased(a, in.ease)};
    return {-a};
}

std::string luaOf(std::string_view op, const LuaOperands &in)
{
    const std::string &a = in.a, &b = in.b, &c = in.c;
    const auto infix = [&](std::string_view sign) { return "(" + a + " " + std::string(sign) + " " + b + ")"; };
    if (op == "add")
        return infix("+");
    if (op == "subtract")
        return infix("-");
    if (op == "multiply")
        return infix("*");
    if (op == "divide")
        return infix("/");
    if (op == "modulo")
        return infix("%");
    if (op == "power")
        return infix("^");
    if (op == "minimum")
        return "math.min(" + a + ", " + b + ")";
    if (op == "maximum")
        return "math.max(" + a + ", " + b + ")";
    if (op == "floor")
        return "math.floor(" + a + ")";
    if (op == "ceil")
        return "math.ceil(" + a + ")";
    if (op == "round")
        return "math.floor(" + a + " + 0.5)";
    if (op == "absolute")
        return "math.abs(" + a + ")";
    if (op == "sine" || op == "cosine")
        return luaMillionths("math." + std::string(op == "sine" ? "sin" : "cos") + "(" + a + " * math.pi / 180)");
    if (op == "clamp")
        return "math.min(math.max(" + a + ", " + b + "), " + c + ")";
    if (op == "lerp")
        return "(" + a + " + (" + b + " - " + a + ") * " + c + ")";
    if (op == "map_range")
        return call("v, fl, fh, tl, th", "return tl + (v - fl) * (th - tl) / (fh - fl)", {a, b, c, in.d, in.e});
    if (op == "snap")
        return call("v, s", "if s > 0 then return math.floor(v / s + 0.5) * s end return v", {a, b});
    if (op == "sign")
        return call("v", "if v > 0 then return 1 elseif v < 0 then return -1 end return 0", {a});
    if (op == "fraction")
        return call("v", "return v - math.floor(v)", {a});
    if (op == "square_root")
        return call("v", "if v < 0 then return 0 end return math.sqrt(v)", {a});
    if (op == "log")
        return call("v", "if v <= 0 then return 0 end return " + luaMillionths("math.log(v)"), {a});
    if (op == "exp")
        return luaMillionths("math.exp(" + a + ")");
    if (op == "tangent")
        return luaMillionths("math.tan(" + a + " * math.pi / 180)");
    if (op == "atan2")
        return luaMillionths("(math.atan2(" + a + ", " + b + ") * 180 / math.pi)");
    if (op == "distance")
        return call("dx, dy", "return math.sqrt(dx * dx + dy * dy)",
                    {"(" + in.q.x + " - " + in.p.x + ")", "(" + in.q.y + " - " + in.p.y + ")"});
    if (op == "angle")
        return luaMillionths("(math.atan2(" + in.p.y + " - " + in.q.y + ", " + in.q.x + " - " + in.p.x + ") * 180 / math.pi)");
    if (op.starts_with("wave_"))
        return call("p, lo, hi", "local f = p - math.floor(p); return lo + (hi - lo) * " + luaWaveShape(op), {a, b, c});
    if (op == "ease")
        return luaEased(a, in.ease);
    return "(-" + a + ")";
}

}
