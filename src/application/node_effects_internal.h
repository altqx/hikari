#pragma once

#include "hikari/application/node_effects.h"
#include "hikari/application/node_graph.h"

#include <map>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace hikari::application::node_effects_detail {

enum class Kind {
    ForEach, Repeat, Frames, ClipGradient, Array, Particles, Highlights, InlineFx, Info, SourceTags, Number, Text, Colour, Point,
    Choose, Calculate, Compare, Progress, Random, Retime, Stagger, Tag, Tags, Move, Fade, Transform, Gradient, Shape,
    TextShape, CombineShapes, AudioPeaks, Join, Build, Emit, Lua
};

enum class Level { Constant, Line, Element };

enum class UnitKind { Line, Syl, Char, Furi };

inline constexpr int kUnwired = -1;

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
        json::Json value;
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

Compiled compile(const NodeGraph &flat);
std::string narrow(std::u8string_view s);
std::u8string wide(std::string_view s);
NodeColour colourOf(const json::Json &value);
NodeValue constantOf(const json::Json &value, PortType type);
std::string assColour(const NodeColour &c);
std::string assAlpha(double a);
std::string clipTagOf(std::string_view tag, const NodeDrawing &d);
double toThousandths(double v);

}
