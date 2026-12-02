#pragma once

#include <optional>
#include <span>
#include <string>
#include <string_view>

namespace hikari::application::node_math {

// An input Calculate reads for an operation, with the name the Node panel gives it there.
struct OperationInput {
    std::string_view port;
    std::string_view label;
};

struct Operation {
    std::string_view name;
    std::span<const OperationInput> inputs;
    bool eased = false;
};

std::span<const Operation> operations();
const Operation *operation(std::string_view name);

struct Point {
    double x = 0, y = 0;
};

struct Operands {
    double a = 0, b = 0, c = 0, d = 0, e = 0;
    Point p, q;
    std::string_view ease;
};

struct Result {
    double value = 0;
    // square_root of a negative number or log of 0 or less: value is 0.
    std::optional<std::string> problem;
};

Result calculated(std::string_view op, const Operands &in);

// Lua operands, each already safe to place inside an expression.
struct LuaPoint {
    std::string x, y;
};

struct LuaOperands {
    std::string a, b, c, d, e;
    LuaPoint p, q;
    std::string_view ease;
};

bool pointInput(std::string_view port);
// The Number input named `port`, "a" to "e"; the Point input "p" or "q".
double &numberInput(Operands &in, std::string_view port);
std::string &numberInput(LuaOperands &in, std::string_view port);
Point &pointInput(Operands &in, std::string_view port);
LuaPoint &pointInput(LuaOperands &in, std::string_view port);

// The same operation as a Lua 5.1 expression that gives the same doubles.
std::string luaOf(std::string_view op, const LuaOperands &in);

double eased(double t, std::string_view ease);
std::string luaEased(std::string_view t, std::string_view ease);

}
